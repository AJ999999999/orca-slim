use crate::compaction_loop::emit_compaction_state;
use crate::dispatch_mcp::{resolve_mcp_servers_for_project, try_handle_mcp};
use crate::events::EventBus;
use crate::watchers::WorktreeWatcherRegistry;
use chrono::Utc;
use orca_acp::{
    discover_agent_capabilities, parse_session_capabilities, AcpEvent, AcpImageAttachment,
    AcpLaunchOptions, AcpModelOption, AcpTransportSession, AgyBrainObserver, CompactionAction,
    IdleCompactionController, RewindCheckpointService, WarmAcpPool,
};
use orca_context::{
    build_immutable_kernel, compile_prompt_ir, load_skill_index,
    reconcile_bot_models_with_catalog, resolve_project_config, CacheTier, PromptBlock,
    StructuredHandoffPacket, TrustLevel,
};
use orca_mcp::SharedMcpHost;
use orca_protocol::{
    AcpEventNotification, AcpPromptRequestNotification, AgentKind, AgentSessionRecord,
    DaemonHealth, DaemonNotification, MailboxEventNotification, PermissionMode, ProjectConfig,
    ProjectRecord, RpcRequest, RpcResponse, WorktreeKind, WorktreeRecord,
};
use orca_pty::{PtyHost, SpawnPtyOptions};
use orca_storage::{CoreDb, IndexDb, InsightRecord};
use orca_workspace::fs_ops::{open_contained_regular_file, SelfWriteRegistry};
use orca_workspace::git_ops::{add_worktree, archive_linked_worktree, remove_worktree};
use orca_workspace::materializer::{build_materialize_spec, materialize_worktree_content};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, Notify, Semaphore};
use uuid::Uuid;

pub struct DaemonState {
    pub endpoint: String,
    pub core_db: CoreDb,
    pub index_db: IndexDb,
    pub pty_host: PtyHost,
    pub active_sessions: Mutex<HashMap<String, Arc<AcpTransportSession>>>,
    pub compaction: Mutex<IdleCompactionController>,
    pub scheduler: Mutex<crate::scheduler_loop::SchedulerRuntime>,
    pub event_bus: EventBus,
    pub mcp_host: SharedMcpHost,
    pub pending_prompts: Mutex<HashMap<(String, String), AcpPromptRequestNotification>>,
    pub brain_observers: Mutex<HashMap<String, AgyBrainObserver>>,
    pub watchers: WorktreeWatcherRegistry,
    pub self_writes: Arc<SelfWriteRegistry>,
    pub ledger_dir: PathBuf,
    pub hmac_secret: Vec<u8>,
    /// Per-hop read-only consult semaphores (level 0 -> level 1) to prevent re-entrant deadlocks.
    pub consult_semaphores: [Arc<Semaphore>; 2],
    pub consult_counts: Mutex<HashMap<String, u32>>,
    pub acp_pool: Arc<WarmAcpPool>,
    pub v2: Arc<crate::v2_rpc::V2Runtime>,
    pub shutdown: Arc<Notify>,
}

pub fn canonical_request_id_key(request_id: &Value) -> String {
    match request_id {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

const MAX_LIVE_TOOL_INPUT_BYTES: usize = 8_192;
const MAX_LIVE_TOOL_OUTPUT_BYTES: usize = 16_384;
const MAX_LIVE_TOOL_DIFF_BYTES: usize = 32_768;

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated]", &s[..end])
}

fn truncate_json_bytes(val: &Value, max_bytes: usize) -> Value {
    let serialized = serde_json::to_string(val).unwrap_or_default();
    if serialized.len() <= max_bytes {
        return val.clone();
    }
    Value::String(truncate_utf8_bytes(&serialized, max_bytes))
}

fn cap_acp_event_for_storage(ev: &AcpEvent) -> AcpEvent {
    match ev {
        AcpEvent::ToolUpdate {
            call_id,
            name,
            status,
            kind,
            child_agent_id,
            locations,
            input,
            output,
            diff,
        } => AcpEvent::ToolUpdate {
            call_id: call_id.clone(),
            name: name.clone(),
            status: status.clone(),
            kind: kind.clone(),
            child_agent_id: child_agent_id.clone(),
            locations: locations.clone(),
            input: input
                .as_ref()
                .map(|v| truncate_json_bytes(v, MAX_LIVE_TOOL_INPUT_BYTES)),
            output: output
                .as_ref()
                .map(|v| truncate_json_bytes(v, MAX_LIVE_TOOL_OUTPUT_BYTES)),
            diff: diff
                .as_deref()
                .map(|d| truncate_utf8_bytes(d, MAX_LIVE_TOOL_DIFF_BYTES)),
        },
        other => other.clone(),
    }
}

