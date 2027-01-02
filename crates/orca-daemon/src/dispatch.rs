use crate::compaction_loop::emit_compaction_state;
use crate::dispatch_mcp::{resolve_mcp_servers_for_project, try_handle_mcp};
use crate::events::EventBus;
use crate::watchers::WorktreeWatcherRegistry;
use chrono::Utc;
use orca_acp::{
    discover_agent_capabilities, parse_session_capabilities, AcpEvent, AcpImageAttachment,
    AcpLaunchOptions, AcpModelOption, AcpTransportSession, AgyBrainObserver, CompactionAction,
    IdleCompactionController, SuspendedSessionRegistry, WarmAcpPool,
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
    pub suspended_sessions: Arc<SuspendedSessionRegistry>,
    pub first_mate: Arc<crate::first_mate::FirstMateRuntime>,
    /// In-memory local UI capability token protecting human-only approval/mutation RPCs.
    pub ui_capability_token: Option<String>,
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
        tool_profile: None,
        available_tools: vec![],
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

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn requires_human_capability_token(method: &str, params: &Value) -> bool {
    match method {
        "v2.cards.action"
        | "outbox.decide"
        | "outbox.approve"
        | "memory.approve_soul_rule"
        | "memory.promote_env"
        | "memory.promote_to_repo"
        | "memory.graduate"
        | "v2.heuristics.approve"
        | "v2.heuristics.deprecate"
        | "v2.heuristics.recompile"
        | "daemon.shutdown" => true,
        "knowledge.promote" => {
            let is_human = params
                .get("is_human")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let scope = params
                .get("target_scope")
                .and_then(Value::as_str)
                .unwrap_or("");
            let tier = params
                .get("target_trust_tier")
                .and_then(Value::as_str)
                .unwrap_or("");
            is_human || scope == "global" || tier == "trusted_kernel"
        }
        _ => false,
    }
}

fn verify_cap_token(expected: Option<&str>, supplied: Option<&str>) -> bool {
    match expected {
        None => true,
        Some(exp) => supplied
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some_and(|sup| constant_time_eq(exp.as_bytes(), sup.as_bytes())),
    }
}

pub async fn handle_rpc(state: &Arc<DaemonState>, req: RpcRequest) -> RpcResponse {
    let id = req.id.clone();
    if req.method == "system.verify_cap" {
        let enforced = state.ui_capability_token.is_some();
        let valid = verify_cap_token(
            state.ui_capability_token.as_deref(),
            req.cap_token.as_deref(),
        );
        return RpcResponse::ok(id, json!({ "enforced": enforced, "valid": valid }));
    }
    if requires_human_capability_token(&req.method, &req.params)
        && !verify_cap_token(
            state.ui_capability_token.as_deref(),
            req.cap_token.as_deref(),
        )
    {
        return RpcResponse::err(
            id,
            -32003,
            format!(
                "Forbidden: {} requires valid local UI capability token",
                req.method
            ),
        );
    }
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
    if method == "v2.helm.dispatch" {
        return handle_v2_helm_dispatch_live(state, &params).await;
    }
    if method == "v2.cards.action" {
        return handle_v2_cards_action_live(state, &params).await;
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
    if method == "v2.cards.verify" {
        return handle_v2_cards_verify(state, &params).await;
    }
    if method == "v2.cards.reclassify" {
        return handle_v2_cards_reclassify(state, &params).await;
    }
    if method == "v2.ops.worktree_audit" {
        return handle_v2_ops_worktree_audit(state, &params).await;
    }
    if method == "v2.first_mate.status" {
        return Ok(state.first_mate.status_json().await);
    }
    if method.starts_with("v2.heuristics.") {
        return handle_v2_heuristics_rpc(state, method, &params).await;
    }
    if method.starts_with("v2.mindtree.") {
        return crate::mindtree::handle_mindtree_rpc(state, method, &params).await;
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
        "session.steer" => {
            let session_id = req_str(&params, "session_id")?;
            let text = params
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            if text.is_empty() {
                return Err((-32602, "session.steer requires non-empty text".into()));
            }
            let acp = state.active_sessions.lock().await.get(&session_id).cloned();
            let Some(acp) = acp else {
                return Ok(json!({
                    "outcome": "promptRequired",
                    "steered": false,
                    "reason": "noLiveSession"
                }));
            };
            if !acp.supports_steering() {
                return Ok(json!({
                    "outcome": "unsupported",
                    "steered": false
                }));
            }
            let res = acp.steer(&text).await.map_err(internal)?;
            let outcome = res
                .get("outcome")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let steered = outcome == "injected";
            if steered {
                if let Ok(Some(rec)) = state.core_db.get_agent_session(&session_id) {
                    let _ = state.core_db.append_journal_event(
                        &session_id,
                        rec.context_epoch,
                        None,
                        "user.steer",
                        &json!({ "text": text }),
                        None,
                    );
                }
            }
            Ok(json!({
                "outcome": outcome,
                "steered": steered,
                "result": res
            }))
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
            let hidden_keys = state
                .core_db
                .list_hidden_session_keys()
                .unwrap_or_default();
            let main_session_ids = list_all_project_main_session_ids(&state.core_db);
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
                let is_hidden =
                    is_session_hidden(&hidden_keys, &s.id, s.native_session_id.as_deref());
                let is_project_main = main_session_ids.contains(&s.id);
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("title".into(), json!(resolved_title));
                    obj.insert("labels".into(), json!(labels));
                    obj.insert("hidden".into(), json!(is_hidden));
                    obj.insert("is_project_main".into(), json!(is_project_main));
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
            let hidden_keys = state
                .core_db
                .list_hidden_session_keys()
                .unwrap_or_default();
            let main_session_ids = list_all_project_main_session_ids(&state.core_db);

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
                let is_hidden =
                    is_session_hidden(&hidden_keys, &s.id, s.native_session_id.as_deref());
                let is_project_main = main_session_ids.contains(&s.id);
                items.push(json!({
                    "key": format!("orca:{}", s.id),
                    "source": "orca",
                    "session_id": s.id,
                    "native_session_id": s.native_session_id,
                    "title": custom_title.or(auto_name.clone()),
                    "auto_name": auto_name,
                    "labels": labels,
                    "hidden": is_hidden,
                    "is_project_main": is_project_main,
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
                let is_hidden =
                    is_session_hidden(&hidden_keys, "", Some(n.native_session_id.as_str()));
                items.push(json!({
                    "key": format!("native:{}", n.native_session_id),
                    "source": "cli",
                    "session_id": null,
                    "native_session_id": n.native_session_id,
                    "title": custom_title.or(n.name.clone()),
                    "auto_name": n.name,
                    "labels": labels,
                    "hidden": is_hidden,
                    "is_project_main": false,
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
        "session.set_hidden" => {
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
            let hidden = params
                .get("hidden")
                .and_then(Value::as_bool)
                .unwrap_or(true);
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
                    "session.set_hidden requires session_id or native_session_id".into(),
                ));
            };
            state
                .core_db
                .set_session_hidden(&meta_key, hidden)
                .map_err(internal)?;
            if let Some(sid) = session_id {
                let orca_key = format!("orca:{sid}");
                if orca_key != meta_key {
                    let _ = state.core_db.set_session_hidden(&orca_key, hidden);
                }
            }
            Ok(json!({
                "ok": true,
                "meta_key": meta_key,
                "session_id": session_id,
                "native_session_id": native_session_id,
                "hidden": hidden,
            }))
        }
        "session.get_or_start_project_main" => {
            let project_id = req_str(&params, "project_id")?;
            let project = state
                .core_db
                .get_project(&project_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("project not found: {project_id}")))?;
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
            let (session_id, _acp, actual_model, native_id, wt, created) =
                ensure_project_main_session(
                    state,
                    &project,
                    requested_model.as_deref(),
                    requested_effort.as_deref(),
                )
                .await?;
            // Un-hide if user explicitly opened the project's Main Loop.
            let _ = state
                .core_db
                .set_session_hidden(&format!("orca:{session_id}"), false);
            let _ = state
                .core_db
                .set_session_hidden(&format!("native:{native_id}"), false);
            Ok(json!({
                "session_id": session_id,
                "native_session_id": native_id,
                "project_id": project.id,
                "worktree_id": wt.id,
                "worktree_path": wt.path,
                "model": actual_model,
                "is_project_main": true,
                "created": created,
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
            let _session_id = req_str(&params, "session_id")?;
            Ok(json!([]))
        }
        "v2.routing.get" => {
            let cache_key = "agent_models:copilot";
            let now = Utc::now().timestamp_millis();
            let cached_pairs: Vec<(String, String)> = state
                .index_db
                .get_cache(cache_key, now)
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
            } else if state.v2.live_catalog.lock().await.is_none() {
                if let Ok(caps) = discover_agent_capabilities(AgentKind::Copilot, None).await {
                    auto_reconcile_copilot_models(state, &caps.models);
                    if let Ok(val) = serde_json::to_value(&caps) {
                        let _ = state.index_db.set_cache(cache_key, &val, now + 5 * 60 * 1000);
                    }
                    let pairs: Vec<(String, String)> =
                        caps.models.into_iter().map(|m| (m.id, m.name)).collect();
                    let _ = state.v2.update_live_catalog(&pairs, "copilot").await;
                }
            }
            let config = state.v2.routing.lock().await.clone();
            let catalog = state.v2.live_catalog.lock().await.clone();
            let data_cfg_path = state.v2.store.data_dir().join("orca-daemon.toml");
            let repo_cfg_path = state.v2.config_root.join("orca-daemon.toml");
            let config_path = if data_cfg_path.is_file() || !repo_cfg_path.is_file() {
                data_cfg_path
            } else {
                repo_cfg_path
            };
            Ok(json!({
                "config": config,
                "catalog": catalog,
                "config_path": config_path.to_string_lossy(),
            }))
        }
        "v2.routing.save" => {
            let mut next_cfg = state.v2.routing.lock().await.clone();
            if let Some(v) = params.get("easy_model").and_then(Value::as_str) {
                if !v.trim().is_empty() { next_cfg.easy_model = v.trim().to_string(); }
            }
            if let Some(v) = params.get("medium_model").and_then(Value::as_str) {
                if !v.trim().is_empty() { next_cfg.medium_model = v.trim().to_string(); }
            }
            if let Some(v) = params.get("difficult_model").and_then(Value::as_str) {
                if !v.trim().is_empty() { next_cfg.difficult_model = v.trim().to_string(); }
            }
            if let Some(v) = params.get("easy_reviewer").and_then(Value::as_str) {
                if !v.trim().is_empty() { next_cfg.easy_reviewer = v.trim().to_string(); }
            }
            if let Some(v) = params.get("medium_reviewer").and_then(Value::as_str) {
                if !v.trim().is_empty() { next_cfg.medium_reviewer = v.trim().to_string(); }
            }
            if let Some(v) = params.get("difficult_reviewer").and_then(Value::as_str) {
                if !v.trim().is_empty() { next_cfg.difficult_reviewer = v.trim().to_string(); }
            }
            if let Some(b) = params.get("auto_upgrade_latest").and_then(Value::as_bool) {
                next_cfg.auto_upgrade_latest = b;
            }
            if let Some(prefs) = params.get("review_preferences").and_then(Value::as_object) {
                for (k, v) in prefs {
                    if let Some(arr) = v.as_array() {
                        let list: Vec<String> = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                            .collect();
                        if !list.is_empty() {
                            next_cfg.review_preferences.insert(k.to_ascii_lowercase(), list);
                        }
                    }
                }
            }
            let config_path = state.v2.store.data_dir().join("orca-daemon.toml");
            if let Some(parent) = config_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            next_cfg.save_to_path(&config_path).map_err(internal)?;
            let repo_cfg_path = state.v2.config_root.join("orca-daemon.toml");
            if repo_cfg_path != config_path && repo_cfg_path.is_file() {
                let _ = next_cfg.save_to_path(&repo_cfg_path);
            }
            *state.v2.routing.lock().await = next_cfg.clone();

            // Immediately recompute live catalog from cached/live models so Ask Helm updates at once.
            let existing_pairs: Vec<(String, String)> = state
                .v2
                .live_catalog
                .lock()
                .await
                .as_ref()
                .map(|c| c.models.iter().map(|m| (m.id.clone(), m.name.clone())).collect())
                .unwrap_or_default();
            let catalog = if !existing_pairs.is_empty() {
                Some(state.v2.update_live_catalog(&existing_pairs, "copilot").await)
            } else {
                let now = Utc::now().timestamp_millis();
                let cached_pairs: Vec<(String, String)> = state
                    .index_db
                    .get_cache("agent_models:copilot", now)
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
                    Some(state.v2.update_live_catalog(&cached_pairs, "copilot").await)
                } else {
                    None
                }
            };
            Ok(json!({
                "ok": true,
                "config": next_cfg,
                "catalog": catalog,
                "config_path": config_path.to_string_lossy(),
            }))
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
            let session_id = params
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let mut native_session_id = params
                .get("native_session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let delete_native_folder = params
                .get("delete_native_folder")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            if session_id.is_none() && native_session_id.is_none() {
                return Err((
                    -32602,
                    "session.delete requires session_id or native_session_id".into(),
                ));
            }

            let existing_rec = if let Some(ref sid) = session_id {
                state.core_db.get_agent_session(sid).ok().flatten()
            } else {
                None
            };
            if native_session_id.is_none() {
                if let Some(ref rec) = existing_rec {
                    native_session_id = rec.native_session_id.clone();
                }
            }

            // Close active ACP handle first so Windows doesn't hold a lockfile when deleting the folder.
            if let Some(ref sid) = session_id {
                crate::native_sync::stop_watching_native_session(sid);
                state.brain_observers.lock().await.remove(sid);
                state
                    .pending_prompts
                    .lock()
                    .await
                    .retain(|(s, _), _| s != sid);
                if let Some(acp) = state.active_sessions.lock().await.remove(sid) {
                    let _ = acp.close().await;
                }
            }

            let mut deleted_native_folder = false;
            let mut deleted_path: Option<String> = None;
            if delete_native_folder {
                if let Some(ref nid) = native_session_id {
                    let nid_owned = nid.clone();
                    let folder_res = tokio::task::spawn_blocking(move || {
                        crate::native_sync::delete_copilot_session_folder(&nid_owned)
                    })
                    .await
                    .map_err(internal)?;
                    match folder_res {
                        Ok(Some(path)) => {
                            deleted_native_folder = true;
                            deleted_path = Some(path.to_string_lossy().into_owned());
                        }
                        Ok(None) => {}
                        Err(err) => {
                            return Err((-32005, err));
                        }
                    }
                }
            }

            let mut deleted = false;
            if let Some(ref sid) = session_id {
                if let Some(ref rec) = existing_rec {
                    let key = crate::project_main_loop::project_main_session_setting_key(
                        &rec.project_id,
                    );
                    if lookup_project_main_session_id(&state.core_db, &rec.project_id).as_deref()
                        == Some(sid.as_str())
                    {
                        let _ = state.core_db.set_setting(&key, &Value::Null);
                    }
                }
                let _ = state.core_db.delete_session_meta(&format!("orca:{sid}"));
                deleted = state
                    .core_db
                    .delete_agent_session(sid)
                    .map_err(internal)?;
            }
            if let Some(ref nid) = native_session_id {
                let _ = state.core_db.delete_session_meta(&format!("native:{nid}"));
            }
            Ok(json!({
                "deleted": deleted,
                "deleted_native_folder": deleted_native_folder,
                "deleted_path": deleted_path,
                "session_id": session_id,
                "native_session_id": native_session_id,
            }))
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
            let matched_project = project_name.and_then(|pn| {
                let target_slug = crate::working_state::project_slug(pn);
                state
                    .core_db
                    .list_projects()
                    .ok()
                    .and_then(|rows| {
                        rows.into_iter().find(|p| {
                            p.id.eq_ignore_ascii_case(pn)
                                || p.name.eq_ignore_ascii_case(pn)
                                || crate::working_state::project_slug(&p.name)
                                    .eq_ignore_ascii_case(&target_slug)
                        })
                    })
            });
            let mut results = Vec::new();
            for hit in hits {
                if results.len() >= limit {
                    break;
                }
                if project_name.is_some()
                    && !knowledge_entry_matches_project(
                        &hit.scope,
                        hit.scope_id.as_deref(),
                        matched_project.as_ref(),
                        project_name,
                        None,
                    )
                {
                    continue;
                }
                if let Ok(Some(entry)) = state.core_db.get_knowledge_entry(&hit.id) {
                    if entry.status != "active"
                        || entry.expires_at.is_some_and(|exp| exp <= now_ms)
                    {
                        continue;
                    }
                    let (axis, domain) =
                        classify_memory_axis(&entry.scope, entry.scope_id.as_deref());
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
                        "axis": axis,
                        "domain": domain,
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
        "memory.promote_to_repo" => {
            let project_id = req_str(&params, "project_id")?;
            let rule_text = req_str(&params, "rule_text")?;
            let target_kind = params
                .get("target_kind")
                .and_then(Value::as_str)
                .unwrap_or("agents_md");
            let skill_slug = params
                .get("skill_slug")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());
            let knowledge_id = params
                .get("knowledge_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());

            let project = match state.core_db.get_project(&project_id).map_err(internal)? {
                Some(p) => p,
                None => state
                    .core_db
                    .list_projects()
                    .map_err(internal)?
                    .into_iter()
                    .find(|p| p.name.eq_ignore_ascii_case(&project_id))
                    .ok_or_else(|| (-32004, format!("project not found: {project_id}")))?,
            };
            let receipt = crate::copilot_brain::promote_rule_to_repo(
                Path::new(&project.root_path),
                &rule_text,
                target_kind,
                skill_slug,
            )
            .map_err(|e| (-32000, e))?;

            if let Some(kid) = knowledge_id {
                let now_ms = Utc::now().timestamp_millis();
                if let Ok(entry) = state.core_db.promote_knowledge_entry(
                    kid,
                    "app",
                    Some(&project.id),
                    "advisory",
                    Some("human"),
                    true,
                    now_ms,
                ) {
                    let _ = state.index_db.upsert_knowledge_fts(
                        &entry.id,
                        &entry.scope,
                        entry.scope_id.as_deref(),
                        &entry.kind,
                        &entry.status,
                        &entry.trust_tier,
                        &entry.title,
                        &entry.body,
                        now_ms,
                    );
                }
            }
            Ok(serde_json::to_value(receipt).map_err(internal)?)
        }
        "memory.promote_env" => {
            let raw_domain = req_str(&params, "domain")?;
            let domain = orca_protocol::normalize_workspace_domain(&raw_domain)
                .ok_or_else(|| (-32602, format!("invalid workspace_domain: '{raw_domain}'")))?;
            let rule_text = req_str(&params, "rule_text")?;
            let title = params
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| truncate_utf8_bytes(&rule_text, 120));
            let knowledge_id = params
                .get("knowledge_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);

            let ledger_dir = state.ledger_dir.clone();
            let self_writes = Arc::clone(&state.self_writes);
            let dom_for_io = domain.clone();
            let title_for_io = title.clone();
            let body_for_io = rule_text.clone();
            let target_path = tokio::task::spawn_blocking(move || {
                crate::ledger::write_env_rule_to_ledger(
                    &ledger_dir,
                    &self_writes,
                    &dom_for_io,
                    &title_for_io,
                    &body_for_io,
                )
            })
            .await
            .map_err(internal)?
            .map_err(|e| (-32000, e))?;

            let now_ms = Utc::now().timestamp_millis();
            let scope_id = format!("env:{domain}");
            let env_trait = scope_id.clone();
            let entry_id = knowledge_id
                .clone()
                .unwrap_or_else(|| format!("env-{domain}-{}", &Uuid::new_v4().simple().to_string()[..8]));
            let saved = if let Some(existing) = knowledge_id
                .as_deref()
                .and_then(|kid| state.core_db.get_knowledge_entry(kid).ok().flatten())
            {
                let mut traits = existing.trigger_traits;
                if !traits.iter().any(|t| t == "axis:env") {
                    traits.push("axis:env".into());
                }
                if !traits.iter().any(|t| t == &env_trait) {
                    traits.push(env_trait.clone());
                }
                let input = orca_storage::NewKnowledgeEntryInput {
                    id: existing.id,
                    scope: "global".into(),
                    scope_id: Some(scope_id.clone()),
                    kind: "ruling".into(),
                    status: "active".into(),
                    trust_tier: "advisory".into(),
                    title: if title.trim().is_empty() {
                        existing.title
                    } else {
                        title
                    },
                    body: rule_text,
                    applies_when: Some(format!("Projects tagged workspace_domain={domain}")),
                    failure_boundary: existing.failure_boundary,
                    provenance_json: existing.provenance_json,
                    evidence_status: "verified".into(),
                    evidence_ref: existing
                        .evidence_ref
                        .or_else(|| Some(format!("envs/{domain}.md"))),
                    conflict_with: None,
                    manual_override: true,
                    expires_at: None,
                    now_ms,
                    source_file: Some(format!("envs/{domain}.md")),
                    source_hash: None,
                    trigger_traits: traits,
                    authority_level: "stack_rule".into(),
                    superseded_by: None,
                    invalidates_when: None,
                    last_verified_at: Some(now_ms),
                    material_facts: existing.material_facts,
                    narrowing_clauses: existing.narrowing_clauses,
                };
                state
                    .core_db
                    .upsert_ledger_knowledge_entry(&input, true)
                    .map_err(internal)?
            } else {
                let input = orca_storage::NewKnowledgeEntryInput {
                    id: entry_id,
                    scope: "global".into(),
                    scope_id: Some(scope_id.clone()),
                    kind: "ruling".into(),
                    status: "active".into(),
                    trust_tier: "advisory".into(),
                    title,
                    body: rule_text.clone(),
                    applies_when: Some(format!("Projects tagged workspace_domain={domain}")),
                    failure_boundary: None,
                    provenance_json: json!({
                        "source": "human_env_promote",
                        "axis": "env",
                        "domain": domain,
                    })
                    .to_string(),
                    evidence_status: "verified".into(),
                    evidence_ref: Some(format!("envs/{domain}.md")),
                    conflict_with: None,
                    manual_override: true,
                    expires_at: None,
                    now_ms,
                    source_file: Some(format!("envs/{domain}.md")),
                    source_hash: None,
                    trigger_traits: vec!["axis:env".into(), env_trait],
                    authority_level: "stack_rule".into(),
                    superseded_by: None,
                    invalidates_when: None,
                    last_verified_at: Some(now_ms),
                    material_facts: vec![orca_protocol::MaterialFact::new(
                        rule_text.clone(),
                        rule_text,
                        format!("envs/{domain}.md"),
                    )],
                    narrowing_clauses: vec![],
                };
                state
                    .core_db
                    .upsert_ledger_knowledge_entry(&input, true)
                    .map_err(internal)?
            };
            let _ = state.index_db.upsert_knowledge_fts(
                &saved.id,
                &saved.scope,
                saved.scope_id.as_deref(),
                &saved.kind,
                &saved.status,
                &saved.trust_tier,
                &saved.title,
                &saved.body,
                saved.updated_at,
            );
            Ok(json!({
                "ok": true,
                "domain": domain,
                "target_path": target_path.display().to_string(),
                "entry": saved,
            }))
        }
        "memory.weekly_digest" => {
            let days = params
                .get("days")
                .and_then(Value::as_u64)
                .unwrap_or(7)
                .clamp(1, 90);
            let filter_pid = params
                .get("project_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let cutoff = Utc::now() - chrono::Duration::days(days as i64);

            fn extract_jira_keys(text: &str) -> Vec<String> {
                let mut keys = Vec::new();
                for raw in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
                    let tok = raw.trim_matches('-');
                    let Some((prefix, num)) = tok.split_once('-') else {
                        continue;
                    };
                    if prefix.len() >= 2
                        && prefix.len() <= 10
                        && prefix.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                        && prefix
                            .chars()
                            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                        && !num.is_empty()
                        && num.chars().all(|c| c.is_ascii_digit())
                    {
                        let s = tok.to_string();
                        if !keys.contains(&s) {
                            keys.push(s);
                        }
                    }
                }
                keys
            }

            let all_cards = state.v2.store.list_cards(None, false).map_err(internal)?;
            let mut merged = 0usize;
            let mut briefings = 0usize;
            let mut outbox = 0usize;
            let mut discarded = 0usize;
            let mut open = 0usize;
            let mut project_names: std::collections::BTreeMap<String, String> =
                std::collections::BTreeMap::new();
            let mut card_items = Vec::new();

            for c in all_cards {
                if let Some(pid) = filter_pid {
                    if c.project_id != pid {
                        continue;
                    }
                }
                let updated_ok = chrono::DateTime::parse_from_rfc3339(&c.updated_at)
                    .map(|dt| dt.with_timezone(&Utc) >= cutoff)
                    .unwrap_or(true);
                if !updated_ok {
                    continue;
                }
                let payload: Value =
                    serde_json::from_str(&c.payload_json).unwrap_or_else(|_| json!({}));
                let proj_name = payload
                    .get("project_name")
                    .and_then(Value::as_str)
                    .unwrap_or(&c.project_id)
                    .to_string();
                project_names.insert(c.project_id.clone(), proj_name.clone());

                let kind = payload
                    .pointer("/flow_card/kind")
                    .and_then(Value::as_str)
                    .unwrap_or(
                        payload
                            .get("archetype")
                            .and_then(Value::as_str)
                            .unwrap_or("merge_lite"),
                    )
                    .to_string();
                let task_key = payload
                    .pointer("/flow_card/taskKey")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| c.id[c.id.len().saturating_sub(6)..].to_ascii_uppercase());
                let res_action = payload
                    .pointer("/resolution/action")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let res_summary = payload
                    .pointer("/resolution/summary")
                    .and_then(Value::as_str)
                    .or_else(|| payload.get("assistant_summary").and_then(Value::as_str))
                    .map(|s| truncate_utf8_bytes(s, 280))
                    .unwrap_or_default();
                let changed_files_count = payload
                    .get("changed_file_stats")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .or_else(|| {
                        payload
                            .get("changed_files")
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                    })
                    .unwrap_or(0);
                let jira_keys = extract_jira_keys(&format!("{} {}", c.title, res_summary));

                if c.status == "rejected" || c.status == "archived" || c.mailbox_folder == "archive"
                {
                    discarded += 1;
                } else if kind == "outbox_action" {
                    outbox += 1;
                } else if kind == "briefing" || kind == "note" {
                    briefings += 1;
                } else if c.status == "approved" {
                    merged += 1;
                } else {
                    open += 1;
                }

                card_items.push(json!({
                    "id": c.id,
                    "task_key": task_key,
                    "project_id": c.project_id,
                    "project_name": proj_name,
                    "title": c.title,
                    "kind": kind,
                    "status": c.status,
                    "resolution_action": res_action,
                    "resolution_summary": res_summary,
                    "changed_files_count": changed_files_count,
                    "jira_keys": jira_keys,
                    "updated_at": c.updated_at,
                }));
            }

            let filter_project = filter_pid
                .and_then(|pid| state.core_db.get_project(pid).ok().flatten());
            let raw_entries = state
                .core_db
                .list_knowledge_entries(None, None, None, 200)
                .unwrap_or_default();
            let mut soul_candidates = 0usize;
            let mut personal_candidates = 0usize;
            let mut env_candidates = 0usize;
            let mut project_candidates = 0usize;
            let mut graduation_ready = 0usize;
            let mut candidate_items = Vec::new();
            for e in raw_entries {
                if e.status == "retired" {
                    continue;
                }
                if filter_pid.is_some()
                    && !knowledge_entry_matches_project(
                        &e.scope,
                        e.scope_id.as_deref(),
                        filter_project.as_ref(),
                        filter_project.as_ref().map(|p| p.name.as_str()),
                        filter_pid,
                    )
                {
                    continue;
                }
                let (axis, domain) = classify_memory_axis(&e.scope, e.scope_id.as_deref());
                let is_soul = axis == "personal"
                    || (axis == "project" && e.distinct_projects.len() >= 2);
                let is_grad = e.helped_count >= crate::memory_lifecycle::GRADUATE_MIN_HELPED;
                match axis {
                    "personal" => personal_candidates += 1,
                    "env" => env_candidates += 1,
                    _ => project_candidates += 1,
                }
                if is_soul {
                    soul_candidates += 1;
                }
                if is_grad {
                    graduation_ready += 1;
                }
                candidate_items.push(json!({
                    "id": e.id,
                    "axis": axis,
                    "domain": domain,
                    "scope": e.scope,
                    "scope_id": e.scope_id,
                    "status": e.status,
                    "title": e.title,
                    "quote": e.body,
                    "helped_count": e.helped_count,
                    "distinct_projects": e.distinct_projects,
                    "is_soul_candidate": is_soul,
                    "is_graduation_ready": is_grad,
                }));
            }

            let projects_list: Vec<Value> = project_names
                .into_iter()
                .map(|(id, name)| json!({ "id": id, "name": name }))
                .collect();

            Ok(json!({
                "days": days,
                "generated_at": Utc::now().to_rfc3339(),
                "counts": {
                    "total_cards": card_items.len(),
                    "merged": merged,
                    "briefings": briefings,
                    "outbox": outbox,
                    "discarded": discarded,
                    "open": open,
                    "candidates": candidate_items.len(),
                    "soul_candidates": soul_candidates,
                    "personal_candidates": personal_candidates,
                    "env_candidates": env_candidates,
                    "project_candidates": project_candidates,
                    "graduation_ready": graduation_ready,
                },
                "projects": projects_list,
                "cards": card_items,
                "candidates": candidate_items,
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
                knowledge_entry_matches_project(
                    &e.scope,
                    e.scope_id.as_deref(),
                    resolved_proj.as_ref(),
                    Some(name),
                    pid,
                )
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
                    let (axis, domain) = classify_memory_axis(&e.scope, e.scope_id.as_deref());
                    let is_soul = axis == "personal" && e.kind == "judgment";
                    let is_env = axis == "env";
                    if !is_soul && !is_env {
                        continue;
                    }
                    let quote = e
                        .material_facts
                        .first()
                        .map(|f| f.quote.clone())
                        .unwrap_or_default();
                    pending_candidates.push(json!({
                        "id": e.id,
                        "axis": axis,
                        "domain": domain,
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
                            knowledge_entry_matches_project(
                                &e.scope,
                                e.scope_id.as_deref(),
                                resolved_proj.as_ref(),
                                Some(name),
                                pid,
                            )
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

fn is_session_hidden(
    hidden_keys: &std::collections::HashSet<String>,
    session_id: &str,
    native_session_id: Option<&str>,
) -> bool {
    if let Some(nid) = native_session_id {
        if hidden_keys.contains(&format!("native:{nid}")) {
            return true;
        }
    }
    !session_id.is_empty() && hidden_keys.contains(&format!("orca:{session_id}"))
}

fn lookup_project_main_session_id(db: &CoreDb, project_id: &str) -> Option<String> {
    let key = crate::project_main_loop::project_main_session_setting_key(project_id);
    db.get_setting(&key)
        .ok()
        .flatten()
        .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(ToOwned::to_owned))
}

fn list_all_project_main_session_ids(db: &CoreDb) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for proj in db.list_projects().unwrap_or_default() {
        if let Some(sid) = lookup_project_main_session_id(db, &proj.id) {
            out.insert(sid);
        }
    }
    out
}

fn pick_primary_project_worktree(db: &CoreDb, project: &ProjectRecord) -> Option<WorktreeRecord> {
    let wts = db.list_worktrees(Some(&project.id)).unwrap_or_default();
    let root_norm = crate::native_sync::normalize_path_key(&project.root_path);
    wts.iter()
        .find(|w| {
            w.archived_at.is_none()
                && !root_norm.is_empty()
                && crate::native_sync::normalize_path_key(&w.path) == root_norm
        })
        .or_else(|| {
            wts.iter().find(|w| {
                w.archived_at.is_none()
                    && !w.branch.as_deref().unwrap_or("").starts_with("helm/")
            })
        })
        .or_else(|| wts.iter().find(|w| w.archived_at.is_none()))
        .or_else(|| wts.first())
        .cloned()
}

pub(crate) async fn ensure_project_main_session(
    state: &Arc<DaemonState>,
    project: &ProjectRecord,
    requested_model: Option<&str>,
    requested_effort: Option<&str>,
) -> Result<(String, Arc<AcpTransportSession>, String, String, WorktreeRecord, bool), (i32, String)> {
    let primary_wt = pick_primary_project_worktree(&state.core_db, project).ok_or_else(|| {
        (
            -32004,
            format!("Project '{}' has no worktree yet.", project.name),
        )
    })?;
    let now_ms = Utc::now().timestamp_millis();

    if let Some(existing_sid) = lookup_project_main_session_id(&state.core_db, &project.id) {
        if let Ok(Some(mut rec)) = state.core_db.get_agent_session(&existing_sid) {
            // 1. Reuse already-live in-memory ACP session.
            let live_acp = state.active_sessions.lock().await.get(&existing_sid).cloned();
            if let Some(acp) = live_acp {
                if let Some(model) = requested_model {
                    let _ = acp.set_config_option("model", json!(model)).await;
                }
                if let Some(eff) = requested_effort {
                    let _ = acp
                        .set_config_option("reasoning_effort", json!(eff))
                        .await;
                    let _ = state.core_db.set_session_effort(&existing_sid, Some(eff));
                }
                let caps = acp.capabilities();
                let actual_model = caps
                    .current_model
                    .clone()
                    .or_else(|| requested_model.map(ToOwned::to_owned))
                    .or_else(|| rec.model.clone())
                    .unwrap_or_default();
                let native_id = rec
                    .native_session_id
                    .clone()
                    .unwrap_or_else(|| acp.native_session_id.clone());
                rec.model = if actual_model.is_empty() {
                    rec.model.clone()
                } else {
                    Some(actual_model.clone())
                };
                rec.status = "live".into();
                rec.updated_at = now_ms;
                let _ = state.core_db.upsert_agent_session(&rec);
                let _ = state
                    .core_db
                    .set_session_hidden(&format!("orca:{existing_sid}"), false);
                let _ = state
                    .core_db
                    .set_session_hidden(&format!("native:{native_id}"), false);
                return Ok((existing_sid, acp, actual_model, native_id, primary_wt, false));
            }

            // 2. Resume persisted native Copilot session if still present on disk.
            if let Some(resume_nid) = rec.native_session_id.clone() {
                let (ev_tx, ev_rx) = mpsc::unbounded_channel();
                let wt_for_resume = state
                    .core_db
                    .get_worktree(&rec.worktree_id)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| primary_wt.clone());
                let mut launch_opts = build_interactive_launch_options(
                    state,
                    &existing_sid,
                    project,
                    &wt_for_resume,
                    AgentKind::Copilot,
                    PermissionMode::FullAccess,
                    requested_model
                        .map(ToOwned::to_owned)
                        .or_else(|| rec.model.clone()),
                    requested_effort.map(ToOwned::to_owned),
                    None,
                    Some(resume_nid.clone()),
                )
                .await;
                launch_opts.bot_role = Some("worker".to_string());
                match AcpTransportSession::start(launch_opts, ev_tx).await {
                    Ok(acp) => {
                        if let Some(model) = requested_model {
                            let _ = acp.set_config_option("model", json!(model)).await;
                        }
                        if let Some(eff) = requested_effort {
                            let _ = acp
                                .set_config_option("reasoning_effort", json!(eff))
                                .await;
                            let _ = state.core_db.set_session_effort(&existing_sid, Some(eff));
                        }
                        let caps = acp.capabilities();
                        let actual_model = caps
                            .current_model
                            .clone()
                            .or_else(|| requested_model.map(ToOwned::to_owned))
                            .or_else(|| rec.model.clone())
                            .unwrap_or_default();
                        let acp_native_id = acp.native_session_id.clone();
                        rec.native_session_id = Some(acp_native_id.clone());
                        rec.model = if actual_model.is_empty() {
                            rec.model.clone()
                        } else {
                            Some(actual_model.clone())
                        };
                        rec.status = "live".into();
                        rec.updated_at = now_ms;
                        let _ = state.core_db.upsert_agent_session(&rec);
                        state
                            .active_sessions
                            .lock()
                            .await
                            .insert(existing_sid.clone(), Arc::clone(&acp));
                        crate::native_sync::record_acp_watermark(&existing_sid, &acp_native_id);
                        crate::native_sync::start_watching_native_session(
                            Arc::clone(state),
                            existing_sid.clone(),
                            acp_native_id.clone(),
                        );
                        spawn_acp_event_pump(Arc::clone(state), existing_sid.clone(), ev_rx);
                        let _ = state
                            .core_db
                            .set_session_hidden(&format!("orca:{existing_sid}"), false);
                        let _ = state
                            .core_db
                            .set_session_hidden(&format!("native:{acp_native_id}"), false);
                        return Ok((
                            existing_sid,
                            acp,
                            actual_model,
                            acp_native_id,
                            wt_for_resume,
                            false,
                        ));
                    }
                    Err(err) => {
                        tracing::warn!(
                            "project main loop resume failed for {} ({resume_nid}): {err}; starting fresh",
                            project.name
                        );
                    }
                }
            }
        }
    }

    // 3. Create a fresh persistent Main Loop session for this project.
    let session_id = Uuid::new_v4().to_string();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let mut launch_opts = build_interactive_launch_options(
        state,
        &session_id,
        project,
        &primary_wt,
        AgentKind::Copilot,
        PermissionMode::FullAccess,
        requested_model.map(ToOwned::to_owned),
        requested_effort.map(ToOwned::to_owned),
        None,
        None,
    )
    .await;
    launch_opts.bot_role = Some("worker".to_string());
    let acp = AcpTransportSession::start(launch_opts, ev_tx)
        .await
        .map_err(internal)?;
    let initial_caps = acp.capabilities();
    let actual_model = initial_caps
        .current_model
        .clone()
        .or_else(|| requested_model.map(ToOwned::to_owned))
        .unwrap_or_default();
    let acp_native_id = acp.native_session_id.clone();
    let rec = AgentSessionRecord {
        id: session_id.clone(),
        project_id: project.id.clone(),
        worktree_id: primary_wt.id.clone(),
        agent_kind: AgentKind::Copilot,
        native_session_id: Some(acp_native_id.clone()),
        model: if actual_model.is_empty() {
            None
        } else {
            Some(actual_model.clone())
        },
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
        .or(requested_effort)
    {
        let _ = state.core_db.set_session_effort(&session_id, Some(eff));
    }
    let title = format!("{} · Main Loop", project.name);
    let _ = state
        .core_db
        .upsert_session_meta(&format!("orca:{session_id}"), Some(&title), &["main-loop".into()]);
    let _ = state
        .core_db
        .upsert_session_meta(&format!("native:{acp_native_id}"), Some(&title), &["main-loop".into()]);
    let key = crate::project_main_loop::project_main_session_setting_key(&project.id);
    state
        .core_db
        .set_setting(&key, &json!(session_id))
        .map_err(internal)?;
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
    let _ = state
        .core_db
        .set_session_hidden(&format!("orca:{session_id}"), false);
    let _ = state
        .core_db
        .set_session_hidden(&format!("native:{acp_native_id}"), false);
    Ok((session_id, acp, actual_model, acp_native_id, primary_wt, true))
}

fn req_str(params: &Value, key: &str) -> Result<String, (i32, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| (-32602, format!("missing required string parameter: {key}")))
}

/// Classifies a `knowledge_entries` row into the 3-Axis Semantic Memory Graph.
pub(crate) fn classify_memory_axis(
    scope: &str,
    scope_id: Option<&str>,
) -> (&'static str, Option<String>) {
    if scope == "global" {
        let trimmed = scope_id.map(str::trim).unwrap_or("");
        if trimmed.is_empty() {
            return ("personal", None);
        }
        if let Some(rest) = trimmed
            .strip_prefix("env:")
            .or_else(|| trimmed.strip_prefix("ENV:"))
        {
            return ("env", orca_protocol::normalize_workspace_domain(rest));
        }
        if trimmed.len() >= 4 && trimmed[..4].eq_ignore_ascii_case("env:") {
            return ("env", orca_protocol::normalize_workspace_domain(&trimmed[4..]));
        }
        return ("env", orca_protocol::normalize_workspace_domain(trimmed));
    }
    ("project", scope_id.map(str::to_string))
}

/// Central 3-axis isolation gate enforced across every memory reader.
///
/// - `global` with empty/NULL `scope_id` (`personal`) matches all projects.
/// - `global` with `env:<domain>` matches ONLY projects whose normalized
///   `ProjectConfig.workspace_domain` equals `<domain>`. Untagged repos NEVER match.
/// - `app` matches project id, name, or `project_slug(name)` (case-insensitive).
pub(crate) fn knowledge_entry_matches_project(
    scope: &str,
    scope_id: Option<&str>,
    project: Option<&ProjectRecord>,
    fallback_name: Option<&str>,
    fallback_id: Option<&str>,
) -> bool {
    match scope {
        "global" => {
            let trimmed = scope_id.map(str::trim).unwrap_or("");
            if trimmed.is_empty() {
                return true;
            }
            if trimmed.len() >= 4 && trimmed[..4].eq_ignore_ascii_case("env:") {
                let Some(entry_domain) =
                    orca_protocol::normalize_workspace_domain(&trimmed[4..])
                else {
                    return false;
                };
                return project
                    .and_then(|p| p.config.normalized_workspace_domain())
                    .is_some_and(|proj_domain| proj_domain == entry_domain);
            }
            false
        }
        "app" => {
            let Some(sid) = scope_id.map(str::trim).filter(|s| !s.is_empty()) else {
                return false;
            };
            if let Some(p) = project {
                let slug = crate::working_state::project_slug(&p.name);
                if sid.eq_ignore_ascii_case(&p.id)
                    || sid.eq_ignore_ascii_case(&p.name)
                    || sid.eq_ignore_ascii_case(&slug)
                {
                    return true;
                }
            }
            if let Some(fid) = fallback_id {
                if sid.eq_ignore_ascii_case(fid) {
                    return true;
                }
            }
            if let Some(fname) = fallback_name {
                let slug = crate::working_state::project_slug(fname);
                if sid.eq_ignore_ascii_case(fname) || sid.eq_ignore_ascii_case(&slug) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn interactive_entry_in_scope(
    scope: &str,
    scope_id: Option<&str>,
    project: &ProjectRecord,
) -> bool {
    knowledge_entry_matches_project(scope, scope_id, Some(project), None, None)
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

fn is_reparse_or_symlink(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Safely removes materialized directory junctions/symlinks inside an isolated worktree
/// without traversing into or deleting target directories in the main repo.
fn unlink_shared_junctions(wt_path: &Path, shared_rels: &[String]) {
    for rel in shared_rels {
        let p = wt_path.join(rel);
        if is_reparse_or_symlink(&p) {
            let _ = orca_workspace::fs_ops::remove_symlink_or_junction(&p);
        }
    }
}

fn cleanup_isolated_worktree(
    repo_root: &Path,
    wt_path: &Path,
    task_branch: &str,
    shared_rels: &[String],
) {
    unlink_shared_junctions(wt_path, shared_rels);
    let _ = remove_worktree(repo_root, wt_path, true);
    let _ = orca_workspace::git_ops::delete_branch_force(repo_root, task_branch);
}

fn git_has_user_identity(cwd: &Path) -> bool {
    let name = orca_workspace::git_ops::run_git(cwd, &["config", "user.name"]).unwrap_or_default();
    let email = orca_workspace::git_ops::run_git(cwd, &["config", "user.email"]).unwrap_or_default();
    !name.trim().is_empty() && !email.trim().is_empty()
}

fn single_line_commit_msg(prefix: &str, title: &str) -> String {
    let clean: String = title
        .lines()
        .next()
        .unwrap_or("task")
        .chars()
        .filter(|c| !c.is_control())
        .take(72)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}: {trimmed}")
    }
}

fn parse_porcelain_paths(porcelain: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in porcelain.lines() {
        // `run_git` trims stdout, so the leading space on `" M path"` may be stripped.
        let trimmed = line.trim();
        let Some((_status, rest)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim();
        if rest.is_empty() {
            continue;
        }
        if let Some((a, b)) = rest.split_once(" -> ") {
            out.push(a.trim().trim_matches('"').replace('\\', "/"));
            out.push(b.trim().trim_matches('"').replace('\\', "/"));
        } else {
            out.push(rest.trim_matches('"').replace('\\', "/"));
        }
    }
    out
}

fn extract_shared_junctions(payload: &Value) -> Vec<String> {
    payload
        .get("shared_junctions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_else(|| {
            vec![
                "node_modules".into(),
                "desktop/node_modules".into(),
                "apps/web/node_modules".into(),
            ]
        })
}

const MAX_HELM_BOT_PERSONA_BYTES: usize = 3500;

fn parse_helm_bot_and_prompt(
    params: &Value,
    raw_prompt: &str,
) -> (Option<String>, bool, String) {
    let mut bot_id: Option<String> = params
        .get("bot_id")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_start_matches('@').to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "ea" | "lead" | "worker"));

    let mut trimmed = raw_prompt.trim().to_string();
    let lower = trimmed.to_ascii_lowercase();
    for candidate in ["ea", "lead", "worker"] {
        let prefix = format!("@{candidate}");
        if lower == prefix {
            bot_id = Some(candidate.to_string());
            trimmed.clear();
            break;
        }
        if lower.starts_with(&format!("{prefix} ")) {
            bot_id = Some(candidate.to_string());
            trimmed = trimmed[prefix.len()..].trim().to_string();
            break;
        }
    }

    let (read_only, prompt) = if let Some(rest) = trimmed.strip_prefix("/ask ") {
        (true, rest.trim().to_string())
    } else if trimmed.eq_ignore_ascii_case("/ask") {
        (true, String::new())
    } else {
        (
            params
                .get("read_only")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            trimmed,
        )
    };
    let read_only = read_only || bot_id.as_deref() == Some("ea");
    (bot_id, read_only, prompt)
}

fn load_helm_bot_persona_block(config_root: &Path, bot_id: &str) -> Option<String> {
    if !matches!(bot_id, "ea" | "lead" | "worker") {
        return None;
    }
    let soul_path = config_root.join("bots").join(bot_id).join("SOUL.md");
    let raw = std::fs::read_to_string(soul_path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let capped = truncate_utf8_bytes(trimmed, MAX_HELM_BOT_PERSONA_BYTES);
    Some(format!("\n\n[Bot Persona: @{bot_id}]\n{capped}"))
}

/// Forces isolated pooled worker sessions when running parallel workers (`N > 1`)
/// or read-only tasks (`@ea` / `/ask`) so they never serialize on the single
/// `FullAccess` project main-session lock.
pub(crate) fn should_use_project_main_session(
    dispatch_mode: &str,
    read_only: bool,
    parallel_worker_count: usize,
) -> bool {
    dispatch_mode == "direct" && !read_only && parallel_worker_count <= 1
}

/// Returns true when an explicit Helm shortcut or override should bypass First Mate
/// conversational routing with 0 latency.
pub(crate) fn should_bypass_conversational_router(
    params: &Value,
    raw_prompt: &str,
    requested_bot_id: Option<&str>,
    read_only: bool,
    pinned_skills: &[String],
    images_len: usize,
) -> bool {
    if params
        .get("explicit_shortcut")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || params
            .get("skip_orchestrator")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return true;
    }
    if params
        .get("dispatch_mode")
        .and_then(Value::as_str)
        .is_some_and(|m| m != "direct")
    {
        return true;
    }
    if params
        .get("model_override")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return true;
    }
    if requested_bot_id.is_some() || read_only || !pinned_skills.is_empty() || images_len > 0 {
        return true;
    }
    let trimmed = raw_prompt.trim_start();
    trimmed.starts_with('/')
        || trimmed.starts_with('@')
        || trimmed.starts_with("[UntrustedExternal")
}

async fn run_heuristic_fast_path_for_helm(
    state: &Arc<DaemonState>,
    project: &ProjectRecord,
    params: &Value,
    prompt: &str,
    requested_bot_id: Option<&str>,
    loaded: crate::heuristics::LoadedHeuristic,
) -> Result<Option<Value>, (i32, String)> {
    let run_id = format!("run-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let group_id = format!("grp-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let repo_root = PathBuf::from(&project.root_path);
    let data_dir_for_h = state.v2.store.data_dir().to_path_buf();
    let h_input = json!({
        "prompt": prompt,
        "project_id": project.id,
        "project_name": project.name,
        "run_id": run_id,
    });
    let loaded_for_exec = loaded.clone();
    let input_for_exec = h_input.clone();
    let exec_cwd = if repo_root.is_dir() {
        repo_root
    } else {
        data_dir_for_h
    };
    let exec_res = tokio::task::spawn_blocking(move || {
        crate::heuristics::verify_and_execute_heuristic(
            &loaded_for_exec,
            &input_for_exec,
            &exec_cwd,
            false,
        )
    })
    .await
    .map_err(internal)?;
    match exec_res {
        Ok(res) => {
            let now_rfc = Utc::now().to_rfc3339();
            let run_row = crate::store::RunRow {
                id: run_id.clone(),
                campaign_id: params
                    .get("campaign_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                project_id: project.id.clone(),
                bot_id: requested_bot_id.map(str::to_string),
                parent_id: None,
                group_id,
                workstream_id: "heuristic".into(),
                depends_json: "[]".into(),
                is_critical_path: 0,
                mode: "linear".into(),
                role: "worker".into(),
                entry_point: "chat".into(),
                difficulty: "easy".into(),
                model: Some(format!("heuristic:{}:v{}", res.slug, res.version)),
                model_family: Some("local".into()),
                copilot_session_id: None,
                skill: None,
                worktree_path: Some(project.root_path.clone()),
                precedent_id: None,
                lifecycle: "sealed".into(),
                kripke: "true".into(),
                friction_score: 0.0,
                handoff_json: "{}".into(),
                milestones_json: "[]".into(),
                unchecked_paths_json: "[]".into(),
                created_at: now_rfc.clone(),
                sealed_at: Some(now_rfc.clone()),
            };
            state.v2.store.upsert_run(&run_row).map_err(internal)?;
            let card_id = format!("card-{}", &Uuid::new_v4().simple().to_string()[..8]);
            let short_key = run_id[run_id.len().saturating_sub(4)..].to_ascii_uppercase();
            let proj_prefix: String = project
                .name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(4)
                .collect::<String>()
                .to_ascii_uppercase();
            let task_key = format!(
                "{}-{short_key}",
                if proj_prefix.is_empty() { "HEUR" } else { &proj_prefix }
            );
            let capsule = orca_protocol::WorkerCardCapsule::Briefing {
                headline: res.summary.clone(),
                highlights: res.details.clone(),
                recommendation: None,
                suggested_next: vec![],
            };
            let mut summary = crate::store::CardSummary {
                mailbox_folder: "inbox".into(),
                card_type: "review_verdict".into(),
                severity: "green".into(),
                header: crate::store::CardHeader {
                    title: format!("{} · {}", res.slug, truncate_utf8_bytes(prompt, 48)),
                    breadcrumb: format!("{} > heuristic > {} v{}", project.name, res.slug, res.version),
                    executor_model: format!("heuristic:{}:v{}", res.slug, res.version),
                    reviewer_model: None,
                    difficulty: "easy".into(),
                },
                ten_second_box: crate::store::TenSecondBox {
                    done: res.summary.clone(),
                    proof: res.evidence.clone(),
                    unproven: vec!["none".into()],
                    silent_decisions: vec![format!("System-1 fast path ran in {}ms (0 LLM tokens).", res.latency_ms)],
                },
                gates: crate::store::CardGates {
                    kripke: "true".into(),
                    danger_flags: vec![],
                    unchecked_paths: vec![],
                    can_quick_approve: true,
                },
                compressed_milestones: vec![],
                attachments: crate::store::CardAttachments::default(),
                actions: vec!["ack".into(), "reject".into()],
            }
            .normalize();
            let mut flow_card = orca_protocol::FlowCard {
                id: card_id.clone(),
                task_key,
                project_id: project.id.clone(),
                project_name: project.name.clone(),
                branch: None,
                isolated_worktree: false,
                kind: capsule.kind_str().into(),
                priority: "normal".into(),
                status: "needs_you".into(),
                title: summary.header.title.clone(),
                subtitle: format!("Heuristic {} v{} · {}ms · 0 tokens", res.slug, res.version, res.latency_ms),
                created_at: Utc::now().timestamp_millis(),
                session_id: None,
                worktree_id: None,
                capsule,
                resolution: None,
                put_aside: None,
                obligations: vec![],
                pinned_annotations: vec![],
                thread: vec![],
                hydrated: orca_protocol::FlowCardHydrated {
                    full_report_md: Some(res.output.clone()),
                    proof_pills: Some(vec![orca_protocol::ProofPill {
                        label: format!("SHA-256 verified · {}ms", res.latency_ms),
                        status: "passed".into(),
                        command: Some(format!("heuristic:{}:v{}", res.slug, res.version)),
                        summary: Some(res.evidence.clone()),
                        raw_output: Some(truncate_utf8_bytes(&res.output, 500)),
                    }]),
                    telemetry: Some(orca_protocol::FlowTelemetry {
                        card_author: Some("deterministic_fallback".into()),
                        synthesis_latency_ms: Some(res.latency_ms),
                        ..orca_protocol::FlowTelemetry::default()
                    }),
                    ..orca_protocol::FlowCardHydrated::default()
                },
            };
            if state.first_mate.config.enabled {
                let fm_facts = crate::first_mate::FactBundle {
                    user_prompt: prompt.to_string(),
                    project_name: project.name.clone(),
                    isolated_worktree: false,
                    task_branch: None,
                    base_branch: None,
                    changed_file_stats: vec![],
                    diff_excerpt: String::new(),
                    verification_rows: vec![crate::card_synthesis::VerificationRow {
                        command: format!("heuristic:{}:v{}", res.slug, res.version),
                        label: format!("Heuristic {} v{}", res.slug, res.version),
                        passed: true,
                        summary: res.evidence.clone(),
                        output_excerpt: String::new(),
                    }],
                    visual_proof: vec![],
                    danger_flags: vec![],
                    kripke: "true".into(),
                    worker_final_answer: res.output.clone(),
                    existing_capsule: flow_card.capsule.clone(),
                };
                let _ = state
                    .first_mate
                    .author_flow_card(state, &fm_facts, &mut summary, &mut flow_card)
                    .await;
            }
            let card_row = crate::store::CardRow {
                id: card_id,
                campaign_id: run_row.campaign_id.clone(),
                project_id: project.id.clone(),
                run_id: Some(run_id),
                mailbox_folder: "inbox".into(),
                card_type: "review_verdict".into(),
                severity: "green".into(),
                title: summary.header.title.clone(),
                summary_json: serde_json::to_string(&summary).map_err(internal)?,
                payload_json: json!({
                    "project_name": project.name,
                    "assistant_summary": res.output,
                    "archetype": "note",
                    "evidence": res.evidence,
                    "heuristic": {
                        "slug": res.slug,
                        "version": res.version,
                        "sha256": res.sha256,
                        "latency_ms": res.latency_ms,
                        "dir_path": res.dir_path,
                        "input": h_input,
                    },
                    "flow_card": flow_card,
                    "replies": [],
                })
                .to_string(),
                kripke: "true".into(),
                danger_flags_json: "[]".into(),
                action_hash: None,
                is_read: 0,
                is_flagged: 0,
                remind_at: None,
                status: "inbox".into(),
                created_at: now_rfc.clone(),
                updated_at: now_rfc,
            };
            state.v2.store.upsert_card(&card_row).map_err(internal)?;
            Ok(Some(json!({
                "run": run_row,
                "card": card_row,
                "project_id": project.id,
                "project_name": project.name,
                "route": { "mode": "heuristic_fast_path", "slug": res.slug, "version": res.version },
                "status": "heuristic_fast_path",
                "heuristic": {
                    "slug": res.slug,
                    "version": res.version,
                    "latency_ms": res.latency_ms,
                    "evidence": res.evidence,
                },
            })))
        }
        Err(err) => {
            if !matches!(err, crate::heuristics::HeuristicExecError::Tampered(_)) {
                let _ = crate::heuristics::append_regression_fixture(
                    &loaded.dir,
                    &h_input,
                    Some(&run_id),
                    &err.to_string(),
                );
            }
            tracing::warn!(
                "heuristic '{}' failed/escalated in Helm ({err}); falling back to Worker Copilot",
                loaded.manifest.id
            );
            Ok(None)
        }
    }
}

pub(crate) async fn execute_helm_route_decision(
    state: &Arc<DaemonState>,
    default_project: &ProjectRecord,
    params: &Value,
    raw_prompt: &str,
    decision: crate::first_mate::HelmRouteDecision,
) -> Result<Option<Value>, (i32, String)> {
    match decision {
        crate::first_mate::HelmRouteDecision::AnswerDirect { answer, citations } => {
            let run_id = format!("run-{}", &Uuid::new_v4().simple().to_string()[..8]);
            let group_id = format!("grp-{}", &Uuid::new_v4().simple().to_string()[..8]);
            let now_rfc = Utc::now().to_rfc3339();
            let run_row = crate::store::RunRow {
                id: run_id.clone(),
                campaign_id: None,
                project_id: default_project.id.clone(),
                bot_id: Some("lead".into()),
                parent_id: None,
                group_id,
                workstream_id: "answer_direct".into(),
                depends_json: "[]".into(),
                is_critical_path: 0,
                mode: "linear".into(),
                role: "worker".into(),
                entry_point: "chat".into(),
                difficulty: "easy".into(),
                model: Some("first_mate:direct".into()),
                model_family: Some("local".into()),
                copilot_session_id: None,
                skill: None,
                worktree_path: Some(default_project.root_path.clone()),
                precedent_id: None,
                lifecycle: "sealed".into(),
                kripke: "true".into(),
                friction_score: 0.0,
                handoff_json: "{}".into(),
                milestones_json: "[]".into(),
                unchecked_paths_json: "[]".into(),
                created_at: now_rfc.clone(),
                sealed_at: Some(now_rfc.clone()),
            };
            state.v2.store.upsert_run(&run_row).map_err(internal)?;
            let card_id = format!("card-{}", &Uuid::new_v4().simple().to_string()[..8]);
            let short_key = run_id[run_id.len().saturating_sub(4)..].to_ascii_uppercase();
            let proj_prefix: String = default_project
                .name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(4)
                .collect::<String>()
                .to_ascii_uppercase();
            let task_key = format!(
                "{}-{short_key}",
                if proj_prefix.is_empty() { "HELM" } else { &proj_prefix }
            );
            let proof_str = if citations.is_empty() {
                "Grounded in STATE.md / scoped memory (0 worker spin-up)".into()
            } else {
                format!("Grounded in: {}", citations.join(", "))
            };
            let capsule = orca_protocol::WorkerCardCapsule::Briefing {
                headline: answer.clone(),
                highlights: citations.clone(),
                recommendation: None,
                suggested_next: vec![],
            };
            let summary = crate::store::CardSummary {
                mailbox_folder: "inbox".into(),
                card_type: "review_verdict".into(),
                severity: "green".into(),
                header: crate::store::CardHeader {
                    title: truncate_utf8_bytes(raw_prompt, 72),
                    breadcrumb: format!("{} > First Mate > answer_direct", default_project.name),
                    executor_model: "first_mate:direct".into(),
                    reviewer_model: None,
                    difficulty: "easy".into(),
                },
                ten_second_box: crate::store::TenSecondBox {
                    done: truncate_utf8_bytes(&answer, 240),
                    proof: truncate_utf8_bytes(&proof_str, 200),
                    unproven: vec!["Read-only answer from memory; no repo files re-read.".into()],
                    silent_decisions: vec!["Skipped worker/worktree spin-up.".into()],
                },
                gates: crate::store::CardGates {
                    kripke: "true".into(),
                    danger_flags: vec![],
                    unchecked_paths: vec![],
                    can_quick_approve: true,
                },
                compressed_milestones: vec![],
                attachments: crate::store::CardAttachments::default(),
                actions: vec!["ack".into(), "reject".into()],
            }
            .normalize();
            let flow_card = orca_protocol::FlowCard {
                id: card_id.clone(),
                task_key,
                project_id: default_project.id.clone(),
                project_name: default_project.name.clone(),
                branch: None,
                isolated_worktree: false,
                kind: capsule.kind_str().into(),
                priority: "normal".into(),
                status: "needs_you".into(),
                title: summary.header.title.clone(),
                subtitle: "First Mate direct answer · 0 worker spin-up".into(),
                created_at: Utc::now().timestamp_millis(),
                session_id: None,
                worktree_id: None,
                capsule,
                resolution: None,
                put_aside: None,
                obligations: vec![],
                pinned_annotations: vec![],
                thread: vec![],
                hydrated: orca_protocol::FlowCardHydrated {
                    full_report_md: Some(answer.clone()),
                    telemetry: Some(orca_protocol::FlowTelemetry {
                        card_author: Some("first_mate".into()),
                        ..orca_protocol::FlowTelemetry::default()
                    }),
                    ..orca_protocol::FlowCardHydrated::default()
                },
            };
            let card_row = crate::store::CardRow {
                id: card_id,
                campaign_id: None,
                project_id: default_project.id.clone(),
                run_id: Some(run_id),
                mailbox_folder: "inbox".into(),
                card_type: "review_verdict".into(),
                severity: "green".into(),
                title: summary.header.title.clone(),
                summary_json: serde_json::to_string(&summary).map_err(internal)?,
                payload_json: json!({
                    "project_name": default_project.name,
                    "assistant_summary": answer,
                    "archetype": "note",
                    "citations": citations,
                    "flow_card": flow_card,
                    "replies": [],
                })
                .to_string(),
                kripke: "true".into(),
                danger_flags_json: "[]".into(),
                action_hash: None,
                is_read: 0,
                is_flagged: 0,
                remind_at: None,
                status: "inbox".into(),
                created_at: now_rfc.clone(),
                updated_at: now_rfc,
            };
            state.v2.store.upsert_card(&card_row).map_err(internal)?;
            Ok(Some(json!({
                "run": run_row,
                "card": card_row,
                "project_id": default_project.id,
                "project_name": default_project.name,
                "answer": answer,
                "citations": citations,
                "route": { "mode": "answer_direct" },
                "status": "answer_direct",
            })))
        }
        crate::first_mate::HelmRouteDecision::RunHeuristic { slug, .. } => {
            let repo_root = PathBuf::from(&default_project.root_path);
            let proj_root_opt = repo_root.is_dir().then_some(repo_root.as_path());
            let Some(loaded) = crate::heuristics::find_active_by_slug(
                state.v2.store.data_dir(),
                proj_root_opt,
                &slug,
            ) else {
                return Ok(None);
            };
            run_heuristic_fast_path_for_helm(state, default_project, params, raw_prompt, None, loaded)
                .await
        }
        crate::first_mate::HelmRouteDecision::OpenMindTree {
            title,
            initial_branches,
            reason,
        } => {
            let (tree_id, snapshot) = crate::mindtree::create_mindtree_with_branches(
                state,
                &default_project.id,
                &title,
                raw_prompt,
                &initial_branches,
            )?;
            Ok(Some(json!({
                "status": "open_mindtree",
                "tree_id": tree_id,
                "mindtree": snapshot,
                "project_id": default_project.id,
                "project_name": default_project.name,
                "route": { "mode": "open_mindtree", "reason": reason },
            })))
        }
        crate::first_mate::HelmRouteDecision::DispatchWorkers { workers } => {
            if workers.is_empty() {
                return Ok(None);
            }
            let capped: Vec<_> = workers.into_iter().take(3).collect();
            let count = capped.len();
            let all_projects = state.core_db.list_projects().unwrap_or_default();
            let mut results = Vec::new();
            for plan in capped {
                let target_proj = plan
                    .project
                    .as_deref()
                    .and_then(|pn| {
                        let slug = crate::working_state::project_slug(pn);
                        all_projects.iter().find(|p| {
                            p.id.eq_ignore_ascii_case(pn)
                                || p.name.eq_ignore_ascii_case(pn)
                                || crate::working_state::project_slug(&p.name)
                                    .eq_ignore_ascii_case(&slug)
                        })
                    })
                    .cloned()
                    .unwrap_or_else(|| default_project.clone());
                let mut w_params = params.clone();
                if let Some(obj) = w_params.as_object_mut() {
                    if let Some(ref d) = plan.difficulty {
                        obj.insert("difficulty".into(), json!(d));
                    }
                    obj.insert("read_only".into(), json!(plan.read_only));
                }
                let res = dispatch_single_helm_worker(
                    state,
                    &target_proj,
                    &w_params,
                    plan.prompt,
                    plan.bot_id,
                    plan.read_only,
                    Vec::new(),
                    Vec::new(),
                    count,
                )
                .await?;
                results.push(res);
            }
            let first = results[0].clone();
            let runs: Vec<Value> = results
                .iter()
                .filter_map(|r| r.get("run").cloned())
                .collect();
            Ok(Some(json!({
                "run": first.get("run").cloned().unwrap_or(Value::Null),
                "runs": runs,
                "worker_count": results.len(),
                "session_id": first.get("session_id").cloned().unwrap_or(Value::Null),
                "project_main_session": first.get("project_main_session").cloned().unwrap_or(json!(false)),
                "worktree_id": first.get("worktree_id").cloned().unwrap_or(Value::Null),
                "worktree_path": first.get("worktree_path").cloned().unwrap_or(Value::Null),
                "isolated_worktree": first.get("isolated_worktree").cloned().unwrap_or(json!(false)),
                "task_branch": first.get("task_branch").cloned().unwrap_or(Value::Null),
                "base_branch": first.get("base_branch").cloned().unwrap_or(Value::Null),
                "project_id": default_project.id,
                "project_name": default_project.name,
                "route": { "mode": "dispatch_workers", "parallel": results.len() > 1, "count": results.len() },
                "status": if results.len() > 1 { "dispatched_parallel" } else { "running" },
            })))
        }
    }
}

pub(crate) async fn handle_v2_helm_dispatch_live(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let raw_prompt = params
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let (requested_bot_id, read_only, prompt) = parse_helm_bot_and_prompt(params, &raw_prompt);
    let mut pinned_skills: Vec<String> = Vec::new();
    if let Some(arr) = params.get("pinned_skills").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                let t = s.trim().to_ascii_lowercase();
                if !t.is_empty() && !pinned_skills.contains(&t) {
                    pinned_skills.push(t);
                    if pinned_skills.len() >= crate::project_main_loop::MAX_DYNAMIC_SKILLS_PER_TURN {
                        break;
                    }
                }
            }
        }
    }
    let images = validate_prompt_images(params)?;
    if prompt.is_empty() && images.is_empty() {
        return Err((-32602, "prompt or image attachment is required".into()));
    }
    if params.get("dispatch_mode").and_then(Value::as_str) == Some("tournament") {
        return Err((
            -32602,
            "3-Way Tournament dispatch mode has been removed; use direct or campaign_pilot".into(),
        ));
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

    let repo_root = PathBuf::from(&project.root_path);
    // 1. Phase 3 System-1 fast path (0 tokens) before router/worktree spin-up.
    let skip_heuristics = params
        .get("skip_heuristics")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !skip_heuristics && images.is_empty() {
        let matched = crate::heuristics::match_active_heuristic(
            state.v2.store.data_dir(),
            repo_root.is_dir().then_some(repo_root.as_path()),
            &prompt,
        );
        if let Some(loaded) = matched {
            if let Some(fast_res) = run_heuristic_fast_path_for_helm(
                state,
                &project,
                params,
                &prompt,
                requested_bot_id.as_deref(),
                loaded,
            )
            .await?
            {
                return Ok(fast_res);
            }
        }
    }

    // 2. Phase 4 Conversational Helm Orchestrator (bypassed with 0 latency on explicit shortcuts).
    let bypass = should_bypass_conversational_router(
        params,
        &raw_prompt,
        requested_bot_id.as_deref(),
        read_only,
        &pinned_skills,
        images.len(),
    );
    if !bypass && state.first_mate.config.enabled {
        let all_projects = state.core_db.list_projects().unwrap_or_default();
        let active_heuristics = crate::heuristics::list_heuristics(
            state.v2.store.data_dir(),
            repo_root.is_dir().then_some(repo_root.as_path()),
        );
        let state_md = crate::working_state::read_project_state_capsule(
            &state.ledger_dir,
            &project.name,
            Some(&project.id),
            &state.core_db,
        );
        let scoped_memory: Vec<String> = state
            .index_db
            .search_knowledge_fts_terms(&format!("{} {}", prompt, project.name), true, 8)
            .ok()
            .map(|hits| {
                hits.into_iter()
                    .filter(|h| {
                        knowledge_entry_matches_project(
                            &h.scope,
                            h.scope_id.as_deref(),
                            Some(&project),
                            Some(&project.name),
                            Some(&project.id),
                        )
                    })
                    .take(4)
                    .map(|h| h.title)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(decision) = state
            .first_mate
            .route_helm_intent(
                state,
                &project,
                &all_projects,
                &active_heuristics,
                state_md.as_deref(),
                &scoped_memory,
                &prompt,
            )
            .await
        {
            if let Some(routed_res) =
                execute_helm_route_decision(state, &project, params, &prompt, decision).await?
            {
                return Ok(routed_res);
            }
        }
    }

    // 3. Default single-worker dispatch fallback.
    dispatch_single_helm_worker(
        state,
        &project,
        params,
        prompt,
        requested_bot_id,
        read_only,
        pinned_skills,
        images,
        1,
    )
    .await
}

async fn dispatch_single_helm_worker(
    state: &Arc<DaemonState>,
    project: &ProjectRecord,
    params: &Value,
    prompt: String,
    requested_bot_id: Option<String>,
    read_only: bool,
    pinned_skills: Vec<String>,
    images: Vec<AcpImageAttachment>,
    parallel_worker_count: usize,
) -> Result<Value, (i32, String)> {
    let project = project.clone();
    let run_id = format!("run-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let group_id = format!("grp-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let repo_root = PathBuf::from(&project.root_path);
    let is_git = repo_root.join(".git").exists();
    let should_isolate = is_git && !read_only;

    let (worktree, isolated_worktree, task_branch, base_branch, base_sha, shared_junctions) =
        if should_isolate {
            use sha2::{Digest, Sha256};
            let base_branch = orca_workspace::git_ops::run_git(
                &repo_root,
                &["rev-parse", "--abbrev-ref", "HEAD"],
            )
            .unwrap_or_else(|_| "HEAD".into());
            let base_sha =
                orca_workspace::git_ops::run_git(&repo_root, &["rev-parse", "HEAD"])
                    .map_err(internal)?;
            let task_branch = format!("helm/{run_id}");
            let proj_hash = hex::encode(Sha256::digest(project.id.as_bytes()));
            let proj_hash8 = &proj_hash[..8];
            let proj_slug: String = project
                .name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(16)
                .collect();
            let proj_ns = if proj_slug.is_empty() {
                format!("proj-{proj_hash8}")
            } else {
                format!("{proj_slug}-{proj_hash8}")
            };
            let parent_dir = repo_root
                .parent()
                .map(|p| p.join(".orca-task-worktrees").join(&proj_ns))
                .unwrap_or_else(|| {
                    std::env::temp_dir()
                        .join("orca-task-worktrees")
                        .join(&proj_ns)
                });
            let wt_path = parent_dir.join(&run_id);
            add_worktree(&repo_root, &wt_path, &task_branch, Some(&base_sha))
                .map_err(internal)?;

            let mut shared_rels: Vec<String> = project.config.symlink_paths.clone();
            let mut mat_spec = build_materialize_spec(
                &repo_root,
                &wt_path,
                project.config.symlink_paths.clone(),
            )
            .unwrap_or_default();
            for dep_dir in ["node_modules", "desktop/node_modules", "apps/web/node_modules"] {
                let already_listed = mat_spec.symlink_paths.iter().any(|s| s == dep_dir)
                    || mat_spec.shared_directories.iter().any(|s| s == dep_dir);
                if !already_listed
                    && repo_root.join(dep_dir).is_dir()
                    && !wt_path.join(dep_dir).exists()
                {
                    mat_spec.shared_directories.push(dep_dir.to_string());
                    shared_rels.push(dep_dir.to_string());
                }
            }
            for sd in &mat_spec.shared_directories {
                if !shared_rels.iter().any(|s| s == sd) {
                    shared_rels.push(sd.clone());
                }
            }
            if let Err(err) = materialize_worktree_content(&repo_root, &wt_path, &mat_spec) {
                tracing::warn!(
                    "helm worktree materialization partial for {}: {err}",
                    wt_path.display()
                );
            }

            let wt = WorktreeRecord {
                id: format!("{}::{}", project.id, wt_path.to_string_lossy()),
                project_id: project.id.clone(),
                kind: WorktreeKind::GitWorktree,
                path: wt_path.to_string_lossy().into_owned(),
                branch: Some(task_branch.clone()),
                members: vec![],
                archived_at: None,
                created_at: Utc::now().timestamp_millis(),
            };
            if let Err(e) = state.core_db.upsert_worktree(&wt) {
                cleanup_isolated_worktree(&repo_root, &wt_path, &task_branch, &shared_rels);
                return Err(internal(e));
            }
            state
                .watchers
                .watch_worktree(wt.id.clone(), wt_path, state.event_bus.clone())
                .await;
            (
                wt,
                true,
                Some(task_branch),
                Some(base_branch),
                Some(base_sha),
                shared_rels,
            )
        } else {
            let req_wt_id = params
                .get("worktree_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let wt = match req_wt_id {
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
            (wt, false, None, None, None, Vec::new())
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

    let routing_cfg = state.v2.routing.lock().await.clone();
    let mut route = crate::run::resolve_execution_model(
        &routing_cfg,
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

    // Force isolated pooled worker sessions when running parallel workers (N > 1) or read-only
    // tasks (@ea / /ask) so they never serialize on the single FullAccess project main-session lock.
    let use_project_main_session =
        should_use_project_main_session(&dispatch_mode, read_only, parallel_worker_count);
    let (session_id, acp, actual_model, acp_native_id) = if use_project_main_session {
        let (sid, handle, model, nid, _main_wt, _created) = ensure_project_main_session(
            state,
            &project,
            Some(&route.executor_model),
            requested_effort.as_deref(),
        )
        .await?;
        let resolved_model = if model.is_empty() {
            route.executor_model.clone()
        } else {
            model
        };
        (sid, handle, resolved_model, nid)
    } else {
        let session_id = Uuid::new_v4().to_string();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let worker_permission = if read_only {
            PermissionMode::Ask
        } else {
            PermissionMode::FullAccess
        };
        let mut launch_opts = build_interactive_launch_options(
            state,
            &session_id,
            &project,
            &worktree,
            AgentKind::Copilot,
            worker_permission,
            Some(route.executor_model.clone()),
            requested_effort.clone(),
            None,
            None,
        )
        .await;
        if read_only {
            // Hard platform-level read-only tool stripping (no web_fetch, no write/shell).
            launch_opts.available_tools = orca_acp::copilot_strict_readonly_tools(false);
            launch_opts.bot_role = Some(
                requested_bot_id
                    .clone()
                    .unwrap_or_else(|| "ea".to_string()),
            );
        } else {
            // Stamp ORCA_BOT_ROLE=worker so local red-line guards remain active while skipping interactive-only hooks.
            launch_opts.bot_role = Some(
                requested_bot_id
                    .clone()
                    .unwrap_or_else(|| "worker".to_string()),
            );
        }

        let acp = AcpTransportSession::start(launch_opts, ev_tx)
            .await
            .map_err(internal)?;

        let initial_caps = acp.capabilities();
        let actual_model = initial_caps
            .current_model
            .clone()
            .unwrap_or_else(|| route.executor_model.clone());
        let rec = AgentSessionRecord {
            id: session_id.clone(),
            project_id: project.id.clone(),
            worktree_id: worktree.id.clone(),
            agent_kind: AgentKind::Copilot,
            native_session_id: Some(acp.native_session_id.clone()),
            model: Some(actual_model.clone()),
            permission_mode: worker_permission,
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
        (session_id, acp, actual_model, acp_native_id)
    };
    let actual_family = crate::run::infer_model_family(&actual_model);

    let now_rfc = Utc::now().to_rfc3339();
    let campaign_id = if dispatch_mode == "campaign_pilot" {
        Some(format!("camp-{}", &Uuid::new_v4().simple().to_string()[..6]))
    } else {
        params
            .get("campaign_id")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let mode_str = match dispatch_mode.as_str() {
        "campaign_pilot" => "review",
        _ => "linear",
    };
    let initial_handoff = json!({
        "version": 1,
        "workstream_id": format!("ws:chat:{run_id}"),
        "project_name": project.name,
        "session_id": session_id,
        "worktree_id": worktree.id,
        "worktree_path": worktree.path,
        "isolated_worktree": isolated_worktree,
        "task_branch": task_branch,
        "base_branch": base_branch,
        "bot_id": requested_bot_id,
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
        bot_id: requested_bot_id.clone().or_else(|| Some("lead".into())),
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
    let bg_isolated_worktree = isolated_worktree;
    let bg_task_branch = task_branch.clone();
    let bg_base_branch = base_branch.clone();
    let bg_base_sha = base_sha.clone();
    let bg_shared_junctions = shared_junctions.clone();
    let bg_use_project_main = use_project_main_session;
    let bg_read_only = read_only;
    let bg_pinned_skills = pinned_skills.clone();
    let bg_bot_id = requested_bot_id.clone();
    let bg_mindtree_ctx = params
        .get("mindtree_context_block")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_default();

    tokio::spawn(async move {
        let main_lock_handle = if bg_use_project_main {
            Some(crate::project_main_loop::project_main_lock(&bg_project.id))
        } else {
            None
        };
        let _main_turn_guard = match main_lock_handle.as_ref() {
            Some(m) => Some(m.lock().await),
            None => None,
        };
        let turn_since_seq = bg_state
            .core_db
            .latest_journal_seq(&bg_session_id)
            .unwrap_or(0);
        let turn_id = Uuid::new_v4().to_string();
        {
            let mut comp = bg_state.compaction.lock().await;
            comp.on_turn_start(&bg_session_id, &turn_id);
        }
        let resolved_cfg =
            resolve_project_config(None, None, None, Some(&bg_project.config));
        let orca_skills_dir = crate::work_engine::resolve_config_root().join("skills");
        let extra_skill_roots = if orca_skills_dir.is_dir() {
            vec![orca_skills_dir]
        } else {
            vec![]
        };
        let dynamic_skills = crate::project_main_loop::select_dynamic_task_skills_with_pins(
            Path::new(&bg_project.root_path),
            Path::new(&bg_worktree.path),
            &extra_skill_roots,
            &resolved_cfg.disabled_skills,
            &bg_prompt,
            &bg_pinned_skills,
            crate::project_main_loop::MAX_DYNAMIC_SKILLS_PER_TURN,
            crate::project_main_loop::MAX_DYNAMIC_SKILL_TOTAL_BYTES,
        );
        let loaded_skill_ids: Vec<String> =
            dynamic_skills.iter().map(|s| s.id.clone()).collect();
        let dynamic_skill_block =
            crate::project_main_loop::format_dynamic_skills_block(&dynamic_skills);
        let _ = bg_state.core_db.append_journal_event(
            &bg_session_id,
            1,
            Some(&turn_id),
            "user.prompt",
            &json!({
                "text": bg_prompt,
                "image_count": images.len(),
                "loaded_skills": loaded_skill_ids,
                "pinned_skills": bg_pinned_skills,
                "read_only": bg_read_only,
                "project_main_session": bg_use_project_main,
            }),
            None,
        );
        let guard = crate::native_sync::begin_acp_turn(&bg_session_id, Some(bg_native_id));
        let wire_prompt = {
            let now = Utc::now().timestamp_millis();
            let wt_directive = if bg_read_only {
                "\n\n[Read-Only Mode]\nDo NOT edit repository files or run mutating commands. Provide a clear read-only analysis in the user's language.".to_string()
            } else if bg_use_project_main && bg_isolated_worktree {
                format!(
                    "\n\n[Isolated Task Worktree]\nRun ID: {}\nWorktree path: {}\nBranch: {}\nPerform ALL edits, git commands, and verification inside this isolated worktree, NOT in {}.",
                    bg_run.id,
                    bg_worktree.path,
                    bg_task_branch.as_deref().unwrap_or("HEAD"),
                    bg_project.root_path
                )
            } else {
                String::new()
            };
            let persona_part = bg_bot_id
                .as_deref()
                .and_then(|bid| {
                    load_helm_bot_persona_block(&bg_state.v2.config_root, bid).or_else(|| {
                        let fallback = crate::work_engine::resolve_config_root();
                        load_helm_bot_persona_block(&fallback, bid)
                    })
                })
                .unwrap_or_default();
            let skill_part = dynamic_skill_block.unwrap_or_default();
            let mem_part = build_interactive_turn_memory_suffix(
                &bg_state,
                &bg_project,
                &bg_session_id,
                &bg_prompt,
                now,
            )
            .unwrap_or_default();
            format!(
                "{bg_prompt}{persona_part}{wt_directive}{skill_part}{mem_part}{bg_mindtree_ctx}{}",
                crate::card_synthesis::summary_contract_footer()
            )
        };
        let prompt_res = acp.prompt_with_images(&wire_prompt, &images).await;
        drop(guard);
        {
            let mut comp = bg_state.compaction.lock().await;
            comp.on_turn_end(&bg_session_id, &turn_id);
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = bg_state.core_db.compact_session_deltas(&bg_session_id);
        let _ = bg_state.core_db.drop_analysis_before_final(&bg_session_id);
        let turn_until_seq = bg_state
            .core_db
            .latest_journal_seq(&bg_session_id)
            .unwrap_or(0);

        let events: Vec<_> = bg_state
            .core_db
            .list_journal_events(&bg_session_id, turn_since_seq)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.seq <= turn_until_seq)
            .collect();
        drop(_main_turn_guard);
        let wt_path = Path::new(&bg_worktree.path);
        let (raw_diff, _wt_stats) = crate::card_synthesis::collect_worktree_diff_and_stats(
            wt_path,
            bg_base_sha.as_deref(),
        );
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
            bg_base_sha.as_deref(),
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
        } else if synth.archetype == "decision" {
            ("true", "yellow")
        } else {
            ("true", "green")
        };

        let sealed_at = Utc::now().to_rfc3339();
        let mut final_run = bg_run.clone();
        final_run.lifecycle = "sealed".into();
        final_run.kripke = kripke.into();
        if !loaded_skill_ids.is_empty() {
            final_run.skill = Some(loaded_skill_ids.join(","));
        }
        final_run.milestones_json =
            serde_json::to_string(&synth.milestones).unwrap_or_else(|_| "[]".into());
        final_run.sealed_at = Some(sealed_at.clone());
        final_run.handoff_json = json!({
            "version": 2,
            "workstream_id": bg_run.workstream_id,
            "project_name": bg_project.name,
            "session_id": bg_session_id,
            "worktree_id": bg_worktree.id,
            "worktree_path": bg_worktree.path,
            "isolated_worktree": bg_isolated_worktree,
            "task_branch": bg_task_branch,
            "base_branch": bg_base_branch,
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
                title: summarize_first_line(&bg_prompt, 72, "Helm task"),
                breadcrumb: format!("{} > Helm > {}", bg_project.name, bg_dispatch_mode),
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
                diff_ref: bg_task_branch
                    .as_ref()
                    .zip(bg_base_branch.as_ref())
                    .map(|(t, b)| format!("{b}...{t}")),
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

        let card_id = format!("card-{}", bg_run.id);
        let (mut flow_card, used_prose_rescue) = crate::flow_hydration::build_flow_card_from_synthesis(
            crate::flow_hydration::FlowCardBuildCtx {
                card_id: card_id.clone(),
                task_key: format!(
                    "{}-{}",
                    bg_project
                        .name
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .take(4)
                        .collect::<String>()
                        .to_ascii_uppercase(),
                    &bg_run.id[bg_run.id.len().saturating_sub(4)..].to_ascii_uppercase()
                ),
                project_id: bg_project.id.clone(),
                project_name: bg_project.name.clone(),
                branch: bg_task_branch.clone(),
                isolated_worktree: bg_isolated_worktree,
                priority: if kripke != "true" { "urgent" } else { "normal" }.into(),
                title: summary.header.title.clone(),
                subtitle: crate::flow_hydration::format_flow_subtitle(
                    &bg_executor_label,
                    &bg_reviewer_label,
                    &synth.changed_file_stats,
                    synth.time_breakdown.total_sec,
                ),
                created_at: Utc::now().timestamp_millis(),
                session_id: Some(bg_session_id.clone()),
                worktree_id: Some(bg_worktree.id.clone()),
                worktree_root: wt_path,
                data_dir: bg_state.v2.store.data_dir(),
                base_sha: bg_base_sha.as_deref(),
                cli_version: "1.0.129",
                raw_diff: &raw_diff,
                critic_badge: Some(bg_reviewer_label.clone()),
                raw_log_ref: Some(format!("session://{bg_session_id}")),
            },
            &synth,
        );
        let mut summary = summary;
        let fm_facts = crate::first_mate::FactBundle {
            user_prompt: bg_prompt.clone(),
            project_name: bg_project.name.clone(),
            isolated_worktree: bg_isolated_worktree,
            task_branch: bg_task_branch.clone(),
            base_branch: bg_base_branch.clone(),
            changed_file_stats: synth.changed_file_stats.clone(),
            diff_excerpt: truncate_utf8_bytes(&raw_diff, 4_096),
            verification_rows: synth.verification_rows.clone(),
            visual_proof: synth.visual_proof.clone(),
            danger_flags: matzinger.danger_flags.clone(),
            kripke: kripke.into(),
            worker_final_answer: synth.final_report.clone(),
            existing_capsule: flow_card.capsule.clone(),
        };
        let fm_used = bg_state
            .first_mate
            .author_flow_card(&bg_state, &fm_facts, &mut summary, &mut flow_card)
            .await;

        let card = crate::store::CardRow {
            id: card_id,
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
                "worktree_path": bg_worktree.path,
                "isolated_worktree": bg_isolated_worktree,
                "task_branch": bg_task_branch,
                "base_branch": bg_base_branch,
                "base_sha": bg_base_sha,
                "shared_junctions": bg_shared_junctions,
                "checked_obligations": [],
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
                "capsule_mode": if fm_used { "first_mate" } else if used_prose_rescue { "prose_rescue" } else { "structured" },
                "card_author": if fm_used { "first_mate" } else { "deterministic_fallback" },
                "journal_since_seq": turn_since_seq,
                "journal_until_seq": turn_until_seq,
                "journal_ranges": [[turn_since_seq, turn_until_seq]],
                "loaded_skills": loaded_skill_ids,
                "pinned_skills": bg_pinned_skills,
                "read_only": bg_read_only,
                "project_main_session": bg_use_project_main,
                "flow_card": flow_card,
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
        crate::mindtree::sync_node_on_card_ready(&bg_state, &card);
    });

    Ok(json!({
        "run": run,
        "session_id": session_id,
        "project_main_session": use_project_main_session,
        "worktree_id": worktree.id,
        "worktree_path": worktree.path,
        "isolated_worktree": isolated_worktree,
        "task_branch": task_branch,
        "base_branch": base_branch,
        "project_id": project.id,
        "project_name": project.name,
        "route": route,
        "status": "running",
    }))
}

async fn resynthesize_card_in_place(
    state: &Arc<DaemonState>,
    card_id: &str,
    mark_revised: bool,
    use_first_mate: bool,
) -> Result<Option<Value>, (i32, String)> {
    let Some(card) = state.v2.store.get_card(card_id).map_err(internal)? else {
        return Ok(None);
    };
    let mut payload: Value =
        serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    let Some(session_id) = payload
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let ranges = crate::project_main_loop::extract_journal_ranges(&payload);
    let min_since = ranges
        .as_deref()
        .and_then(|rs| rs.iter().map(|(s, _)| *s).min())
        .unwrap_or(0);
    let raw_events = state
        .core_db
        .list_journal_events(&session_id, min_since)
        .unwrap_or_default();
    let events = match ranges {
        Some(ref rs) => {
            crate::project_main_loop::filter_events_by_ranges(raw_events, rs, |e| e.seq)
        }
        None => raw_events,
    };
    if events.is_empty() {
        return Ok(None);
    }
    let worktree_path = payload
        .get("worktree_path")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| {
            payload
                .get("worktree_id")
                .and_then(Value::as_str)
                .and_then(|wid| state.core_db.get_worktree(wid).ok().flatten())
                .map(|w| PathBuf::from(w.path))
                .filter(|p| p.is_dir())
        })
        .or_else(|| {
            state
                .core_db
                .get_project(&card.project_id)
                .ok()
                .flatten()
                .map(|p| PathBuf::from(p.root_path))
        });
    let Some(wt_path) = worktree_path else {
        return Ok(None);
    };
    let mut summary: crate::store::CardSummary = match serde_json::from_str(&card.summary_json) {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    let base_sha = payload
        .get("base_sha")
        .and_then(Value::as_str)
        .map(str::to_string);
    let (raw_diff, _wt_stats) =
        crate::card_synthesis::collect_worktree_diff_and_stats(&wt_path, base_sha.as_deref());
    let diff_preview = truncate_utf8_bytes(&raw_diff, MAX_LIVE_TOOL_DIFF_BYTES);
    let matzinger = crate::gate::analyze_matzinger_diff(&raw_diff, true, false);
    let mode = summary
        .header
        .breadcrumb
        .split('>')
        .last()
        .map(str::trim)
        .unwrap_or("direct")
        .to_string();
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
        &mode,
        &exec_label,
        &rev_label,
        &matzinger,
        None,
        base_sha.as_deref(),
    );
    let changed_files: Vec<String> = synth
        .changed_file_stats
        .iter()
        .map(|s| s.path.clone())
        .collect();
    let (kripke, severity) = if !matzinger.danger_flags.is_empty() {
        ("ungrounded", "red")
    } else if mode == "campaign_pilot" {
        ("true", "blue")
    } else if synth.archetype == "decision" {
        ("true", "yellow")
    } else {
        ("true", "green")
    };
    summary.severity = severity.into();
    summary.gates.kripke = kripke.into();
    summary.gates.danger_flags = matzinger.danger_flags.clone();
    summary.gates.can_quick_approve = kripke == "true" && matzinger.danger_flags.is_empty();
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
        let proj_name = obj
            .get("project_name")
            .and_then(Value::as_str)
            .unwrap_or("project")
            .to_string();
        let branch = obj
            .get("task_branch")
            .and_then(Value::as_str)
            .map(str::to_string);
        let isolated_wt = obj
            .get("isolated_worktree")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let wt_id = obj
            .get("worktree_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        let prev_pins: Vec<orca_protocol::PinnedAnnotation> = obj
            .get("flow_card")
            .and_then(|fc| fc.get("pinnedAnnotations"))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let prev_verification_review: Option<orca_protocol::CardVerificationReview> = obj
            .get("flow_card")
            .and_then(|fc| fc.get("hydrated"))
            .and_then(|h| h.get("verificationReview"))
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let (mut flow_card, used_rescue) = crate::flow_hydration::build_flow_card_from_synthesis(
            crate::flow_hydration::FlowCardBuildCtx {
                card_id: card.id.clone(),
                task_key: format!(
                    "{}-{}",
                    proj_name
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .take(4)
                        .collect::<String>()
                        .to_ascii_uppercase(),
                    &card.id[card.id.len().saturating_sub(4)..].to_ascii_uppercase()
                ),
                project_id: card.project_id.clone(),
                project_name: proj_name,
                branch: branch.clone(),
                isolated_worktree: isolated_wt,
                priority: if kripke != "true" { "urgent" } else { "normal" }.into(),
                title: summary.header.title.clone(),
                subtitle: crate::flow_hydration::format_flow_subtitle(
                    &exec_label,
                    &rev_label,
                    &synth.changed_file_stats,
                    synth.time_breakdown.total_sec,
                ),
                created_at: Utc::now().timestamp_millis(),
                session_id: Some(session_id.clone()),
                worktree_id: wt_id,
                worktree_root: &wt_path,
                data_dir: state.v2.store.data_dir(),
                base_sha: base_sha.as_deref(),
                cli_version: "1.0.129",
                raw_diff: &raw_diff,
                critic_badge: Some(rev_label.clone()),
                raw_log_ref: Some(format!("session://{session_id}")),
            },
            &synth,
        );
        flow_card.pinned_annotations = prev_pins;
        if prev_verification_review.is_some() {
            flow_card.hydrated.verification_review = prev_verification_review;
        }
        let fm_used = if use_first_mate {
            let proj_name_for_fm = obj
                .get("project_name")
                .and_then(Value::as_str)
                .unwrap_or("project")
                .to_string();
            let fm_facts = crate::first_mate::FactBundle {
                user_prompt: card.title.clone(),
                project_name: proj_name_for_fm,
                isolated_worktree: isolated_wt,
                task_branch: branch.clone(),
                base_branch: obj.get("base_branch").and_then(Value::as_str).map(str::to_string),
                changed_file_stats: synth.changed_file_stats.clone(),
                diff_excerpt: truncate_utf8_bytes(&raw_diff, 4_096),
                verification_rows: synth.verification_rows.clone(),
                visual_proof: synth.visual_proof.clone(),
                danger_flags: matzinger.danger_flags.clone(),
                kripke: kripke.into(),
                worker_final_answer: synth.final_report.clone(),
                existing_capsule: flow_card.capsule.clone(),
            };
            state
                .first_mate
                .author_flow_card(state, &fm_facts, &mut summary, &mut flow_card)
                .await
        } else {
            false
        };
        obj.insert(
            "capsule_mode".into(),
            json!(if fm_used { "first_mate" } else if used_rescue { "prose_rescue" } else { "structured" }),
        );
        obj.insert(
            "card_author".into(),
            json!(if fm_used { "first_mate" } else { "deterministic_fallback" }),
        );
        obj.insert("flow_card".into(), serde_json::to_value(&flow_card).unwrap_or(Value::Null));
        if mark_revised {
            let task_branch = obj.get("task_branch").cloned().unwrap_or(Value::Null);
            let target_branch = obj.get("base_branch").cloned().unwrap_or(Value::Null);
            obj.insert(
                "resolution".into(),
                json!({
                    "status": "revised",
                    "action": "revised",
                    "at": Utc::now().to_rfc3339(),
                    "summary": "Card updated in place by Helm — ready for review.",
                    "task_branch": task_branch,
                    "target_branch": target_branch,
                }),
            );
        }
    }

    let mut next_card = card.clone();
    next_card.severity = severity.into();
    next_card.kripke = kripke.into();
    next_card.danger_flags_json =
        serde_json::to_string(&matzinger.danger_flags).unwrap_or_else(|_| "[]".into());
    next_card.summary_json = serde_json::to_string(&summary).map_err(internal)?;
    next_card.payload_json = serde_json::to_string(&payload).map_err(internal)?;
    next_card.updated_at = Utc::now().to_rfc3339();
    state.v2.store.upsert_card(&next_card).map_err(internal)?;
    crate::mindtree::sync_node_on_card_ready(state, &next_card);

    Ok(Some(json!({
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
    })))
}

async fn record_followup_error(state: &Arc<DaemonState>, card_id: &str, err_msg: &str) {
    if let Ok(Some(card)) = state.v2.store.get_card(card_id) {
        let mut payload: Value =
            serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
        let task_branch = payload.get("task_branch").cloned().unwrap_or(Value::Null);
        let target_branch = payload.get("base_branch").cloned().unwrap_or(Value::Null);
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "resolution".into(),
                json!({
                    "status": "error",
                    "action": "followup_failed",
                    "at": Utc::now().to_rfc3339(),
                    "error": err_msg,
                    "task_branch": task_branch,
                    "target_branch": target_branch,
                    "summary": "Helm follow-up failed — inspect error or open Live Chat.",
                }),
            );
        }
        let _ = state.v2.store.update_card(
            &card.project_id,
            card_id,
            None,
            None,
            Some(1),
            None,
            None,
            None,
            Some(payload.to_string()),
        );
    }
}

async fn start_recovery_session_for_card(
    state: &Arc<DaemonState>,
    card_id: &str,
) -> Result<(String, Arc<AcpTransportSession>, String, String), String> {
    let card = state
        .v2
        .store
        .get_card(card_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("card '{card_id}' not found"))?;
    let mut payload: Value =
        serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    let project = state
        .core_db
        .get_project(&card.project_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("project '{}' not found", card.project_id))?;

    let wt_from_path = payload
        .get("worktree_path")
        .and_then(Value::as_str)
        .filter(|p| Path::new(p).is_dir())
        .and_then(|p| {
            state
                .core_db
                .list_worktrees(Some(&project.id))
                .ok()
                .and_then(|wts| wts.into_iter().find(|w| w.path == p))
        });
    let worktree = wt_from_path
        .or_else(|| {
            payload
                .get("worktree_id")
                .and_then(Value::as_str)
                .and_then(|wid| state.core_db.get_worktree(wid).ok().flatten())
                .filter(|w| Path::new(&w.path).is_dir())
        })
        .or_else(|| {
            state
                .core_db
                .list_worktrees(Some(&project.id))
                .ok()
                .and_then(|wts| wts.into_iter().find(|w| w.archived_at.is_none() && Path::new(&w.path).is_dir()))
        })
        .ok_or_else(|| format!("no accessible worktree found for project '{}'", project.name))?;

    let summary_opt: Option<crate::store::CardSummary> =
        serde_json::from_str(&card.summary_json).ok();
    let preferred_model = summary_opt
        .as_ref()
        .map(|s| s.header.executor_model.clone())
        .filter(|m| !m.trim().is_empty() && !m.starts_with("auto"));
    let done_ctx = summary_opt
        .as_ref()
        .map(|s| s.ten_second_box.done.clone())
        .unwrap_or_default();

    let new_session_id = Uuid::new_v4().to_string();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let mut launch_opts = build_interactive_launch_options(
        state,
        &new_session_id,
        &project,
        &worktree,
        AgentKind::Copilot,
        PermissionMode::FullAccess,
        preferred_model.clone(),
        Some("medium".to_string()),
        None,
        None,
    )
    .await;
    launch_opts.bot_role = Some("worker".to_string());

    let acp = AcpTransportSession::start(launch_opts, ev_tx)
        .await
        .map_err(|e| format!("failed to start recovery Copilot session: {e}"))?;
    let caps = acp.capabilities();
    let actual_model = caps.current_model.clone().or(preferred_model);
    let now_ms = Utc::now().timestamp_millis();
    let rec = AgentSessionRecord {
        id: new_session_id.clone(),
        project_id: project.id.clone(),
        worktree_id: worktree.id.clone(),
        agent_kind: AgentKind::Copilot,
        native_session_id: Some(acp.native_session_id.clone()),
        model: actual_model,
        permission_mode: PermissionMode::FullAccess,
        context_epoch: 1,
        compaction_deadline_at: None,
        last_usage: caps.current_context_window.map(|cw| orca_protocol::ContextUsage {
            context_window: Some(cw),
            ..Default::default()
        }),
        status: "live".into(),
        created_at: now_ms,
        updated_at: now_ms,
    };
    state.core_db.upsert_agent_session(&rec).map_err(|e| e.to_string())?;
    let nid = acp.native_session_id.clone();
    state
        .active_sessions
        .lock()
        .await
        .insert(new_session_id.clone(), Arc::clone(&acp));
    crate::native_sync::record_acp_watermark(&new_session_id, &nid);
    crate::native_sync::start_watching_native_session(
        Arc::clone(state),
        new_session_id.clone(),
        nid.clone(),
    );
    spawn_acp_event_pump(Arc::clone(state), new_session_id.clone(), ev_rx);

    if let Some(obj) = payload.as_object_mut() {
        obj.insert("session_id".into(), json!(new_session_id));
    }
    let _ = state.v2.store.update_card(
        &card.project_id,
        card_id,
        None,
        None,
        Some(1),
        None,
        None,
        None,
        Some(payload.to_string()),
    );

    let ctx_prefix = format!(
        "Context from card '{}': {}\n\nUser follow-up instruction:\n",
        card.title, done_ctx
    );
    Ok((new_session_id, acp, nid, ctx_prefix))
}

pub(crate) fn spawn_card_followup_turn(
    state: Arc<DaemonState>,
    card_id: String,
    session_id_opt: Option<String>,
    message: String,
    mark_obligations_done: Vec<usize>,
) {
    tokio::spawn(async move {
        let card_snapshot = state.v2.store.get_card(&card_id).ok().flatten();
        let card_payload: Value = card_snapshot
            .as_ref()
            .and_then(|c| serde_json::from_str(&c.payload_json).ok())
            .unwrap_or_else(|| json!({}));
        let is_project_main = card_payload
            .get("project_main_session")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let main_lock_handle = if is_project_main {
            card_snapshot
                .as_ref()
                .map(|c| crate::project_main_loop::project_main_lock(&c.project_id))
        } else {
            None
        };
        let _main_turn_guard = match main_lock_handle {
            Some(m) => Some(m.lock_owned().await),
            None => None,
        };

        let mut recovered_prefix = String::new();
        // Fast path: reuse warm suspended session parked by `decision_fork` / `[ORCA_SUSPEND_FOR_CARD]`.
        let suspended_hit = match state.suspended_sessions.take(&card_id).await {
            Some(entry) => Some(entry),
            None => match session_id_opt.as_deref() {
                Some(sid) => state.suspended_sessions.take(sid).await,
                None => None,
            },
        };
        let (session_id, acp, native_id_opt) = if let Some(entry) = suspended_hit {
            let sid = session_id_opt.clone().unwrap_or_else(|| entry.run_id.clone());
            state
                .active_sessions
                .lock()
                .await
                .insert(sid.clone(), Arc::clone(&entry.session));
            (sid, entry.session, Some(entry.native_session_id))
        } else {
            match session_id_opt {
                Some(ref sid) => match ensure_live_session(&state, sid).await {
                    Ok(acp) => {
                        let nid = state
                            .core_db
                            .get_agent_session(sid)
                            .ok()
                            .flatten()
                            .and_then(|r| r.native_session_id);
                        (sid.clone(), acp, nid)
                    }
                    Err(resume_err) => {
                        tracing::warn!(
                            "followup session resume failed for card {card_id} ({}); spawning fresh session",
                            resume_err.1
                        );
                        match start_recovery_session_for_card(&state, &card_id).await {
                            Ok((new_sid, new_acp, new_nid, prefix)) => {
                                recovered_prefix = prefix;
                                (new_sid, new_acp, Some(new_nid))
                            }
                            Err(rec_err) => {
                                let msg = format!(
                                    "Resume failed: {} | Recovery failed: {rec_err}",
                                    resume_err.1
                                );
                                record_followup_error(&state, &card_id, &msg).await;
                                return;
                            }
                        }
                    }
                },
                None => match start_recovery_session_for_card(&state, &card_id).await {
                    Ok((new_sid, new_acp, new_nid, prefix)) => {
                        recovered_prefix = prefix;
                        (new_sid, new_acp, Some(new_nid))
                    }
                    Err(rec_err) => {
                        record_followup_error(&state, &card_id, &rec_err).await;
                        return;
                    }
                },
            }
        };

        let followup_since_seq = state.core_db.latest_journal_seq(&session_id).unwrap_or(0);
        let turn_id = Uuid::new_v4().to_string();
        let wt_reminder = if is_project_main
            && card_payload
                .get("isolated_worktree")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            card_payload
                .get("worktree_path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|wt| {
                    let branch = card_payload
                        .get("task_branch")
                        .and_then(Value::as_str)
                        .unwrap_or("HEAD");
                    format!(
                        "[Isolated Task Worktree]\nWorktree path: {wt}\nBranch: {branch}\nPerform ALL edits, git commands, and verification inside this isolated worktree.\n\n"
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let prompt_body = format!("{recovered_prefix}{wt_reminder}{message}");
        let _ = state.core_db.append_journal_event(
            &session_id,
            1,
            Some(&turn_id),
            "user.prompt",
            &json!({ "text": prompt_body }),
            None,
        );
        let guard = crate::native_sync::begin_acp_turn(&session_id, native_id_opt);
        let wire = format!("{prompt_body}{}", crate::card_synthesis::summary_contract_footer());
        let prompt_res = acp.prompt_with_images(&wire, &[]).await;
        drop(guard);

        if let Err(err) = prompt_res {
            record_followup_error(&state, &card_id, &err.to_string()).await;
            return;
        }

        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = state.core_db.compact_session_deltas(&session_id);
        let _ = state.core_db.drop_analysis_before_final(&session_id);
        let followup_until_seq = state.core_db.latest_journal_seq(&session_id).unwrap_or(0);

        if let Ok(Some(card)) = state.v2.store.get_card(&card_id) {
            let mut payload: Value =
                serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
            if let Some(obj) = payload.as_object_mut() {
                if !mark_obligations_done.is_empty() {
                    let arr = obj
                        .entry("checked_obligations")
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .unwrap();
                    for idx in mark_obligations_done {
                        if !arr.iter().any(|v| v.as_u64() == Some(idx as u64)) {
                            arr.push(json!(idx));
                        }
                    }
                }
                if is_project_main || obj.contains_key("journal_ranges") || obj.contains_key("journal_until_seq") {
                    let mut ranges: Vec<(i64, i64)> = obj
                        .get("journal_ranges")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| {
                                    let pair = item.as_array()?;
                                    if pair.len() == 2 {
                                        Some((pair[0].as_i64()?, pair[1].as_i64()?))
                                    } else {
                                        None
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if ranges.is_empty() {
                        if let (Some(s), Some(u)) = (
                            obj.get("journal_since_seq").and_then(Value::as_i64),
                            obj.get("journal_until_seq").and_then(Value::as_i64),
                        ) {
                            ranges.push((s, u));
                        }
                    }
                    ranges.push((followup_since_seq, followup_until_seq));
                    obj.insert(
                        "journal_ranges".into(),
                        Value::Array(
                            ranges
                                .into_iter()
                                .map(|(s, u)| json!([s, u]))
                                .collect(),
                        ),
                    );
                    obj.insert("journal_until_seq".into(), json!(followup_until_seq));
                }
            }
            let _ = state.v2.store.update_card(
                &card.project_id,
                &card_id,
                None,
                None,
                Some(1),
                None,
                None,
                None,
                Some(payload.to_string()),
            );
        }
        drop(_main_turn_guard);

        if let Err(err) = resynthesize_card_in_place(&state, &card_id, true, true).await {
            record_followup_error(&state, &card_id, &err.1).await;
        }
    });
}

fn execute_isolated_merge_or_conflict(
    repo_root: &Path,
    wt_path: &Path,
    task_branch: &str,
    base_sha: &str,
    run_id: &str,
    title: &str,
    shared_rels: &[String],
) -> Result<(String, String, Vec<String>), String> {
    let wt_status = orca_workspace::git_ops::run_git(wt_path, &["status", "--porcelain"])
        .map_err(|e| e.to_string())?;
    let has_uncommitted = !wt_status.trim().is_empty();
    let ahead_count = orca_workspace::git_ops::run_git(
        wt_path,
        &["rev-list", "--count", &format!("{base_sha}..HEAD")],
    )
    .ok()
    .and_then(|s| s.trim().parse::<usize>().ok())
    .unwrap_or(0);

    if !has_uncommitted && ahead_count == 0 {
        cleanup_isolated_worktree(repo_root, wt_path, task_branch, shared_rels);
        return Ok((String::new(), String::new(), Vec::new()));
    }

    if has_uncommitted {
        orca_workspace::git_ops::run_git(wt_path, &["add", "-A"]).map_err(|e| e.to_string())?;
        let msg = single_line_commit_msg(&format!("helm({run_id})"), title);
        if git_has_user_identity(wt_path) {
            orca_workspace::git_ops::run_git(wt_path, &["commit", "-m", &msg])
                .map_err(|e| e.to_string())?;
        } else {
            orca_workspace::git_ops::run_git(
                wt_path,
                &[
                    "-c",
                    "user.name=Helm",
                    "-c",
                    "user.email=helm@orca-slim.local",
                    "commit",
                    "-m",
                    &msg,
                ],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    let target_branch =
        orca_workspace::git_ops::run_git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"])
            .unwrap_or_else(|_| "HEAD".into());
    let files_out = orca_workspace::git_ops::run_git(
        repo_root,
        &["diff", "--name-only", &format!("{base_sha}..{task_branch}")],
    )
    .map_err(|e| e.to_string())?;
    let files_merged: Vec<String> = files_out
        .lines()
        .map(|l| l.trim().replace('\\', "/"))
        .filter(|l| !l.is_empty())
        .collect();

    // Fail-closed pre-merge safety checks on repo_root (never mutates main checkout on error).
    let staged = orca_workspace::git_ops::run_git(repo_root, &["diff", "--cached", "--name-only"])
        .unwrap_or_default();
    if !staged.trim().is_empty() {
        return Err(
            "Main checkout has staged changes; commit or unstage them before merging.".into(),
        );
    }

    let main_status =
        orca_workspace::git_ops::run_git(repo_root, &["status", "--porcelain"]).unwrap_or_default();
    let dirty_paths = parse_porcelain_paths(&main_status);
    let overlapping: Vec<String> = files_merged
        .iter()
        .filter(|f| {
            let fl = f.to_ascii_lowercase();
            dirty_paths.iter().any(|d| d.to_ascii_lowercase() == fl)
        })
        .cloned()
        .collect();
    if !overlapping.is_empty() {
        return Err(format!(
            "Uncommitted edits in main checkout overlap with this task: {}",
            overlapping.join(", ")
        ));
    }

    // Dry-run conflict check via git merge-tree (Git 2.38+).
    if let Err(err) =
        orca_workspace::git_ops::run_git(repo_root, &["merge-tree", "--write-tree", "HEAD", task_branch])
    {
        return Err(format!("Merge conflict detected against {target_branch}: {err}"));
    }

    let merge_msg = single_line_commit_msg(&format!("Merge {task_branch}"), title);
    let merge_res = if git_has_user_identity(repo_root) {
        orca_workspace::git_ops::run_git(
            repo_root,
            &["merge", "--no-ff", task_branch, "-m", &merge_msg],
        )
    } else {
        orca_workspace::git_ops::run_git(
            repo_root,
            &[
                "-c",
                "user.name=Helm",
                "-c",
                "user.email=helm@orca-slim.local",
                "merge",
                "--no-ff",
                task_branch,
                "-m",
                &merge_msg,
            ],
        )
    };
    if let Err(err) = merge_res {
        if repo_root.join(".git").join("MERGE_HEAD").exists() {
            let _ = orca_workspace::git_ops::run_git(repo_root, &["merge", "--abort"]);
        }
        return Err(format!("Merge into {target_branch} failed: {err}"));
    }

    let commit_sha =
        orca_workspace::git_ops::run_git(repo_root, &["rev-parse", "--short", "HEAD"])
            .map_err(|e| e.to_string())?;
    cleanup_isolated_worktree(repo_root, wt_path, task_branch, shared_rels);
    Ok((target_branch, commit_sha, files_merged))
}

fn sync_flow_card_status(payload: &mut Value, status: &str) {
    if let Some(fc) = payload.get_mut("flow_card").and_then(Value::as_object_mut) {
        fc.insert("status".into(), json!(status));
    }
}

async fn handle_v2_cards_action_live(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let action = req_str(params, "action")?;
    let card = state
        .v2
        .store
        .get_card(&id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("card '{id}' not found")))?;
    let danger_flags: Vec<String> =
        serde_json::from_str(&card.danger_flags_json).unwrap_or_default();

    if matches!(action.as_str(), "approve" | "approve_as_precedent")
        && (card.kripke == "ungrounded" || !danger_flags.is_empty())
    {
        return Err((
            -32003,
            "Anti-rubber-stamp lock: cannot approve ungrounded card or card with danger_flags"
                .into(),
        ));
    }

    let mut payload: Value =
        serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    let now_rfc = Utc::now().to_rfc3339();
    let now_ms = Utc::now().timestamp_millis();
    let isolated = payload
        .get("isolated_worktree")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let wt_id = payload
        .get("worktree_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let wt_path_opt = payload
        .get("worktree_path")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| {
            wt_id
                .as_deref()
                .and_then(|wid| state.core_db.get_worktree(wid).ok().flatten())
                .map(|w| PathBuf::from(w.path))
        });
    let task_branch = payload
        .get("task_branch")
        .and_then(Value::as_str)
        .map(str::to_string);
    let base_branch = payload
        .get("base_branch")
        .and_then(Value::as_str)
        .map(str::to_string);
    let base_sha = payload
        .get("base_sha")
        .and_then(Value::as_str)
        .map(str::to_string);
    let shared_rels = extract_shared_junctions(&payload);
    let repo_root_opt = state
        .core_db
        .get_project(&card.project_id)
        .ok()
        .flatten()
        .map(|p| PathBuf::from(p.root_path));

    match action.as_str() {
        "approve" | "approve_as_precedent" => {
            if card.card_type == "sleep_proposal" {
                let written = crate::clerk::approve_sleep_proposal(
                    &state.v2.store,
                    &id,
                    &state.v2.ledger_lessons_path,
                )
                .map_err(internal)?;
                let resolution = json!({
                    "status": "approved",
                    "action": action,
                    "at": now_rfc,
                    "summary": "Appended rule to lessons.md.",
                });
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("resolution".into(), resolution.clone());
                }
                let _ = state.v2.store.update_card(
                    &card.project_id,
                    &id,
                    None,
                    None,
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                );
                let updated = state.v2.store.get_card(&id).map_err(internal)?;
                return Ok(json!({ "ok": true, "written_lesson": written, "card": updated, "resolution": resolution }));
            }

            // Decision cards with an explicit choice send a live follow-up build turn instead of archiving.
            let archetype = payload
                .get("archetype")
                .and_then(Value::as_str)
                .unwrap_or("");
            let choice_id = params
                .get("choice_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let choice_text = params
                .get("choice_text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if archetype == "decision" && (choice_id.is_some() || choice_text.is_some()) {
                let choice_label = choice_id
                    .and_then(|cid| {
                        payload
                            .get("choices")
                            .and_then(Value::as_array)
                            .and_then(|arr| {
                                arr.iter()
                                    .find(|c| c.get("id").and_then(Value::as_str) == Some(cid))
                            })
                            .and_then(|c| c.get("label").and_then(Value::as_str))
                    })
                    .unwrap_or("Selected option")
                    .to_string();
                let reply_msg = match choice_text {
                    Some(txt) => format!("Decision: {choice_label} — {txt}"),
                    None => format!("Decision: {choice_label}"),
                };
                if let Some(arr) = payload
                    .as_object_mut()
                    .and_then(|o| o.entry("replies").or_insert_with(|| json!([])).as_array_mut())
                {
                    arr.push(json!({ "text": reply_msg, "at": now_rfc, "from": "human" }));
                }
                let resolution = json!({
                    "status": "revising",
                    "action": "approve_decision",
                    "at": now_rfc,
                    "choice_label": choice_label,
                    "task_branch": task_branch,
                    "target_branch": base_branch,
                    "summary": "Decision sent to Helm — building in isolated worktree…",
                });
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("resolution".into(), resolution.clone());
                }
                state
                    .v2
                    .store
                    .update_card(
                        &card.project_id,
                        &id,
                        Some("inbox".into()),
                        Some("inbox".into()),
                        Some(1),
                        None,
                        None,
                        None,
                        Some(payload.to_string()),
                    )
                    .map_err(internal)?;
                let session_id_opt = payload
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                spawn_card_followup_turn(
                    Arc::clone(state),
                    id.clone(),
                    session_id_opt,
                    reply_msg,
                    Vec::new(),
                );
                let updated = state.v2.store.get_card(&id).map_err(internal)?;
                return Ok(json!({ "ok": true, "revising": true, "card": updated, "resolution": resolution }));
            }

            let mut precedent_id: Option<String> = None;
            let resolution = if isolated
                && wt_path_opt.as_ref().is_some_and(|p| p.exists())
                && task_branch.is_some()
                && base_sha.is_some()
                && repo_root_opt.is_some()
            {
                let repo_root = repo_root_opt.unwrap();
                let wt_path = wt_path_opt.unwrap();
                let t_branch = task_branch.unwrap();
                let b_sha = base_sha.unwrap();
                let run_id = card.run_id.as_deref().unwrap_or("task");
                match execute_isolated_merge_or_conflict(
                    &repo_root,
                    &wt_path,
                    &t_branch,
                    &b_sha,
                    run_id,
                    &card.title,
                    &shared_rels,
                ) {
                    Ok((target_branch, commit_sha, files_merged)) => {
                        if let Some(wid) = wt_id.as_deref() {
                            state.watchers.unwatch_worktree(wid).await;
                            let _ = state.core_db.mark_worktree_archived(wid, Some(now_ms));
                        }
                        if action == "approve_as_precedent" {
                            precedent_id = create_precedent_from_card(&state.v2.store, &card, params).ok();
                        }
                        if commit_sha.is_empty() {
                            json!({
                                "status": "approved",
                                "action": action,
                                "at": now_rfc,
                                "task_branch": t_branch,
                                "target_branch": base_branch,
                                "worktree_cleaned": true,
                                "precedent_id": precedent_id,
                                "summary": "Approved (no code changes; isolated worktree removed).",
                            })
                        } else {
                            json!({
                                "status": "merged",
                                "action": action,
                                "at": now_rfc,
                                "task_branch": t_branch,
                                "target_branch": target_branch,
                                "commit_sha": commit_sha,
                                "files_merged": files_merged,
                                "worktree_cleaned": true,
                                "precedent_id": precedent_id,
                                "summary": format!("Merged {t_branch} into {target_branch} @ {commit_sha} ({} file(s)); worktree cleaned.", files_merged.len()),
                            })
                        }
                    }
                    Err(err) => {
                        let conflict_res = json!({
                            "status": "conflict",
                            "action": "merge_failed",
                            "at": now_rfc,
                            "task_branch": t_branch,
                            "target_branch": base_branch,
                            "worktree_path": wt_path.to_string_lossy(),
                            "worktree_cleaned": false,
                            "error": err,
                            "summary": format!("Merge into {} blocked — isolated worktree preserved.", base_branch.as_deref().unwrap_or("main branch")),
                        });
                        if let Some(obj) = payload.as_object_mut() {
                            obj.insert("resolution".into(), conflict_res.clone());
                        }
                        state
                            .v2
                            .store
                            .update_card(
                                &card.project_id,
                                &id,
                                Some("inbox".into()),
                                Some("inbox".into()),
                                Some(1),
                                None,
                                None,
                                None,
                                Some(payload.to_string()),
                            )
                            .map_err(internal)?;
                        let updated = state.v2.store.get_card(&id).map_err(internal)?;
                        return Ok(json!({
                            "ok": false,
                            "conflict": true,
                            "error": err,
                            "card": updated,
                            "resolution": conflict_res,
                        }));
                    }
                }
            } else {
                if action == "approve_as_precedent" {
                    precedent_id = create_precedent_from_card(&state.v2.store, &card, params).ok();
                }
                let summary_text = if let Some(ref root) = repo_root_opt {
                    if !root.join(".git").exists() {
                        "Approved (folder workspace — edits already in place)."
                    } else {
                        let changed = payload
                            .get("changed_files")
                            .and_then(Value::as_array)
                            .map(|a| !a.is_empty())
                            .unwrap_or(false);
                        let dirty = !orca_workspace::git_ops::run_git(root, &["status", "--porcelain"])
                            .unwrap_or_default()
                            .trim()
                            .is_empty();
                        if changed && dirty {
                            "Approved (legacy in-place run — changes remain uncommitted in your working tree)."
                        } else {
                            "Approved."
                        }
                    }
                } else {
                    "Approved."
                };
                json!({
                    "status": "approved",
                    "action": action,
                    "at": now_rfc,
                    "worktree_cleaned": false,
                    "precedent_id": precedent_id,
                    "summary": summary_text,
                })
            };

            if let Some(obj) = payload.as_object_mut() {
                obj.insert("resolution".into(), resolution.clone());
            }
            sync_flow_card_status(&mut payload, "merged");
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    Some("archive".into()),
                    Some("approved".into()),
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            if let Some(ref uc) = updated {
                crate::mindtree::sync_node_on_card_ready(state, uc);
            }
            Ok(json!({
                "ok": true,
                "precedent_id": precedent_id,
                "card": updated,
                "resolution": resolution,
            }))
        }
        "reject" => {
            let mut cleaned = false;
            let summary_text = if isolated
                && wt_path_opt.as_ref().is_some_and(|p| p.exists())
                && task_branch.is_some()
                && repo_root_opt.is_some()
            {
                let repo_root = repo_root_opt.unwrap();
                let wt_path = wt_path_opt.unwrap();
                let t_branch = task_branch.clone().unwrap();
                if let Some(wid) = wt_id.as_deref() {
                    state.watchers.unwatch_worktree(wid).await;
                    let _ = state.core_db.mark_worktree_archived(wid, Some(now_ms));
                }
                cleanup_isolated_worktree(&repo_root, &wt_path, &t_branch, &shared_rels);
                cleaned = true;
                if let Some(rid) = card.run_id.as_deref() {
                    let _ = state
                        .v2
                        .store
                        .seal_run(&card.project_id, rid, "discarded", &card.kripke);
                }
                format!("Discarded {t_branch} and removed isolated worktree.")
            } else {
                "Declined / discarded.".to_string()
            };
            let resolution = json!({
                "status": "discarded",
                "action": "reject",
                "at": now_rfc,
                "task_branch": task_branch,
                "worktree_cleaned": cleaned,
                "summary": summary_text,
            });
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("resolution".into(), resolution.clone());
            }
            sync_flow_card_status(&mut payload, "discarded");
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    Some("archive".into()),
                    Some("rejected".into()),
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            if let Some(ref uc) = updated {
                crate::mindtree::sync_node_on_card_ready(state, uc);
            }
            let reject_reason_opt = params
                .get("reason")
                .or_else(|| params.get("custom_text"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(h_meta) = payload.get("heuristic") {
                if let Some(dir_str) = h_meta.get("dir_path").and_then(Value::as_str) {
                    let h_input = h_meta.get("input").cloned().unwrap_or_else(|| json!({}));
                    let _ = crate::heuristics::append_regression_fixture(
                        Path::new(dir_str),
                        &h_input,
                        card.run_id.as_deref(),
                        reject_reason_opt.unwrap_or("Rejected by human in Flow Deck"),
                    );
                }
            }
            if let Some(reason) = reject_reason_opt {
                let fm_state = Arc::clone(state);
                let fm_pid = card.project_id.clone();
                let fm_title = card.title.clone();
                let fm_reason = reason.to_string();
                let fm_ref = format!("card://{id}/reject");
                tokio::spawn(async move {
                    let _ = fm_state
                        .first_mate
                        .extract_memories_from_human_signal(
                            &fm_state,
                            &fm_pid,
                            &fm_reason,
                            &fm_title,
                            &fm_ref,
                        )
                        .await;
                });
            }
            Ok(json!({ "ok": true, "card": updated, "resolution": resolution }))
        }
        "revert" => {
            let Some(repo_root) = repo_root_opt else {
                return Err((-32004, "project root not found".into()));
            };
            let Some(commit_sha) = payload
                .get("resolution")
                .and_then(|r| r.get("commit_sha"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
            else {
                return Err((-32602, "card has no recorded merge commit_sha to revert".into()));
            };
            let staged =
                orca_workspace::git_ops::run_git(&repo_root, &["diff", "--cached", "--name-only"])
                    .unwrap_or_default();
            if !staged.trim().is_empty() {
                return Ok(json!({
                    "ok": false,
                    "error": "Main checkout has staged changes; commit or unstage them before reverting.",
                    "card": card,
                }));
            }
            let revert_res = if git_has_user_identity(&repo_root) {
                orca_workspace::git_ops::run_git(
                    &repo_root,
                    &["revert", "-m", "1", "--no-edit", &commit_sha],
                )
                .or_else(|_| {
                    orca_workspace::git_ops::run_git(
                        &repo_root,
                        &["revert", "--no-edit", &commit_sha],
                    )
                })
            } else {
                orca_workspace::git_ops::run_git(
                    &repo_root,
                    &[
                        "-c",
                        "user.name=Helm",
                        "-c",
                        "user.email=helm@orca-slim.local",
                        "revert",
                        "-m",
                        "1",
                        "--no-edit",
                        &commit_sha,
                    ],
                )
                .or_else(|_| {
                    orca_workspace::git_ops::run_git(
                        &repo_root,
                        &[
                            "-c",
                            "user.name=Helm",
                            "-c",
                            "user.email=helm@orca-slim.local",
                            "revert",
                            "--no-edit",
                            &commit_sha,
                        ],
                    )
                })
            };
            if let Err(err) = revert_res {
                if repo_root.join(".git").join("REVERT_HEAD").exists() {
                    let _ = orca_workspace::git_ops::run_git(&repo_root, &["revert", "--abort"]);
                }
                return Ok(json!({
                    "ok": false,
                    "error": err.to_string(),
                    "card": card,
                }));
            }
            let revert_sha =
                orca_workspace::git_ops::run_git(&repo_root, &["rev-parse", "--short", "HEAD"])
                    .unwrap_or_default();
            let mut res_obj = payload
                .get("resolution")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if let Some(ro) = res_obj.as_object_mut() {
                ro.insert("status".into(), json!("reverted"));
                ro.insert("action".into(), json!("revert"));
                ro.insert("revert_sha".into(), json!(revert_sha));
                ro.insert("at".into(), json!(now_rfc));
                ro.insert(
                    "summary".into(),
                    json!(format!("Reverted merge {commit_sha} via {revert_sha}.")),
                );
            }
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("resolution".into(), res_obj.clone());
            }
            sync_flow_card_status(&mut payload, "reverted");
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    None,
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "card": updated, "resolution": res_obj }))
        }
        "reopen" => {
            if let Some(obj) = payload.as_object_mut() {
                if let Some(res_obj) = obj.get_mut("resolution").and_then(Value::as_object_mut) {
                    res_obj.insert("reopened_at".into(), json!(now_rfc));
                }
            }
            sync_flow_card_status(&mut payload, "needs_you");
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    Some("inbox".into()),
                    Some("inbox".into()),
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "card": updated }))
        }
        "run_obligation" => {
            let mut indices: Vec<usize> = params
                .get("indices")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_u64)
                        .map(|n| n as usize)
                        .collect()
                })
                .unwrap_or_default();
            if indices.is_empty() {
                if let Some(i) = params.get("index").and_then(Value::as_u64) {
                    indices.push(i as usize);
                }
            }
            if indices.is_empty() {
                return Err((-32602, "obligation index or indices required".into()));
            }
            let obligations: Vec<String> = payload
                .get("obligations")
                .and_then(Value::as_array)
                .or_else(|| {
                    payload
                        .get("story")
                        .and_then(|s| s.get("obligations"))
                        .and_then(Value::as_array)
                })
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let chosen: Vec<String> = indices
                .iter()
                .filter_map(|&idx| obligations.get(idx).cloned())
                .collect();
            if chosen.is_empty() {
                return Err((-32004, "requested obligation(s) not found on card".into()));
            }
            let prompt_msg = format!(
                "Approved — please execute the following follow-up action(s) now and verify completion:\n{}",
                chosen
                    .iter()
                    .map(|item| format!("- {item}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            if let Some(arr) = payload
                .as_object_mut()
                .and_then(|o| o.entry("replies").or_insert_with(|| json!([])).as_array_mut())
            {
                arr.push(json!({ "text": prompt_msg, "at": now_rfc, "from": "human" }));
            }
            let resolution = json!({
                "status": "revising",
                "action": "run_obligation",
                "at": now_rfc,
                "task_branch": task_branch,
                "target_branch": base_branch,
                "summary": "Helm is executing the selected follow-up action(s)…",
            });
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("resolution".into(), resolution.clone());
            }
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    None,
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let session_id_opt = payload
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            spawn_card_followup_turn(
                Arc::clone(state),
                id.clone(),
                session_id_opt,
                prompt_msg,
                indices,
            );
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "revising": true, "card": updated, "resolution": resolution }))
        }
        "toggle_obligation" => {
            let idx = params
                .get("index")
                .and_then(Value::as_u64)
                .ok_or_else(|| (-32602, "obligation index required".into()))?
                as usize;
            if let Some(obj) = payload.as_object_mut() {
                let arr = obj
                    .entry("checked_obligations")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .unwrap();
                let pos = arr.iter().position(|v| v.as_u64() == Some(idx as u64));
                if let Some(p) = pos {
                    arr.remove(p);
                } else {
                    arr.push(json!(idx));
                }
            }
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "card": updated }))
        }
        "answer_fork" => {
            if payload.pointer("/resolution/status").and_then(Value::as_str) == Some("revising")
                && payload.pointer("/resolution/action").and_then(Value::as_str)
                    == Some("answer_fork")
            {
                return Ok(json!({
                    "ok": true,
                    "resuming": true,
                    "already_resuming": true,
                    "card": card,
                }));
            }
            let option_index = params
                .get("option_index")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let custom_text = params
                .get("custom_text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let answer_msg = if let Some(custom) = custom_text {
                custom.to_string()
            } else if let Some(idx) = option_index {
                let opt_title = payload
                    .pointer(&format!("/flow_card/capsule/options/{}/title", idx.saturating_sub(1)))
                    .and_then(Value::as_str)
                    .unwrap_or("selected option");
                format!("Decision fork answer: selected option #{idx} ({opt_title}). Proceed with this option.")
            } else {
                return Err((-32602, "answer_fork requires option_index or custom_text".into()));
            };
            let session_id_opt = payload
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let resolution = json!({
                "status": "revising",
                "action": "answer_fork",
                "at": now_rfc,
                "summary": answer_msg,
            });
            if let Some(obj) = payload.as_object_mut() {
                obj.remove("put_aside");
                obj.insert("resolution".into(), resolution.clone());
                if let Some(fc) = obj.get_mut("flow_card").and_then(Value::as_object_mut) {
                    fc.insert("status".into(), json!("revising"));
                    fc.insert("putAside".into(), Value::Null);
                    let thread = fc
                        .entry("thread")
                        .or_insert_with(|| json!([]))
                        .as_array_mut();
                    if let Some(arr) = thread {
                        arr.push(json!({
                            "role": "human",
                            "text": answer_msg,
                            "createdAt": now_rfc,
                        }));
                    }
                }
            }
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    Some("inbox".into()),
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            spawn_card_followup_turn(Arc::clone(state), id.clone(), session_id_opt, answer_msg, Vec::new());
            if let Some(custom) = custom_text {
                let fm_state = Arc::clone(state);
                let fm_pid = card.project_id.clone();
                let fm_title = card.title.clone();
                let fm_text = custom.to_string();
                let fm_ref = format!("card://{id}/fork_override");
                tokio::spawn(async move {
                    let _ = fm_state
                        .first_mate
                        .extract_memories_from_human_signal(
                            &fm_state,
                            &fm_pid,
                            &fm_text,
                            &fm_title,
                            &fm_ref,
                        )
                        .await;
                });
            }
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "resuming": true, "card": updated, "resolution": resolution }))
        }
        "put_aside" => {
            let until_iso = params
                .get("until_iso")
                .and_then(Value::as_str)
                .map(str::to_string);
            let draft_reply = params
                .get("draft_reply")
                .and_then(Value::as_str)
                .map(str::to_string);
            let selected_option_id = params
                .get("selected_option_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let put_aside_val = json!({
                "untilIso": until_iso,
                "draftReply": draft_reply,
                "selectedOptionId": selected_option_id,
            });
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("put_aside".into(), put_aside_val.clone());
                if let Some(fc) = obj.get_mut("flow_card").and_then(Value::as_object_mut) {
                    fc.insert("status".into(), json!("put_aside"));
                    fc.insert("putAside".into(), put_aside_val.clone());
                }
            }
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    None,
                    Some(1),
                    None,
                    until_iso,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "put_aside": put_aside_val, "card": updated }))
        }
        "save_pins" => {
            let pins: Vec<orca_protocol::PinnedAnnotation> = match params.get("pinned_annotations") {
                Some(v) => serde_json::from_value(v.clone())
                    .map_err(|e| (-32602, format!("invalid pinned_annotations: {e}")))?,
                None => Vec::new(),
            };
            let pins_json = serde_json::to_value(&pins).map_err(internal)?;
            if let Some(obj) = payload.as_object_mut() {
                if let Some(fc) = obj.get_mut("flow_card").and_then(Value::as_object_mut) {
                    fc.insert("pinnedAnnotations".into(), pins_json.clone());
                } else {
                    obj.insert("pinned_annotations".into(), pins_json.clone());
                }
            }
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "pinned_annotations": pins_json, "card": updated }))
        }
        "execute_outbox" => {
            let mut targets: Vec<orca_protocol::OutboxTargetRef> = payload
                .pointer("/flow_card/capsule/targets")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            if targets.is_empty() {
                if let Some(v) = params.get("targets") {
                    targets = serde_json::from_value(v.clone()).unwrap_or_default();
                }
            }
            let command = params
                .get("edited_command")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    payload
                        .pointer("/flow_card/capsule/command")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            let message_md = params
                .get("edited_message_md")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    payload
                        .pointer("/flow_card/capsule/message_md")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            let edited_by_human = params
                .get("edited_by_human")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || params.get("edited_command").is_some()
                || params.get("edited_message_md").is_some();
            let retry_failed_only = params
                .get("retry_failed_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            if edited_by_human {
                crate::flow_hydration::validate_outbox_payload_guardrails(
                    command.as_deref(),
                    message_md.as_deref(),
                )
                .map_err(|msg| (-32003, msg))?;
            }

            let sha = crate::flow_hydration::compute_outbox_payload_sha256(
                &targets,
                command.as_deref(),
                message_md.as_deref(),
            );
            let outbox_id = params
                .get("outbox_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    payload
                        .pointer("/flow_card/hydrated/outboxId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| format!("outbox-{}", &sha[..16]));

            if let Ok(Some(existing)) = state.core_db.get_action_outbox(&outbox_id) {
                if existing.status == "executed" && !retry_failed_only {
                    return Ok(json!({
                        "ok": true,
                        "idempotent_replay": true,
                        "payload_sha256": sha,
                        "outbox": existing,
                        "card": card,
                    }));
                }
            }

            let preview_md = message_md
                .clone()
                .or_else(|| command.clone())
                .unwrap_or_else(|| card.title.clone());
            let target_type = targets
                .first()
                .map(|t| crate::flow_hydration::map_outbox_target_type(&t.target_type))
                .unwrap_or("mr_note")
                .to_string();
            let target_ref = targets.first().map(|t| t.target_ref.clone());

            let outbox_rec = match state.core_db.get_action_outbox(&outbox_id).map_err(internal)? {
                Some(existing) if existing.status == "approved" || existing.status == "executed" => existing,
                Some(_) | None => {
                    let existing_opt = state.core_db.get_action_outbox(&outbox_id).map_err(internal)?;
                    if existing_opt.is_none() {
                        state
                            .core_db
                            .insert_action_outbox(&orca_storage::NewActionOutboxInput {
                                id: outbox_id.clone(),
                                bot_id: "worker".into(),
                                project_id: Some(card.project_id.clone()),
                                work_item_id: card.run_id.clone(),
                                app_name: card.project_id.clone(),
                                target_type,
                                target_ref,
                                title: card.title.clone(),
                                preview_md: preview_md.clone(),
                                payload_json: json!({
                                    "payload_sha256": sha,
                                    "targets": targets,
                                    "command": command,
                                    "message_md": message_md,
                                    "retry_failed_only": retry_failed_only,
                                })
                                .to_string(),
                                evidence_status: if card.kripke == "true" {
                                    "verified"
                                } else {
                                    "not_verified"
                                }
                                .into(),
                                likely_failure_point: payload
                                    .pointer("/flow_card/capsule/likely_failure_point")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                now_ms,
                            })
                            .map_err(internal)?;
                    }
                    let approved = state
                        .core_db
                        .decide_action_outbox(
                            &outbox_id,
                            "approved",
                            Some("human"),
                            if edited_by_human {
                                Some(preview_md.as_str())
                            } else {
                                None
                            },
                            now_ms,
                        )
                        .map_err(internal)?;
                    if edited_by_human {
                        let _ = state.core_db.record_governance_event(
                            "outbox_edited",
                            Some(&card.project_id),
                            Some(&outbox_id),
                            &json!({ "payload_sha256": sha }).to_string(),
                            now_ms,
                        );
                    }
                    let _ = state.core_db.record_governance_event(
                        "outbox_approved",
                        Some(&card.project_id),
                        Some(&outbox_id),
                        &json!({ "payload_sha256": sha, "edited": edited_by_human }).to_string(),
                        now_ms,
                    );
                    approved
                }
            };

            let updated_targets: Vec<orca_protocol::OutboxTargetRef>;
            let mut exec_summary: Option<String> = None;
            let mut exec_error: Option<String> = None;
            let mut final_card_status: Option<String> = Some("approved".into());
            let mut outbox_final_status: Option<(&'static str, String)> = None;

            let is_worktree_prune = targets.iter().any(|t| t.target_type == "worktree_prune")
                && payload
                    .get("prune_candidates")
                    .and_then(Value::as_array)
                    .is_some();
            let should_run_command = params
                .get("run_command")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                && !is_worktree_prune;

            if is_worktree_prune {
                let candidates: Vec<Value> = payload
                    .get("prune_candidates")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut ok_count = 0usize;
                let mut fail_count = 0usize;
                let mut notes: Vec<String> = Vec::new();
                let mut next_targets = targets.clone();

                for (idx, t) in next_targets.iter_mut().enumerate() {
                    if retry_failed_only && t.status.as_deref() == Some("succeeded") {
                        ok_count += 1;
                        continue;
                    }
                    let Some(cand) = candidates.get(idx) else {
                        t.status = Some("failed".into());
                        fail_count += 1;
                        notes.push(format!("{}: missing candidate metadata", t.target_ref));
                        continue;
                    };
                    let repo_root_str = cand.get("repo_root").and_then(Value::as_str).unwrap_or("");
                    let wt_path_str = cand.get("worktree_path").and_then(Value::as_str).unwrap_or("");
                    let branch_opt = cand.get("branch").and_then(Value::as_str).filter(|b| !b.trim().is_empty());
                    let prunable_only = cand.get("prunable_only").and_then(Value::as_bool).unwrap_or(false);
                    let repo_p = PathBuf::from(repo_root_str);
                    let wt_p = PathBuf::from(wt_path_str);

                    if prunable_only || !wt_p.exists() {
                        match orca_workspace::git_ops::run_git(&repo_p, &["worktree", "prune"]) {
                            Ok(_) => {
                                t.status = Some("succeeded".into());
                                ok_count += 1;
                                notes.push(format!("Pruned stale admin entry {}", t.target_ref));
                            }
                            Err(e) => {
                                t.status = Some("failed".into());
                                fail_count += 1;
                                notes.push(format!("{}: prune failed ({e})", t.target_ref));
                            }
                        }
                        continue;
                    }

                    // Safety re-check right before deletion: refuse if worktree became dirty.
                    let status_now = orca_workspace::git_ops::run_git(&wt_p, &["status", "--porcelain"])
                        .unwrap_or_else(|_| "ERR".into());
                    if !status_now.trim().is_empty() {
                        t.status = Some("failed".into());
                        fail_count += 1;
                        notes.push(format!("{}: Refused — worktree is dirty", t.target_ref));
                        continue;
                    }

                    match orca_workspace::git_ops::remove_worktree(&repo_p, &wt_p, false) {
                        Ok(()) => {
                            if let Some(br) = branch_opt {
                                // Strictly lowercase `-d` so unmerged commits are never lost.
                                let _ = orca_workspace::git_ops::run_git(&repo_p, &["branch", "-d", br]);
                            }
                            if let Ok(all_wts) = state.core_db.list_worktrees(None) {
                                for mut rec in all_wts {
                                    if rec.path.eq_ignore_ascii_case(wt_path_str) {
                                        rec.archived_at = Some(now_ms);
                                        let _ = state.core_db.upsert_worktree(&rec);
                                    }
                                }
                            }
                            t.status = Some("succeeded".into());
                            ok_count += 1;
                            notes.push(format!("Removed {}", t.target_ref));
                        }
                        Err(e) => {
                            t.status = Some("failed".into());
                            fail_count += 1;
                            notes.push(format!("{}: remove failed ({e})", t.target_ref));
                        }
                    }
                }

                updated_targets = next_targets;
                let summary_line = format!(
                    "Pruned {ok_count}/{} worktree(s){}",
                    ok_count + fail_count,
                    if notes.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", notes.join("; "))
                    }
                );
                let summary_line = truncate_utf8_bytes(&summary_line, 1800);
                if fail_count > 0 {
                    exec_error = Some(summary_line.clone());
                    final_card_status = None;
                    outbox_final_status = Some(("failed", summary_line));
                } else {
                    exec_summary = Some(summary_line.clone());
                    outbox_final_status = Some(("executed", summary_line));
                }
            } else if should_run_command {
                if let Some(cmd_str) = command.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    crate::flow_hydration::validate_outbox_payload_guardrails(
                        Some(cmd_str),
                        message_md.as_deref(),
                    )
                    .map_err(|msg| (-32003, msg))?;
                    let cwd = wt_path_opt
                        .clone()
                        .filter(|p| p.is_dir())
                        .or_else(|| repo_root_opt.clone().filter(|p| p.is_dir()))
                        .unwrap_or_else(|| PathBuf::from("."));
                    let mut proc_cmd = if cfg!(windows) {
                        let mut c = tokio::process::Command::new("powershell");
                        c.args(["-NoProfile", "-NonInteractive", "-Command", cmd_str]);
                        #[cfg(windows)]
                        c.creation_flags(0x0800_0000);
                        c
                    } else {
                        let mut c = tokio::process::Command::new("sh");
                        c.args(["-c", cmd_str]);
                        c
                    };
                    proc_cmd.current_dir(&cwd);
                    let cmd_res = tokio::time::timeout(
                        std::time::Duration::from_secs(60),
                        proc_cmd.output(),
                    )
                    .await;
                    match cmd_res {
                        Ok(Ok(output)) => {
                            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
                            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                            let combined = if !stdout.is_empty() && !stderr.is_empty() {
                                format!("{stdout}\n{stderr}")
                            } else if !stdout.is_empty() {
                                stdout
                            } else {
                                stderr
                            };
                            let receipt = truncate_utf8_bytes(
                                if combined.is_empty() {
                                    "Command completed with no output."
                                } else {
                                    &combined
                                },
                                2048,
                            );
                            if output.status.success() {
                                updated_targets = targets
                                    .into_iter()
                                    .map(|mut t| {
                                        if !retry_failed_only || t.status.as_deref() == Some("failed") {
                                            t.status = Some("succeeded".into());
                                        }
                                        t
                                    })
                                    .collect();
                                exec_summary = Some(receipt.clone());
                                outbox_final_status = Some(("executed", receipt));
                            } else {
                                let code = output.status.code().unwrap_or(-1);
                                let err_msg = format!("Exit code {code}: {receipt}");
                                updated_targets = targets
                                    .into_iter()
                                    .map(|mut t| {
                                        if !retry_failed_only || t.status.as_deref() == Some("failed") {
                                            t.status = Some("failed".into());
                                        }
                                        t
                                    })
                                    .collect();
                                exec_error = Some(err_msg.clone());
                                final_card_status = None;
                                outbox_final_status = Some(("failed", err_msg));
                            }
                        }
                        Ok(Err(e)) => {
                            let err_msg = format!("Failed to spawn command: {e}");
                            updated_targets = targets
                                .into_iter()
                                .map(|mut t| {
                                    t.status = Some("failed".into());
                                    t
                                })
                                .collect();
                            exec_error = Some(err_msg.clone());
                            final_card_status = None;
                            outbox_final_status = Some(("failed", err_msg));
                        }
                        Err(_) => {
                            let err_msg = "Command timed out after 60s.".to_string();
                            updated_targets = targets
                                .into_iter()
                                .map(|mut t| {
                                    t.status = Some("failed".into());
                                    t
                                })
                                .collect();
                            exec_error = Some(err_msg.clone());
                            final_card_status = None;
                            outbox_final_status = Some(("failed", err_msg));
                        }
                    }
                } else {
                    updated_targets = targets
                        .into_iter()
                        .map(|mut t| {
                            if !retry_failed_only || t.status.as_deref() == Some("failed") {
                                t.status = Some("pending".into());
                            }
                            t
                        })
                        .collect();
                }
            } else {
                updated_targets = targets
                    .into_iter()
                    .map(|mut t| {
                        if !retry_failed_only || t.status.as_deref() == Some("failed") {
                            t.status = Some("pending".into());
                        }
                        t
                    })
                    .collect();
            }

            let outbox_rec = if let Some((st_label, receipt)) = outbox_final_status {
                let _ = state.core_db.mark_action_outbox_executed(
                    &outbox_id,
                    st_label,
                    &receipt,
                    now_ms,
                );
                state
                    .core_db
                    .get_action_outbox(&outbox_id)
                    .ok()
                    .flatten()
                    .unwrap_or(outbox_rec)
            } else {
                outbox_rec
            };

            let res_status = if exec_error.is_some() { "error" } else { "approved" };
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "resolution".into(),
                    json!({
                        "status": res_status,
                        "action": "execute_outbox",
                        "at": now_rfc,
                        "payload_sha256": sha,
                        "outbox_id": outbox_id,
                        "summary": exec_summary,
                        "error": exec_error,
                    }),
                );
                if let Some(fc) = obj.get_mut("flow_card").and_then(Value::as_object_mut) {
                    fc.insert(
                        "resolution".into(),
                        json!({
                            "action": "execute_outbox",
                            "payloadSha256": sha,
                            "error": exec_error,
                            "resolvedAt": now_rfc,
                        }),
                    );
                    if let Some(cap) = fc.get_mut("capsule").and_then(Value::as_object_mut) {
                        cap.insert("targets".into(), serde_json::to_value(&updated_targets).unwrap_or(json!([])));
                        cap.insert("edited_by_human".into(), json!(edited_by_human));
                    }
                }
            }
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    final_card_status,
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({
                "ok": exec_error.is_none(),
                "payload_sha256": sha,
                "outbox": outbox_rec,
                "card": updated,
                "summary": exec_summary,
                "error": exec_error,
            }))
        }
        "rerun_bench" => {
            let wt_path = wt_path_opt
                .ok_or_else(|| (-32004, "no worktree path available for rerun_bench".into()))?;
            let baseline_path = payload
                .pointer("/flow_card/capsule/baseline_path")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "card does not contain a benchmark_perf capsule".into()))?
                .to_string();
            let candidate_path = payload
                .pointer("/flow_card/capsule/candidate_path")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "benchmark_perf capsule missing candidate_path".into()))?
                .to_string();
            let sha = base_sha.as_deref().unwrap_or("unknown");
            let bench = crate::flow_hydration::hydrate_benchmark_perf(
                &wt_path,
                state.v2.store.data_dir(),
                &card.project_id,
                sha,
                &baseline_path,
                &candidate_path,
                "1.0.129",
            )
            .map_err(|e| (-32000, e))?;
            if let Some(obj) = payload.as_object_mut() {
                if let Some(fc) = obj.get_mut("flow_card").and_then(Value::as_object_mut) {
                    if let Some(hyd) = fc.get_mut("hydrated").and_then(Value::as_object_mut) {
                        hyd.insert("benchmark".into(), serde_json::to_value(&bench).unwrap_or(Value::Null));
                    }
                }
            }
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "benchmark": bench, "card": updated }))
        }
        "archive" => {
            if payload.get("resolution").is_none() {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert(
                        "resolution".into(),
                        json!({
                            "status": "archived",
                            "action": "archive",
                            "at": now_rfc,
                            "summary": "Archived without merging.",
                        }),
                    );
                }
            }
            sync_flow_card_status(&mut payload, "discarded");
            state
                .v2
                .store
                .update_card(
                    &card.project_id,
                    &id,
                    Some("archive".into()),
                    Some("archived".into()),
                    Some(1),
                    None,
                    None,
                    None,
                    Some(payload.to_string()),
                )
                .map_err(internal)?;
            let updated = state.v2.store.get_card(&id).map_err(internal)?;
            Ok(json!({ "ok": true, "card": updated }))
        }
        _ => {
            let mut res = crate::v2_rpc::try_handle_v2_rpc(&state.v2, "v2.cards.action", params)
                .await
                .ok_or_else(|| (-32601, "v2.cards.action unavailable".into()))?
                .map_err(internal)?;
            if let Ok(Some(updated)) = state.v2.store.get_card(&id) {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("card".into(), serde_json::to_value(updated).unwrap_or(Value::Null));
                }
            }
            Ok(res)
        }
    }
}

fn create_precedent_from_card(
    store: &crate::store::V2Store,
    card: &crate::store::CardRow,
    params: &Value,
) -> anyhow::Result<String> {
    let campaign_id = card.campaign_id.clone().unwrap_or_else(|| card.project_id.clone());
    let allowed_prefixes = params
        .get("allowed_prefixes")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
        .unwrap_or_default();
    let allowed_suffixes = params
        .get("allowed_suffixes")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
        .unwrap_or_default();
    let prec_id = format!("prec-{}", &Uuid::new_v4().simple().to_string()[..8]);
    store.create_precedent(
        &card.project_id,
        &crate::store::NoteRow {
            id: prec_id.clone(),
            scope: format!("campaign:{campaign_id}"),
            run_id: card.run_id.clone(),
            kind: "precedent".into(),
            subject: format!("Precedent from {}", card.title),
            body: "Approved via Mailbox [P]".into(),
            meta_json: json!({
                "allowed_prefixes": allowed_prefixes,
                "allowed_suffixes": allowed_suffixes,
                "pilot_run_id": card.run_id.clone().unwrap_or_default(),
                "target_branch": null,
            })
            .to_string(),
            disposition: "active".into(),
            kripke: "true".into(),
            valid_to: None,
            superseded_by: None,
            expires_at: Some((Utc::now() + chrono::Duration::days(14)).to_rfc3339()),
            decay: 1.0,
            pinned: 0,
            cluster_key: None,
            source_event_id: format!("card-p-{}", card.id),
            created_at: Utc::now().to_rfc3339(),
        },
    )?;
    Ok(prec_id)
}