pub fn spawn_acp_event_pump(
    state: Arc<DaemonState>,
    session_id: String,
    mut ev_rx: mpsc::UnboundedReceiver<AcpEvent>,
) {
    tokio::spawn(async move {
        const DELTA_FLUSH_WINDOW: std::time::Duration = std::time::Duration::from_millis(60);

        let lookup_epoch = |state: &DaemonState, session_id: &str| -> i64 {
            state
                .core_db
                .get_agent_session(session_id)
                .ok()
                .flatten()
                .map(|r| r.context_epoch)
                .unwrap_or(1)
        };

        let emit_event = |state: &DaemonState, session_id: &str, epoch: i64, ev: &AcpEvent| {
            let bounded = cap_acp_event_for_storage(ev);
            if let Ok(payload) = serde_json::to_value(&bounded) {
                if let Ok(seq) = state.core_db.append_journal_event(
                    session_id,
                    epoch,
                    None,
                    "acp.event",
                    &payload,
                    None,
                ) {
                    state
                        .event_bus
                        .publish(DaemonNotification::AcpEvent(AcpEventNotification {
                            session_id: session_id.to_string(),
                            seq,
                            epoch,
                            turn_id: None,
                            event: payload,
                        }));
                }
            }
        };

        let mut pending_text = String::new();
        let mut pending_thinking = String::new();
        let mut flush_deadline: Option<tokio::time::Instant> = None;

        let flush_pending = |state: &DaemonState,
                             session_id: &str,
                             pending_thinking: &mut String,
                             pending_text: &mut String,
                             flush_deadline: &mut Option<tokio::time::Instant>| {
            if pending_thinking.is_empty() && pending_text.is_empty() {
                *flush_deadline = None;
                return;
            }
            let epoch = lookup_epoch(state, session_id);
            if !pending_thinking.is_empty() {
                let text = std::mem::take(pending_thinking);
                emit_event(state, session_id, epoch, &AcpEvent::ThinkingDelta { text });
            }
            if !pending_text.is_empty() {
                let text = std::mem::take(pending_text);
                emit_event(state, session_id, epoch, &AcpEvent::TextDelta { text });
            }
            *flush_deadline = None;
        };

        loop {
            let next_ev = match flush_deadline {
                Some(deadline) => tokio::select! {
                    ev = ev_rx.recv() => ev,
                    _ = tokio::time::sleep_until(deadline) => {
                        flush_pending(
                            &state,
                            &session_id,
                            &mut pending_thinking,
                            &mut pending_text,
                            &mut flush_deadline,
                        );
                        continue;
                    }
                },
                None => ev_rx.recv().await,
            };

            let Some(ev) = next_ev else {
                flush_pending(
                    &state,
                    &session_id,
                    &mut pending_thinking,
                    &mut pending_text,
                    &mut flush_deadline,
                );
                break;
            };

            match ev {
                AcpEvent::TextDelta { text } => {
                    if !pending_thinking.is_empty() {
                        flush_pending(
                            &state,
                            &session_id,
                            &mut pending_thinking,
                            &mut pending_text,
                            &mut flush_deadline,
                        );
                    }
                    pending_text.push_str(&text);
                    if flush_deadline.is_none() {
                        flush_deadline = Some(tokio::time::Instant::now() + DELTA_FLUSH_WINDOW);
                    }
                    continue;
                }
                AcpEvent::ThinkingDelta { text } => {
                    if !pending_text.is_empty() {
                        flush_pending(
                            &state,
                            &session_id,
                            &mut pending_thinking,
                            &mut pending_text,
                            &mut flush_deadline,
                        );
                    }
                    pending_thinking.push_str(&text);
                    if flush_deadline.is_none() {
                        flush_deadline = Some(tokio::time::Instant::now() + DELTA_FLUSH_WINDOW);
                    }
                    continue;
                }
                other => {
                    flush_pending(
                        &state,
                        &session_id,
                        &mut pending_thinking,
                        &mut pending_text,
                        &mut flush_deadline,
                    );
                    let epoch = lookup_epoch(&state, &session_id);

                    match &other {
                        AcpEvent::RequestPrompt {
                            request_id,
                            method,
                            params,
                        } => {
                            let kind = if method.to_ascii_lowercase().contains("elicit") {
                                "elicitation"
                            } else {
                                "permission"
                            };
                            let notif = AcpPromptRequestNotification {
                                session_id: session_id.clone(),
                                request_id: request_id.clone(),
                                kind: kind.to_string(),
                                method: method.clone(),
                                params: params.clone(),
                                created_at: Utc::now().timestamp_millis(),
                            };
                            let key = (session_id.clone(), canonical_request_id_key(request_id));
                            state.pending_prompts.lock().await.insert(key, notif.clone());
                            state
                                .event_bus
                                .publish(DaemonNotification::AcpPromptRequest(notif));
                        }
                        AcpEvent::UsageUpdate { usage } => {
                            let now_ms = Utc::now().timestamp_millis();
                            let action = {
                                let mut comp = state.compaction.lock().await;
                                comp.on_usage_observed(&session_id, usage, now_ms)
                            };
                            if let Ok(Some(mut rec)) = state.core_db.get_agent_session(&session_id)
                            {
                                rec.last_usage = Some(usage.clone());
                                if let CompactionAction::Schedule { deadline_at_ms } = action {
                                    rec.compaction_deadline_at = Some(deadline_at_ms);
                                }
                                rec.updated_at = now_ms;
                                let _ = state.core_db.upsert_agent_session(&rec);
                            }
                            if let CompactionAction::Schedule { deadline_at_ms } = action {
                                emit_compaction_state(
                                    &state,
                                    &session_id,
                                    epoch,
                                    "scheduled",
                                    Some(deadline_at_ms),
                                );
                            }
                        }
                        AcpEvent::SessionExit { .. } => {
                            state.active_sessions.lock().await.remove(&session_id);
                        }
                        _ => {}
                    }

                    emit_event(&state, &session_id, epoch, &other);
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
async fn build_interactive_launch_options(
    state: &Arc<DaemonState>,
    session_id: &str,
    project: &ProjectRecord,
    worktree: &WorktreeRecord,
    agent: AgentKind,
    permission_mode: PermissionMode,
    requested_model: Option<String>,
    requested_effort: Option<String>,
    requested_context_window: Option<u64>,
    resume_native_id: Option<String>,
) -> AcpLaunchOptions {
    let wt_path = PathBuf::from(&worktree.path);
    let resolved_cfg = resolve_project_config(None, None, None, Some(&project.config));

    let mut blocks = vec![build_immutable_kernel(&project.name, &worktree.path)];
    if let Some(ref instr_rel) = resolved_cfg.instructions_path {
        if let Ok(content) =
            open_contained_regular_file(&wt_path, Path::new(instr_rel), 32 * 1024)
        {
            blocks.push(PromptBlock {
                id: "project.instructions".into(),
                label: format!("Project Instructions ({instr_rel})"),
                trust: TrustLevel::UntrustedRepo,
                cache_tier: CacheTier::SessionStable,
                max_bytes: Some(32 * 1024),
                body: content,
            });
        }
    }
    let skill_idx = load_skill_index(&[wt_path.clone()], &resolved_cfg.disabled_skills);
    if !skill_idx.rendered.is_empty() {
        blocks.push(PromptBlock {
            id: "project.skills".into(),
            label: "Available Project Skills".into(),
            trust: TrustLevel::UntrustedRepo,
            cache_tier: CacheTier::SessionStable,
            max_bytes: Some(12 * 1024),
            body: skill_idx.rendered,
        });
    }
    // SessionStable: inject pinned/trusted_kernel invariants (budget-capped <= 1.6 KB)
    let now_ms = Utc::now().timestamp_millis();
    if let Some(pinned_body) = build_interactive_pinned_invariants(state, project, now_ms) {
        blocks.push(PromptBlock {
            id: "memory.pinned".into(),
            label: "Pinned Workspace Invariants".into(),
            trust: TrustLevel::TrustedKernel,
            cache_tier: CacheTier::SessionStable,
            max_bytes: Some(1_600),
            body: pinned_body,
        });
    }
    // SessionStable: inject active project Working State capsule (STATE.md, <= 1.4 KB)
    if let Some(state_capsule) = crate::working_state::read_project_state_capsule(
        &state.ledger_dir,
        &project.name,
        Some(&project.id),
        &state.core_db,
    ) {
        blocks.push(PromptBlock {
            id: "memory.working_state".into(),
            label: "Active Project Working State (STATE.md)".into(),
            trust: TrustLevel::UntrustedTranscript,
            cache_tier: CacheTier::SessionStable,
            max_bytes: Some(crate::working_state::STATE_CAPSULE_MAX_BYTES),
            body: state_capsule,
        });
    }
    let instructions_text = compile_prompt_ir(&blocks);
    let mut mcp_servers = resolve_mcp_servers_for_project(state, &project.id, None).await;
    if !mcp_servers
        .iter()
        .any(|s| s.get("name").and_then(Value::as_str) == Some("orca-memory"))
    {
        mcp_servers.push(crate::dispatch_mcp::build_builtin_orca_memory_mcp_server(
            state,
        ));
    }

    let orca_skills_dir = crate::work_engine::resolve_config_root().join("skills");
    let interactive_skill_dirs = if orca_skills_dir.is_dir() {
        vec![orca_skills_dir]
    } else {
        vec![]
    };

    AcpLaunchOptions {
        session_id: session_id.to_string(),
        agent,
        cwd: wt_path,
        additional_dirs: vec![],
        skill_dirs: interactive_skill_dirs,
        permission_mode,
        model: requested_model,
        effort: requested_effort,
        context_window: requested_context_window,
        instructions_text: Some(instructions_text),
        resume_native_id,
        project_env: resolved_cfg.env_vars,
        mcp_servers,
        require_pinned_model: false,
        pool_role: None,
        bot_role: None,
        command_override: None,
    }
}

/// Synchronizes any externally appended Copilot CLI turns from `~/.copilot/session-state/<native_id>/events.jsonl`
/// and detaches any stale in-memory ACP process whose file watermark predates those CLI writes.
async fn sync_native_and_detach_if_stale(
    state: &Arc<DaemonState>,
    session_id: &str,
) -> Result<crate::native_sync::NativeSyncReport, (i32, String)> {
    if crate::native_sync::is_acp_turn_active(session_id) {
        return Ok(crate::native_sync::NativeSyncReport {
            skipped_active_acp: true,
            ..Default::default()
        });
    }
    let sync_lock = crate::native_sync::session_sync_lock(session_id);
    let _sync_guard = sync_lock.lock().await;
    if crate::native_sync::is_acp_turn_active(session_id) {
        return Ok(crate::native_sync::NativeSyncReport {
            skipped_active_acp: true,
            ..Default::default()
        });
    }

    let state_clone = Arc::clone(state);
    let sid = session_id.to_string();
    let (mut report, _emissions) = tokio::task::spawn_blocking(move || {
        crate::native_sync::sync_copilot_native_session(&state_clone.core_db, &sid)
    })
    .await
    .map_err(internal)?
    .map_err(|e| (-32004, e))?;

    let is_stale = !report.skipped_active_acp
        && (report.imported > 0
            || crate::native_sync::is_acp_watermark_stale(session_id, report.file_size));
    if is_stale && !crate::native_sync::is_acp_turn_active(session_id) {
        let stale_acp = state.active_sessions.lock().await.remove(session_id);
        if let Some(acp) = stale_acp {
            let _ = acp.close().await;
            crate::native_sync::clear_acp_watermark(session_id);
            report.stale_acp_detached = true;
            if let Ok(Some(mut rec)) = state.core_db.get_agent_session(session_id) {
                if rec.status == "live" {
                    rec.status = "detached".into();
                    rec.updated_at = Utc::now().timestamp_millis();
                    let _ = state.core_db.upsert_agent_session(&rec);
                }
            }
        }
    }

    Ok(report)
}

/// Returns a live ACP transport for `session_id`, transparently reviving/resuming
/// detached sessions (e.g. after daemon restart, child exit, or external CLI turns)
/// from SQLite metadata. Never silently overwrites `native_session_id` with a fresh session.
async fn ensure_live_session(
    state: &Arc<DaemonState>,
    session_id: &str,
) -> Result<Arc<AcpTransportSession>, (i32, String)> {
    // If Copilot CLI appended turns externally, pull them into journal and detach stale ACP first.
    let _ = sync_native_and_detach_if_stale(state, session_id).await;

    if let Some(existing) = state.active_sessions.lock().await.get(session_id).cloned() {
        if existing.is_alive() {
            return Ok(existing);
        }
        state.active_sessions.lock().await.remove(session_id);
    }

    let mut rec = state
        .core_db
        .get_agent_session(session_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("session not found: {session_id}")))?;

    if rec.status == "closed" {
        return Err((-32004, format!("session is closed: {session_id}")));
    }

    if rec.agent_kind == AgentKind::Copilot {
        if let Some(ref nid) = rec.native_session_id {
            let nid_check = nid.clone();
            let locked = tokio::task::spawn_blocking(move || {
                crate::native_sync::is_copilot_cli_session_locked(&nid_check)
            })
            .await
            .unwrap_or(false);
            if locked {
                return Err((
                    -32009,
                    format!(
                        "Copilot session {} is currently open in Terminal CLI. Exit Copilot CLI (/exit) before sending from Chat.",
                        &nid[..nid.len().min(8)]
                    ),
                ));
            }
        }
    }

    let project = state
        .core_db
        .get_project(&rec.project_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("project not found: {}", rec.project_id)))?;
    let worktree = state
        .core_db
        .get_worktree(&rec.worktree_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("worktree not found: {}", rec.worktree_id)))?;

    let saved_effort = state.core_db.get_session_effort(session_id).ok().flatten();
    let context_window = rec.last_usage.as_ref().and_then(|u| u.context_window);
    let base_opts = build_interactive_launch_options(
        state,
        session_id,
        &project,
        &worktree,
        rec.agent_kind,
        rec.permission_mode,
        rec.model.clone(),
        saved_effort,
        context_window,
        rec.native_session_id.clone(),
    )
    .await;

    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let acp = match AcpTransportSession::start(base_opts, ev_tx.clone()).await {
        Ok(sess) => sess,
        Err(err) => {
            if let Some(ref nid) = rec.native_session_id {
                return Err((
                    -32009,
                    format!(
                        "Failed to resume session {} ({err}). If it is open in Copilot CLI, exit CLI first or click Fresh session.",
                        &nid[..nid.len().min(8)]
                    ),
                ));
            }
            return Err(internal(err));
        }
    };

    if rec.agent_kind == AgentKind::Antigravity {
        if let Ok(Some(observer)) =
            AgyBrainObserver::start_default(acp.native_session_id.clone(), ev_tx)
        {
            state
                .brain_observers
                .lock()
                .await
                .insert(session_id.to_string(), observer);
        }
    }

    let caps = acp.capabilities();
    if rec.agent_kind == AgentKind::Copilot {
        auto_reconcile_copilot_models(state, &caps.models);
    }
    if rec.native_session_id.is_none() {
        rec.native_session_id = Some(acp.native_session_id.clone());
    }
    if rec.model.is_none() {
        rec.model = caps.current_model;
    }
    rec.status = "live".into();
    rec.updated_at = Utc::now().timestamp_millis();
    state.core_db.upsert_agent_session(&rec).map_err(internal)?;
    state
        .active_sessions
        .lock()
        .await
        .insert(session_id.to_string(), Arc::clone(&acp));
    if rec.agent_kind == AgentKind::Copilot {
        crate::native_sync::record_acp_watermark(session_id, &acp.native_session_id);
        crate::native_sync::start_watching_native_session(
            Arc::clone(state),
            session_id.to_string(),
            acp.native_session_id.clone(),
        );
    }

    spawn_acp_event_pump(Arc::clone(state), session_id.to_string(), ev_rx);
    Ok(acp)
}

pub async fn handle_rpc(state: &Arc<DaemonState>, req: RpcRequest) -> RpcResponse {
    let id = req.id.clone();
    match dispatch_inner(state, &req.method, req.params).await {
        Ok(val) => RpcResponse::ok(id, val),
        Err((code, msg)) => RpcResponse::err(id, code, msg),
    }
}

async fn dispatch_inner(
    state: &Arc<DaemonState>,
    method: &str,
    params: Value,
) -> Result<Value, (i32, String)> {
    if let Some(mcp_res) = try_handle_mcp(state, method, params.clone()).await {
        return mcp_res;
    }
    if method == "v2.first_mate.dispatch" {
        return handle_v2_first_mate_dispatch_live(state, &params).await;
    }
    if method == "v2.cards.reply" {
        return handle_v2_cards_reply_live(state, &params).await;
    }
    if method == "v2.media.preview" {
        return handle_v2_media_preview(state, &params).await;
    }
    if method == "v2.cards.resynthesize" {
        return handle_v2_cards_resynthesize(state, &params).await;
    }
    if let Some(v2_res) = crate::v2_rpc::try_handle_v2_rpc(&state.v2, method, &params).await {
        return v2_res.map_err(internal);
    }
    if let Some(fs_res) = crate::dispatch_fs::try_handle_fs(state, method, params.clone()).await {
        return fs_res;
    }
    if let Some(work_res) =
        crate::dispatch_work::try_handle_work(state, method, params.clone()).await
    {
        return work_res;
    }

    match method {
        "daemon.health" => {
            let health = DaemonHealth {
                status: "ok".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                pid: std::process::id(),
                endpoint: state.endpoint.clone(),
                active_ptys: state.pty_host.active_count(),
                core_db_paused: state.core_db.is_paused(),
            };
            Ok(serde_json::to_value(health).map_err(internal)?)
        }
        "daemon.shutdown" => {
            state.watchers.stop_all().await;
            crate::native_sync::stop_all_native_watchers();
            state.brain_observers.lock().await.clear();
            state.mcp_host.stop_all().await;
            state.shutdown.notify_waiters();
            Ok(json!({ "shutting_down": true }))
        }
        "project.register" => {
            let name = req_str(&params, "name")?;
            let root_path = req_str(&params, "root_path")?;
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let now = Utc::now().timestamp_millis();
            let project = ProjectRecord {
                id: id.clone(),
                name,
                root_path: root_path.clone(),
                config: ProjectConfig::default(),
                updated_at: now,
            };
            state.core_db.upsert_project(&project).map_err(internal)?;

            // Auto-register the project root as an immediately usable workspace/worktree.
            let root_pb = PathBuf::from(&root_path);
            let is_git = root_pb.join(".git").exists();
            let detected_branch = if is_git {
                orca_workspace::git_ops::run_git(&root_pb, &["rev-parse", "--abbrev-ref", "HEAD"])
                    .ok()
                    .filter(|b| !b.is_empty() && b != "HEAD")
            } else {
                None
            };
            let root_wt = WorktreeRecord {
                id: format!("{id}::{root_path}"),
                project_id: id,
                kind: if is_git {
                    WorktreeKind::GitWorktree
                } else {
                    WorktreeKind::Folder
                },
                path: root_path,
                branch: detected_branch,
                members: vec![],
                archived_at: None,
                created_at: now,
            };
            let _ = state.core_db.upsert_worktree(&root_wt);
            if is_git {
                state
                    .watchers
                    .watch_worktree(root_wt.id.clone(), root_pb.clone(), state.event_bus.clone())
                    .await;
            }
            state
                .watchers
                .watch_worktree_fs(
                    root_wt.id.clone(),
                    root_pb,
                    state.event_bus.clone(),
                    Arc::clone(&state.self_writes),
                )
                .await;

            Ok(serde_json::to_value(project).map_err(internal)?)
        }
        "project.delete" => {
            let id = req_str(&params, "id")?;
            if let Ok(wts) = state.core_db.list_worktrees(Some(&id)) {
                for wt in wts {
                    state.watchers.unwatch_worktree(&wt.id).await;
                }
            }
            let deleted = state.core_db.delete_project(&id).map_err(internal)?;
            Ok(json!({ "deleted": deleted }))
        }
        "project.list" => {
            let projects = state.core_db.list_projects().map_err(internal)?;
            Ok(serde_json::to_value(projects).map_err(internal)?)
        }
        "worktree.create" => {
            let project_id = req_str(&params, "project_id")?;
            let branch = req_str(&params, "branch")?;
            let checkout_path = PathBuf::from(req_str(&params, "checkout_path")?);
            let base_ref = params.get("base_ref").and_then(Value::as_str);

            let project = state
                .core_db
                .get_project(&project_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("project not found: {project_id}")))?;
            let repo_root = PathBuf::from(&project.root_path);

            add_worktree(&repo_root, &checkout_path, &branch, base_ref).map_err(internal)?;

            let mat_spec = match build_materialize_spec(
                &repo_root,
                &checkout_path,
                project.config.symlink_paths.clone(),
            ) {
                Ok(spec) => spec,
                Err(e) => {
                    let _ = remove_worktree(&repo_root, &checkout_path, true);
                    return Err(internal(e));
                }
            };
            if let Err(e) = materialize_worktree_content(&repo_root, &checkout_path, &mat_spec) {
                let _ = remove_worktree(&repo_root, &checkout_path, true);
                return Err(internal(e));
            }

            let wt = WorktreeRecord {
                id: format!("{}::{}", project.id, checkout_path.to_string_lossy()),
                project_id: project.id,
                kind: WorktreeKind::GitWorktree,
                path: checkout_path.to_string_lossy().into_owned(),
                branch: Some(branch),
                members: vec![],
                archived_at: None,
                created_at: Utc::now().timestamp_millis(),
            };
            if let Err(e) = state.core_db.upsert_worktree(&wt) {
                let _ = remove_worktree(&repo_root, &checkout_path, true);
                return Err(internal(e));
            }
            state
                .watchers
                .watch_worktree(wt.id.clone(), checkout_path.clone(), state.event_bus.clone())
                .await;
            state
                .watchers
                .watch_worktree_fs(
                    wt.id.clone(),
                    checkout_path,
                    state.event_bus.clone(),
                    Arc::clone(&state.self_writes),
                )
                .await;
            Ok(serde_json::to_value(wt).map_err(internal)?)
        }
        "worktree.list" => {
            let project_id = params.get("project_id").and_then(Value::as_str);
            let wts = state.core_db.list_worktrees(project_id).map_err(internal)?;
            Ok(serde_json::to_value(wts).map_err(internal)?)
        }
        "worktree.archive" => {
            let id = req_str(&params, "id")?;
            let wsl_distro = params.get("wsl_distro").and_then(Value::as_str);
            let wt = state
                .core_db
                .get_worktree(&id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("worktree not found: {id}")))?;
            let proj = state
                .core_db
                .get_project(&wt.project_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("project not found: {}", wt.project_id)))?;
            archive_linked_worktree(
                &PathBuf::from(&proj.root_path),
                &PathBuf::from(&wt.path),
                wsl_distro,
            )
            .map_err(internal)?;
            let now = Utc::now().timestamp_millis();
            state
                .core_db
                .mark_worktree_archived(&id, Some(now))
                .map_err(internal)?;
            state.watchers.unwatch_worktree(&id).await;
            Ok(json!({ "archived": true, "archived_at": now }))
        }
        "worktree.remove" => {
            let id = req_str(&params, "id")?;
            let force = params
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(wt) = state.core_db.get_worktree(&id).map_err(internal)? {
                if wt.archived_at.is_none() && wt.kind == WorktreeKind::GitWorktree {
                    if let Some(proj) = state.core_db.get_project(&wt.project_id).map_err(internal)?
                    {
                        remove_worktree(
                            &PathBuf::from(&proj.root_path),
                            &PathBuf::from(&wt.path),
                            force,
                        )
                        .map_err(internal)?;
                    }
                }
            }
            state.watchers.unwatch_worktree(&id).await;
            let deleted = state.core_db.delete_worktree(&id).map_err(internal)?;
            Ok(json!({ "deleted": deleted }))
        }
        "pty.spawn" => {
            let cwd = PathBuf::from(req_str(&params, "cwd")?);
            let worktree_id = params
                .get("worktree_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let shell = params
                .get("shell")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let args: Vec<String> = params
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let cols = params.get("cols").and_then(Value::as_u64).unwrap_or(120) as u16;
            let rows = params.get("rows").and_then(Value::as_u64).unwrap_or(32) as u16;
            let info = state
                .pty_host
                .spawn(SpawnPtyOptions {
                    worktree_id,
                    cwd,
                    shell,
                    args,
                    cols,
                    rows,
                })
                .map_err(internal)?;
            Ok(serde_json::to_value(info).map_err(internal)?)
        }
        "pty.write" => {
            let id = req_str(&params, "id")?;
            let data = req_str(&params, "data")?;
            state
                .pty_host
                .write(&id, data.as_bytes())
                .map_err(internal)?;
            Ok(json!({ "ok": true }))
        }
        "pty.resize" => {
            let id = req_str(&params, "id")?;
            let cols = params.get("cols").and_then(Value::as_u64).unwrap_or(120) as u16;
            let rows = params.get("rows").and_then(Value::as_u64).unwrap_or(32) as u16;
            state.pty_host.resize(&id, cols, rows).map_err(internal)?;
            Ok(json!({ "ok": true }))
        }
        "pty.snapshot" => {
            let id = req_str(&params, "id")?;
            let snap = state.pty_host.snapshot(&id).map_err(internal)?;
            Ok(serde_json::to_value(snap).map_err(internal)?)
        }
        "pty.list" => {
            let list = state.pty_host.list();
            Ok(serde_json::to_value(list).map_err(internal)?)
        }
        "pty.kill" => {
            let id = req_str(&params, "id")?;
            let killed = state.pty_host.kill(&id).map_err(internal)?;
            Ok(json!({ "killed": killed }))
        }
        "vault.search" => {
            let query = req_str(&params, "query")?;
            let project_id = params.get("project_id").and_then(Value::as_str);
            let page_size = params.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
            let cursor = params.get("cursor").and_then(Value::as_str);
            let page = state
                .index_db
                .search_vault_paged(&query, project_id, page_size, cursor)
                .map_err(internal)?;
            Ok(serde_json::to_value(page).map_err(internal)?)
        }
        "run.create" => {
            let project_id = req_str(&params, "project_id")?;
            let worktree_id = req_str(&params, "worktree_id")?;
            let goal_text = req_str(&params, "goal")?;
            let run = state
                .core_db
                .create_run(&project_id, &worktree_id, &goal_text)
                .map_err(internal)?;
            Ok(serde_json::to_value(run).map_err(internal)?)
        }
        "task.create" => {
            let run_id = req_str(&params, "run_id")?;
            let assigned_agent = req_str(&params, "assigned_agent")?;
            let parent_task_id = params.get("parent_task_id").and_then(Value::as_str);
            let spec = params.get("spec").cloned().unwrap_or_else(|| json!({}));
            let task = state
                .core_db
                .create_task(&run_id, parent_task_id, &assigned_agent, &spec)
                .map_err(internal)?;
            Ok(serde_json::to_value(task).map_err(internal)?)
        }
        "dispatch.create" => {
            let task_id = req_str(&params, "task_id")?;
            let session_id = params.get("session_id").and_then(Value::as_str);
            let run_id = params
                .get("run_id")
                .and_then(Value::as_str)
                .unwrap_or(&task_id)
                .to_string();
            let handoff_packet = params
                .get("handoff_packet")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let ttl_ms = params
                .get("ttl_ms")
                .and_then(Value::as_i64)
                .unwrap_or(5 * 60 * 1000);
            let created = state
                .core_db
                .create_dispatch(
                    &task_id,
                    session_id,
                    &handoff_packet,
                    &state.hmac_secret,
                    ttl_ms,
                )
                .map_err(internal)?;
            let created_val = serde_json::to_value(&created).map_err(internal)?;
            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id,
                    seq: 0,
                    from_session_id: session_id.map(ToOwned::to_owned),
                    to_session_id: None,
                    kind: "dispatch.created".into(),
                    body: json!({ "dispatch_id": created.dispatch_id, "task_id": task_id }),
                    created_at: Utc::now().timestamp_millis(),
                }));
            Ok(created_val)
        }
        "dispatch.fetch_brief" => {
            let dispatch_id = req_str(&params, "dispatch_id")?;
            let nonce = params.get("nonce").and_then(Value::as_str).unwrap_or("");
            let now = Utc::now().timestamp_millis();
            let brief = state
                .core_db
                .fetch_dispatch_brief(&dispatch_id, nonce, &state.hmac_secret, now)
                .map_err(|e| match e {
                    orca_storage::StorageError::Forbidden(msg) => (-32003, msg),
                    other => internal(other),
                })?;
            let _ = state.core_db.mark_task_running(&brief.task_id, now);
            let run_id = params
                .get("run_id")
                .and_then(Value::as_str)
                .unwrap_or(&dispatch_id)
                .to_string();
            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id,
                    seq: 0,
                    from_session_id: None,
                    to_session_id: None,
                    kind: "dispatch.brief_fetched".into(),
                    body: json!({ "dispatch_id": dispatch_id }),
                    created_at: now,
                }));
            Ok(serde_json::to_value(brief).map_err(internal)?)
        }
        "mailbox.post" => {
            let run_id = req_str(&params, "run_id")?;
            let kind = req_str(&params, "kind")?;
            let from_session_id = params.get("from_session_id").and_then(Value::as_str);
            let to_session_id = params.get("to_session_id").and_then(Value::as_str);
            let body = params.get("body").cloned().unwrap_or_else(|| json!({}));
            let msg = state
                .core_db
                .post_mailbox_message(&run_id, from_session_id, to_session_id, &kind, &body)
                .map_err(internal)?;

            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id: msg.run_id.clone(),
                    seq: msg.seq,
                    from_session_id: msg.from_session_id.clone(),
                    to_session_id: msg.to_session_id.clone(),
                    kind: msg.kind.clone(),
                    body: msg.body.clone(),
                    created_at: msg.created_at,
                }));

            // Enqueue episode distillation onto the reserved background lane instead of running inline.
            if kind == "worker_done" || kind == "decision_gate" || kind == "handoff" {
                let now = Utc::now().timestamp_millis();
                if let (Some(project_id), Some(text)) = (
                    params.get("project_id").and_then(Value::as_str),
                    body.get("summary").and_then(Value::as_str),
                ) {
                    let _ = state.core_db.enqueue_background_job(
                        "distill_episode",
                        project_id,
                        params.get("worktree_id").and_then(Value::as_str),
                        from_session_id,
                        Some(&run_id),
                        &json!({ "text": text }),
                        now,
                        now,
                    );
                }
                if kind == "worker_done" {
                    if let Some(task_id) = body.get("task_id").and_then(Value::as_str) {
                        let diff_lines = body.get("diff_lines").and_then(Value::as_i64);
                        let drift_commits = body
                            .get("drift_commits")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let _ = crate::scheduler_loop::run_pre_review_gate(
                            state,
                            task_id,
                            &run_id,
                            params.get("project_id").and_then(Value::as_str),
                            params.get("worktree_id").and_then(Value::as_str),
                            diff_lines,
                            drift_commits,
                            now,
                        )
                        .await;
                    }
                }
            }
            Ok(serde_json::to_value(msg).map_err(internal)?)
        }
        "review.queue" => {
            let now = Utc::now().timestamp_millis();
            let mut blocking_prompts: Vec<AcpPromptRequestNotification> = state
                .pending_prompts
                .lock()
                .await
                .values()
                .cloned()
                .collect();
            blocking_prompts.sort_by_key(|p| p.created_at);
            let deliverables = state
                .core_db
                .list_review_queue_tasks(now)
                .map_err(internal)?;
            Ok(json!({
                "blocking_prompts": blocking_prompts,
                "deliverables": deliverables,
            }))
        }
        "review.start" => {
            let task_id = req_str(&params, "task_id")?;
            let now = Utc::now().timestamp_millis();
            state
                .core_db
                .start_task_review(&task_id, now)
                .map_err(internal)?;
            Ok(json!({ "task_id": task_id, "review_started_at": now }))
        }
        "review.resolve" => {
            let task_id = req_str(&params, "task_id")?;
            let outcome = req_str(&params, "outcome")?;
            let now = Utc::now().timestamp_millis();
            let next_status = state
                .core_db
                .resolve_task_review(&task_id, &outcome, now)
                .map_err(internal)?;
            Ok(json!({
                "task_id": task_id,
                "outcome": outcome,
                "status": next_status,
                "resolved_at": now,
            }))
        }
        "scheduler.metrics" => {
            let window_minutes = params
                .get("window_minutes")
                .and_then(Value::as_i64)
                .unwrap_or(60);
            let now = Utc::now().timestamp_millis();
            let counts = state.core_db.scheduler_counts().map_err(internal)?;
            let pending_prompts = state.pending_prompts.lock().await.len();
            let pending_questions = state.core_db.count_open_pending_questions().unwrap_or(0);
            let review_wip =
                counts.ready_for_review + counts.in_review + pending_prompts + pending_questions;
            let metrics = state
                .core_db
                .compute_scheduler_metrics(window_minutes, now, review_wip)
                .map_err(internal)?;
            let (paused_reason, target_rho, max_review_wip) = {
                let rt = state.scheduler.lock().await;
                (
                    rt.last_paused_reason.clone(),
                    rt.config.target_rho,
                    rt.config.max_review_wip,
                )
            };
            Ok(json!({
                "window_minutes": metrics.window_minutes,
                "sample_count": metrics.sample_count,
                "resolved_count": metrics.resolved_count,
                "avg_wait_ms": metrics.avg_wait_ms,
                "avg_service_ms": metrics.avg_service_ms,
                "c_s": metrics.c_s,
                "rework_rate_p": metrics.rework_rate_p,
                "rho": metrics.rho,
                "target_rho": target_rho,
                "max_review_wip": max_review_wip,
                "counts": counts,
                "pending_prompts": pending_prompts,
                "pending_questions": pending_questions,
                "review_wip": review_wip,
                "paused_reason": paused_reason,
                "littles_law_check": metrics.littles_law_check,
            }))
        }
        "mailbox.read" => {
            let run_id = req_str(&params, "run_id")?;
            let since_seq = params.get("since_seq").and_then(Value::as_i64).unwrap_or(0);
            let msgs = state
                .core_db
                .read_mailbox_messages(&run_id, since_seq)
                .map_err(internal)?;
            Ok(serde_json::to_value(msgs).map_err(internal)?)
        }
        "insights.distill" => {
            let project_id = req_str(&params, "project_id")?;
            let text = req_str(&params, "text")?;
            let worktree_id = params
                .get("worktree_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let session_id = params
                .get("session_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let run_id = params
                .get("run_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let now = Utc::now().timestamp_millis();
            let tags = crate::stc::record_distilled_text(
                state,
                &project_id,
                worktree_id.as_deref(),
                session_id.as_deref(),
                run_id.as_deref(),
                &text,
                now,
            );
            let stored: Vec<InsightRecord> = tags.into_iter().map(|tag| tag.insight).collect();
            Ok(serde_json::to_value(stored).map_err(internal)?)
        }
        "insights.query" => {
            let query = params.get("query").and_then(Value::as_str);
            let project_id = params.get("project_id").and_then(Value::as_str);
            let max_tokens = params
                .get("max_tokens")
                .and_then(Value::as_i64)
                .unwrap_or(2000);
            let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
            let items = state
                .index_db
                .query_insights(query, project_id, max_tokens, limit)
                .map_err(internal)?;
            Ok(serde_json::to_value(items).map_err(internal)?)
        }
        "session.start" => {
            let project_id = req_str(&params, "project_id")?;
            let worktree_id = req_str(&params, "worktree_id")?;
            let agent_str = req_str(&params, "agent")?;
            let agent = AgentKind::from_db(&agent_str).ok_or_else(|| {
                (
                    -32602,
                    format!("unsupported agent (expected copilot|antigravity): {agent_str}"),
                )
            })?;
            let perm_str = params
                .get("permission_mode")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let permission_mode = PermissionMode::from_db(perm_str)
                .ok_or_else(|| (-32602, format!("invalid permission_mode: {perm_str}")))?;
            let resume_native_id = params
                .get("resume_native_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let requested_model = params
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let requested_effort = params
                .get("effort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let requested_context_window = params.get("context_window").and_then(Value::as_u64);

            let project = state
                .core_db
                .get_project(&project_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("project not found: {project_id}")))?;
            let worktree = state
                .core_db
                .get_worktree(&worktree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("worktree not found: {worktree_id}")))?;

            let session_id = Uuid::new_v4().to_string();
            let now = Utc::now().timestamp_millis();
            let (ev_tx, ev_rx) = mpsc::unbounded_channel();

            let launch_opts = build_interactive_launch_options(
                state,
                &session_id,
                &project,
                &worktree,
                agent,
                permission_mode,
                requested_model.clone(),
                requested_effort,
                requested_context_window,
                resume_native_id,
            )
            .await;

            let acp = AcpTransportSession::start(launch_opts, ev_tx.clone())
                .await
                .map_err(internal)?;

            if agent == AgentKind::Antigravity {
                if let Ok(Some(observer)) =
                    AgyBrainObserver::start_default(acp.native_session_id.clone(), ev_tx)
                {
                    state
                        .brain_observers
                        .lock()
                        .await
                        .insert(session_id.clone(), observer);
                }
            }

            let initial_caps = acp.capabilities();
            if agent == AgentKind::Copilot {
                auto_reconcile_copilot_models(state, &initial_caps.models);
            }
            let resolved_model = initial_caps
                .current_model
                .clone()
                .or(requested_model);
            let initial_usage = initial_caps
                .current_context_window
                .or(requested_context_window)
                .map(|cw| orca_protocol::ContextUsage {
                    context_window: Some(cw),
                    ..Default::default()
                });
            let caps_json = serde_json::to_value(&initial_caps).map_err(internal)?;

            let rec = AgentSessionRecord {
                id: session_id.clone(),
                project_id: project.id,
                worktree_id: worktree.id,
                agent_kind: agent,
                native_session_id: Some(acp.native_session_id.clone()),
                model: resolved_model,
                permission_mode,
                context_epoch: 1,
                compaction_deadline_at: None,
                last_usage: initial_usage,
                status: "live".into(),
                created_at: now,
                updated_at: now,
            };
            state.core_db.upsert_agent_session(&rec).map_err(internal)?;
            if let Some(ref eff) = initial_caps.current_effort {
                let _ = state.core_db.set_session_effort(&session_id, Some(eff));
            }
            let acp_native_id = acp.native_session_id.clone();
            state
                .active_sessions
                .lock()
                .await
                .insert(session_id.clone(), acp);
            if agent == AgentKind::Copilot {
                crate::native_sync::record_acp_watermark(&session_id, &acp_native_id);
                crate::native_sync::start_watching_native_session(
                    Arc::clone(state),
                    session_id.clone(),
                    acp_native_id,
                );
            }

            spawn_acp_event_pump(Arc::clone(state), session_id, ev_rx);

            let mut out = serde_json::to_value(rec).map_err(internal)?;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("capabilities".into(), caps_json);
            }
            Ok(out)
        }
        "session.prompt" => {
            let session_id = req_str(&params, "session_id")?;
            let text = params
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let images: Vec<AcpImageAttachment> = match params.get("images") {
                None | Some(Value::Null) => Vec::new(),
                Some(v) => serde_json::from_value(v.clone())
                    .map_err(|e| (-32602, format!("invalid images array: {e}")))?,
            };
            if text.trim().is_empty() && images.is_empty() {
                return Err((-32602, "session.prompt requires non-empty text or images".into()));
            }
            if images.len() > 6 {
                return Err((-32602, "at most 6 image attachments per prompt".into()));
            }
            for img in &images {
                if !img.mime_type.to_ascii_lowercase().starts_with("image/") {
                    return Err((
                        -32602,
                        format!("unsupported image mime_type: {}", img.mime_type),
                    ));
                }
                if img.data.is_empty() || img.data.len() > 11_000_000 {
                    return Err((-32602, "image attachment exceeds 8 MiB limit or is empty".into()));
                }
            }
            let turn_id = Uuid::new_v4().to_string();

            let rec = state
                .core_db
                .get_agent_session(&session_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("session not found: {session_id}")))?;
            // Ensure or transparently revive the live ACP process BEFORE appending to journal
            let acp = ensure_live_session(state, &session_id).await?;

            if let Some(wt) = state
                .core_db
                .get_worktree(&rec.worktree_id)
                .map_err(internal)?
            {
                let _ = RewindCheckpointService::capture(
                    &state.core_db,
                    &session_id,
                    &wt.id,
                    Path::new(&wt.path),
                    &turn_id,
                );
            }

            {
                let mut comp = state.compaction.lock().await;
                comp.on_turn_start(&session_id, &turn_id);
            }
            let _ = state.core_db.append_journal_event(
                &session_id,
                rec.context_epoch,
                Some(&turn_id),
                "user.prompt",
                &json!({
                    "text": text,
                    "image_count": images.len(),
                }),
                None,
            );

            let _acp_turn_guard = if rec.agent_kind == AgentKind::Copilot {
                Some(crate::native_sync::begin_acp_turn(
                    &session_id,
                    Some(acp.native_session_id.clone()),
                ))
            } else {
                None
            };

            let wire_prompt = if let Ok(Some(project)) = state.core_db.get_project(&rec.project_id) {
                let now_ms = Utc::now().timestamp_millis();
                if let Some(suffix) = build_interactive_turn_memory_suffix(
                    state,
                    &project,
                    &session_id,
                    &text,
                    now_ms,
                ) {
                    format!("{text}{suffix}")
                } else {
                    text.clone()
                }
            } else {
                text.clone()
            };

            let result = acp
                .prompt_with_images(&wire_prompt, &images)
                .await
                .map_err(internal)?;

            drop(_acp_turn_guard);

            {
                let mut comp = state.compaction.lock().await;
                comp.on_turn_end(&session_id, &turn_id);
            }
            // Coalesce streaming text/thinking micro-chunks in SQLite after the 60ms event pump flushes.
            let compact_state = Arc::clone(state);
            let compact_sid = session_id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = compact_state.core_db.compact_session_deltas(&compact_sid);
                })
                .await;
            });
            Ok(json!({ "turn_id": turn_id, "result": result }))
        }
        "session.reply" => {
            let session_id = req_str(&params, "session_id")?;
            let request_id = params
                .get("request_id")
                .cloned()
                .ok_or_else(|| (-32602, "missing required parameter: request_id".into()))?;
            let decision = params.get("decision").and_then(Value::as_str);
            let form_values = params.get("form_values").cloned();
            let raw_result = params.get("raw_result").cloned();

            let key = (session_id.clone(), canonical_request_id_key(&request_id));
            let pending = state
                .pending_prompts
                .lock()
                .await
                .remove(&key)
                .ok_or_else(|| {
                    (
                        -32004,
                        format!("no pending prompt for session {session_id} request {request_id}"),
                    )
                })?;

            let acp = state
                .active_sessions
                .lock()
                .await
                .get(&session_id)
                .cloned()
                .ok_or_else(|| (-32004, format!("session not live: {session_id}")))?;

            if decision == Some("deny") && raw_result.is_none() && pending.kind == "elicitation" {
                acp.reply_prompt_error(request_id.clone(), -32001, "user denied elicitation")
                    .await
                    .map_err(internal)?;
            } else {
                let result_payload = if let Some(raw) = raw_result {
                    raw
                } else {
                    let mut obj = serde_json::Map::new();
                    if let Some(d) = decision {
                        obj.insert("decision".into(), json!(d));
                    }
                    if let Some(fv) = form_values.clone() {
                        obj.insert("formValues".into(), fv);
                    }
                    Value::Object(obj)
                };
                acp.reply_prompt(request_id.clone(), result_payload)
                    .await
                    .map_err(internal)?;
            }

            let epoch = state
                .core_db
                .get_agent_session(&session_id)
                .ok()
                .flatten()
                .map(|r| r.context_epoch)
                .unwrap_or(1);
            let _ = state.core_db.append_journal_event(
                &session_id,
                epoch,
                None,
                "user.reply",
                &json!({
                    "request_id": request_id,
                    "kind": pending.kind,
                    "decision": decision,
                    "form_values": form_values,
                }),
                None,
            );
            Ok(json!({ "replied": true, "request_id": request_id }))
        }
        "session.cancel" => {
            let session_id = req_str(&params, "session_id")?;
            if let Some(acp) = state.active_sessions.lock().await.get(&session_id).cloned() {
                acp.cancel().await.map_err(internal)?;
            }
            state
                .pending_prompts
                .lock()
                .await
                .retain(|(sid, _), _| sid != &session_id);
            Ok(json!({ "cancelled": true }))
        }
        "session.set_option" => {
            let session_id = req_str(&params, "session_id")?;
            let config_id = req_str(&params, "config_id")?;
            let value = params
                .get("value")
                .cloned()
                .ok_or_else(|| (-32602, "missing required parameter: value".into()))?;

            let acp = ensure_live_session(state, &session_id).await?;
            let live_caps = acp.capabilities();
            let mut resolved_value = value.clone();
            let resolved_config_id = if matches!(
                config_id.as_str(),
                "effort" | "reasoning_effort" | "thought_level"
            ) {
                if let Some(req_effort) = value.as_str() {
                    let mapped =
                        orca_acp::map_effort_to_supported(req_effort, &live_caps.effort_options);
                    resolved_value = Value::String(mapped);
                }
                live_caps.effort_config_id.clone().unwrap_or_else(|| {
                    match acp.profile.agent {
                        AgentKind::Copilot => "reasoning_effort".to_string(),
                        AgentKind::Antigravity => "thought_level".to_string(),
                    }
                })
            } else if config_id == "permission_mode" {
                if let Some(pm) = value.as_str().and_then(PermissionMode::from_db) {
                    if let Some((cfg_id, cfg_val)) = acp.profile.permission_config_option(pm) {
                        resolved_value = Value::String(cfg_val.to_string());
                        cfg_id.to_string()
                    } else {
                        config_id.clone()
                    }
                } else {
                    config_id.clone()
                }
            } else if config_id == "context_window" {
                live_caps
                    .context_window_config_id
                    .clone()
                    .unwrap_or(config_id.clone())
            } else {
                config_id.clone()
            };
            let acp_result = acp
                .set_config_option(&resolved_config_id, resolved_value.clone())
                .await
                .map_err(internal)?;

            if matches!(
                config_id.as_str(),
                "effort" | "reasoning_effort" | "thought_level"
            ) {
                if let Some(eff_str) = resolved_value.as_str() {
                    let _ = state.core_db.set_session_effort(&session_id, Some(eff_str));
                }
            }

            if let Ok(Some(mut rec)) = state.core_db.get_agent_session(&session_id) {
                let mut changed = false;
                if config_id == "model" {
                    rec.model = value.as_str().map(ToOwned::to_owned);
                    changed = true;
                } else if config_id == "context_window" {
                    if let Some(cw) = value
                        .as_u64()
                        .or_else(|| value.as_str().and_then(|s| s.parse::<u64>().ok()))
                    {
                        let mut usage = rec.last_usage.unwrap_or_default();
                        usage.context_window = Some(cw);
                        rec.last_usage = Some(usage);
                        changed = true;
                    }
                } else if config_id == "permission_mode" || config_id == "allow_all" {
                    if let Some(s) = value.as_str() {
                        let mapped = PermissionMode::from_db(s).or_else(|| match s {
                            "off" => Some(PermissionMode::Ask),
                            "on" => Some(PermissionMode::FullAccess),
                            _ => None,
                        });
                        if let Some(pm) = mapped {
                            rec.permission_mode = pm;
                            changed = true;
                        }
                    }
                }
                if changed {
                    rec.updated_at = Utc::now().timestamp_millis();
                    let _ = state.core_db.upsert_agent_session(&rec);
                }
            }

            let updated_caps = if acp_result.get("configOptions").is_some()
                || acp_result.get("models").is_some()
            {
                Some(parse_session_capabilities(&acp_result))
            } else {
                None
            };

            Ok(json!({ "ok": true, "result": acp_result, "capabilities": updated_caps }))
        }
        "session.compact" => {
            let session_id = req_str(&params, "session_id")?;
            let instructions = params.get("instructions").and_then(Value::as_str);
            let auto_compact_disabled = params.get("auto_compact_disabled").and_then(Value::as_bool);

            let mut rec = state
                .core_db
                .get_agent_session(&session_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("session not found: {session_id}")))?;

            if let Some(disabled) = auto_compact_disabled {
                state
                    .compaction
                    .lock()
                    .await
                    .set_auto_compact_disabled(&session_id, disabled);
                if disabled {
                    rec.compaction_deadline_at = None;
                    rec.updated_at = Utc::now().timestamp_millis();
                    state.core_db.upsert_agent_session(&rec).map_err(internal)?;
                }
                if instructions.is_none()
                    && !params
                        .get("force")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                {
                    return Ok(json!({
                        "session_id": session_id,
                        "auto_compact_disabled": disabled,
                        "context_epoch": rec.context_epoch,
                    }));
                }
            }

            emit_compaction_state(state, &session_id, rec.context_epoch, "running", None);

            let preserve_fallback = if instructions.is_none() {
                crate::working_state::build_compaction_preserve_instructions(state, &session_id)
            } else {
                None
            };
            let effective_instructions = instructions.or(preserve_fallback.as_deref());

            let acp_result =
                if let Some(acp) = state.active_sessions.lock().await.get(&session_id).cloned() {
                    Some(acp.compact(effective_instructions).await.map_err(internal)?)
                } else {
                    None
                };

            rec.context_epoch += 1;
            rec.compaction_deadline_at = None;
            rec.updated_at = Utc::now().timestamp_millis();
            state.core_db.upsert_agent_session(&rec).map_err(internal)?;

            emit_compaction_state(state, &session_id, rec.context_epoch, "completed", None);

            Ok(json!({
                "session_id": session_id,
                "context_epoch": rec.context_epoch,
                "result": acp_result,
            }))
        }
        "session.pending_prompts" => {
            let filter_sid = params.get("session_id").and_then(Value::as_str);
            let prompts: Vec<AcpPromptRequestNotification> = state
                .pending_prompts
                .lock()
                .await
                .values()
                .filter(|p| filter_sid.map_or(true, |sid| p.session_id == sid))
                .cloned()
                .collect();
            Ok(serde_json::to_value(prompts).map_err(internal)?)
        }
        "session.list" => {
            let worktree_id = params.get("worktree_id").and_then(Value::as_str);
            let sessions = state
                .core_db
                .list_agent_sessions(worktree_id)
                .map_err(internal)?;
            let meta_map = state.core_db.list_all_session_meta().unwrap_or_default();
            // Resolve fallback Copilot workspace.yaml names on blocking pool (mtime-cached, never blocks Tokio).
            let native_ids_to_lookup: Vec<String> = sessions
                .iter()
                .filter(|s| s.agent_kind == AgentKind::Copilot)
                .filter_map(|s| {
                    let (custom, _) =
                        lookup_session_meta_for(&meta_map, &s.id, s.native_session_id.as_deref());
                    if custom.is_none() {
                        s.native_session_id.clone()
                    } else {
                        None
                    }
                })
                .collect();
            let ws_names: HashMap<String, String> = if native_ids_to_lookup.is_empty() {
                HashMap::new()
            } else {
                tokio::task::spawn_blocking(move || {
                    let mut map = HashMap::new();
                    for nid in native_ids_to_lookup {
                        if let Some(name) = crate::native_sync::read_copilot_workspace_name(&nid) {
                            map.insert(nid, name);
                        }
                    }
                    map
                })
                .await
                .unwrap_or_default()
            };

            let mut enriched = Vec::with_capacity(sessions.len());
            for s in sessions {
                let mut val = serde_json::to_value(&s).map_err(internal)?;
                let (custom_title, labels) =
                    lookup_session_meta_for(&meta_map, &s.id, s.native_session_id.as_deref());
                let resolved_title = custom_title.or_else(|| {
                    s.native_session_id
                        .as_deref()
                        .and_then(|nid| ws_names.get(nid).cloned())
                });
                let effort = state.core_db.get_session_effort(&s.id).ok().flatten();
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("title".into(), json!(resolved_title));
                    obj.insert("labels".into(), json!(labels));
                    if let Some(eff) = effort {
                        obj.insert("effort".into(), json!(eff));
                    }
                }
                enriched.push(val);
            }
            Ok(Value::Array(enriched))
        }
        "session.list_all_copilot" => {
            let orca_sessions = state.core_db.list_agent_sessions(None).map_err(internal)?;
            let projects = state.core_db.list_projects().unwrap_or_default();
            let worktrees = state.core_db.list_worktrees(None).unwrap_or_default();
            let meta_map = state.core_db.list_all_session_meta().unwrap_or_default();

            let proj_by_id: HashMap<String, ProjectRecord> =
                projects.into_iter().map(|p| (p.id.clone(), p)).collect();
            let wt_by_id: HashMap<String, WorktreeRecord> =
                worktrees.into_iter().map(|w| (w.id.clone(), w)).collect();

            let mut linked_by_native: HashMap<String, String> = HashMap::new();
            for s in &orca_sessions {
                if s.agent_kind == AgentKind::Copilot {
                    if let Some(ref nid) = s.native_session_id {
                        linked_by_native.insert(nid.clone(), s.id.clone());
                    }
                }
            }
            let linked_clone = linked_by_native.clone();
            let native_all = tokio::task::spawn_blocking(move || {
                crate::native_sync::list_all_native_cli_sessions(&linked_clone)
            })
            .await
            .map_err(internal)?;

            let mut native_by_id: HashMap<String, crate::native_sync::NativeCliSessionInfo> =
                HashMap::new();
            for item in &native_all {
                native_by_id.insert(item.native_session_id.clone(), item.clone());
            }

            let mut items: Vec<Value> = Vec::new();
            let mut seen_native: std::collections::HashSet<String> = std::collections::HashSet::new();

            for s in orca_sessions {
                if s.agent_kind != AgentKind::Copilot {
                    continue;
                }
                let native_info = s
                    .native_session_id
                    .as_deref()
                    .and_then(|nid| native_by_id.get(nid));
                if let Some(ref nid) = s.native_session_id {
                    seen_native.insert(nid.clone());
                }
                let (custom_title, labels) =
                    lookup_session_meta_for(&meta_map, &s.id, s.native_session_id.as_deref());
                let auto_name = native_info.and_then(|n| n.name.clone());
                let proj = proj_by_id.get(&s.project_id);
                let wt = wt_by_id.get(&s.worktree_id);
                let updated_at = std::cmp::max(
                    s.updated_at,
                    native_info.map(|n| n.updated_at_ms).unwrap_or(0),
                );
                items.push(json!({
                    "key": format!("orca:{}", s.id),
                    "source": "orca",
                    "session_id": s.id,
                    "native_session_id": s.native_session_id,
                    "title": custom_title.or(auto_name.clone()),
                    "auto_name": auto_name,
                    "labels": labels,
                    "project_id": s.project_id,
                    "project_name": proj.map(|p| p.name.clone()),
                    "worktree_id": s.worktree_id,
                    "cwd": wt.map(|w| w.path.clone()).or_else(|| native_info.map(|n| n.cwd.clone())),
                    "branch": wt.and_then(|w| w.branch.clone()),
                    "model": s.model,
                    "permission_mode": s.permission_mode.as_str(),
                    "status": s.status,
                    "last_client_name": native_info.and_then(|n| n.last_client_name.clone()),
                    "events_size_bytes": native_info.map(|n| n.events_size_bytes).unwrap_or(0),
                    "created_at": s.created_at,
                    "updated_at": updated_at,
                }));
            }

            // Include CLI-only Copilot sessions not yet linked to any Orca session
            for n in native_all {
                if seen_native.contains(&n.native_session_id) {
                    continue;
                }
                let (custom_title, labels) =
                    lookup_session_meta_for(&meta_map, "", Some(n.native_session_id.as_str()));
                // Match against any registered worktree path using normalized UNC/slash keys.
                let norm_n = crate::native_sync::normalize_path_key(&n.cwd);
                let matched_wt = wt_by_id.values().find(|w| {
                    !norm_n.is_empty() && crate::native_sync::normalize_path_key(&w.path) == norm_n
                });
                let matched_proj = matched_wt.and_then(|w| proj_by_id.get(&w.project_id));
                items.push(json!({
                    "key": format!("native:{}", n.native_session_id),
                    "source": "cli",
                    "session_id": null,
                    "native_session_id": n.native_session_id,
                    "title": custom_title.or(n.name.clone()),
                    "auto_name": n.name,
                    "labels": labels,
                    "project_id": matched_wt.map(|w| w.project_id.clone()),
                    "project_name": matched_proj.map(|p| p.name.clone()),
                    "worktree_id": matched_wt.map(|w| w.id.clone()),
                    "cwd": n.cwd,
                    "branch": matched_wt.and_then(|w| w.branch.clone()),
                    "model": null,
                    "permission_mode": "auto",
                    "status": "cli",
                    "last_client_name": n.last_client_name.or(n.client_name),
                    "events_size_bytes": n.events_size_bytes,
                    "created_at": n.updated_at_ms,
                    "updated_at": n.updated_at_ms,
                }));
            }

            items.sort_by(|a, b| {
                let ta = a.get("updated_at").and_then(Value::as_i64).unwrap_or(0);
                let tb = b.get("updated_at").and_then(Value::as_i64).unwrap_or(0);
                tb.cmp(&ta)
            });
            Ok(Value::Array(items))
        }
        "session.update_meta" => {
            let session_id = params
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut native_session_id = params
                .get("native_session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);

            if native_session_id.is_none() {
                if let Some(sid) = session_id {
                    if let Ok(Some(rec)) = state.core_db.get_agent_session(sid) {
                        native_session_id = rec.native_session_id;
                    }
                }
            }

            let meta_key = if let Some(ref nid) = native_session_id {
                format!("native:{nid}")
            } else if let Some(sid) = session_id {
                format!("orca:{sid}")
            } else {
                return Err((
                    -32602,
                    "session.update_meta requires session_id or native_session_id".into(),
                ));
            };

            let existing = state
                .core_db
                .get_session_meta(&meta_key)
                .map_err(internal)?
                .unwrap_or((None, Vec::new()));

            let next_title: Option<String> = match params.get("title") {
                Some(Value::String(s)) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    }
                }
                Some(Value::Null) => None,
                _ => existing.0,
            };

            let next_labels: Vec<String> = match params.get("labels") {
                Some(Value::Array(arr)) => {
                    let mut deduped: Vec<String> = Vec::new();
                    for item in arr {
                        if let Some(raw) = item.as_str() {
                            let clean = raw.trim();
                            if !clean.is_empty()
                                && !deduped.iter().any(|l| l.eq_ignore_ascii_case(clean))
                            {
                                deduped.push(clean.to_string());
                            }
                        }
                    }
                    deduped
                }
                _ => existing.1,
            };

            state
                .core_db
                .upsert_session_meta(&meta_key, next_title.as_deref(), &next_labels)
                .map_err(internal)?;
            // Also keep orca:<session_id> mirrored if session_id was provided
            if let Some(sid) = session_id {
                let orca_key = format!("orca:{sid}");
                if orca_key != meta_key {
                    let _ = state.core_db.upsert_session_meta(
                        &orca_key,
                        next_title.as_deref(),
                        &next_labels,
                    );
                }
            }

            let mut synced_workspace_yaml = false;
            if params.get("title").is_some() {
                if let Some(ref nid) = native_session_id {
                    let nid_owned = nid.clone();
                    let title_owned = next_title.clone();
                    if let Ok(Ok(ok)) = tokio::task::spawn_blocking(move || {
                        crate::native_sync::update_copilot_workspace_name(
                            &nid_owned,
                            title_owned.as_deref(),
                        )
                    })
                    .await
                    {
                        synced_workspace_yaml = ok;
                    }
                }
            }

            Ok(json!({
                "ok": true,
                "meta_key": meta_key,
                "session_id": session_id,
                "native_session_id": native_session_id,
                "title": next_title,
                "labels": next_labels,
                "synced_workspace_yaml": synced_workspace_yaml,
            }))
        }
        "session.events" => {
            let session_id = req_str(&params, "session_id")?;
            let since_seq = params.get("since_seq").and_then(Value::as_i64).unwrap_or(0);
            if since_seq <= 0
                && !crate::native_sync::is_acp_turn_active(&session_id)
                && state
                    .core_db
                    .count_journal_events(&session_id)
                    .unwrap_or(0)
                    > 500
            {
                let compact_state = Arc::clone(state);
                let compact_sid = session_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = compact_state.core_db.compact_session_deltas(&compact_sid);
                })
                .await;
            }
            let events = state
                .core_db
                .list_journal_events(&session_id, since_seq)
                .map_err(internal)?;
            Ok(serde_json::to_value(events).map_err(internal)?)
        }
        "session.sync_native" => {
            let session_id = req_str(&params, "session_id")?;
            let report = sync_native_and_detach_if_stale(state, &session_id).await?;
            Ok(serde_json::to_value(report).map_err(internal)?)
        }
        "session.detach" => {
            let session_id = req_str(&params, "session_id")?;
            let removed = state.active_sessions.lock().await.remove(&session_id);
            let was_live = removed.is_some();
            if let Some(acp) = removed {
                let _ = acp.close().await;
            }
            crate::native_sync::clear_acp_watermark(&session_id);
            if let Ok(Some(mut rec)) = state.core_db.get_agent_session(&session_id) {
                if rec.status == "live" {
                    rec.status = "detached".into();
                    rec.updated_at = Utc::now().timestamp_millis();
                    let _ = state.core_db.upsert_agent_session(&rec);
                }
                if rec.agent_kind == AgentKind::Copilot {
                    if let Some(nid) = rec.native_session_id {
                        crate::native_sync::start_watching_native_session(
                            Arc::clone(state),
                            session_id,
                            nid,
                        );
                    }
                }
            }
            Ok(json!({ "detached": was_live }))
        }
        "session.watch_native" => {
            let session_id = req_str(&params, "session_id")?;
            let watching = if let Ok(Some(rec)) = state.core_db.get_agent_session(&session_id) {
                if rec.agent_kind == AgentKind::Copilot {
                    if let Some(nid) = rec.native_session_id {
                        crate::native_sync::start_watching_native_session(
                            Arc::clone(state),
                            session_id,
                            nid,
                        )
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };
            Ok(json!({ "watching": watching }))
        }
        "session.open_in_cli" => {
            let session_id = params
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut native_session_id = params
                .get("native_session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let mut cwd = params
                .get("cwd")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let mut worktree_id = params
                .get("worktree_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let mut permission_mode = params
                .get("permission_mode")
                .and_then(Value::as_str)
                .and_then(PermissionMode::from_db)
                .unwrap_or(PermissionMode::Auto);

            let mut detached = false;
            if let Some(sid) = session_id {
                if let Some(acp) = state.active_sessions.lock().await.remove(sid) {
                    let _ = acp.close().await;
                    detached = true;
                }
                crate::native_sync::clear_acp_watermark(sid);
                if let Ok(Some(mut rec)) = state.core_db.get_agent_session(sid) {
                    if rec.status == "live" {
                        rec.status = "detached".into();
                        rec.updated_at = Utc::now().timestamp_millis();
                        let _ = state.core_db.upsert_agent_session(&rec);
                    }
                    if native_session_id.is_none() {
                        native_session_id = rec.native_session_id.clone();
                    }
                    if worktree_id.is_none() {
                        worktree_id = Some(rec.worktree_id.clone());
                    }
                    permission_mode = rec.permission_mode;
                    if cwd.is_none() {
                        if let Ok(Some(wt)) = state.core_db.get_worktree(&rec.worktree_id) {
                            cwd = Some(PathBuf::from(wt.path));
                        }
                    }
                }
            }

            let native_id = native_session_id.ok_or_else(|| {
                (-32602, "session.open_in_cli requires native_session_id".into())
            })?;
            if !crate::native_sync::is_safe_native_id(&native_id) {
                return Err((-32602, format!("invalid native_session_id: {native_id:?}")));
            }
            let effective_cwd = cwd.ok_or_else(|| {
                (-32602, "session.open_in_cli could not resolve working directory".into())
            })?;
            if !effective_cwd.is_dir() {
                return Err((
                    -32004,
                    format!("working directory does not exist: {}", effective_cwd.display()),
                ));
            }

            // Direct argv spawn (zero shell string interpolation, zero stomping of busy shells).
            // Only pass `--yolo` when the session explicitly uses `full-access`.
            let mut cli_args = vec!["--resume".to_string(), native_id.clone()];
            if permission_mode == PermissionMode::FullAccess {
                cli_args.push("--yolo".to_string());
            }
            let cols = params.get("cols").and_then(Value::as_u64).unwrap_or(120) as u16;
            let rows = params.get("rows").and_then(Value::as_u64).unwrap_or(32) as u16;
            let pty = state
                .pty_host
                .spawn(SpawnPtyOptions {
                    worktree_id,
                    cwd: effective_cwd,
                    shell: Some("copilot".into()),
                    args: cli_args,
                    cols,
                    rows,
                })
                .map_err(internal)?;

            let watching = if let Some(sid) = session_id {
                crate::native_sync::start_watching_native_session(
                    Arc::clone(state),
                    sid.to_string(),
                    native_id,
                )
            } else {
                false
            };

            Ok(json!({
                "pty": pty,
                "detached": detached,
                "watching": watching,
            }))
        }
        "session.supersede_last_user_turn" => {
            let session_id = req_str(&params, "session_id")?;
            let removed = state
                .core_db
                .delete_trailing_unanswered_user_prompt(&session_id)
                .map_err(internal)?;
            Ok(json!({ "removed": removed }))
        }
        "session.list_native_cli" => {
            let worktree_id = req_str(&params, "worktree_id")?;
            let wt = state
                .core_db
                .get_worktree(&worktree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("worktree not found: {worktree_id}")))?;
            let existing = state
                .core_db
                .list_agent_sessions(Some(&worktree_id))
                .map_err(internal)?;
            let mut linked_by_native = HashMap::new();
            for s in existing {
                if let Some(nid) = s.native_session_id {
                    linked_by_native.insert(nid, s.id);
                }
            }
            let wt_path = PathBuf::from(&wt.path);
            let list = tokio::task::spawn_blocking(move || {
                crate::native_sync::list_native_cli_sessions_for_cwd(&wt_path, &linked_by_native)
            })
            .await
            .map_err(internal)?;
            Ok(serde_json::to_value(list).map_err(internal)?)
        }
        "session.attach_native" => {
            let project_id = req_str(&params, "project_id")?;
            let worktree_id = req_str(&params, "worktree_id")?;
            let native_session_id = req_str(&params, "native_session_id")?;
            if !crate::native_sync::is_safe_native_id(&native_session_id) {
                return Err((
                    -32602,
                    format!("invalid native_session_id: {native_session_id:?}"),
                ));
            }
            let perm_str = params
                .get("permission_mode")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let permission_mode = PermissionMode::from_db(perm_str)
                .ok_or_else(|| (-32602, format!("invalid permission_mode: {perm_str}")))?;

            // Reuse existing session record if already linked to this native_session_id in this worktree.
            let existing = state
                .core_db
                .list_agent_sessions(Some(&worktree_id))
                .map_err(internal)?;
            let rec = if let Some(mut found) = existing
                .into_iter()
                .find(|s| s.native_session_id.as_deref() == Some(native_session_id.as_str()))
            {
                if found.status == "closed" {
                    found.status = "detached".into();
                    found.updated_at = Utc::now().timestamp_millis();
                    state.core_db.upsert_agent_session(&found).map_err(internal)?;
                }
                found
            } else {
                let now = Utc::now().timestamp_millis();
                let created = AgentSessionRecord {
                    id: Uuid::new_v4().to_string(),
                    project_id,
                    worktree_id,
                    agent_kind: AgentKind::Copilot,
                    native_session_id: Some(native_session_id.clone()),
                    model: None,
                    permission_mode,
                    context_epoch: 1,
                    compaction_deadline_at: None,
                    last_usage: None,
                    status: "detached".into(),
                    created_at: now,
                    updated_at: now,
                };
                state.core_db.upsert_agent_session(&created).map_err(internal)?;
                created
            };

            let sync_report = sync_native_and_detach_if_stale(state, &rec.id).await?;
            crate::native_sync::start_watching_native_session(
                Arc::clone(state),
                rec.id.clone(),
                native_session_id,
            );
            let refreshed = state
                .core_db
                .get_agent_session(&rec.id)
                .map_err(internal)?
                .unwrap_or(rec);
            let mut out = serde_json::to_value(refreshed).map_err(internal)?;
            if let Some(obj) = out.as_object_mut() {
                obj.insert(
                    "sync_report".into(),
                    serde_json::to_value(sync_report).map_err(internal)?,
                );
            }
            Ok(out)
        }
        "session.checkpoints" => {
            let session_id = req_str(&params, "session_id")?;
            let cps = RewindCheckpointService::list(&state.core_db, &session_id)
                .map_err(internal)?;
            Ok(serde_json::to_value(cps).map_err(internal)?)
        }
        "v2.models.catalog" => {
            let force = params.get("force").and_then(Value::as_bool).unwrap_or(false);
            let cache_key = "agent_models:copilot";
            let now = Utc::now().timestamp_millis();
            let raw_models: Vec<(String, String)> = if !force {
                if let Ok(Some(cached)) = state.index_db.get_cache(cache_key, now) {
                    cached
                        .get("models")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|m| {
                                    let id = m.get("id").and_then(Value::as_str)?;
                                    let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                                    Some((id.to_string(), name.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            let models_pair = if !raw_models.is_empty() {
                raw_models
            } else {
                let caps = discover_agent_capabilities(AgentKind::Copilot, None)
                    .await
                    .map_err(internal)?;
                auto_reconcile_copilot_models(state, &caps.models);
                if let Ok(val) = serde_json::to_value(&caps) {
                    let _ = state.index_db.set_cache(cache_key, &val, now + 5 * 60 * 1000);
                }
                caps.models
                    .into_iter()
                    .map(|m| (m.id, m.name))
                    .collect()
            };
            let catalog = state.v2.update_live_catalog(&models_pair, "copilot").await;
            serde_json::to_value(&catalog).map_err(internal)
        }
        "agent.discover_models" => {
            let agent_str = req_str(&params, "agent")?;
            let agent = AgentKind::from_db(&agent_str).ok_or_else(|| {
                (
                    -32602,
                    format!("unsupported agent (expected copilot|antigravity): {agent_str}"),
                )
            })?;
            let force = params.get("force").and_then(Value::as_bool).unwrap_or(false);
            let cache_key = format!("agent_models:{}", agent.as_str());
            let now = Utc::now().timestamp_millis();

            if !force {
                if let Ok(Some(cached)) = state.index_db.get_cache(&cache_key, now) {
                    if agent == AgentKind::Copilot {
                        let pairs: Vec<(String, String)> = cached
                            .get("models")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|m| {
                                        let id = m.get("id").and_then(Value::as_str)?;
                                        let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                                        Some((id.to_string(), name.to_string()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if !pairs.is_empty() {
                            let _ = state.v2.update_live_catalog(&pairs, "copilot").await;
                        }
                    }
                    return Ok(cached);
                }
            }

            let caps = discover_agent_capabilities(agent, None)
                .await
                .map_err(internal)?;
            if agent == AgentKind::Copilot {
                auto_reconcile_copilot_models(state, &caps.models);
                let pairs: Vec<(String, String)> = caps
                    .models
                    .iter()
                    .map(|m| (m.id.clone(), m.name.clone()))
                    .collect();
                let _ = state.v2.update_live_catalog(&pairs, "copilot").await;
            }
            let val = serde_json::to_value(&caps).map_err(internal)?;
            // Cache for 5 minutes (bypassable via force: true).
            let _ = state.index_db.set_cache(&cache_key, &val, now + 5 * 60 * 1000);
            Ok(val)
        }
        "session.capabilities" => {
            let session_id = req_str(&params, "session_id")?;
            let caps = state
                .active_sessions
                .lock()
                .await
                .get(&session_id)
                .map(|acp| acp.capabilities());
            Ok(serde_json::to_value(caps).map_err(internal)?)
        }
        "session.close" => {
            let session_id = req_str(&params, "session_id")?;
            let delete_record = params
                .get("delete")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            crate::native_sync::stop_watching_native_session(&session_id);
            state.brain_observers.lock().await.remove(&session_id);
            state
                .pending_prompts
                .lock()
                .await
                .retain(|(sid, _), _| sid != &session_id);
            let removed = state.active_sessions.lock().await.remove(&session_id);
            let was_live = removed.is_some();
            if let Some(acp) = removed {
                let _ = acp.close().await;
            }
            if delete_record {
                let deleted = state
                    .core_db
                    .delete_agent_session(&session_id)
                    .map_err(internal)?;
                Ok(json!({ "closed": was_live, "deleted": deleted }))
            } else {
                if let Ok(Some(mut rec)) = state.core_db.get_agent_session(&session_id) {
                    let now_ms = Utc::now().timestamp_millis();
                    rec.status = "closed".into();
                    rec.updated_at = now_ms;
                    let _ = state.core_db.upsert_agent_session(&rec);
                    let _ = crate::memory_lifecycle::attribute_session_outcomes(
                        &state.core_db,
                        &session_id,
                        &rec.project_id,
                        false,
                        now_ms,
                    );
                }
                let harvest_state = Arc::clone(state);
                tokio::spawn(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = crate::trajectory_harvester::harvest_all_sessions(&harvest_state);
                    })
                    .await;
                });
                Ok(json!({ "closed": was_live, "deleted": false }))
            }
        }
        "session.delete" => {
            let session_id = req_str(&params, "session_id")?;
            crate::native_sync::stop_watching_native_session(&session_id);
            state.brain_observers.lock().await.remove(&session_id);
            state
                .pending_prompts
                .lock()
                .await
                .retain(|(sid, _), _| sid != &session_id);
            if let Some(acp) = state.active_sessions.lock().await.remove(&session_id) {
                let _ = acp.close().await;
            }
            let deleted = state
                .core_db
                .delete_agent_session(&session_id)
                .map_err(internal)?;
            Ok(json!({ "deleted": deleted }))
        }
        "memory.harvest" => {
            let harvest_state = Arc::clone(state);
            let report = tokio::task::spawn_blocking(move || {
                crate::trajectory_harvester::harvest_all_sessions(&harvest_state)
            })
            .await
            .map_err(internal)?;
            Ok(serde_json::to_value(report).map_err(internal)?)
        }
        "memory.consolidate" => {
            let project_id = params
                .get("project_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let cons_state = Arc::clone(state);
            let report = tokio::task::spawn_blocking(move || {
                crate::consolidator::consolidate_all_signals(&cons_state, project_id.as_deref())
            })
            .await
            .map_err(internal)?;
            Ok(serde_json::to_value(report).map_err(internal)?)
        }
        "memory.search" => {
            let query = req_str(&params, "query")?;
            let project_name = params.get("project_name").and_then(Value::as_str);
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(6)
                .clamp(1, 20) as usize;
            let now_ms = Utc::now().timestamp_millis();
            let hits = state
                .index_db
                .search_knowledge_fts_terms(&query, true, limit * 3)
                .map_err(internal)?;
            let slug_filter = project_name.map(crate::working_state::project_slug);
            let mut results = Vec::new();
            for hit in hits {
                if results.len() >= limit {
                    break;
                }
                if let Some(ref slug) = slug_filter {
                    let matches_scope = hit.scope == "global"
                        || hit
                            .scope_id
                            .as_deref()
                            .is_some_and(|sid| sid.eq_ignore_ascii_case(slug));
                    if !matches_scope {
                        continue;
                    }
                }
                if let Ok(Some(entry)) = state.core_db.get_knowledge_entry(&hit.id) {
                    if entry.status != "active"
                        || entry.expires_at.is_some_and(|exp| exp <= now_ms)
                    {
                        continue;
                    }
                    let _ = state.core_db.record_knowledge_event(
                        &entry.id,
                        None,
                        None,
                        "used",
                        Some("mcp_search"),
                        slug_filter.as_deref(),
                        now_ms,
                    );
                    results.push(json!({
                        "id": entry.id,
                        "scope": entry.scope,
                        "scope_id": entry.scope_id,
                        "kind": entry.kind,
                        "trust_tier": entry.trust_tier,
                        "title": entry.title,
                        "material_facts": entry.material_facts,
                        "evidence_ref": entry.evidence_ref,
                    }));
                }
            }
            Ok(json!({ "hits": results }))
        }
        "memory.capture" => {
            let project_name = params
                .get("project_name")
                .and_then(Value::as_str)
                .unwrap_or("global");
            let title = req_str(&params, "title")?;
            let quote = req_str(&params, "quote")?;
            let kind = params
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("pattern");
            let evidence_ref = params
                .get("evidence_ref")
                .and_then(Value::as_str)
                .unwrap_or("interactive_capture");
            let now_ms = Utc::now().timestamp_millis();
            let saved = crate::consolidator::capture_explicit_memory(
                &state.core_db,
                &state.index_db,
                project_name,
                &title,
                &quote,
                kind,
                evidence_ref,
                now_ms,
            )
            .map_err(|e| (-32602, e))?;
            Ok(serde_json::to_value(saved).map_err(internal)?)
        }
        "memory.approve_soul_rule" => {
            let knowledge_id = params
                .get("knowledge_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let rule_text = params
                .get("rule_text")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let st = Arc::clone(state);
            let receipt = tokio::task::spawn_blocking(move || {
                crate::copilot_brain::approve_soul_rule(
                    &st,
                    knowledge_id.as_deref(),
                    rule_text.as_deref(),
                )
            })
            .await
            .map_err(internal)?
            .map_err(|e| (-32000, e))?;
            Ok(serde_json::to_value(receipt).map_err(internal)?)
        }
        "memory.activate_skill" => {
            let skill_id = req_str(&params, "skill_id")?;
            let markdown = params
                .get("markdown")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let st = Arc::clone(state);
            let receipt = tokio::task::spawn_blocking(move || {
                crate::copilot_brain::activate_skill_to_copilot(&st, &skill_id, markdown.as_deref())
            })
            .await
            .map_err(internal)?
            .map_err(|e| (-32000, e))?;
            Ok(serde_json::to_value(receipt).map_err(internal)?)
        }
        "memory.sync_copilot_mcp" => {
            let st = Arc::clone(state);
            let receipt = tokio::task::spawn_blocking(move || {
                crate::copilot_brain::sync_orca_memory_mcp_config(&st)
            })
            .await
            .map_err(internal)?
            .map_err(|e| (-32000, e))?;
            Ok(serde_json::to_value(receipt).map_err(internal)?)
        }
        "memory.lifecycle_run" => {
            let now_ms = Utc::now().timestamp_millis();
            let st = Arc::clone(state);
            let report = tokio::task::spawn_blocking(move || {
                crate::memory_lifecycle::evaluate_and_sync_fts(&st.core_db, &st.index_db, now_ms)
            })
            .await
            .map_err(internal)?
            .map_err(internal)?;
            Ok(serde_json::to_value(report).map_err(internal)?)
        }
        "memory.graduate" => {
            let knowledge_id = req_str(&params, "knowledge_id")?;
            let rule_ref = params
                .get("rule_ref")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let now_ms = Utc::now().timestamp_millis();
            let st = Arc::clone(state);
            let (entry, rule_path) = tokio::task::spawn_blocking(move || {
                crate::memory_lifecycle::graduate_entry_to_rule(
                    &st.core_db,
                    &st.index_db,
                    &st.ledger_dir,
                    &knowledge_id,
                    rule_ref.as_deref(),
                    now_ms,
                )
            })
            .await
            .map_err(internal)?
            .map_err(|e| (-32000, e))?;
            Ok(json!({
                "entry": entry,
                "rule_path": rule_path,
            }))
        }
        "memory.pulse" => {
            let project_id = params.get("project_id").and_then(Value::as_str);
            let project_name = params.get("project_name").and_then(Value::as_str);
            let resolved_proj = match project_id {
                Some(pid) => state.core_db.get_project(pid).map_err(internal)?,
                None => None,
            };
            let name = resolved_proj
                .as_ref()
                .map(|p| p.name.as_str())
                .or(project_name)
                .unwrap_or("workspace");
            let pid = resolved_proj.as_ref().map(|p| p.id.as_str()).or(project_id);
            let slug = crate::working_state::project_slug(name);

            let state_md = crate::working_state::read_project_state_capsule(
                &state.ledger_dir,
                name,
                pid,
                &state.core_db,
            );
            let all_entries = state
                .core_db
                .list_knowledge_entries(None, None, None, 300)
                .unwrap_or_default();
            let in_scope = |e: &orca_storage::KnowledgeEntryRecord| -> bool {
                e.scope == "global"
                    || e.scope_id.as_deref().is_some_and(|sid| {
                        sid.eq_ignore_ascii_case(name)
                            || sid.eq_ignore_ascii_case(&slug)
                            || pid == Some(sid)
                    })
            };
            let mut active_count = 0usize;
            let mut pinned_count = 0usize;
            let mut pending_candidates: Vec<Value> = Vec::new();
            for e in &all_entries {
                if !in_scope(e) {
                    continue;
                }
                if e.status == "active" {
                    active_count += 1;
                    if e.trust_tier == "trusted_kernel" {
                        pinned_count += 1;
                    }
                } else if e.status == "candidate" && pending_candidates.len() < 12 {
                    let quote = e
                        .material_facts
                        .first()
                        .map(|f| f.quote.clone())
                        .unwrap_or_default();
                    let is_soul = e.scope == "global" && e.kind == "judgment";
                    pending_candidates.push(json!({
                        "id": e.id,
                        "kind": e.kind,
                        "scope": e.scope,
                        "scope_id": e.scope_id,
                        "is_soul_candidate": is_soul,
                        "title": e.title,
                        "quote": quote,
                        "evidence_ref": e.evidence_ref,
                        "conflict_with": e.conflict_with,
                        "updated_at": e.updated_at,
                    }));
                }
            }
            let pending_skills: Vec<Value> = state
                .core_db
                .list_skills(Some("candidate"), 20)
                .unwrap_or_default()
                .into_iter()
                .filter(|s| {
                    s.traits.is_empty()
                        || s.traits.iter().any(|t| t.eq_ignore_ascii_case(&slug))
                })
                .take(8)
                .map(|s| {
                    json!({
                        "id": s.id,
                        "name": s.name,
                        "description": s.description,
                        "applies_when": s.applies_when,
                        "skill_file": s.skill_file,
                    })
                })
                .collect();
            let graduation_candidates: Vec<Value> =
                crate::memory_lifecycle::list_graduation_candidates(&state.core_db)
                    .into_iter()
                    .filter(|e| in_scope(e))
                    .take(6)
                    .map(|e| {
                        json!({
                            "id": e.id,
                            "title": e.title,
                            "helped_count": e.helped_count,
                            "used_count": e.used_count,
                        })
                    })
                    .collect();
            let vault_stats = state.index_db.vault_stats().unwrap_or_default();
            let copilot_mcp_synced = crate::copilot_brain::is_orca_memory_mcp_synced();

            Ok(json!({
                "project_slug": slug,
                "state_md": state_md,
                "active_count": active_count,
                "pinned_count": pinned_count,
                "pending_candidates": pending_candidates,
                "pending_skills": pending_skills,
                "graduation_candidates": graduation_candidates,
                "copilot_mcp_synced": copilot_mcp_synced,
                "vault_stats": vault_stats,
                "ledger_dir": state.ledger_dir.display().to_string(),
            }))
        }
        "memory.state_get" => {
            let project_id = params.get("project_id").and_then(Value::as_str);
            let project_name = params.get("project_name").and_then(Value::as_str);
            let resolved_proj = match project_id {
                Some(pid) => state.core_db.get_project(pid).map_err(internal)?,
                None => None,
            };
            let name = resolved_proj
                .as_ref()
                .map(|p| p.name.as_str())
                .or(project_name)
                .unwrap_or("workspace");
            let pid = resolved_proj.as_ref().map(|p| p.id.as_str()).or(project_id);
            let slug = crate::working_state::project_slug(name);
            let state_md = crate::working_state::read_project_state_capsule(
                &state.ledger_dir,
                name,
                pid,
                &state.core_db,
            );
            let state_card = match pid {
                Some(id) => state.core_db.get_project_state_card(id).ok().flatten(),
                None => None,
            };
            let active_knowledge_count = state
                .core_db
                .list_knowledge_entries(None, None, Some("active"), 500)
                .map(|rows| {
                    rows.into_iter()
                        .filter(|e| {
                            e.scope == "global"
                                || e.scope_id
                                    .as_deref()
                                    .is_some_and(|sid| sid.eq_ignore_ascii_case(name) || pid == Some(sid))
                        })
                        .count()
                })
                .unwrap_or(0);
            let vault_stats = state.index_db.vault_stats().unwrap_or_default();
            Ok(json!({
                "project_slug": slug,
                "state_md": state_md,
                "state_card": state_card,
                "active_knowledge_count": active_knowledge_count,
                "vault_stats": vault_stats,
                "ledger_dir": state.ledger_dir.display().to_string(),
            }))
        }
        "context.compile_handoff" => {
            let pkt: StructuredHandoffPacket =
                serde_json::from_value(params.clone()).map_err(internal)?;
            let max_bytes = params
                .get("max_recent_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(16_384) as usize;
            let compiled = pkt.compile(max_bytes);
            Ok(json!({ "prompt": compiled }))
        }
        other => {
            if let Some(git_res) = crate::dispatch_git::try_handle(state, other, params).await {
                return git_res;
            }
            Err((-32601, format!("method not found: {other}")))
        }
    }
}

/// Automatically reconciles `bots/*/bot.yaml` against Copilot's live advertised model catalog:
/// auto-heals retired/renamed model IDs immediately and auto-upgrades `auto_after_eval` roles
/// within the same provider namespace and model family.
fn auto_reconcile_copilot_models(state: &Arc<DaemonState>, models: &[AcpModelOption]) {
    if cfg!(test) || models.len() < 2 {
        return;
    }
    let catalog: Vec<orca_protocol::ModelCatalogEntry> = models
        .iter()
        .map(|m| orca_protocol::ModelCatalogEntry {
            id: m.id.clone(),
            name: Some(m.name.clone()),
        })
        .collect();
    let config_root = crate::work_engine::resolve_config_root();
    match reconcile_bot_models_with_catalog(&config_root, &catalog) {
        Ok(report) => {
            for change in &report.applied {
                tracing::info!(
                    "auto-reconciled bot '{}' ({}) model: {} -> {} ({})",
                    change.bot_id.as_str(),
                    change.role,
                    change.previous_model,
                    change.updated_model,
                    change.reason
                );
            }
            if !report.proposals.is_empty() || !report.applied.is_empty() {
                if let Ok(val) = serde_json::to_value(&report.proposals) {
                    let now_ms = Utc::now().timestamp_millis();
                    let _ = state.index_db.set_cache(
                        "model_upgrades:latest",
                        &val,
                        now_ms + 7 * 24 * 60 * 60 * 1000,
                    );
                }
            }
        }
        Err(err) => {
            tracing::warn!("auto-reconcile copilot models skipped: {err}");
        }
    }
}

fn lookup_session_meta_for(
    meta_map: &HashMap<String, (Option<String>, Vec<String>)>,
    session_id: &str,
    native_session_id: Option<&str>,
) -> (Option<String>, Vec<String>) {
    if let Some(nid) = native_session_id {
        if let Some(hit) = meta_map.get(&format!("native:{nid}")) {
            return hit.clone();
        }
    }
    if !session_id.is_empty() {
        if let Some(hit) = meta_map.get(&format!("orca:{session_id}")) {
            return hit.clone();
        }
    }
    (None, Vec::new())
}

fn req_str(params: &Value, key: &str) -> Result<String, (i32, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| (-32602, format!("missing required string parameter: {key}")))
}

fn interactive_entry_in_scope(
    scope: &str,
    scope_id: Option<&str>,
    project: &ProjectRecord,
) -> bool {
    match scope {
        "global" => true,
        "app" => scope_id.is_some_and(|sid| {
            sid.eq_ignore_ascii_case(&project.id)
                || sid.eq_ignore_ascii_case(&project.name)
                || sid.eq_ignore_ascii_case(&crate::working_state::project_slug(&project.name))
        }),
        _ => false,
    }
}

fn build_interactive_pinned_invariants(
    state: &DaemonState,
    project: &ProjectRecord,
    now_ms: i64,
) -> Option<String> {
    let entries = state
        .core_db
        .list_knowledge_entries(None, None, Some("active"), 100)
        .ok()?;
    let mut lines = Vec::new();
    let mut total_bytes = 0usize;
    for entry in entries {
        if entry.trust_tier != "trusted_kernel" {
            continue;
        }
        if entry.expires_at.is_some_and(|exp| exp <= now_ms) {
            continue;
        }
        if !interactive_entry_in_scope(&entry.scope, entry.scope_id.as_deref(), project) {
            continue;
        }
        let line = crate::work_executor::render_knowledge_entry_line(&entry);
        if total_bytes + line.len() > 1_500 && !lines.is_empty() {
            break;
        }
        total_bytes += line.len() + 1;
        lines.push(line);
        if lines.len() >= 6 {
            break;
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// Retrieves Top-3 relevant skeleton knowledge entries for the current interactive Chat prompt
/// as a TurnDelta suffix (preserving prompt-cache prefix stability on all earlier turns).
fn build_interactive_turn_memory_suffix(
    state: &DaemonState,
    project: &ProjectRecord,
    session_id: &str,
    user_prompt: &str,
    now_ms: i64,
) -> Option<String> {
    if user_prompt.trim().len() < 4 {
        return None;
    }
    let query = format!("{} {}", user_prompt, project.name);
    let context = format!(
        "{} app_id={} project={}",
        query, project.id, project.name
    );
    let hits = state
        .index_db
        .search_knowledge_fts_terms(&query, true, 12)
        .ok()?;
    let mut lines = Vec::new();
    let mut total_bytes = 0usize;
    for hit in hits {
        if lines.len() >= 3 {
            break;
        }
        if !interactive_entry_in_scope(&hit.scope, hit.scope_id.as_deref(), project) {
            continue;
        }
        let Ok(Some(entry)) = state.core_db.get_knowledge_entry(&hit.id) else {
            continue;
        };
        if entry.status != "active" || entry.trust_tier == "trusted_kernel" {
            continue;
        }
        if entry.expires_at.is_some_and(|exp| exp <= now_ms) {
            continue;
        }
        if entry
            .narrowing_clauses
            .iter()
            .any(|clause| clause.matches_context(&context))
        {
            continue;
        }
        let line = crate::work_executor::render_knowledge_entry_line(&entry);
        if total_bytes + line.len() > 1_150 && !lines.is_empty() {
            break;
        }
        total_bytes += line.len() + 1;
        lines.push(line);
        let _ = state.core_db.record_knowledge_event(
            &entry.id,
            None,
            Some(session_id),
            "impressed",
            None,
            Some(&project.id),
            now_ms,
        );
    }
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "{}[Relevant Project Memory — Advisory]\n{}{}",
        crate::native_sync::ORCA_TURN_MEMORY_START,
        lines.join("\n"),
        crate::native_sync::ORCA_TURN_MEMORY_END,
    ))
}

fn internal(err: impl std::fmt::Display) -> (i32, String) {
    (-32000, err.to_string())
}

fn validate_prompt_images(params: &Value) -> Result<Vec<AcpImageAttachment>, (i32, String)> {
    let images: Vec<AcpImageAttachment> = match params.get("images") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| (-32602, format!("invalid images array: {e}")))?,
    };
    if images.len() > 6 {
        return Err((-32602, "at most 6 image attachments per prompt".into()));
    }
    for img in &images {
        if !img.mime_type.to_ascii_lowercase().starts_with("image/") {
            return Err((
                -32602,
                format!("unsupported image mime_type: {}", img.mime_type),
            ));
        }
        if img.data.is_empty() || img.data.len() > 11_000_000 {
            return Err((-32602, "image attachment exceeds 8 MiB limit or is empty".into()));
        }
    }
    Ok(images)
}

fn summarize_first_line(text: &str, max_chars: usize, fallback: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(fallback);
    if line.chars().count() <= max_chars {
        line.to_string()
    } else {
        let mut s: String = line.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

async fn handle_v2_first_mate_dispatch_live(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let prompt = params
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let images = validate_prompt_images(params)?;
    if prompt.is_empty() && images.is_empty() {
        return Err((-32602, "prompt or image attachment is required".into()));
    }

    let req_project_id = params
        .get("project_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let project = match req_project_id {
        Some(pid) => match state.core_db.get_project(pid).map_err(internal)? {
            Some(p) => p,
            None => state
                .core_db
                .list_projects()
                .map_err(internal)?
                .into_iter()
                .find(|p| p.name.eq_ignore_ascii_case(pid))
                .ok_or_else(|| (-32004, format!("project not found: {pid}. Click + Add Project first.")))?,
        },
        None => state
            .core_db
            .list_projects()
            .map_err(internal)?
            .into_iter()
            .next()
            .ok_or_else(|| (-32004, "No project registered yet. Click + Add Project first.".into()))?,
    };

    let req_wt_id = params
        .get("worktree_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let worktree = match req_wt_id {
        Some(wid) => state
            .core_db
            .get_worktree(wid)
            .map_err(internal)?
            .ok_or_else(|| (-32004, format!("worktree not found: {wid}")))?,
        None => {
            let wts = state
                .core_db
                .list_worktrees(Some(&project.id))
                .map_err(internal)?;
            wts.iter()
                .find(|w| w.archived_at.is_none())
                .cloned()
                .or_else(|| wts.into_iter().next())
                .ok_or_else(|| {
                    (
                        -32004,
                        format!("Project '{}' has no worktree yet.", project.name),
                    )
                })?
        }
    };

    let dispatch_mode = params
        .get("dispatch_mode")
        .and_then(Value::as_str)
        .unwrap_or("direct")
        .to_string();
    let difficulty = params
        .get("difficulty")
        .and_then(Value::as_str)
        .map(crate::run::Difficulty::from_str_lossy);
    let model_override = params
        .get("model_override")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Ensure live Copilot catalog is populated if cached or discoverable.
    let now_ms = Utc::now().timestamp_millis();
    if state.v2.live_catalog.lock().await.is_none() {
        let cached_pairs: Vec<(String, String)> = state
            .index_db
            .get_cache("agent_models:copilot", now_ms)
            .ok()
            .flatten()
            .and_then(|v| {
                v.get("models").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .filter_map(|m| {
                            let id = m.get("id").and_then(Value::as_str)?;
                            let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                            Some((id.to_string(), name.to_string()))
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        if !cached_pairs.is_empty() {
            let _ = state.v2.update_live_catalog(&cached_pairs, "copilot").await;
        } else if let Ok(caps) = discover_agent_capabilities(AgentKind::Copilot, None).await {
            auto_reconcile_copilot_models(state, &caps.models);
            let pairs: Vec<(String, String)> = caps
                .models
                .iter()
                .map(|m| (m.id.clone(), m.name.clone()))
                .collect();
            let _ = state.v2.update_live_catalog(&pairs, "copilot").await;
        }
    }

    let mut route = crate::run::resolve_execution_model(
        &state.v2.routing,
        difficulty,
        model_override,
        &prompt,
        2,
    );
    let mut executor_label = route.executor_model.clone();
    let mut reviewer_label = route.reviewer_model.clone();
    if model_override.is_none() {
        if let Some(cat) = state.v2.live_catalog.lock().await.as_ref() {
            if let Some(live) = cat.routes.get(route.difficulty.as_str()) {
                route.executor_model = live.executor_id.clone();
                route.executor_family = live.executor_family;
                route.reviewer_model = live.reviewer_id.clone();
                route.reviewer_family = live.reviewer_family;
                executor_label = live.executor_name.clone();
                reviewer_label = live.reviewer_name.clone();
            }
        }
    }

    // Tier-appropriate reasoning effort so Easy/Medium tasks don't burn time on high hidden reasoning.
    let requested_effort = match route.difficulty {
        crate::run::Difficulty::Easy => Some("low".to_string()),
        crate::run::Difficulty::Medium => Some("medium".to_string()),
        crate::run::Difficulty::Difficult => Some("high".to_string()),
    };

    // Start a real Copilot ACP worker session bound to this dispatch.
    let session_id = Uuid::new_v4().to_string();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let mut launch_opts = build_interactive_launch_options(
        state,
        &session_id,
        &project,
        &worktree,
        AgentKind::Copilot,
        PermissionMode::FullAccess,
        Some(route.executor_model.clone()),
        requested_effort.clone(),
        None,
        None,
    )
    .await;
    // Stamp ORCA_BOT_ROLE=worker so local red-line guards remain active while skipping interactive-only hooks.
    launch_opts.bot_role = Some("worker".to_string());

    let acp = AcpTransportSession::start(launch_opts, ev_tx)
        .await
        .map_err(internal)?;

    let initial_caps = acp.capabilities();
    let actual_model = initial_caps
        .current_model
        .clone()
        .unwrap_or_else(|| route.executor_model.clone());
    let actual_family = crate::run::infer_model_family(&actual_model);
    let rec = AgentSessionRecord {
        id: session_id.clone(),
        project_id: project.id.clone(),
        worktree_id: worktree.id.clone(),
        agent_kind: AgentKind::Copilot,
        native_session_id: Some(acp.native_session_id.clone()),
        model: Some(actual_model.clone()),
        permission_mode: PermissionMode::FullAccess,
        context_epoch: 1,
        compaction_deadline_at: None,
        last_usage: initial_caps.current_context_window.map(|cw| {
            orca_protocol::ContextUsage {
                context_window: Some(cw),
                ..Default::default()
            }
        }),
        status: "live".into(),
        created_at: now_ms,
        updated_at: now_ms,
    };
    state.core_db.upsert_agent_session(&rec).map_err(internal)?;
    if let Some(eff) = initial_caps
        .current_effort
        .as_deref()
        .or(requested_effort.as_deref())
    {
        let _ = state.core_db.set_session_effort(&session_id, Some(eff));
    }
    let acp_native_id = acp.native_session_id.clone();
    state
        .active_sessions
        .lock()
        .await
        .insert(session_id.clone(), Arc::clone(&acp));
    crate::native_sync::record_acp_watermark(&session_id, &acp_native_id);
    crate::native_sync::start_watching_native_session(
        Arc::clone(state),
        session_id.clone(),
        acp_native_id.clone(),
    );
    spawn_acp_event_pump(Arc::clone(state), session_id.clone(), ev_rx);

    let now_rfc = Utc::now().to_rfc3339();
    let run_id = format!("run-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let group_id = format!("grp-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let campaign_id = if dispatch_mode == "campaign_pilot" {
        Some(format!("camp-{}", &Uuid::new_v4().simple().to_string()[..6]))
    } else {
        params
            .get("campaign_id")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let mode_str = match dispatch_mode.as_str() {
        "tournament" => "tournament",
        "campaign_pilot" => "review",
        _ => "linear",
    };
    let initial_handoff = json!({
        "version": 1,
        "workstream_id": format!("ws:chat:{run_id}"),
        "project_name": project.name,
        "session_id": session_id,
        "worktree_id": worktree.id,
        "goal": prompt,
        "completed": [],
        "in_progress": ["Running Copilot worker…"],
        "blockers": [],
        "open_questions": [],
        "next_step": "Wait for worker completion or watch in Live Chat"
    });
    let run = crate::store::RunRow {
        id: run_id.clone(),
        campaign_id: campaign_id.clone(),
        project_id: project.id.clone(),
        bot_id: Some("lead".into()),
        parent_id: None,
        group_id,
        workstream_id: format!("ws:chat:{run_id}"),
        depends_json: "[]".into(),
        is_critical_path: 1,
        mode: mode_str.into(),
        role: "worker".into(),
        entry_point: "chat".into(),
        difficulty: route.difficulty.as_str().into(),
        model: Some(actual_model.clone()),
        model_family: Some(actual_family.as_str().into()),
        copilot_session_id: Some(session_id.clone()),
        skill: None,
        worktree_path: Some(worktree.path.clone()),
        precedent_id: None,
        lifecycle: "staged".into(),
        kripke: "ungrounded".into(),
        friction_score: 0.0,
        handoff_json: initial_handoff.to_string(),
        milestones_json: "[]".into(),
        unchecked_paths_json: "[]".into(),
        created_at: now_rfc.clone(),
        sealed_at: None,
    };
    state.v2.store.upsert_run(&run).map_err(internal)?;

    // Execute the worker prompt in the background; emit the real Mailbox Proof Card when finished.
    let bg_state = Arc::clone(state);
    let bg_run = run.clone();
    let bg_project = project.clone();
    let bg_worktree = worktree.clone();
    let bg_session_id = session_id.clone();
    let bg_native_id = acp_native_id;
    let bg_prompt = prompt.clone();
    let bg_dispatch_mode = dispatch_mode.clone();
    let bg_reviewer_model = route.reviewer_model.clone();
    let bg_executor_label = executor_label.clone();
    let bg_reviewer_label = reviewer_label.clone();
    let bg_actual_model = actual_model.clone();

    tokio::spawn(async move {
        let turn_id = Uuid::new_v4().to_string();
        let _ = RewindCheckpointService::capture(
            &bg_state.core_db,
            &bg_session_id,
            &bg_worktree.id,
            Path::new(&bg_worktree.path),
            &turn_id,
        );
        {
            let mut comp = bg_state.compaction.lock().await;
            comp.on_turn_start(&bg_session_id, &turn_id);
        }
        let _ = bg_state.core_db.append_journal_event(
            &bg_session_id,
            1,
            Some(&turn_id),
            "user.prompt",
            &json!({ "text": bg_prompt, "image_count": images.len() }),
            None,
        );
        let guard = crate::native_sync::begin_acp_turn(&bg_session_id, Some(bg_native_id));
        let wire_prompt = {
            let now = Utc::now().timestamp_millis();
            if let Some(suffix) = build_interactive_turn_memory_suffix(
                &bg_state,
                &bg_project,
                &bg_session_id,
                &bg_prompt,
                now,
            ) {
                format!("{bg_prompt}{suffix}{}", crate::card_synthesis::SUMMARY_CONTRACT_FOOTER)
            } else {
                format!("{bg_prompt}{}", crate::card_synthesis::SUMMARY_CONTRACT_FOOTER)
            }
        };
        let prompt_res = acp.prompt_with_images(&wire_prompt, &images).await;
        drop(guard);
        {
            let mut comp = bg_state.compaction.lock().await;
            comp.on_turn_end(&bg_session_id, &turn_id);
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = bg_state.core_db.compact_session_deltas(&bg_session_id);

        let events = bg_state
            .core_db
            .list_journal_events(&bg_session_id, 0)
            .unwrap_or_default();
        let wt_path = Path::new(&bg_worktree.path);
        let raw_diff = orca_workspace::git_ops::run_git(wt_path, &["diff", "--no-color"])
            .unwrap_or_default();
        let diff_preview = truncate_utf8_bytes(&raw_diff, MAX_LIVE_TOOL_DIFF_BYTES);
        let matzinger = crate::gate::analyze_matzinger_diff(&raw_diff, true, false);
        let prompt_err_str = prompt_res.as_ref().err().map(|e| e.to_string());

        let synth = crate::card_synthesis::synthesize_card_from_run(
            &bg_prompt,
            &events,
            wt_path,
            &bg_dispatch_mode,
            &bg_executor_label,
            &bg_reviewer_label,
            &matzinger,
            prompt_err_str.as_deref(),
        );
        let changed_files: Vec<String> = synth
            .changed_file_stats
            .iter()
            .map(|s| s.path.clone())
            .collect();
        let scoped_diff_preview = if changed_files.is_empty() {
            String::new()
        } else {
            diff_preview
        };

        let (kripke, severity) = if prompt_err_str.is_some() {
            ("false", "red")
        } else if !matzinger.danger_flags.is_empty() {
            ("ungrounded", "red")
        } else if bg_dispatch_mode == "campaign_pilot" {
            ("true", "blue")
        } else if bg_dispatch_mode == "tournament" {
            ("true", "purple")
        } else if synth.archetype == "decision" {
            ("true", "yellow")
        } else {
            ("true", "green")
        };

        let sealed_at = Utc::now().to_rfc3339();
        let mut final_run = bg_run.clone();
        final_run.lifecycle = "sealed".into();
        final_run.kripke = kripke.into();
        final_run.milestones_json =
            serde_json::to_string(&synth.milestones).unwrap_or_else(|_| "[]".into());
        final_run.sealed_at = Some(sealed_at.clone());
        final_run.handoff_json = json!({
            "version": 2,
            "workstream_id": bg_run.workstream_id,
            "project_name": bg_project.name,
            "session_id": bg_session_id,
            "worktree_id": bg_worktree.id,
            "goal": bg_prompt,
            "completed": [synth.done_line.clone()],
            "in_progress": [],
            "blockers": matzinger.danger_flags,
            "open_questions": [],
            "next_step": "Review Decision Card in Mailbox"
        })
        .to_string();
        let _ = bg_state.v2.store.upsert_run(&final_run);

        let card_type = if bg_dispatch_mode == "campaign_pilot" {
            "pilot_review"
        } else if bg_dispatch_mode == "tournament" {
            "tournament"
        } else if kripke != "true" {
            "guard_ask"
        } else {
            "review_verdict"
        };
        let summary = crate::store::CardSummary {
            mailbox_folder: "inbox".into(),
            card_type: card_type.into(),
            severity: severity.into(),
            header: crate::store::CardHeader {
                title: summarize_first_line(&bg_prompt, 72, "First Mate task"),
                breadcrumb: format!("{} > First Mate > {}", bg_project.name, bg_dispatch_mode),
                executor_model: bg_actual_model.clone(),
                reviewer_model: Some(bg_reviewer_model.clone()),
                difficulty: bg_run.difficulty.clone(),
            },
            ten_second_box: crate::store::TenSecondBox {
                done: synth.done_line.clone(),
                proof: synth.proof_line.clone(),
                unproven: synth.unproven.clone(),
                silent_decisions: synth.silent_decisions.clone(),
            },
            gates: crate::store::CardGates {
                kripke: kripke.into(),
                danger_flags: matzinger.danger_flags.clone(),
                unchecked_paths: vec![],
                can_quick_approve: kripke == "true" && matzinger.danger_flags.is_empty(),
            },
            compressed_milestones: synth.milestones.clone(),
            attachments: crate::store::CardAttachments {
                review_html_path: None,
                diff_ref: None,
                tournament_gems: vec![],
                second_opinion: None,
            },
            actions: if kripke == "true" {
                vec!["approve".into(), "reject".into(), "ask_second_model".into(), "remind_later".into()]
            } else {
                vec!["reject".into(), "ask_second_model".into(), "remind_later".into()]
            },
        }
        .normalize();

        let card = crate::store::CardRow {
            id: format!("card-{}", bg_run.id),
            campaign_id: bg_run.campaign_id.clone(),
            project_id: bg_project.id.clone(),
            run_id: Some(bg_run.id.clone()),
            mailbox_folder: "inbox".into(),
            card_type: card_type.into(),
            severity: severity.into(),
            title: summary.header.title.clone(),
            summary_json: serde_json::to_string(&summary).unwrap_or_else(|_| "{}".into()),
            payload_json: json!({
                "session_id": bg_session_id,
                "worktree_id": bg_worktree.id,
                "project_id": bg_project.id,
                "project_name": bg_project.name,
                "diff_preview": scoped_diff_preview,
                "assistant_summary": synth.final_report,
                "raw_log": synth.raw_log,
                "changed_files": changed_files,
                "changed_file_stats": synth.changed_file_stats,
                "archetype": synth.archetype,
                "story": synth.story,
                "risk_profile": synth.risk_profile,
                "verification_rows": synth.verification_rows,
                "visual_proof": synth.visual_proof,
                "choices": synth.choices,
                "obligations": synth.story.obligations,
                "time_breakdown": synth.time_breakdown,
                "replies": []
            })
            .to_string(),
            kripke: kripke.into(),
            danger_flags_json: serde_json::to_string(&matzinger.danger_flags)
                .unwrap_or_else(|_| "[]".into()),
            action_hash: None,
            is_read: 0,
            is_flagged: 0,
            remind_at: None,
            status: "inbox".into(),
            created_at: sealed_at.clone(),
            updated_at: sealed_at,
        };
        let _ = bg_state.v2.store.upsert_card(&card);
    });

    Ok(json!({
        "run": run,
        "session_id": session_id,
        "worktree_id": worktree.id,
        "project_id": project.id,
        "project_name": project.name,
        "route": route,
        "status": "running",
    }))
}

async fn handle_v2_cards_reply_live(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let reply_text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let res = crate::v2_rpc::try_handle_v2_rpc(&state.v2, "v2.cards.reply", params)
        .await
        .ok_or_else(|| (-32601, "v2.cards.reply unavailable".into()))?
        .map_err(internal)?;

    if !reply_text.is_empty() {
        if let Some(session_id) = res
            .get("payload")
            .and_then(|p| p.get("session_id"))
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            let bg_state = Arc::clone(state);
            tokio::spawn(async move {
                if let Ok(acp) = ensure_live_session(&bg_state, &session_id).await {
                    let _ = acp.prompt_with_images(&reply_text, &[]).await;
                }
            });
        }
    }
    Ok(res)
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

async fn handle_v2_media_preview(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let project_id = req_str(params, "project_id")?;
    let rel_path = req_str(params, "rel_path")?;
    let req_wt_id = params
        .get("worktree_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let lower_rel = rel_path.to_ascii_lowercase();
    let mime_type = if lower_rel.ends_with(".png") {
        "image/png"
    } else if lower_rel.ends_with(".jpg") || lower_rel.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower_rel.ends_with(".webp") {
        "image/webp"
    } else {
        return Err((-32602, "unsupported image extension".into()));
    };

    let wt_root = match req_wt_id {
        Some(wid) => state
            .core_db
            .get_worktree(wid)
            .map_err(internal)?
            .map(|w| PathBuf::from(w.path)),
        None => state
            .core_db
            .list_worktrees(Some(&project_id))
            .map_err(internal)?
            .into_iter()
            .next()
            .map(|w| PathBuf::from(w.path)),
    }
    .or_else(|| {
        state
            .core_db
            .get_project(&project_id)
            .ok()
            .flatten()
            .map(|p| PathBuf::from(p.root_path))
    })
    .ok_or_else(|| (-32004, format!("project or worktree not found: {project_id}")))?;

    let root_canon = wt_root
        .canonicalize()
        .map_err(|e| (-32004, format!("worktree root inaccessible: {e}")))?;
    let rel = Path::new(&rel_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err((-32602, "invalid relative media path".into()));
    }
    let candidate = root_canon
        .join(rel)
        .canonicalize()
        .map_err(|e| (-32004, format!("media file not found: {e}")))?;
    if !candidate.starts_with(&root_canon) || !candidate.is_file() {
        return Err((-32003, "media path escapes worktree root".into()));
    }
    let meta = std::fs::metadata(&candidate).map_err(internal)?;
    if meta.len() > 4 * 1024 * 1024 {
        return Err((-32602, "media file exceeds 4 MiB preview limit".into()));
    }
    let bytes = std::fs::read(&candidate).map_err(internal)?;
    let b64 = encode_base64(&bytes);
    Ok(json!({
        "mime_type": mime_type,
        "data_url": format!("data:{mime_type};base64,{b64}"),
        "size_bytes": bytes.len(),
    }))
}

async fn handle_v2_cards_resynthesize(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let target_id = params
        .get("card_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let cards = match target_id {
        Some(id) => state
            .v2
            .store
            .get_card(id)
            .map_err(internal)?
            .into_iter()
            .collect::<Vec<_>>(),
        None => state
            .v2
            .store
            .list_cards(Some("inbox"), false)
            .map_err(internal)?,
    };

    let mut updated = Vec::new();
    for card in cards {
        let mut payload: Value = serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
        let Some(session_id) = payload
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        let events = state
            .core_db
            .list_journal_events(&session_id, 0)
            .unwrap_or_default();
        if events.is_empty() {
            continue;
        }
        let worktree_path = payload
            .get("worktree_id")
            .and_then(Value::as_str)
            .and_then(|wid| state.core_db.get_worktree(wid).ok().flatten())
            .map(|w| PathBuf::from(w.path))
            .or_else(|| {
                state
                    .core_db
                    .get_project(&card.project_id)
                    .ok()
                    .flatten()
                    .map(|p| PathBuf::from(p.root_path))
            });
        let Some(wt_path) = worktree_path else {
            continue;
        };
        let mut summary: crate::store::CardSummary = match serde_json::from_str(&card.summary_json) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let raw_diff = orca_workspace::git_ops::run_git(&wt_path, &["diff", "--no-color"])
            .unwrap_or_default();
        let diff_preview = truncate_utf8_bytes(&raw_diff, MAX_LIVE_TOOL_DIFF_BYTES);
        let matzinger = crate::gate::analyze_matzinger_diff(&raw_diff, true, false);
        let mode = summary
            .header
            .breadcrumb
            .split('>')
            .last()
            .map(str::trim)
            .unwrap_or("direct");
        let exec_label = summary.header.executor_model.clone();
        let rev_label = summary
            .header
            .reviewer_model
            .clone()
            .unwrap_or_else(|| "orthogonal".into());

        let synth = crate::card_synthesis::synthesize_card_from_run(
            &card.title,
            &events,
            &wt_path,
            mode,
            &exec_label,
            &rev_label,
            &matzinger,
            None,
        );
        let changed_files: Vec<String> = synth
            .changed_file_stats
            .iter()
            .map(|s| s.path.clone())
            .collect();
        let severity = if !matzinger.danger_flags.is_empty() {
            "red"
        } else if mode == "campaign_pilot" {
            "blue"
        } else if mode == "tournament" {
            "purple"
        } else if synth.archetype == "decision" {
            "yellow"
        } else {
            "green"
        };
        summary.severity = severity.into();
        summary.ten_second_box.done = synth.done_line.clone();
        summary.ten_second_box.proof = synth.proof_line.clone();
        summary.ten_second_box.unproven = synth.unproven.clone();
        summary.ten_second_box.silent_decisions = synth.silent_decisions.clone();
        summary.compressed_milestones = synth.milestones.clone();
        summary = summary.normalize();

        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "diff_preview".into(),
                json!(if changed_files.is_empty() { String::new() } else { diff_preview }),
            );
            obj.insert("assistant_summary".into(), json!(synth.final_report));
            obj.insert("raw_log".into(), json!(synth.raw_log));
            obj.insert("changed_files".into(), json!(changed_files));
            obj.insert("changed_file_stats".into(), json!(synth.changed_file_stats));
            obj.insert("archetype".into(), json!(synth.archetype));
            obj.insert("story".into(), json!(synth.story));
            obj.insert("risk_profile".into(), json!(synth.risk_profile));
            obj.insert("verification_rows".into(), json!(synth.verification_rows));
            obj.insert("visual_proof".into(), json!(synth.visual_proof));
            obj.insert("choices".into(), json!(synth.choices));
            obj.insert("obligations".into(), json!(synth.story.obligations));
            obj.insert("time_breakdown".into(), json!(synth.time_breakdown));
        }

        let mut next_card = card.clone();
        next_card.severity = severity.into();
        next_card.summary_json = serde_json::to_string(&summary).map_err(internal)?;
        next_card.payload_json = serde_json::to_string(&payload).map_err(internal)?;
        next_card.updated_at = Utc::now().to_rfc3339();
        state.v2.store.upsert_card(&next_card).map_err(internal)?;

        updated.push(json!({
            "id": next_card.id,
            "archetype": synth.archetype,
            "done": summary.ten_second_box.done,
            "proof": summary.ten_second_box.proof,
            "what_changed_count": synth.story.what_changed.len(),
            "changed_files": changed_files,
            "verification_rows": synth.verification_rows.len(),
            "choices": synth.choices.len(),
            "obligations": synth.story.obligations,
            "visual_proof": synth.visual_proof.len(),
        }));
    }

    Ok(json!({ "updated": updated }))
}