async fn handle_v2_cards_reply_live(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let mut reply_text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let incoming_pins: Option<Vec<orca_protocol::PinnedAnnotation>> = params
        .get("pinned_annotations")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    let mut res = crate::v2_rpc::try_handle_v2_rpc(&state.v2, "v2.cards.reply", params)
        .await
        .ok_or_else(|| (-32601, "v2.cards.reply unavailable".into()))?
        .map_err(internal)?;

    if !reply_text.is_empty() {
        let raw_human_reply = reply_text.clone();
        let session_id_opt = res
            .get("payload")
            .and_then(|p| p.get("session_id"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Ok(Some(card)) = state.v2.store.get_card(&id) {
            let fm_state = Arc::clone(state);
            let fm_pid = card.project_id.clone();
            let fm_title = card.title.clone();
            let fm_ref = format!("card://{id}/reply");
            tokio::spawn(async move {
                let _ = fm_state
                    .first_mate
                    .extract_memories_from_human_signal(
                        &fm_state,
                        &fm_pid,
                        &raw_human_reply,
                        &fm_title,
                        &fm_ref,
                    )
                    .await;
            });
            let mut payload: Value =
                serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
            let active_pins: Vec<orca_protocol::PinnedAnnotation> = incoming_pins
                .clone()
                .or_else(|| {
                    payload
                        .pointer("/flow_card/pinnedAnnotations")
                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                })
                .unwrap_or_default();
            if !active_pins.is_empty() {
                let prefix = active_pins
                    .iter()
                    .map(|p| p.format_for_revision())
                    .collect::<Vec<_>>()
                    .join("\n");
                reply_text = format!("{prefix}\n\n{reply_text}");
            }
            let task_branch = payload.get("task_branch").cloned().unwrap_or(Value::Null);
            let target_branch = payload.get("base_branch").cloned().unwrap_or(Value::Null);
            if let Some(obj) = payload.as_object_mut() {
                if let Some(pins) = incoming_pins {
                    if let Some(fc) = obj.get_mut("flow_card").and_then(Value::as_object_mut) {
                        fc.insert(
                            "pinnedAnnotations".into(),
                            serde_json::to_value(pins).unwrap_or(json!([])),
                        );
                    }
                }
                obj.insert(
                    "resolution".into(),
                    json!({
                        "status": "revising",
                        "action": "reply",
                        "at": Utc::now().to_rfc3339(),
                        "summary": "Helm is revising this card in place…",
                        "task_branch": task_branch,
                        "target_branch": target_branch,
                    }),
                );
            }
            let _ = state.v2.store.update_card(
                &card.project_id,
                &id,
                None,
                None,
                Some(1),
                None,
                None,
                None,
                Some(payload.to_string()),
            );
            if let Ok(Some(updated)) = state.v2.store.get_card(&id) {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("card".into(), serde_json::to_value(updated).unwrap_or(Value::Null));
                }
            }
        }
        spawn_card_followup_turn(Arc::clone(state), id, session_id_opt, reply_text, Vec::new());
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

    let single_card = target_id.is_some();
    let mut updated = Vec::new();
    for card in cards {
        if let Some(info) = resynthesize_card_in_place(state, &card.id, false, single_card).await? {
            updated.push(info);
        }
    }

    Ok(json!({ "updated": updated }))
}

fn parse_verification_review_output(
    raw: &str,
    reviewer_model: &str,
    reviewer_family: &str,
) -> orca_protocol::CardVerificationReview {
    let now = Utc::now().to_rfc3339();
    let mut candidate_json: Option<&str> = None;
    let normalized = raw.replace("\r\n", "\n");
    let mut cursor = normalized.as_str();
    while let Some(open) = cursor.find("```") {
        let after = &cursor[open + 3..];
        let Some(nl) = after.find('\n') else {
            break;
        };
        let lang = after[..nl].trim().to_ascii_lowercase();
        let body_start = &after[nl + 1..];
        let Some(close) = body_start.find("```") else {
            break;
        };
        let body = body_start[..close].trim();
        if (lang == "json" || lang.is_empty()) && body.starts_with('{') && body.ends_with('}') {
            candidate_json = Some(body);
        }
        cursor = &body_start[close + 3..];
    }

    if let Some(json_str) = candidate_json {
        if let Ok(val) = serde_json::from_str::<Value>(json_str) {
            let verdict = match val
                .get("verdict")
                .and_then(Value::as_str)
                .unwrap_or("partial")
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "aligned" => "aligned",
                "misaligned" => "misaligned",
                _ => "partial",
            }
            .to_string();
            let answered_prompt = val
                .get("answered_prompt")
                .or_else(|| val.get("answeredPrompt"))
                .and_then(Value::as_bool)
                .unwrap_or(verdict == "aligned");
            let summary = val
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| truncate_utf8_bytes(s, 600))
                .unwrap_or_else(|| "Independent verification completed.".into());
            let gaps = val
                .get("gaps")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .take(4)
                        .map(|s| truncate_utf8_bytes(s, 200))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let suggested_kind = val
                .get("suggested_kind")
                .or_else(|| val.get("suggestedKind"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| matches!(s.as_str(), "briefing" | "decision_fork" | "merge_lite"));
            return orca_protocol::CardVerificationReview {
                status: "done".into(),
                verdict,
                answered_prompt,
                reviewer_model: reviewer_model.to_string(),
                reviewer_family: reviewer_family.to_string(),
                summary,
                gaps,
                suggested_kind,
                verified_at: now,
            };
        }
    }

    let cleaned = raw
        .replace("```", "")
        .trim()
        .to_string();
    let summary = if cleaned.is_empty() {
        "Reviewer returned an empty response.".into()
    } else {
        truncate_utf8_bytes(&cleaned, 480)
    };
    orca_protocol::CardVerificationReview {
        status: "done".into(),
        verdict: "partial".into(),
        answered_prompt: false,
        reviewer_model: reviewer_model.to_string(),
        reviewer_family: reviewer_family.to_string(),
        summary,
        gaps: vec![],
        suggested_kind: None,
        verified_at: now,
    }
}

async fn resolve_orthogonal_reviewer(
    state: &Arc<DaemonState>,
    difficulty: crate::run::Difficulty,
    executor_label: &str,
    goal: &str,
) -> (String, String, String) {
    let routing_cfg = state.v2.routing.lock().await.clone();
    let exec_family = crate::run::infer_model_family(executor_label);
    if let Some(cat) = state.v2.live_catalog.lock().await.as_ref() {
        if let Some(live) = cat.routes.get(difficulty.as_str()) {
            if live.reviewer_family != exec_family && !live.reviewer_id.trim().is_empty() {
                return (
                    live.reviewer_id.clone(),
                    live.reviewer_name.clone(),
                    live.reviewer_family.as_str().to_string(),
                );
            }
        }
        if let Some(alt) = cat
            .models
            .iter()
            .find(|m| !m.is_auto && m.family != exec_family)
        {
            return (
                alt.id.clone(),
                alt.name.clone(),
                alt.family.as_str().to_string(),
            );
        }
    }
    let route = crate::run::resolve_execution_model(&routing_cfg, Some(difficulty), None, goal, 2);
    (
        route.reviewer_model.clone(),
        route.reviewer_model,
        route.reviewer_family.as_str().to_string(),
    )
}

async fn handle_v2_cards_reclassify(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let card_id = req_str(params, "card_id")?;
    let target_kind = params
        .get("target_kind")
        .and_then(Value::as_str)
        .unwrap_or("briefing")
        .trim()
        .to_ascii_lowercase();
    if target_kind != "briefing" {
        return Err((
            -32602,
            format!("unsupported target_kind '{target_kind}' (only 'briefing' is supported)"),
        ));
    }

    let mut card = state
        .v2
        .store
        .get_card(&card_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("card '{card_id}' not found")))?;
    let mut payload: Value =
        serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));

    if let Some(fc_val) = payload.get("flow_card").cloned() {
        let mut flow_card: orca_protocol::FlowCard =
            serde_json::from_value(fc_val).map_err(|e| internal(e.to_string()))?;
        crate::flow_hydration::reclassify_card_to_briefing(&mut flow_card, None);
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "flow_card".into(),
                serde_json::to_value(&flow_card).map_err(internal)?,
            );
            obj.insert("archetype".into(), json!("note"));
        }
        card.payload_json = serde_json::to_string(&payload).map_err(internal)?;
        card.severity = "green".into();
        card.updated_at = Utc::now().to_rfc3339();
        state.v2.store.upsert_card(&card).map_err(internal)?;
        return Ok(json!({ "ok": true, "card_id": card_id, "kind": flow_card.kind }));
    }

    Err((-32004, format!("card '{card_id}' has no flow_card payload")))
}

async fn write_card_verification_review(
    state: &Arc<DaemonState>,
    card_id: &str,
    review: &orca_protocol::CardVerificationReview,
    auto_reclassify: bool,
) -> Result<(), String> {
    let Some(mut card) = state.v2.store.get_card(card_id).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let mut payload: Value =
        serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    let changed_count = payload
        .get("changed_file_stats")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);

    if let Some(fc_val) = payload.get("flow_card").cloned() {
        if let Ok(mut flow_card) = serde_json::from_value::<orca_protocol::FlowCard>(fc_val) {
            flow_card.hydrated.verification_review = Some(review.clone());
            if auto_reclassify
                && review.status == "done"
                && review.suggested_kind.as_deref() == Some("briefing")
                && flow_card.kind == "decision_fork"
                && changed_count == 0
            {
                crate::flow_hydration::reclassify_card_to_briefing(&mut flow_card, None);
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("archetype".into(), json!("note"));
                }
                card.severity = "green".into();
            }
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "flow_card".into(),
                    serde_json::to_value(&flow_card).unwrap_or(Value::Null),
                );
            }
        }
    }

    if let Ok(mut summary) = serde_json::from_str::<crate::store::CardSummary>(&card.summary_json) {
        summary.attachments.second_opinion = Some(json!({
            "reviewer_model": review.reviewer_model,
            "reviewer_family": review.reviewer_family,
            "verdict": review.verdict,
            "note": review.summary,
            "requested_at": review.verified_at,
        }));
        card.summary_json = serde_json::to_string(&summary).unwrap_or(card.summary_json);
    }

    card.payload_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    card.updated_at = Utc::now().to_rfc3339();
    state
        .v2
        .store
        .upsert_card(&card)
        .map_err(|e| e.to_string())
}

async fn handle_v2_cards_verify(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let card_id = req_str(params, "card_id")?;
    let auto_reclassify = params
        .get("auto_reclassify")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let card = state
        .v2
        .store
        .get_card(&card_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("card '{card_id}' not found")))?;
    let payload: Value = serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));

    if let Some(status) = payload
        .get("flow_card")
        .and_then(|fc| fc.get("hydrated"))
        .and_then(|h| h.get("verificationReview"))
        .and_then(|vr| vr.get("status"))
        .and_then(Value::as_str)
    {
        if status == "running" {
            return Ok(json!({ "ok": true, "status": "already_running" }));
        }
    }

    let summary: crate::store::CardSummary =
        serde_json::from_str(&card.summary_json).map_err(internal)?;
    let difficulty = match summary.header.difficulty.as_str() {
        "easy" => crate::run::Difficulty::Easy,
        "difficult" => crate::run::Difficulty::Difficult,
        _ => crate::run::Difficulty::Medium,
    };
    let (rev_id, rev_name, rev_family) = resolve_orthogonal_reviewer(
        state,
        difficulty,
        &summary.header.executor_model,
        &card.title,
    )
    .await;

    let running_review = orca_protocol::CardVerificationReview {
        status: "running".into(),
        verdict: "pending".into(),
        answered_prompt: false,
        reviewer_model: rev_name.clone(),
        reviewer_family: rev_family.clone(),
        summary: "Independently checking worker output against your prompt…".into(),
        gaps: vec![],
        suggested_kind: None,
        verified_at: Utc::now().to_rfc3339(),
    };
    write_card_verification_review(state, &card_id, &running_review, false)
        .await
        .map_err(internal)?;

    let cwd = payload
        .get("worktree_path")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| {
            state
                .core_db
                .get_project(&card.project_id)
                .ok()
                .flatten()
                .map(|p| PathBuf::from(p.root_path))
                .filter(|p| p.is_dir())
        })
        .unwrap_or_else(|| PathBuf::from("."));

    let current_kind = payload
        .get("flow_card")
        .and_then(|fc| fc.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("briefing")
        .to_string();
    let capsule_json = payload
        .get("flow_card")
        .and_then(|fc| fc.get("capsule"))
        .map(|c| truncate_utf8_bytes(&c.to_string(), 1_600))
        .unwrap_or_else(|| "{}".into());
    let report_body = payload
        .get("flow_card")
        .and_then(|fc| fc.get("hydrated"))
        .and_then(|h| h.get("fullReportMd"))
        .and_then(Value::as_str)
        .or_else(|| payload.get("assistant_summary").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let report_excerpt = truncate_utf8_bytes(&report_body, 6_000);
    let changed_count = payload
        .get("changed_file_stats")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let checks_summary = payload
        .get("verification_rows")
        .and_then(Value::as_array)
        .map(|arr| {
            let passed = arr
                .iter()
                .filter(|r| r.get("passed").and_then(Value::as_bool).unwrap_or(false))
                .count();
            format!("{passed}/{} checks passed", arr.len())
        })
        .unwrap_or_else(|| "no automated checks recorded".into());
    let prompt_title = card.title.clone();
    let bg_state = Arc::clone(state);
    let bg_card_id = card_id.clone();
    let bg_rev_id = rev_id.clone();
    let bg_rev_name = rev_name.clone();
    let bg_rev_family = rev_family.clone();

    tokio::spawn(async move {
        let verify_prompt = format!(
            "You are an independent read-only Reviewer verifying a Flow Deck card.\n\
            Do NOT edit files. Make at most 2 quick read-only spot checks if something looks suspicious.\n\
            Reply in the same language as the user/worker report.\n\n\
            Original user prompt: {prompt_title}\n\
            Current card kind: {current_kind}\n\
            Changed files count: {changed_count} ({checks_summary})\n\
            Current card capsule: {capsule_json}\n\n\
            Worker report:\n{report_excerpt}\n\n\
            Judge:\n\
            1. Did the worker actually answer the user's prompt?\n\
            2. Are conclusions and claims grounded (no fabricated gaps or missing context)?\n\
            3. Was this card misclassified? For read-only status/analysis/Q&A with 0 changed files, suggested_kind should be \"briefing\" even if the worker asked a polite closing question.\n\n\
            End with exactly one fenced ```json object:\n\
            ```json\n\
            {{\n\
              \"verdict\": \"aligned\" | \"partial\" | \"misaligned\",\n\
              \"answered_prompt\": true,\n\
              \"summary\": \"2-3 concise sentences explaining whether the card answers the prompt and the real takeaway\",\n\
              \"gaps\": [\"up to 3 concrete gaps if any\"],\n\
              \"suggested_kind\": \"briefing\" | \"decision_fork\" | \"merge_lite\" | null\n\
            }}\n\
            ```"
        );

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AcpEvent>();
        let drain_task = tokio::spawn(async move {
            let mut buf = String::new();
            while let Some(ev) = ev_rx.recv().await {
                if let AcpEvent::TextDelta { text } = ev {
                    if buf.len() < 16 * 1024 {
                        buf.push_str(&text);
                    }
                }
            }
            buf
        });

        let opts = AcpLaunchOptions {
            session_id: format!("verify-{}", Uuid::new_v4().simple()),
            agent: AgentKind::Copilot,
            cwd,
            additional_dirs: vec![],
            skill_dirs: vec![],
            permission_mode: PermissionMode::Ask,
            model: Some(bg_rev_id),
            effort: Some("low".into()),
            context_window: None,
            instructions_text: None,
            resume_native_id: None,
            project_env: std::collections::BTreeMap::new(),
            mcp_servers: vec![],
            require_pinned_model: false,
            pool_role: Some("critic".into()),
            bot_role: Some("critic".into()),
            tool_profile: Some("readonly".into()),
            available_tools: orca_acp::copilot_readonly_tools(false),
            command_override: None,
        };

        let review = match AcpTransportSession::start(opts, ev_tx).await {
            Ok(acp) => {
                let prompt_res = tokio::time::timeout(
                    std::time::Duration::from_secs(90),
                    acp.prompt(&verify_prompt),
                )
                .await;
                let _ = acp.close().await;
                let raw_text = drain_task.await.unwrap_or_default();
                match prompt_res {
                    Ok(Ok(_)) => parse_verification_review_output(
                        &raw_text,
                        &bg_rev_name,
                        &bg_rev_family,
                    ),
                    Ok(Err(e)) => orca_protocol::CardVerificationReview {
                        status: "error".into(),
                        verdict: "error".into(),
                        answered_prompt: false,
                        reviewer_model: bg_rev_name.clone(),
                        reviewer_family: bg_rev_family.clone(),
                        summary: format!("Verification failed: {}", truncate_utf8_bytes(&e.to_string(), 240)),
                        gaps: vec![],
                        suggested_kind: None,
                        verified_at: Utc::now().to_rfc3339(),
                    },
                    Err(_) => orca_protocol::CardVerificationReview {
                        status: "error".into(),
                        verdict: "error".into(),
                        answered_prompt: false,
                        reviewer_model: bg_rev_name.clone(),
                        reviewer_family: bg_rev_family.clone(),
                        summary: "Verification timed out after 90s.".into(),
                        gaps: vec![],
                        suggested_kind: None,
                        verified_at: Utc::now().to_rfc3339(),
                    },
                }
            }
            Err(e) => {
                let _ = drain_task.await;
                orca_protocol::CardVerificationReview {
                    status: "error".into(),
                    verdict: "error".into(),
                    answered_prompt: false,
                    reviewer_model: bg_rev_name.clone(),
                    reviewer_family: bg_rev_family.clone(),
                    summary: format!("Could not start reviewer session: {}", truncate_utf8_bytes(&e.to_string(), 240)),
                    gaps: vec![],
                    suggested_kind: None,
                    verified_at: Utc::now().to_rfc3339(),
                }
            }
        };

        let _ = write_card_verification_review(&bg_state, &bg_card_id, &review, auto_reclassify)
            .await;
    });

    Ok(json!({
        "ok": true,
        "status": "running",
        "reviewer_model": rev_name,
        "reviewer_family": rev_family,
    }))
}

#[derive(Debug, Clone, serde::Serialize)]
struct WorktreePruneCandidate {
    project_id: String,
    project_name: String,
    repo_root: String,
    worktree_path: String,
    branch: Option<String>,
    branch_or_leaf: String,
    prunable_only: bool,
}

fn parse_porcelain_linked_worktrees(porcelain: &str) -> Vec<(String, Option<String>, bool)> {
    let mut entries: Vec<(String, Option<String>, bool)> = Vec::new();
    let mut cur_path: Option<String> = None;
    let mut cur_branch: Option<String> = None;
    let mut cur_prunable = false;

    for raw in porcelain.lines().chain(std::iter::once("")) {
        let line = raw.trim();
        if line.is_empty() {
            if let Some(p) = cur_path.take() {
                entries.push((p, cur_branch.take(), cur_prunable));
                cur_prunable = false;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("worktree ") {
            cur_path = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("branch ") {
            let br = rest
                .trim()
                .strip_prefix("refs/heads/")
                .unwrap_or(rest.trim())
                .to_string();
            cur_branch = Some(br);
        } else if line.starts_with("prunable") {
            cur_prunable = true;
        }
    }

    // Always skip the first (primary/main) worktree entry.
    if entries.len() > 1 {
        entries.into_iter().skip(1).collect()
    } else {
        Vec::new()
    }
}

async fn handle_v2_ops_worktree_audit(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let filter_project_id = params
        .get("project_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let all_projects = state.core_db.list_projects().map_err(internal)?;
    let projects: Vec<ProjectRecord> = match filter_project_id {
        Some(pid) => all_projects
            .into_iter()
            .filter(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
            .collect(),
        None => all_projects,
    };

    let mut safe_candidates: Vec<WorktreePruneCandidate> = Vec::new();
    let mut skipped_lines: Vec<String> = Vec::new();
    let mut scanned_projects = 0usize;

    for proj in &projects {
        let repo_root = PathBuf::from(&proj.root_path);
        if !repo_root.join(".git").exists() {
            skipped_lines.push(format!("- **{}**: folder workspace (no git repo)", proj.name));
            continue;
        }
        scanned_projects += 1;
        let porcelain = match orca_workspace::git_ops::run_git(&repo_root, &["worktree", "list", "--porcelain"]) {
            Ok(out) => out,
            Err(e) => {
                skipped_lines.push(format!("- **{}**: git worktree list failed ({e})", proj.name));
                continue;
            }
        };
        let linked = parse_porcelain_linked_worktrees(&porcelain);
        if linked.is_empty() {
            continue;
        }
        for (wt_path, branch_opt, prunable) in linked {
            let wt_p = PathBuf::from(&wt_path);
            let branch_or_leaf = branch_opt
                .clone()
                .unwrap_or_else(|| {
                    wt_p.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("worktree")
                        .to_string()
                });
            if prunable || !wt_p.exists() {
                safe_candidates.push(WorktreePruneCandidate {
                    project_id: proj.id.clone(),
                    project_name: proj.name.clone(),
                    repo_root: proj.root_path.clone(),
                    worktree_path: wt_path,
                    branch: branch_opt,
                    branch_or_leaf,
                    prunable_only: true,
                });
                continue;
            }
            let status_out =
                orca_workspace::git_ops::run_git(&wt_p, &["status", "--porcelain"]).unwrap_or_default();
            if !status_out.trim().is_empty() {
                skipped_lines.push(format!(
                    "- **{}** `{}` — protected (dirty working tree)",
                    proj.name, branch_or_leaf
                ));
                continue;
            }
            if let Some(ref br) = branch_opt {
                let unmerged = orca_workspace::git_ops::run_git(
                    &repo_root,
                    &["rev-list", "--count", &format!("HEAD..{br}")],
                )
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(1);
                if unmerged > 0 {
                    skipped_lines.push(format!(
                        "- **{}** `{}` — protected ({unmerged} unmerged commit(s))",
                        proj.name, branch_or_leaf
                    ));
                    continue;
                }
            }
            safe_candidates.push(WorktreePruneCandidate {
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                repo_root: proj.root_path.clone(),
                worktree_path: wt_path,
                branch: branch_opt,
                branch_or_leaf,
                prunable_only: false,
            });
        }
    }

    let now_rfc = Utc::now().to_rfc3339();
    let now_ms = Utc::now().timestamp_millis();
    let card_id = format!("card-wt-audit-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let owner_proj = projects.first();
    let owner_proj_id = owner_proj
        .map(|p| p.id.clone())
        .unwrap_or_else(|| "workspace".into());
    let owner_proj_name = if filter_project_id.is_some() {
        owner_proj
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "All Projects".into())
    } else {
        "All Projects".into()
    };

    let mut report_parts = vec![format!(
        "Scanned **{scanned_projects}** git project(s) across {} registered workspace(s).",
        projects.len()
    )];
    if !safe_candidates.is_empty() {
        report_parts.push(format!(
            "\n### Safe to Prune ({})\n{}",
            safe_candidates.len(),
            safe_candidates
                .iter()
                .map(|c| format!(
                    "- **{}** `{}` (`{}`){}",
                    c.project_name,
                    c.branch_or_leaf,
                    c.worktree_path,
                    if c.prunable_only { " — stale admin entry" } else { " — clean & merged" }
                ))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    if !skipped_lines.is_empty() {
        report_parts.push(format!(
            "\n### Protected / Skipped ({})\n{}",
            skipped_lines.len(),
            skipped_lines.join("\n")
        ));
    }
    let full_report_md = report_parts.join("\n");

    let (capsule, kind, severity, title, done_line, action_list, outbox_id_opt, payload_sha_opt) =
        if !safe_candidates.is_empty() {
            let targets: Vec<orca_protocol::OutboxTargetRef> = safe_candidates
                .iter()
                .map(|c| orca_protocol::OutboxTargetRef {
                    target_type: "worktree_prune".into(),
                    target_ref: format!("{}:{}", c.project_name, c.branch_or_leaf),
                    status: Some("pending".into()),
                })
                .collect();
            let preview_cmd = safe_candidates
                .iter()
                .map(|c| {
                    if c.prunable_only {
                        format!("git -C \"{}\" worktree prune", c.repo_root)
                    } else {
                        format!("git -C \"{}\" worktree remove \"{}\"", c.repo_root, c.worktree_path)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let sha = crate::flow_hydration::compute_outbox_payload_sha256(
                &targets,
                Some(&preview_cmd),
                None,
            );
            let outbox_id = format!("outbox-{}", &sha[..16]);
            let cap = orca_protocol::WorkerCardCapsule::OutboxAction {
                targets,
                command: Some(preview_cmd),
                message_md: None,
                likely_failure_point:
                    "Worktree becomes dirty before approval (re-verified live prior to removal)."
                        .into(),
                rollback_cmd:
                    "Branches are merged into HEAD; recreate via git worktree add if needed."
                        .into(),
                edited_by_human: false,
            };
            (
                cap,
                "outbox_action",
                "yellow",
                format!("Prune {} merged worktree(s) across projects", safe_candidates.len()),
                format!(
                    "{} safe merged/stale worktree(s) found; {} protected.",
                    safe_candidates.len(),
                    skipped_lines.len()
                ),
                vec!["approve".into(), "reject".into()],
                Some(outbox_id),
                Some(sha),
            )
        } else {
            let cap = orca_protocol::WorkerCardCapsule::Briefing {
                headline: format!(
                    "All {scanned_projects} git project(s) audited — 0 stale merged worktrees to prune."
                ),
                highlights: skipped_lines
                    .iter()
                    .take(6)
                    .map(|l| l.trim_start_matches("- ").replace("**", ""))
                    .collect(),
                recommendation: None,
                suggested_next: Vec::new(),
            };
            (
                cap,
                "briefing",
                "green",
                format!("Worktree audit clean ({scanned_projects} projects)"),
                format!(
                    "0 stale merged worktrees to prune; {} protected/skipped.",
                    skipped_lines.len()
                ),
                vec!["approve".into()],
                None,
                None,
            )
        };

    let flow_card = orca_protocol::FlowCard {
        id: card_id.clone(),
        task_key: format!("OPS-{}", &card_id[card_id.len().saturating_sub(4)..].to_ascii_uppercase()),
        project_id: owner_proj_id.clone(),
        project_name: owner_proj_name.clone(),
        branch: None,
        isolated_worktree: false,
        kind: kind.into(),
        priority: if safe_candidates.is_empty() { "normal" } else { "urgent" }.into(),
        status: "needs_you".into(),
        title: title.clone(),
        subtitle: format!("Deterministic Worktree Audit · {scanned_projects} git repo(s)"),
        created_at: now_ms,
        session_id: None,
        worktree_id: None,
        capsule,
        resolution: None,
        put_aside: None,
        obligations: vec![],
        pinned_annotations: vec![],
        thread: vec![],
        hydrated: orca_protocol::FlowCardHydrated {
            full_report_md: Some(full_report_md.clone()),
            outbox_id: outbox_id_opt,
            payload_sha256: payload_sha_opt,
            ..orca_protocol::FlowCardHydrated::default()
        },
    };

    let summary = crate::store::CardSummary {
        mailbox_folder: "inbox".into(),
        card_type: if safe_candidates.is_empty() { "review_verdict" } else { "guard_ask" }.into(),
        severity: severity.into(),
        header: crate::store::CardHeader {
            title: title.clone(),
            breadcrumb: format!("{owner_proj_name} > ops > worktree_audit"),
            executor_model: "deterministic".into(),
            reviewer_model: None,
            difficulty: "easy".into(),
        },
        ten_second_box: crate::store::TenSecondBox {
            done: done_line,
            proof: format!("Scanned {scanned_projects} git repo(s) via git worktree list --porcelain."),
            unproven: vec![],
            silent_decisions: vec![],
        },
        gates: crate::store::CardGates {
            kripke: "true".into(),
            danger_flags: vec![],
            unchecked_paths: vec![],
            can_quick_approve: true,
        },
        compressed_milestones: vec![],
        attachments: crate::store::CardAttachments {
            review_html_path: None,
            diff_ref: None,
            tournament_gems: vec![],
            second_opinion: None,
        },
        actions: action_list,
    };

    let card_row = crate::store::CardRow {
        id: card_id.clone(),
        campaign_id: None,
        project_id: owner_proj_id,
        run_id: None,
        mailbox_folder: "inbox".into(),
        card_type: summary.card_type.clone(),
        severity: severity.into(),
        title,
        summary_json: serde_json::to_string(&summary).map_err(internal)?,
        payload_json: json!({
            "project_name": owner_proj_name,
            "assistant_summary": full_report_md,
            "archetype": if safe_candidates.is_empty() { "note" } else { "merge" },
            "prune_candidates": safe_candidates,
            "flow_card": flow_card,
            "replies": []
        })
        .to_string(),
        kripke: "true".into(),
        danger_flags_json: "[]".into(),
        action_hash: None,
        is_read: 0,
        is_flagged: 0,
        remind_at: None,
        status: "inbox".into(),
        created_at: now_rfc.clone(),
        updated_at: now_rfc,
    };
    state.v2.store.upsert_card(&card_row).map_err(internal)?;

    Ok(json!({
        "ok": true,
        "card_id": card_id,
        "card": card_row,
        "safe_count": safe_candidates.len(),
        "skipped_count": skipped_lines.len(),
        "scanned_projects": scanned_projects,
    }))
}

async fn handle_v2_heuristics_rpc(
    state: &Arc<DaemonState>,
    method: &str,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let data_dir = state.v2.store.data_dir().to_path_buf();
    let project_opt = params
        .get("project_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|pid| state.core_db.get_project(pid).ok().flatten());
    let project_root = project_opt.as_ref().map(|p| PathBuf::from(&p.root_path));

    match method {
        "v2.heuristics.list" => {
            let items = crate::heuristics::list_heuristics(&data_dir, project_root.as_deref());
            let runtimes = crate::heuristics::probe_runtimes();
            Ok(json!({ "heuristics": items, "runtimes": runtimes }))
        }
        "v2.heuristics.propose" => {
            let slug = req_str(params, "slug")?;
            let runtime_raw = params
                .get("runtime")
                .and_then(Value::as_str)
                .unwrap_or("node");
            let runtime = crate::heuristics::HeuristicRuntime::from_str_lossy(runtime_raw)
                .map_err(|e| (-32602, e))?;
            let description = params
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("");
            let triggers: Vec<String> = params
                .get("triggers")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let scope = params
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("global");
            let script = params.get("script").and_then(Value::as_str);
            let created = crate::heuristics::propose_heuristic(
                &data_dir,
                project_root.as_deref(),
                &slug,
                runtime,
                description,
                triggers,
                scope,
                script,
                None,
            )
            .map_err(|e| (-32000, e))?;
            Ok(json!({ "ok": true, "heuristic": created }))
        }
        "v2.heuristics.compile" | "v2.heuristics.recompile" => {
            let slug = req_str(params, "slug")?;
            let script = params
                .get("script")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let bump_version = params
                .get("bump_version")
                .and_then(Value::as_bool)
                .unwrap_or(method == "v2.heuristics.recompile");
            let cwd = project_root
                .clone()
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| data_dir.clone());
            let dd = data_dir.clone();
            let pr = project_root.clone();
            let sl = slug.clone();
            let (summary_item, report) = tokio::task::spawn_blocking(move || {
                crate::heuristics::compile_heuristic(
                    &dd,
                    pr.as_deref(),
                    &sl,
                    script.as_deref(),
                    bump_version,
                    &cwd,
                )
            })
            .await
            .map_err(internal)?
            .map_err(|e| (-32000, e))?;

            let mut review_card_id: Option<String> = None;
            if let Some(proj) = project_opt.as_ref() {
                let now_rfc = Utc::now().to_rfc3339();
                let cid = format!("card-{}", &Uuid::new_v4().simple().to_string()[..8]);
                let passed_all = report.total > 0 && report.passed == report.total;
                let capsule = orca_protocol::WorkerCardCapsule::MergeLite {
                    impact: format!(
                        "Heuristic {} v{}: {}/{} Golden Fixtures passed (median {}ms)",
                        summary_item.id, summary_item.version, report.passed, report.total, report.median_ms
                    ),
                    silent_decision: None,
                    unchecked: if passed_all {
                        None
                    } else {
                        Some(format!("{} fixture(s) still failing", report.total - report.passed))
                    },
                    after_merge: Some("Approve in Settings -> Heuristics to activate.".into()),
                };
                let card_summary = crate::store::CardSummary {
                    mailbox_folder: "inbox".into(),
                    card_type: "review_verdict".into(),
                    severity: if passed_all { "green" } else { "yellow" }.into(),
                    header: crate::store::CardHeader {
                        title: format!("Heuristic {} v{} eval", summary_item.id, summary_item.version),
                        breadcrumb: format!("{} > heuristics > {}", proj.name, summary_item.id),
                        executor_model: summary_item.runtime.clone(),
                        reviewer_model: None,
                        difficulty: "easy".into(),
                    },
                    ten_second_box: crate::store::TenSecondBox {
                        done: format!("{}/{} fixtures passed (median {}ms)", report.passed, report.total, report.median_ms),
                        proof: format!("sha256:{}", &summary_item.live_sha256[..summary_item.live_sha256.len().min(16)]),
                        unproven: if passed_all { vec!["none".into()] } else { vec!["failing fixtures".into()] },
                        silent_decisions: vec![],
                    },
                    gates: crate::store::CardGates {
                        kripke: if passed_all { "true" } else { "false" }.into(),
                        danger_flags: vec![],
                        unchecked_paths: vec![],
                        can_quick_approve: passed_all,
                    },
                    compressed_milestones: vec![],
                    attachments: crate::store::CardAttachments::default(),
                    actions: vec!["ack".into(), "reject".into()],
                }
                .normalize();
                let flow_card = orca_protocol::FlowCard {
                    id: cid.clone(),
                    task_key: format!("HEUR-{}", summary_item.id.chars().take(4).collect::<String>().to_ascii_uppercase()),
                    project_id: proj.id.clone(),
                    project_name: proj.name.clone(),
                    branch: None,
                    isolated_worktree: false,
                    kind: capsule.kind_str().into(),
                    priority: if passed_all { "normal" } else { "urgent" }.into(),
                    status: "needs_you".into(),
                    title: card_summary.header.title.clone(),
                    subtitle: format!("{} v{} · {}/{} passed", summary_item.id, summary_item.version, report.passed, report.total),
                    created_at: Utc::now().timestamp_millis(),
                    session_id: None,
                    worktree_id: None,
                    capsule,
                    resolution: None,
                    put_aside: None,
                    obligations: vec![],
                    pinned_annotations: vec![],
                    thread: vec![],
                    hydrated: orca_protocol::FlowCardHydrated {
                        full_report_md: Some(format!("```text\n{}\n```", summary_item.script_preview)),
                        ..orca_protocol::FlowCardHydrated::default()
                    },
                };
                let row = crate::store::CardRow {
                    id: cid.clone(),
                    campaign_id: None,
                    project_id: proj.id.clone(),
                    run_id: None,
                    mailbox_folder: "inbox".into(),
                    card_type: "review_verdict".into(),
                    severity: card_summary.severity.clone(),
                    title: card_summary.header.title.clone(),
                    summary_json: serde_json::to_string(&card_summary).map_err(internal)?,
                    payload_json: json!({
                        "project_name": proj.name,
                        "archetype": "merge",
                        "flow_card": flow_card,
                        "heuristic_eval": report,
                        "replies": [],
                    })
                    .to_string(),
                    kripke: card_summary.gates.kripke.clone(),
                    danger_flags_json: "[]".into(),
                    action_hash: None,
                    is_read: 0,
                    is_flagged: 0,
                    remind_at: None,
                    status: "inbox".into(),
                    created_at: now_rfc.clone(),
                    updated_at: now_rfc,
                };
                if state.v2.store.upsert_card(&row).is_ok() {
                    review_card_id = Some(cid);
                }
            }

            Ok(json!({
                "ok": true,
                "heuristic": summary_item,
                "eval_report": report,
                "review_card_id": review_card_id,
            }))
        }
        "v2.heuristics.approve" => {
            let slug = req_str(params, "slug")?;
            let approved_by = params
                .get("approved_by")
                .and_then(Value::as_str)
                .unwrap_or("owner");
            let updated = crate::heuristics::approve_heuristic(
                &data_dir,
                project_root.as_deref(),
                &slug,
                approved_by,
            )
            .map_err(|e| (-32003, e))?;
            Ok(json!({ "ok": true, "heuristic": updated }))
        }
        "v2.heuristics.deprecate" => {
            let slug = req_str(params, "slug")?;
            let updated = crate::heuristics::deprecate_heuristic(
                &data_dir,
                project_root.as_deref(),
                &slug,
            )
            .map_err(|e| (-32000, e))?;
            Ok(json!({ "ok": true, "heuristic": updated }))
        }
        "v2.heuristics.run" => {
            let slug = req_str(params, "slug")?;
            let allow_draft = params
                .get("allow_draft")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let input_json = params
                .get("input")
                .cloned()
                .unwrap_or_else(|| json!({ "prompt": params.get("prompt").and_then(Value::as_str).unwrap_or("") }));
            let loaded = crate::heuristics::load_heuristic_by_slug(
                &data_dir,
                project_root.as_deref(),
                &slug,
            )
            .ok_or_else(|| (-32004, format!("heuristic not found: {slug}")))?;
            let cwd = project_root
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| data_dir.clone());
            let exec = tokio::task::spawn_blocking(move || {
                crate::heuristics::verify_and_execute_heuristic(&loaded, &input_json, &cwd, allow_draft)
            })
            .await
            .map_err(internal)?
            .map_err(|e| (-32000, e.to_string()))?;
            Ok(json!({ "ok": true, "result": exec }))
        }
        other => Err((-32601, format!("unknown heuristic method: {other}"))),
    }
}

#[cfg(test)]
mod card_verify_tests {
    use super::*;

    #[test]
    fn parses_structured_verification_json_and_falls_back_on_prose() {
        let structured = r#"已快速核查，原卡被误判为 decision_fork。
```json
{
  "verdict": "misaligned",
  "answered_prompt": true,
  "summary": "Worker answered the status update cleanly, but emitted decision_fork instead of briefing.",
  "gaps": ["Full 3-section briefing was hidden behind fork options"],
  "suggested_kind": "briefing"
}
```"#;
        let rev = parse_verification_review_output(structured, "DeepSeek V4.1 Flash", "deepseek");
        assert_eq!(rev.status, "done");
        assert_eq!(rev.verdict, "misaligned");
        assert!(rev.answered_prompt);
        assert_eq!(rev.suggested_kind.as_deref(), Some("briefing"));
        assert_eq!(rev.gaps.len(), 1);

        let prose = "This report looks mostly reasonable but lacked one line citation.";
        let fallback = parse_verification_review_output(prose, "MiniMax-M4", "minimax");
        assert_eq!(fallback.status, "done");
        assert_eq!(fallback.verdict, "partial");
        assert!(!fallback.answered_prompt);
        assert!(fallback.summary.contains("lacked one line citation"));
        assert!(fallback.suggested_kind.is_none());
    }
}

#[cfg(test)]
mod v2_helm_worktree_tests {
    use super::*;
    use orca_workspace::git_ops::{add_worktree, run_git};

    fn init_temp_git_repo() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "-b", "main"]).unwrap();
        run_git(&repo, &["config", "user.name", "Test User"]).unwrap();
        run_git(&repo, &["config", "user.email", "test@example.com"]).unwrap();
        std::fs::write(repo.join("README.md"), "# Hello\nline two\n").unwrap();
        run_git(&repo, &["add", "."]).unwrap();
        run_git(&repo, &["commit", "-m", "initial"]).unwrap();
        (dir, repo)
    }

    #[test]
    fn isolated_worktree_merge_lands_tracked_and_untracked_files_and_cleans_up() {
        let (dir, repo) = init_temp_git_repo();
        let base_sha = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
        let wt = dir.path().join("wt-merge");
        let branch = "helm/run-merge1";
        add_worktree(&repo, &wt, branch, Some(&base_sha)).unwrap();

        std::fs::write(wt.join("README.md"), "# Hello\nupdated line\n").unwrap();
        std::fs::write(wt.join("added.txt"), "brand new\nfile line\n").unwrap();

        let (diff, stats) =
            crate::card_synthesis::collect_worktree_diff_and_stats(&wt, Some(&base_sha));
        assert!(diff.contains("updated line"));
        assert!(diff.contains("brand new"));
        assert!(stats.iter().any(|s| s.path == "README.md"));
        assert!(stats.iter().any(|s| s.path == "added.txt" && s.added == 2));

        let (target, sha, files) = execute_isolated_merge_or_conflict(
            &repo,
            &wt,
            branch,
            &base_sha,
            "run-merge1",
            "Update README and add file",
            &[],
        )
        .unwrap();

        assert_eq!(target, "main");
        assert!(!sha.is_empty());
        assert!(files.contains(&"README.md".to_string()));
        assert!(files.contains(&"added.txt".to_string()));
        assert!(!wt.exists(), "merged isolated worktree should be removed");
        assert!(std::fs::read_to_string(repo.join("README.md")).unwrap().contains("updated line"));
        assert!(repo.join("added.txt").is_file());
        assert!(run_git(&repo, &["rev-parse", "--verify", branch]).is_err());
    }

    #[test]
    fn isolated_worktree_merge_blocks_on_overlapping_dirty_file_and_preserves_worktree() {
        let (dir, repo) = init_temp_git_repo();
        let base_sha = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
        let wt = dir.path().join("wt-conflict");
        let branch = "helm/run-conf1";
        add_worktree(&repo, &wt, branch, Some(&base_sha)).unwrap();

        std::fs::write(wt.join("README.md"), "# Worker edit\n").unwrap();
        std::fs::write(repo.join("README.md"), "# Local uncommitted edit\n").unwrap();

        let err = execute_isolated_merge_or_conflict(
            &repo,
            &wt,
            branch,
            &base_sha,
            "run-conf1",
            "Conflicting README edit",
            &[],
        )
        .unwrap_err();

        assert!(err.contains("overlap"), "unexpected error: {err}");
        assert!(wt.exists(), "worktree MUST be preserved on conflict");
        assert!(std::fs::read_to_string(repo.join("README.md")).unwrap().contains("Local uncommitted edit"));
        cleanup_isolated_worktree(&repo, &wt, branch, &[]);
    }

    #[test]
    fn discard_cleans_isolated_worktree_and_branch_without_touching_main_repo() {
        let (dir, repo) = init_temp_git_repo();
        let base_sha = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
        let wt = dir.path().join("wt-discard");
        let branch = "helm/run-disc1";
        add_worktree(&repo, &wt, branch, Some(&base_sha)).unwrap();

        std::fs::write(wt.join("README.md"), "# Throw away\n").unwrap();
        std::fs::write(wt.join("junk.txt"), "discard me\n").unwrap();

        cleanup_isolated_worktree(&repo, &wt, branch, &[]);
        assert!(!wt.exists());
        assert!(!repo.join("junk.txt").exists());
        assert!(std::fs::read_to_string(repo.join("README.md")).unwrap().contains("line two"));
        assert!(run_git(&repo, &["rev-parse", "--verify", branch]).is_err());
    }

    #[tokio::test]
    async fn phase3_outbox_idempotency_guardrails_put_aside_and_pins() {
        let dir = tempfile::tempdir().unwrap();
        let core_db = CoreDb::open(&dir.path().join("orca-core.db")).unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let v2 = Arc::new(
            crate::v2_rpc::V2Runtime::init(dir.path(), dir.path(), &dir.path().join("ledger"))
                .unwrap(),
        );
        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(dir.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(orca_acp::CompactionConfig::default())),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: dir.path().join("ledger"),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [Arc::new(Semaphore::new(2)), Arc::new(Semaphore::new(2))],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(WarmAcpPool::default()),
            suspended_sessions: Arc::new(SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2,
            shutdown: Arc::new(Notify::new()),
        });

        let now = Utc::now().to_rfc3339();
        state
            .v2
            .store
            .upsert_card(&crate::store::CardRow {
                id: "card-out-1".into(),
                campaign_id: None,
                project_id: "p1".into(),
                run_id: None,
                mailbox_folder: "inbox".into(),
                card_type: "review_verdict".into(),
                severity: "blue".into(),
                title: "Promote API".into(),
                summary_json: "{}".into(),
                payload_json: json!({
                    "flow_card": {
                        "capsule": {
                            "kind": "outbox_action",
                            "targets": [{ "type": "deploy_promote", "ref": "prod-api", "status": "pending" }],
                            "command": "oc rollout status deploy/api",
                            "likely_failure_point": "readiness timeout",
                            "rollback_cmd": "oc rollout undo deploy/api",
                            "edited_by_human": false
                        },
                        "hydrated": {},
                        "pinnedAnnotations": []
                    }
                })
                .to_string(),
                kripke: "true".into(),
                danger_flags_json: "[]".into(),
                action_hash: None,
                is_read: 0,
                is_flagged: 0,
                remind_at: None,
                status: "inbox".into(),
                created_at: now.clone(),
                updated_at: now,
            })
            .unwrap();

        // Unsafe human edit is rejected by Layer-0 outbox guardrails.
        let bad = handle_v2_cards_action_live(
            &state,
            &json!({
                "id": "card-out-1",
                "action": "execute_outbox",
                "edited_by_human": true,
                "edited_command": "git push --force origin main"
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(bad.0, -32003);

        // Safe execution approves action_outbox record and marks idempotent replay once executed.
        let ok = handle_v2_cards_action_live(
            &state,
            &json!({ "id": "card-out-1", "action": "execute_outbox" }),
        )
        .await
        .unwrap();
        let outbox_id = ok["outbox"]["id"].as_str().unwrap().to_string();
        state
            .core_db
            .mark_action_outbox_executed(&outbox_id, "executed", "ok-receipt", 1000)
            .unwrap();
        let replay = handle_v2_cards_action_live(
            &state,
            &json!({ "id": "card-out-1", "action": "execute_outbox" }),
        )
        .await
        .unwrap();
        assert_eq!(replay["idempotent_replay"], json!(true));

        // put_aside and save_pins persist cleanly on flow_card.
        let aside = handle_v2_cards_action_live(
            &state,
            &json!({
                "id": "card-out-1",
                "action": "put_aside",
                "until_iso": "2026-12-30T09:00:00Z",
                "draft_reply": "check metrics first",
                "selected_option_id": "opt-2"
            }),
        )
        .await
        .unwrap();
        assert_eq!(aside["put_aside"]["draftReply"], "check metrics first");

        let pins = handle_v2_cards_action_live(
            &state,
            &json!({
                "id": "card-out-1",
                "action": "save_pins",
                "pinned_annotations": [{
                    "id": "pin-1",
                    "viewport": "desktop",
                    "xPct": 25.0,
                    "yPct": 50.0,
                    "note": "align header"
                }]
            }),
        )
        .await
        .unwrap();
        assert_eq!(pins["pinned_annotations"][0]["note"], "align header");
    }

    #[tokio::test]
    async fn worktree_audit_and_execute_outbox_prunes_clean_merged_and_protects_dirty_worktree() {
        let (dir, repo) = init_temp_git_repo();
        let base_sha = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
        let clean_wt = dir.path().join("wt-clean");
        let dirty_wt = dir.path().join("wt-dirty");
        add_worktree(&repo, &clean_wt, "helm/clean-merged", Some(&base_sha)).unwrap();
        add_worktree(&repo, &dirty_wt, "helm/dirty-wip", Some(&base_sha)).unwrap();
        std::fs::write(dirty_wt.join("wip.txt"), "uncommitted").unwrap();

        let core_db = CoreDb::open(&dir.path().join("orca-core.db")).unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let v2 = Arc::new(
            crate::v2_rpc::V2Runtime::init(dir.path(), dir.path(), &dir.path().join("ledger"))
                .unwrap(),
        );
        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(dir.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(orca_acp::CompactionConfig::default())),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: dir.path().join("ledger"),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [Arc::new(Semaphore::new(2)), Arc::new(Semaphore::new(2))],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(WarmAcpPool::default()),
            suspended_sessions: Arc::new(SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2,
            shutdown: Arc::new(Notify::new()),
        });
        state
            .core_db
            .upsert_project(&ProjectRecord {
                id: "proj-demo".into(),
                name: "demo-repo".into(),
                root_path: repo.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: Utc::now().timestamp_millis(),
            })
            .unwrap();

        let audit = handle_v2_ops_worktree_audit(&state, &json!({})).await.unwrap();
        assert_eq!(audit["safe_count"], 1);
        assert_eq!(audit["skipped_count"], 1);
        let card_id = audit["card_id"].as_str().unwrap().to_string();

        let exec = handle_v2_cards_action_live(
            &state,
            &json!({ "id": card_id, "action": "execute_outbox" }),
        )
        .await
        .unwrap();
        assert_eq!(exec["ok"], json!(true));
        assert!(!clean_wt.exists(), "clean merged worktree should be removed");
        assert!(dirty_wt.exists(), "dirty worktree must remain untouched");
    }

    #[test]
    fn parses_helm_bot_mentions_and_loads_ea_persona() {
        let (bot, ro, prompt) = parse_helm_bot_and_prompt(&json!({}), "@ea summarize open risks");
        assert_eq!(bot.as_deref(), Some("ea"));
        assert!(ro, "@ea must force read_only=true");
        assert_eq!(prompt, "summarize open risks");

        let (bot2, ro2, prompt2) = parse_helm_bot_and_prompt(&json!({}), "@lead design migration");
        assert_eq!(bot2.as_deref(), Some("lead"));
        assert!(!ro2);
        assert_eq!(prompt2, "design migration");

        let (bot3, ro3, prompt3) =
            parse_helm_bot_and_prompt(&json!({ "bot_id": "ea" }), "audit branches");
        assert_eq!(bot3.as_deref(), Some("ea"));
        assert!(ro3);
        assert_eq!(prompt3, "audit branches");

        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let persona = load_helm_bot_persona_block(&repo_root, "ea");
        assert!(
            persona
                .as_deref()
                .map(|p| p.contains("[Bot Persona: @ea]") && p.len() > 40)
                .unwrap_or(false),
            "expected non-empty ea SOUL.md persona block"
        );
    }

    #[test]
    fn three_axis_memory_isolation_blocks_corp_leak_into_personal_and_soul() {
        let personal_proj = ProjectRecord {
            id: "proj-personal".into(),
            name: "Orca Slim".into(),
            root_path: "d:/Workspace/orca-slim".into(),
            config: ProjectConfig::default(),
            updated_at: 1_000,
        };
        let corp_proj = ProjectRecord {
            id: "proj-corp".into(),
            name: "Billing API".into(),
            root_path: "d:/Workspace/billing-api".into(),
            config: ProjectConfig {
                workspace_domain: Some("env:Corp".into()),
                ..ProjectConfig::default()
            },
            updated_at: 1_000,
        };
        let client_b_proj = ProjectRecord {
            id: "proj-client-b".into(),
            name: "Portal".into(),
            root_path: "d:/Workspace/portal".into(),
            config: ProjectConfig {
                workspace_domain: Some("client-b".into()),
                ..ProjectConfig::default()
            },
            updated_at: 1_000,
        };

        // Personal entry matches every project.
        assert_eq!(classify_memory_axis("global", None), ("personal", None));
        assert!(knowledge_entry_matches_project("global", None, Some(&personal_proj), None, None));
        assert!(knowledge_entry_matches_project("global", None, Some(&corp_proj), None, None));

        // Work Environment entry matches ONLY matching workspace_domain.
        assert_eq!(
            classify_memory_axis("global", Some("env:corp")),
            ("env", Some("corp".into()))
        );
        assert!(knowledge_entry_matches_project(
            "global",
            Some("env:corp"),
            Some(&corp_proj),
            None,
            None
        ));
        assert!(!knowledge_entry_matches_project(
            "global",
            Some("env:corp"),
            Some(&personal_proj),
            None,
            None
        ));
        assert!(!knowledge_entry_matches_project(
            "global",
            Some("env:corp"),
            Some(&client_b_proj),
            None,
            None
        ));

        // Project entry matches slug, id, or name case-insensitively.
        assert!(knowledge_entry_matches_project(
            "app",
            Some("orca-slim"),
            Some(&personal_proj),
            None,
            None
        ));
        assert!(!knowledge_entry_matches_project(
            "app",
            Some("orca-slim"),
            Some(&corp_proj),
            None,
            None
        ));

        // `approve_soul_rule` refuses env:<domain> entries as defense-in-depth.
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        core_db
            .upsert_ledger_knowledge_entry(
                &orca_storage::NewKnowledgeEntryInput {
                    id: "kn-env-corp".into(),
                    scope: "global".into(),
                    scope_id: Some("env:corp".into()),
                    kind: "ruling".into(),
                    status: "candidate".into(),
                    trust_tier: "advisory".into(),
                    title: "Corp proxy".into(),
                    body: "Use corp proxy for Maven and npm".into(),
                    applies_when: None,
                    failure_boundary: None,
                    provenance_json: "{}".into(),
                    evidence_status: "verified".into(),
                    evidence_ref: None,
                    conflict_with: None,
                    manual_override: false,
                    expires_at: None,
                    now_ms: 1_000,
                    source_file: None,
                    source_hash: None,
                    trigger_traits: vec!["axis:env".into(), "env:corp".into()],
                    authority_level: "stack_rule".into(),
                    superseded_by: None,
                    invalidates_when: None,
                    last_verified_at: Some(1_000),
                    material_facts: vec![],
                    narrowing_clauses: vec![],
                },
                false,
            )
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let v2 = Arc::new(
            crate::v2_rpc::V2Runtime::init(tmp.path(), tmp.path(), &tmp.path().join("ledger"))
                .unwrap(),
        );
        let state = DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(tmp.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(
                orca_acp::CompactionConfig::default(),
            )),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: tmp.path().join("ledger"),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [Arc::new(Semaphore::new(2)), Arc::new(Semaphore::new(2))],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(WarmAcpPool::default()),
            suspended_sessions: Arc::new(SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2,
            shutdown: Arc::new(Notify::new()),
        };
        let err = crate::copilot_brain::approve_soul_rule(&state, Some("kn-env-corp"), None)
            .expect_err("env rule must never promote to Global Soul");
        assert!(err.contains("Env Memory"));
    }

    #[tokio::test]
    async fn capability_token_rejects_missing_or_wrong_token_and_allows_valid_token() {
        let tmp = tempfile::tempdir().unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let v2 = Arc::new(
            crate::v2_rpc::V2Runtime::init(tmp.path(), tmp.path(), &tmp.path().join("ledger"))
                .unwrap(),
        );
        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(tmp.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(
                orca_acp::CompactionConfig::default(),
            )),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: tmp.path().join("ledger"),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [Arc::new(Semaphore::new(2)), Arc::new(Semaphore::new(2))],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(WarmAcpPool::default()),
            suspended_sessions: Arc::new(SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: Some("cap-test-token-xyz".into()),
            v2,
            shutdown: Arc::new(Notify::new()),
        });

        for method in [
            "v2.cards.action",
            "outbox.decide",
            "memory.approve_soul_rule",
            "v2.heuristics.approve",
        ] {
            let missing = handle_rpc(&state, RpcRequest::new(1, method, json!({}))).await;
            assert_eq!(
                missing.error.as_ref().map(|e| e.code),
                Some(-32003),
                "{method} must reject missing cap_token"
            );
            let wrong = handle_rpc(
                &state,
                RpcRequest::new(2, method, json!({})).with_cap_token(Some("wrong".into())),
            )
            .await;
            assert_eq!(
                wrong.error.as_ref().map(|e| e.code),
                Some(-32003),
                "{method} must reject wrong cap_token"
            );
        }

        // Read-only RPC works without capability token.
        let list = handle_rpc(&state, RpcRequest::new(3, "v2.heuristics.list", json!({}))).await;
        assert!(list.error.is_none());

        // verify_cap reflects valid/invalid accurately.
        let bad_verify = handle_rpc(&state, RpcRequest::new(4, "system.verify_cap", json!({}))).await;
        assert_eq!(bad_verify.result.unwrap()["valid"], json!(false));
        let ok_verify = handle_rpc(
            &state,
            RpcRequest::new(5, "system.verify_cap", json!({}))
                .with_cap_token(Some("cap-test-token-xyz".into())),
        )
        .await;
        assert_eq!(ok_verify.result.unwrap()["valid"], json!(true));
    }

    #[tokio::test]
    async fn helm_fast_path_runs_active_heuristic_and_records_review_verdict_card() {
        if crate::heuristics::probe_runtime_binary(crate::heuristics::HeuristicRuntime::Node).is_none() {
            return;
        }
        let (_dir, repo) = init_temp_git_repo();
        let tmp = tempfile::tempdir().unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let v2 = Arc::new(
            crate::v2_rpc::V2Runtime::init(tmp.path(), tmp.path(), &tmp.path().join("ledger"))
                .unwrap(),
        );
        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(tmp.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(
                orca_acp::CompactionConfig::default(),
            )),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: tmp.path().join("ledger"),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [Arc::new(Semaphore::new(2)), Arc::new(Semaphore::new(2))],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(WarmAcpPool::default()),
            suspended_sessions: Arc::new(SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2,
            shutdown: Arc::new(Notify::new()),
        });
        state
            .core_db
            .upsert_project(&ProjectRecord {
                id: "proj-heur".into(),
                name: "demo-repo".into(),
                root_path: repo.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: Utc::now().timestamp_millis(),
            })
            .unwrap();

        let data_dir = state.v2.store.data_dir();
        let script = r#"
import fs from 'node:fs';
const d = JSON.parse(fs.readFileSync(0, 'utf8') || '{}');
console.log(JSON.stringify({ ok: true, summary: 'Extracted key from ' + d.prompt, details: ['0 tokens'] }));
"#;
        crate::heuristics::propose_heuristic(
            data_dir,
            None,
            "fast-audit",
            crate::heuristics::HeuristicRuntime::Node,
            "Fast audit solver",
            vec!["fast audit".into()],
            "global",
            Some(script),
            None,
        )
        .unwrap();
        crate::heuristics::compile_heuristic(data_dir, None, "fast-audit", None, false, data_dir).unwrap();
        crate::heuristics::approve_heuristic(data_dir, None, "fast-audit", "owner").unwrap();

        let res = handle_v2_helm_dispatch_live(
            &state,
            &json!({
                "project_id": "proj-heur",
                "prompt": "run fast audit now",
                "dispatch_mode": "direct",
            }),
        )
        .await
        .unwrap();
        assert_eq!(res["status"], "heuristic_fast_path");
        assert_eq!(res["card"]["card_type"], "review_verdict");
        assert!(res["heuristic"]["evidence"]
            .as_str()
            .unwrap()
            .starts_with("solver:fast-audit:v1:sha256:"));
    }

    #[tokio::test]
    async fn phase4_concurrency_gate_shortcut_bypass_and_route_execution() {
        // Non-serializing concurrency gate.
        assert!(should_use_project_main_session("direct", false, 1));
        assert!(!should_use_project_main_session("direct", false, 2));
        assert!(!should_use_project_main_session("direct", true, 1));
        assert!(!should_use_project_main_session("campaign_pilot", false, 1));

        // 0-latency shortcut bypass rules.
        assert!(!should_bypass_conversational_router(
            &json!({ "dispatch_mode": "direct" }),
            "what is the current status of the app?",
            None,
            false,
            &[],
            0,
        ));
        for prompt in ["/orca fix bug", "@ea summarize", "/ask check", "/jira ABC-1", "/tree arch", "/all prune"] {
            assert!(
                should_bypass_conversational_router(&json!({}), prompt, None, false, &[], 0),
                "expected bypass for {prompt}"
            );
        }
        assert!(should_bypass_conversational_router(
            &json!({ "explicit_shortcut": true }),
            "plain text",
            None,
            false,
            &[],
            0,
        ));
        assert!(should_bypass_conversational_router(&json!({}), "plain", Some("ea"), false, &[], 0));
        assert!(should_bypass_conversational_router(&json!({}), "plain", None, true, &[], 0));
        assert!(should_bypass_conversational_router(&json!({}), "plain", None, false, &["triage".into()], 0));
        assert!(should_bypass_conversational_router(&json!({}), "plain", None, false, &[], 1));

        // End-to-end execution of AnswerDirect, OpenMindTree, and RunHeuristic decisions.
        let tmp = tempfile::tempdir().unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let v2 = Arc::new(
            crate::v2_rpc::V2Runtime::init(tmp.path(), tmp.path(), &tmp.path().join("ledger"))
                .unwrap(),
        );
        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(tmp.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(
                orca_acp::CompactionConfig::default(),
            )),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: tmp.path().join("ledger"),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [Arc::new(Semaphore::new(2)), Arc::new(Semaphore::new(2))],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(WarmAcpPool::default()),
            suspended_sessions: Arc::new(SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2,
            shutdown: Arc::new(Notify::new()),
        });
        let proj = ProjectRecord {
            id: "proj-p4".into(),
            name: "orca-slim".into(),
            root_path: tmp.path().to_string_lossy().into_owned(),
            config: ProjectConfig::default(),
            updated_at: Utc::now().timestamp_millis(),
        };
        state.core_db.upsert_project(&proj).unwrap();

        let direct = execute_helm_route_decision(
            &state,
            &proj,
            &json!({}),
            "What shipped so far?",
            crate::first_mate::HelmRouteDecision::AnswerDirect {
                answer: "Phases 1-3 are shipped.".into(),
                citations: vec!["STATE.md".into()],
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(direct["status"], "answer_direct");
        assert_eq!(direct["run"]["lifecycle"], "sealed");
        assert_eq!(direct["card"]["card_type"], "review_verdict");

        let mt = execute_helm_route_decision(
            &state,
            &proj,
            &json!({}),
            "Compare caching strategies",
            crate::first_mate::HelmRouteDecision::OpenMindTree {
                title: "Caching strategies".into(),
                initial_branches: vec!["In-memory LRU".into(), "SQLite cache".into()],
                reason: "Multi-branch trade-off".into(),
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(mt["status"], "open_mindtree");
        let tree_id = mt["tree_id"].as_str().unwrap();
        let nodes = state.v2.store.list_mind_nodes(tree_id).unwrap();
        assert_eq!(nodes.len(), 3, "expected root + 2 initial decision branches");

        if crate::heuristics::probe_runtime_binary(crate::heuristics::HeuristicRuntime::Node).is_some() {
            let dd = state.v2.store.data_dir();
            let script = "import fs from 'node:fs'; console.log(JSON.stringify({ ok: true, summary: 'routed ok' }));";
            crate::heuristics::propose_heuristic(
                dd,
                None,
                "routed-check",
                crate::heuristics::HeuristicRuntime::Node,
                "Routed check",
                vec!["routed check".into()],
                "global",
                Some(script),
                None,
            )
            .unwrap();
            crate::heuristics::compile_heuristic(dd, None, "routed-check", None, false, dd).unwrap();
            crate::heuristics::approve_heuristic(dd, None, "routed-check", "owner").unwrap();

            let h_res = execute_helm_route_decision(
                &state,
                &proj,
                &json!({}),
                "check it",
                crate::first_mate::HelmRouteDecision::RunHeuristic {
                    slug: "routed-check".into(),
                    reason: "matched".into(),
                },
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(h_res["status"], "heuristic_fast_path");
            assert!(h_res["heuristic"]["evidence"]
                .as_str()
                .unwrap()
                .starts_with("solver:routed-check:v1:sha256:"));
        }
    }
}
