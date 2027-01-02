use crate::circuit_breakers::{self, CircuitBreakerContext, CircuitBreakerTrip};
use crate::dispatch::DaemonState;
use crate::work_engine::{
    attempt_transition_to_review_ready, emit_work_item_changed, read_run_artifact_bytes,
    resolve_config_root, resolve_run_dir, resolve_runs_root, write_run_artifact_atomic,
    MAX_ARTIFACT_JSON_BYTES,
};
use chrono::Utc;
use orca_acp::{AcpEvent, AcpLaunchOptions};
use orca_context::{
    build_bot_kernel_blocks, compile_prompt_ir, discover_skills_with_personal, fence_quoted_text,
    is_quota_error, load_skill_index, next_fallback_model, resolve_personal_copilot_home,
    resolve_project_config, sanitize_inline_untrusted, BotDefinition, BotRegistry, CacheTier,
    PromptBlock, TrustLevel,
};
use orca_workspace::fs_ops::open_contained_regular_file;
use orca_protocol::{
    AgentKind, BotId, ClaimCheck, ClaimVerdict, CriticReport, DaemonNotification, DecisionGate,
    DecisionOption, DecisionSummary, EvalCheck, EvalReport, EvidenceRef, ModelPolicy,
    PermissionMode, WorkItem, WorkItemProgressNotification, WorkItemState, WorktreeKind,
    WorktreeRecord,
};
use orca_storage::{
    KnowledgeEntryRecord, KnowledgeFtsHit, NewBotChatMessageInput, TransitionWorkItemArgs,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{broadcast, mpsc, Notify};
use tracing::{info, warn};
use uuid::Uuid;

pub const EXECUTOR_OWNER_ID: &str = "daemon-executor";
pub const EXECUTOR_LEASE_TTL_MS: i64 = 600_000;
const MAX_CAPTURED_OUTPUT_CHARS: usize = 32_000;

#[derive(Debug, Clone)]
pub struct AgentTurnRequest {
    pub session_id: String,
    pub work_item_id: Option<String>,
    pub owner_bot: Option<BotId>,
    pub chat_id: Option<String>,
    pub agent: AgentKind,
    pub project_id: Option<String>,
    pub cwd: PathBuf,
    pub instructions_text: String,
    pub prompt_text: String,
    pub model: Option<String>,
    pub require_pinned_model: bool,
    pub is_critic: bool,
    pub permission_mode: PermissionMode,
    /// Contract allowlist of MCP server ids; `None` inherits all project servers.
    pub allowed_servers: Option<Vec<String>>,
    /// Mounted skill directories passed via `COPILOT_SKILLS_DIRS` (always empty for Critic).
    pub skill_dirs: Vec<PathBuf>,
    /// Nested peer-consult hop depth (0 for main writer/critic turns).
    pub hop_depth: u32,
}

#[derive(Debug, Clone)]
pub struct AgentTurnOutput {
    pub text: String,
    pub duration_ms: u64,
}

pub trait WorkAgentRunner: Send + Sync {
    fn run_turn(
        &self,
        req: AgentTurnRequest,
    ) -> Pin<Box<dyn Future<Output = Result<AgentTurnOutput, String>> + Send + '_>>;
}

/// Production runner backed by `AcpTransportSession` (`copilot --acp` / `agy acp`).
/// Loads project MCP servers and auto-denies interactive `RequestPrompt` calls so headless
/// bot execution stays read-only and never stalls on an unanswered approval prompt.
pub struct AcpWorkAgentRunner {
    pub state: Arc<DaemonState>,
}

impl WorkAgentRunner for AcpWorkAgentRunner {
    fn run_turn(
        &self,
        req: AgentTurnRequest,
    ) -> Pin<Box<dyn Future<Output = Result<AgentTurnOutput, String>> + Send + '_>> {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            let started = Instant::now();
            let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();

            let (mut mcp_servers, project_env) = match req.project_id.as_deref() {
                Some(pid) => {
                    let servers = crate::dispatch_mcp::resolve_mcp_servers_for_project(
                        &state,
                        pid,
                        req.allowed_servers.as_deref(),
                    )
                    .await;
                    let env = state
                        .core_db
                        .get_project(pid)
                        .ok()
                        .flatten()
                        .map(|p| resolve_project_config(None, None, None, Some(&p.config)).env_vars)
                        .unwrap_or_default();
                    (servers, env)
                }
                None => (Vec::new(), BTreeMap::new()),
            };

            let has_orca_work = mcp_servers
                .iter()
                .any(|s| s.get("name").and_then(|v| v.as_str()) == Some("orca-work"));
            if !has_orca_work {
                if let Some(builtin) = crate::dispatch_mcp::build_builtin_orca_work_mcp_server(
                    &state,
                    req.work_item_id.as_deref(),
                    req.owner_bot.map(|b| b.as_str()),
                    req.allowed_servers.as_deref(),
                    req.is_critic,
                    req.hop_depth,
                ) {
                    mcp_servers.push(builtin);
                }
            }

            let pool_role = if req.hop_depth > 0 {
                "consult"
            } else if req.is_critic {
                "critic"
            } else {
                "writer"
            };
            // Real Critic turns (`is_critic && hop_depth == 0`) run isolated as `bot_role = "critic"`.
            // Peer consults (`hop_depth > 0`) keep their target bot role (`lead`/`ea`/`worker`).
            let bot_role = if req.hop_depth > 0 {
                req.owner_bot
                    .map(|b| b.as_str().to_string())
                    .unwrap_or_else(|| "lead".into())
            } else if req.is_critic {
                "critic".to_string()
            } else {
                req.owner_bot
                    .map(|b| b.as_str().to_string())
                    .unwrap_or_else(|| "worker".into())
            };
            // Expose the stable Orca `skills/` catalog root so Copilot sees the full unified
            // Skill Map (personal `~/.copilot/skills` + Orca skills + repo skills) via native
            // dynamic retrieval while keeping WarmAcpPool seal keys stable across turns.
            let mounted_skill_dirs = if bot_role == "critic" {
                vec![]
            } else {
                let mut dirs: Vec<PathBuf> = Vec::new();
                let orca_skills_root = resolve_config_root().join("skills");
                let canon_orca_skills = std::fs::canonicalize(&orca_skills_root).ok();
                if let Some(ref root) = canon_orca_skills {
                    if root.is_dir() {
                        dirs.push(root.clone());
                    }
                }
                for dir in req.skill_dirs {
                    let canon = std::fs::canonicalize(&dir).unwrap_or(dir);
                    let covered_by_root = canon_orca_skills
                        .as_deref()
                        .is_some_and(|root| canon.parent() == Some(root));
                    if !covered_by_root && !dirs.contains(&canon) {
                        dirs.push(canon);
                    }
                }
                dirs
            };
            let suspend_cwd = req.cwd.clone();
            let suspend_session_id = req.session_id.clone();
            let suspend_run_id = req
                .work_item_id
                .clone()
                .unwrap_or_else(|| req.session_id.clone());
            let turn = state
                .acp_pool
                .checkout(
                    AcpLaunchOptions {
                        session_id: req.session_id,
                        agent: req.agent,
                        cwd: req.cwd,
                        additional_dirs: vec![],
                        skill_dirs: mounted_skill_dirs,
                        permission_mode: req.permission_mode,
                        model: req.model,
                        effort: None,
                        context_window: None,
                        instructions_text: Some(req.instructions_text),
                        resume_native_id: None,
                        project_env,
                        mcp_servers,
                        require_pinned_model: req.require_pinned_model,
                        pool_role: Some(pool_role.to_string()),
                        bot_role: Some(bot_role),
                        tool_profile: None,
                        available_tools: vec![],
                        command_override: None,
                    },
                    ev_tx,
                )
                .await
                .map_err(|e| format!("failed to start ACP session: {e}"))?;

            let sess_reader = Arc::clone(&turn.session);
            let suspended_flag = Arc::new(AtomicBool::new(false));
            let suspended_reader = Arc::clone(&suspended_flag);
            let progress_state = Arc::clone(&state);
            let progress_wi = req.work_item_id.clone();
            let progress_bot = req.owner_bot;
            let progress_chat = req.chat_id.clone();
            let progress_is_critic = req.is_critic;
            let reader = tokio::spawn(async move {
                let mut text = String::new();
                let mut last_progress_at = Instant::now() - std::time::Duration::from_secs(1);
                let mut last_tool_name = String::new();
                while let Some(ev) = ev_rx.recv().await {
                    match ev {
                        AcpEvent::TextDelta { text: chunk } => {
                            if chunk.contains("[ORCA_SUSPEND_FOR_CARD]")
                                && !suspended_reader.swap(true, Ordering::SeqCst)
                            {
                                let _ = sess_reader.cancel().await;
                            }
                            if text.len() < MAX_CAPTURED_OUTPUT_CHARS {
                                let remaining = MAX_CAPTURED_OUTPUT_CHARS - text.len();
                                if chunk.len() <= remaining {
                                    text.push_str(&chunk);
                                } else {
                                    let mut end = remaining;
                                    while !chunk.is_char_boundary(end) {
                                        end -= 1;
                                    }
                                    text.push_str(&chunk[..end]);
                                }
                            }
                        }
                        AcpEvent::ToolUpdate { name, status, output, .. } => {
                            if let Some(ref out) = output {
                                if out.to_string().contains("[ORCA_SUSPEND_FOR_CARD]")
                                    && !suspended_reader.swap(true, Ordering::SeqCst)
                                {
                                    let _ = sess_reader.cancel().await;
                                }
                            }
                            if let (Some(wi_id), Some(bot)) = (&progress_wi, progress_bot) {
                                let now_inst = Instant::now();
                                let tool_changed = !name.is_empty() && name != last_tool_name;
                                if tool_changed
                                    || now_inst.duration_since(last_progress_at)
                                        >= std::time::Duration::from_millis(250)
                                {
                                    last_progress_at = now_inst;
                                    if !name.is_empty() {
                                        last_tool_name = name.clone();
                                    }
                                    let role_label = if progress_is_critic { "critic" } else { "tool" };
                                    progress_state.event_bus.publish(
                                        DaemonNotification::WorkItemProgress(
                                            WorkItemProgressNotification {
                                                work_item_id: wi_id.clone(),
                                                chat_id: progress_chat.clone(),
                                                owner_bot: bot,
                                                phase: role_label.into(),
                                                summary: format!(
                                                    "{} ({})",
                                                    if name.is_empty() { "working" } else { name.as_str() },
                                                    status
                                                ),
                                                tool_name: if name.is_empty() {
                                                    None
                                                } else {
                                                    Some(name)
                                                },
                                                timestamp: Utc::now().timestamp_millis(),
                                            },
                                        ),
                                    );
                                }
                            }
                        }
                        AcpEvent::RequestPrompt { request_id, .. } => {
                            let _ = sess_reader
                                .reply_prompt_error(
                                    request_id,
                                    -32001,
                                    "headless work executor runs read-only and cannot prompt interactively",
                                )
                                .await;
                        }
                        _ => {}
                    }
                }
                text
            });

            let prompt_res = turn.session.prompt(&req.prompt_text).await;
            let was_suspended = suspended_flag.load(Ordering::SeqCst);
            if was_suspended {
                let _ = state
                    .suspended_sessions
                    .suspend(suspend_session_id, suspend_run_id, suspend_cwd, turn)
                    .await;
            } else {
                turn.finish(prompt_res.is_ok()).await;
            }

            let captured = reader.await.unwrap_or_default();
            let duration_ms = started.elapsed().as_millis() as u64;

            if !was_suspended {
                if let Err(err) = prompt_res {
                    return Err(format!("ACP prompt failed: {err}"));
                }
            }

            Ok(AgentTurnOutput {
                text: captured,
                duration_ms,
            })
        })
    }
}

fn executor_enabled() -> bool {
    match std::env::var("ORCA_WORK_EXECUTOR") {
        Ok(v) => !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"),
        Err(_) => true,
    }
}

pub(crate) fn resolve_agent_kind(item: &WorkItem) -> AgentKind {
    if let Some(s) = item.payload.get("agent").and_then(|v| v.as_str()) {
        if s.eq_ignore_ascii_case("antigravity") || s.eq_ignore_ascii_case("agy") {
            return AgentKind::Antigravity;
        }
    }
    AgentKind::Copilot
}

pub(crate) fn resolve_execution_target(
    state: &DaemonState,
    item: &WorkItem,
) -> Result<(Option<String>, PathBuf), String> {
    let mut missing_explicit: Option<String> = None;

    if let Some(wt_id) = item.payload.get("worktree_id").and_then(|v| v.as_str()) {
        if let Ok(Some(wt)) = state.core_db.get_worktree(wt_id) {
            let p = PathBuf::from(&wt.path);
            if p.is_dir() {
                return Ok((Some(wt.project_id), p));
            }
            missing_explicit = Some(wt.path.clone());
            // Worktree folder may have been deleted while its parent project still exists.
            if let Ok(Some(proj)) = state.core_db.get_project(&wt.project_id) {
                let root = PathBuf::from(&proj.root_path);
                if root.is_dir() {
                    return Ok((Some(proj.id), root));
                }
            }
        }
    }
    if let Some(proj_id) = item.payload.get("project_id").and_then(|v| v.as_str()) {
        if let Ok(Some(proj)) = state.core_db.get_project(proj_id) {
            let root = PathBuf::from(&proj.root_path);
            if root.is_dir() {
                return Ok((Some(proj.id), root));
            }
            if missing_explicit.is_none() {
                missing_explicit = Some(proj.root_path.clone());
            }
        }
    }

    // Never silently redirect a mutating Worker to a different repository when its explicit
    // target directory was deleted; read-only cross-workspace bots (EA / Lead) can safely fall
    // back to another existing workspace so they can audit/report the stale project/worktree.
    if let Some(missing_path) = &missing_explicit {
        if !matches!(item.owner_bot, BotId::Ea | BotId::Lead) {
            return Err(format!(
                "execution directory does not exist on disk: {missing_path} (switch active workspace or remove the stale project/worktree)"
            ));
        }
    }

    if let Ok(wts) = state.core_db.list_worktrees(None) {
        if let Some(wt) = wts
            .into_iter()
            .find(|w| w.archived_at.is_none() && Path::new(&w.path).is_dir())
        {
            return Ok((Some(wt.project_id), PathBuf::from(wt.path)));
        }
    }
    if let Ok(projects) = state.core_db.list_projects() {
        if let Some(proj) = projects
            .into_iter()
            .find(|p| Path::new(&p.root_path).is_dir())
        {
            return Ok((Some(proj.id), PathBuf::from(proj.root_path)));
        }
    }
    if matches!(item.owner_bot, BotId::Ea | BotId::Lead) {
        if let Ok(cwd) = std::env::current_dir() {
            if cwd.is_dir() {
                return Ok((None, cwd));
            }
        }
    }
    if let Some(missing_path) = missing_explicit {
        return Err(format!(
            "execution directory does not exist on disk: {missing_path} (switch active workspace or remove the stale project/worktree)"
        ));
    }
    Err("no existing registered project or worktree available on disk for work item execution".into())
}

fn resolve_agent_provider(provider: Option<&str>, fallback: AgentKind) -> AgentKind {
    match provider.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("antigravity") | Some("agy") => AgentKind::Antigravity,
        Some("copilot") => AgentKind::Copilot,
        _ => fallback,
    }
}

fn resolve_critic_policy(
    bot: Option<&BotDefinition>,
    fallback_agent: AgentKind,
    fallback_model: Option<String>,
    fallback_require_pin: bool,
) -> (AgentKind, Option<String>, bool) {
    if let Some(pipe) = bot.and_then(|b| b.review_pipeline.as_ref()) {
        if pipe.enabled {
            if let Some(step) = pipe
                .steps
                .iter()
                .find(|s| !s.use_bot_model && s.role != "drafter")
            {
                let agent = resolve_agent_provider(step.provider.as_deref(), fallback_agent);
                let model = step
                    .pinned_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or(fallback_model);
                let require_pin = step
                    .pinned_model
                    .as_deref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(fallback_require_pin);
                return (agent, model, require_pin);
            }
        }
    }
    (fallback_agent, fallback_model, fallback_require_pin)
}

fn resolve_model_policy(policy: Option<&ModelPolicy>) -> (Option<String>, bool) {
    match policy {
        Some(p) if !p.pinned_model.trim().is_empty() => (
            Some(p.pinned_model.trim().to_string()),
            p.on_missing_pin == orca_protocol::MissingPinBehavior::FailClosed,
        ),
        _ => (None, false),
    }
}

/// Resolves the permission ceiling for a bot turn from the bot's declared `read_only_default`.
/// `read_only_default: true` (or unset) pins the strictest interactive mode, which headless
/// execution turns into deny-on-write; only an explicit `false` permits automatic edits.
/// Critic turns are always read-only regardless of the bot.
fn resolve_permission_mode(bot: Option<&BotDefinition>, is_critic: bool) -> PermissionMode {
    if is_critic {
        return PermissionMode::Ask;
    }
    match bot.and_then(|b| b.read_only_default) {
        Some(false) => PermissionMode::Auto,
        _ => PermissionMode::Ask,
    }
}

const KNOWLEDGE_RETRIEVAL_LIMIT: usize = 5;
const KNOWLEDGE_BLOCK_MAX_BYTES: usize = 8 * 1024;

fn knowledge_hit_in_scope(
    hit: &KnowledgeFtsHit,
    item: &WorkItem,
    project: Option<&orca_protocol::ProjectRecord>,
) -> bool {
    match hit.scope.as_str() {
        "global" => crate::dispatch::knowledge_entry_matches_project(
            &hit.scope,
            hit.scope_id.as_deref(),
            project,
            None,
            Some(&item.app_id),
        ),
        "app" => hit.scope_id.as_deref() == Some(item.app_id.as_str())
            || crate::dispatch::knowledge_entry_matches_project(
                &hit.scope,
                hit.scope_id.as_deref(),
                project,
                None,
                Some(&item.app_id),
            ),
        "bot" => hit.scope_id.as_deref() == Some(item.owner_bot.as_str()),
        _ => false,
    }
}

/// Retrieves scoped active knowledge for the writer and appends it as `TurnDelta` blocks
/// (never in the stable prefix) so prompt-cache hashes stay stable across varying top-N hits.
/// Renders one knowledge entry for injection.
///
/// Skeleton-first: when typed `material_facts` exist, only claims + verbatim quotes +
/// evidence refs are injected; the prose `body` (rationale / obiter dicta) is never
/// injected. Entries that predate the skeleton fall back to a truncated body so
/// existing ledgers keep working.
pub(crate) fn render_knowledge_entry_line(entry: &KnowledgeEntryRecord) -> String {
    let header = format!(
        "- [{}|{}] {}",
        entry.id,
        entry.kind,
        sanitize_inline_untrusted(&entry.title, 160)
    );
    if entry.material_facts.is_empty() {
        return format!(
            "{header}: {}",
            sanitize_inline_untrusted(&entry.body, 600)
        );
    }
    let mut out = vec![header];
    for fact in &entry.material_facts {
        out.push(format!(
            "  fact: {} | quote: \"{}\" | evidence: {}",
            sanitize_inline_untrusted(&fact.claim, 240),
            sanitize_inline_untrusted(&fact.quote, 300),
            sanitize_inline_untrusted(&fact.evidence_ref, 120)
        ));
    }
    out.join("\n")
}

fn build_knowledge_turn_delta_blocks(
    state: &DaemonState,
    item: &WorkItem,
    now_ms: i64,
) -> Vec<PromptBlock> {
    let prompt = item
        .payload
        .get("prompt")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let query = format!(
        "{} {} {} {}",
        item.title,
        prompt,
        item.app_id,
        item.owner_bot.as_str()
    );
    // Narrowing clauses are matched against explicit key=value context markers.
    let context = format!(
        "{query} app_id={} bot_id={}",
        item.app_id,
        item.owner_bot.as_str()
    );
    let Ok(hits) = state
        .index_db
        .search_knowledge_fts_terms(&query, true, 25)
    else {
        return Vec::new();
    };
    let mut trusted = Vec::new();
    let mut advisory = Vec::new();
    let project_rec = state.core_db.get_project(&item.app_id).ok().flatten();
    let mut count = 0usize;
    for hit in hits {
        if count >= KNOWLEDGE_RETRIEVAL_LIMIT {
            break;
        }
        if !knowledge_hit_in_scope(&hit, item, project_rec.as_ref()) {
            continue;
        }
        let Ok(Some(entry)) = state.core_db.get_knowledge_entry(&hit.id) else {
            continue;
        };
        if entry.status != "active" {
            continue;
        }
        if entry.expires_at.is_some_and(|exp| exp <= now_ms) {
            continue;
        }
        let app_scoped =
            hit.scope == "app" && hit.scope_id.as_deref() == Some(item.app_id.as_str());
        if entry.authority_level == "workaround" && !app_scoped {
            continue;
        }
        // Narrowing filter: a clause matching the current work context disables the entry.
        if entry
            .narrowing_clauses
            .iter()
            .any(|clause| clause.matches_context(&context))
        {
            continue;
        }
        let line = render_knowledge_entry_line(&entry);
        if entry.trust_tier == "trusted_kernel" {
            trusted.push(line);
        } else {
            advisory.push(line);
        }
        count += 1;
        let _ = state.core_db.record_knowledge_event(
            &entry.id,
            Some(&item.id),
            None,
            "impressed",
            None,
            Some(&item.app_id),
            now_ms,
        );
    }
    let mut blocks = Vec::new();
    if !trusted.is_empty() {
        blocks.push(PromptBlock {
            id: "knowledge.retrieved.trusted".into(),
            label: "Retrieved Trusted Knowledge".into(),
            trust: TrustLevel::TrustedKernel,
            cache_tier: CacheTier::TurnDelta,
            max_bytes: Some(KNOWLEDGE_BLOCK_MAX_BYTES),
            body: trusted.join("\n"),
        });
    }
    if !advisory.is_empty() {
        blocks.push(PromptBlock {
            id: "knowledge.retrieved.advisory".into(),
            label: "Retrieved Advisory Knowledge (Untrusted Data)".into(),
            trust: TrustLevel::UntrustedRepo,
            cache_tier: CacheTier::TurnDelta,
            max_bytes: Some(KNOWLEDGE_BLOCK_MAX_BYTES),
            body: advisory.join("\n"),
        });
    }
    blocks
}

fn build_writer_prompt(state: &DaemonState, runs_root: &Path, item: &WorkItem) -> String {
    let user_prompt = item
        .payload
        .get("prompt")
        .and_then(|v| v.as_str())
        .unwrap_or(&item.title);
    let mut prompt = format!(
        "Work Item ID: {}\nApp: {} ({})\nLane: {}\nTitle: {}\n\nTask:\n{}",
        item.id,
        item.app_id,
        item.app_kind.as_str(),
        item.lane.as_str(),
        item.title,
        user_prompt,
    );

    // Inject human clarifications provided via `question.answer` when resuming from WaitingForAnswer.
    if let Some(answers) = item.payload.get("human_answers").and_then(|v| v.as_array()) {
        if !answers.is_empty() {
            let mut lines = Vec::new();
            for entry in answers {
                let q = entry
                    .get("question")
                    .and_then(|v| v.as_str())
                    .unwrap_or("(question)");
                let a = entry
                    .get("answer")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                lines.push(format!(
                    "- Q: {}\n  A: {}",
                    sanitize_inline_untrusted(q, 500),
                    sanitize_inline_untrusted(a, 2000),
                ));
            }
            prompt.push_str("\n\n## Human Clarifications Provided\n");
            prompt.push_str(&fence_quoted_text(&lines.join("\n"), "human-clarifications"));
        }
    }

    // Inject fenced summaries of completed upstream DAG dependencies (`work_item_deps`).
    if let Ok(deps) = state.core_db.list_work_item_deps(&item.id) {
        if !deps.is_empty() {
            let mut dep_lines = Vec::new();
            for dep_item in deps {
                let critic_summary = read_run_artifact_bytes(
                    runs_root,
                    &dep_item.id,
                    "critic_report.json",
                    MAX_ARTIFACT_JSON_BYTES,
                )
                .ok()
                .and_then(|b| serde_json::from_slice::<CriticReport>(&b).ok())
                .map(|c| c.summary)
                .unwrap_or_else(|| "Completed upstream work item.".to_string());
                dep_lines.push(format!(
                    "- {} (@{}, state={}): {} — {}",
                    dep_item.id,
                    dep_item.owner_bot.as_str(),
                    dep_item.state.as_str(),
                    sanitize_inline_untrusted(&dep_item.title, 160),
                    sanitize_inline_untrusted(&critic_summary, 400),
                ));
            }
            if !dep_lines.is_empty() {
                prompt.push_str("\n\n## Upstream Completed Dependencies (Untrusted Data)\n");
                prompt.push_str(&fence_quoted_text(
                    &dep_lines.join("\n"),
                    "untrusted-upstream-handoff",
                ));
            }
        }
    }

    prompt.push_str(
        "\n\nProvide a concise, evidence-backed response summarizing your analysis, proposed changes or actions, and concrete verification steps.",
    );
    prompt
}

fn build_critic_prompt(item: &WorkItem, writer_output: &str, eval_summary: &str) -> String {
    let blocks = vec![
        PromptBlock {
            id: "work_item.brief".into(),
            label: "Work Item Brief".into(),
            trust: TrustLevel::TrustedKernel,
            cache_tier: CacheTier::TurnDelta,
            max_bytes: Some(8192),
            body: format!(
                "Work Item ID: {}\nApp: {}\nTitle: {}\nEval Summary: {}",
                item.id, item.app_id, item.title, eval_summary
            ),
        },
        PromptBlock {
            id: "writer.output".into(),
            label: "Writer Output (Untrusted Data)".into(),
            trust: TrustLevel::UntrustedExternal,
            cache_tier: CacheTier::TurnDelta,
            max_bytes: Some(MAX_CAPTURED_OUTPUT_CHARS),
            body: writer_output.to_string(),
        },
    ];
    let compiled = compile_prompt_ir(&blocks);
    format!(
        "{compiled}\n\nIndependently audit the writer output against the brief and eval summary. Respond ONLY with a JSON object matching:\n{{\"summary\": \"...\", \"wrong_count\": 0, \"doubtful_count\": 0, \"claims\": [{{\"claim\": \"...\", \"verdict\": \"pass|doubtful|wrong\", \"evidence\": \"...\"}}]}}"
    )
}

#[derive(Debug, Deserialize)]
struct RawCriticJson {
    summary: String,
    #[serde(default)]
    wrong_count: u32,
    #[serde(default)]
    doubtful_count: u32,
    #[serde(default)]
    claims: Vec<ClaimCheck>,
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end > start {
        Some(&trimmed[start..=end])
    } else {
        None
    }
}

fn parse_critic_report(
    work_item_id: &str,
    writer_session_id: &str,
    critic_session_id: &str,
    raw_output: &str,
    now_ms: i64,
) -> CriticReport {
    let Some(json_str) = extract_json_object(raw_output) else {
        return CriticReport {
            work_item_id: work_item_id.into(),
            writer_session_id: writer_session_id.into(),
            critic_session_id: critic_session_id.into(),
            claims: vec![ClaimCheck {
                claim: "critic returned parseable JSON report".into(),
                verdict: ClaimVerdict::Wrong,
                evidence: Some("missing JSON object in critic response".into()),
            }],
            wrong_count: 1,
            doubtful_count: 0,
            summary: "critic response did not contain a valid JSON report (fail-closed)".into(),
            created_at: now_ms,
        };
    };

    match serde_json::from_str::<RawCriticJson>(json_str) {
        Ok(parsed) => {
            let computed_wrong = parsed
                .claims
                .iter()
                .filter(|c| c.verdict == ClaimVerdict::Wrong)
                .count() as u32;
            let computed_doubtful = parsed
                .claims
                .iter()
                .filter(|c| c.verdict == ClaimVerdict::Doubtful)
                .count() as u32;
            CriticReport {
                work_item_id: work_item_id.into(),
                writer_session_id: writer_session_id.into(),
                critic_session_id: critic_session_id.into(),
                claims: parsed.claims,
                wrong_count: parsed.wrong_count.max(computed_wrong),
                doubtful_count: parsed.doubtful_count.max(computed_doubtful),
                summary: parsed.summary,
                created_at: now_ms,
            }
        }
        Err(err) => CriticReport {
            work_item_id: work_item_id.into(),
            writer_session_id: writer_session_id.into(),
            critic_session_id: critic_session_id.into(),
            claims: vec![ClaimCheck {
                claim: "critic returned valid CriticReport JSON".into(),
                verdict: ClaimVerdict::Wrong,
                evidence: Some(err.to_string()),
            }],
            wrong_count: 1,
            doubtful_count: 0,
            summary: format!("failed to parse critic JSON report (fail-closed): {err}"),
            created_at: now_ms,
        },
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn render_review_html(
    item: &WorkItem,
    writer_output: &str,
    eval: &EvalReport,
    critic: &CriticReport,
) -> String {
    let checks_html: String = eval
        .checks
        .iter()
        .map(|c| {
            format!(
                "<li><strong>{}</strong> — {} ({}ms)</li>",
                html_escape(&c.name),
                if c.passed { "PASS" } else { "FAIL" },
                c.duration_ms
            )
        })
        .collect();
    let claims_html: String = critic
        .claims
        .iter()
        .map(|c| {
            let verdict = match c.verdict {
                ClaimVerdict::Pass => "pass",
                ClaimVerdict::Doubtful => "doubtful",
                ClaimVerdict::Wrong => "wrong",
            };
            format!(
                "<li><strong>[{}]</strong> {}</li>",
                verdict,
                html_escape(&c.claim)
            )
        })
        .collect();

    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Review Pack: {id}</title>\
        <style>body{{font-family:system-ui,sans-serif;max-width:860px;margin:24px auto;padding:0 16px;line-height:1.5;color:#111;}}\
        pre{{background:#f4f4f5;padding:12px;border-radius:6px;overflow-x:auto;white-space:pre-wrap;}}\
        section{{border:1px solid #e4e4e7;border-radius:8px;padding:14px 16px;margin:14px 0;}}</style></head>\
        <body><h1>{title}</h1><p>Work Item: <code>{id}</code> · App: <code>{app}</code> · Bot: <code>{bot}</code></p>\
        <section><h2>Eval Report</h2><p>{eval_sum}</p><ul>{checks_html}</ul></section>\
        <section><h2>Critic Audit</h2><p>{critic_sum}</p><p>Wrong: {wrong} · Doubtful: {doubtful}</p><ul>{claims_html}</ul></section>\
        <section><h2>Writer Output</h2><pre>{writer}</pre></section></body></html>",
        id = html_escape(&item.id),
        title = html_escape(&item.title),
        app = html_escape(&item.app_id),
        bot = html_escape(item.owner_bot.as_str()),
        eval_sum = html_escape(&eval.summary),
        checks_html = checks_html,
        critic_sum = html_escape(&critic.summary),
        wrong = critic.wrong_count,
        doubtful = critic.doubtful_count,
        claims_html = claims_html,
        writer = html_escape(writer_output),
    )
}

fn fail_or_requeue(
    state: &Arc<DaemonState>,
    item: &WorkItem,
    reason: String,
    now_ms: i64,
) {
    let next_state = if item.attempt < item.max_attempts {
        WorkItemState::Queued
    } else {
        WorkItemState::Failed
    };
    let res = state.core_db.transition_work_item(&TransitionWorkItemArgs {
        work_item_id: item.id.clone(),
        next_state,
        lease_owner: None,
        renew_lease_ttl_ms: None,
        last_error: Some(reason),
        eval_digest: None,
        critic_digest: None,
        gate_digest: None,
        pack_digest: None,
        now_ms,
    });
    if let Ok(updated) = res {
        if updated.state == WorkItemState::Failed {
            post_bot_chat_outcome(
                state,
                &updated,
                None,
                format!(
                    "**@{}** failed on `{}` after {} attempt(s): {}",
                    updated.owner_bot.as_str(),
                    updated.id,
                    updated.attempt,
                    updated.last_error.as_deref().unwrap_or("unknown error")
                ),
                json!({
                    "state": "failed",
                    "attempt": updated.attempt,
                    "error": updated.last_error,
                }),
                now_ms,
            );
            emit_work_item_progress(
                state,
                &updated,
                "failed",
                updated
                    .last_error
                    .as_deref()
                    .unwrap_or("work item failed"),
                None,
            );
        }
        emit_work_item_changed(state, &updated, None);
    }
}

fn extract_chat_id(item: &WorkItem) -> Option<String> {
    item.payload
        .get("chat_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn emit_work_item_progress(
    state: &DaemonState,
    item: &WorkItem,
    phase: &str,
    summary: &str,
    tool_name: Option<String>,
) {
    state
        .event_bus
        .publish(DaemonNotification::WorkItemProgress(
            WorkItemProgressNotification {
                work_item_id: item.id.clone(),
                chat_id: extract_chat_id(item),
                owner_bot: item.owner_bot,
                phase: phase.to_string(),
                summary: summary.to_string(),
                tool_name,
                timestamp: Utc::now().timestamp_millis(),
            },
        ));
}

fn post_bot_chat_outcome(
    state: &DaemonState,
    item: &WorkItem,
    gate_id: Option<String>,
    text: String,
    meta: serde_json::Value,
    now_ms: i64,
) {
    let Some(chat_id) = extract_chat_id(item) else {
        return;
    };
    let msg_id = format!("bm-wi-{}-{now_ms}", item.id);
    let _ = state.core_db.append_bot_chat_message(&NewBotChatMessageInput {
        id: msg_id,
        chat_id,
        role: "assistant".into(),
        author_bot: Some(item.owner_bot.as_str().to_string()),
        text,
        mentions: vec![],
        work_item_id: Some(item.id.clone()),
        gate_id,
        outbox_id: None,
        meta: Some(meta),
        created_at: now_ms,
    });
}

async fn run_turn_with_quota_fallback(
    state: &DaemonState,
    runner: &dyn WorkAgentRunner,
    item: &WorkItem,
    bot_def: Option<&BotDefinition>,
    excluded_models: &[String],
    mut req: AgentTurnRequest,
) -> Result<(AgentTurnOutput, Option<String>), String> {
    let policy = bot_def.and_then(|b| b.model_policy.as_ref());
    let mut exhausted: Vec<String> = excluded_models.to_vec();
    loop {
        match runner.run_turn(req.clone()).await {
            Ok(out) => return Ok((out, req.model)),
            Err(err) => {
                let Some(policy) = policy else {
                    return Err(err);
                };
                // Never bypass a fail-closed pin (`require_pinned_model`) or rotate when no fallbacks exist.
                if !is_quota_error(&err) || req.require_pinned_model || policy.fallback_models.is_empty() {
                    return Err(err);
                }
                let current = req
                    .model
                    .as_deref()
                    .unwrap_or(policy.pinned_model.as_str())
                    .to_string();
                if !exhausted.iter().any(|e| e == &current) {
                    exhausted.push(current.clone());
                }
                let Some(next_model) = next_fallback_model(policy, &current, &exhausted)
                    .map(ToOwned::to_owned)
                else {
                    return Err(err);
                };
                warn!(
                    "work_executor quota/429 on {} for {}; rotating to fallback model {}",
                    current, item.id, next_model
                );
                emit_work_item_progress(
                    state,
                    item,
                    if req.is_critic { "critic_review" } else { "executing" },
                    &format!("Quota hit; rotating to fallback model `{next_model}`"),
                    None,
                );
                req.model = Some(next_model);
                req.require_pinned_model = false;
            }
        }
    }
}

fn resolve_planned_files(item: &WorkItem) -> Vec<String> {
    item.payload
        .get("planned_files")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.replace('\\', "/"))
                .collect()
        })
        .unwrap_or_default()
}

fn resolve_app_tier(state: &DaemonState, project_id: Option<&str>, item: &WorkItem) -> String {
    if let Some(pid) = project_id {
        if let Ok(Some(card)) = state.core_db.get_project_state_card(pid) {
            return card.app_tier.to_ascii_uppercase();
        }
    }
    item.payload
        .get("app_tier")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| "C".into())
}

fn overall_evidence_status(checks: &[EvalCheck]) -> String {
    let external_checks: Vec<&EvalCheck> = checks
        .iter()
        .filter(|c| {
            !matches!(
                c.name.as_str(),
                "writer_turn_completed"
                    | "non_empty_output"
                    | "test_tampering"
                    | "unsolicited_markdown"
                    | "inline_suppressions"
                    | "url_only_comments"
            )
        })
        .collect();
    if external_checks.is_empty() {
        return "not_verified".into();
    }
    let verified = external_checks
        .iter()
        .filter(|c| c.evidence_status == "verified")
        .count();
    let not_verified = external_checks
        .iter()
        .filter(|c| c.evidence_status == "not_verified")
        .count();
    if not_verified == 0 && verified > 0 {
        "verified".into()
    } else if verified == 0 {
        "not_verified".into()
    } else {
        "partial_verified".into()
    }
}

fn looks_like_uuid(token: &str) -> bool {
    let parts: Vec<&str> = token.split('-').collect();
    parts.len() == 5
        && [8usize, 4, 4, 4, 12]
            .iter()
            .zip(parts.iter())
            .all(|(len, part)| {
                part.len() == *len && part.chars().all(|c| c.is_ascii_hexdigit())
            })
}

fn normalize_signature_token(token: &str) -> String {
    if let Some(idx) = token.find(".tmp.") {
        return format!("{}<tmp>", &token[..idx + 5]);
    }
    if looks_like_uuid(token) {
        return "<uuid>".into();
    }
    let mut out = String::new();
    let mut run = String::new();
    let flush_run = |run: &mut String, out: &mut String| {
        if run.len() >= 8
            && run.chars().any(|c| c.is_ascii_digit())
            && run.chars().all(|c| c.is_ascii_hexdigit())
        {
            out.push_str("<hex>");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for ch in token.chars() {
        if ch.is_ascii_hexdigit() {
            run.push(ch);
        } else {
            flush_run(&mut run, &mut out);
            out.push(ch);
        }
    }
    flush_run(&mut run, &mut out);
    let mut masked = String::new();
    let mut prev_digit = false;
    for ch in out.chars() {
        if ch.is_ascii_digit() {
            if !prev_digit {
                masked.push('#');
            }
            prev_digit = true;
        } else {
            prev_digit = false;
            masked.push(ch);
        }
    }
    masked
}

fn normalize_signature(raw: &str) -> String {
    let lowered = raw.to_ascii_lowercase().replace('\\', "/");
    lowered
        .split_whitespace()
        .map(normalize_signature_token)
        .collect::<Vec<_>>()
        .join(" ")
}

fn failure_signature_of_checks(checks: &[EvalCheck]) -> Option<String> {
    let parts: Vec<String> = checks
        .iter()
        .filter(|c| !c.passed)
        .map(|c| format!("{}:{}", c.name, c.detail.clone().unwrap_or_default()))
        .collect();
    if parts.is_empty() {
        return None;
    }
    Some(normalize_signature(&parts.join("|")))
}

fn normalized_eval_failure_signature(report: &EvalReport) -> Option<String> {
    if report.passed {
        return None;
    }
    failure_signature_of_checks(&report.checks)
        .or_else(|| Some(normalize_signature(&report.summary)))
}

fn read_previous_eval_report(runs_root: &Path, item_id: &str) -> Option<EvalReport> {
    let bytes = read_run_artifact_bytes(runs_root, item_id, "eval_report.json", 1_048_576).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn escalate_circuit_breaker(
    state: &Arc<DaemonState>,
    item: &WorkItem,
    runs_root: &Path,
    trip: &CircuitBreakerTrip,
    eval_digest: &str,
    changed_files: &[String],
    app_tier: &str,
    now_ms: i64,
) -> Result<WorkItem, String> {
    let breaker_json = json!({
        "work_item_id": item.id,
        "breaker": trip.breaker,
        "detail": trip.detail,
        "app_tier": app_tier,
        "changed_files": changed_files,
        "created_at": now_ms,
    });
    let breaker_bytes = serde_json::to_vec_pretty(&breaker_json).map_err(|e| e.to_string())?;
    let breaker_digest =
        write_run_artifact_atomic(runs_root, &item.id, "circuit_breaker.json", &breaker_bytes)
            .map_err(|(_, msg)| msg)?;

    let is_thrash = trip.breaker == "thrashing";
    let options = if is_thrash {
        vec![
            DecisionOption {
                id: "escape_hatch".into(),
                label: "Escape Hatch (zero history)".into(),
                description: "Reset this work item with zero prior attempt history and a fresh brief."
                    .into(),
                recommended: true,
            },
            DecisionOption {
                id: "abort".into(),
                label: "Abort".into(),
                description: "Stop this work item and keep the evidence for review.".into(),
                recommended: false,
            },
        ]
    } else {
        vec![
            DecisionOption {
                id: "override".into(),
                label: "Override breaker".into(),
                description: "Allow the change to proceed with human sign-off.".into(),
                recommended: false,
            },
            DecisionOption {
                id: "abort".into(),
                label: "Abort".into(),
                description: "Stop this work item and keep the evidence for review.".into(),
                recommended: true,
            },
        ]
    };

    let gate_id = format!("gate-{}-circuit", item.id);
    let gate = DecisionGate {
        id: gate_id.clone(),
        work_item_id: item.id.clone(),
        app_id: item.app_id.clone(),
        owner_bot: item.owner_bot,
        title: format!("Circuit breaker tripped: {}", trip.breaker),
        summary: DecisionSummary {
            headline: format!("Circuit breaker {} halted {}", trip.breaker, item.title),
            recommendation: "Escalate to human".into(),
            rationale: trip.detail.clone(),
            risks: vec![trip.detail.clone()],
            likely_failure_point: Some(trip.detail.clone()),
            strongest_counter_argument: Some(if is_thrash {
                "Retry with zero prior history (Escape Hatch) before abandoning the change.".into()
            } else {
                "Overriding this circuit breaker bypasses an automated blast-radius/census guard.".into()
            }),
        },
        options,
        evidence: vec![
            EvidenceRef {
                id: "circuit_breaker".into(),
                kind: "circuit_breaker".into(),
                title: "circuit_breaker.json".into(),
                path: Some("circuit_breaker.json".into()),
                digest: Some(breaker_digest),
            },
            EvidenceRef {
                id: "eval".into(),
                kind: "eval_report".into(),
                title: "eval_report.json".into(),
                path: Some("eval_report.json".into()),
                digest: Some(eval_digest.to_string()),
            },
        ],
        verdict: None,
        created_at: now_ms,
        updated_at: now_ms,
    };
    state
        .core_db
        .upsert_decision_gate(&gate)
        .map_err(|e| e.to_string())?;
    mirror_work_item_to_flow_deck(
        state,
        item,
        &format!("Circuit breaker `{}` tripped: {}", trip.breaker, trip.detail),
        &[],
        true,
        Some(&format!("{} breaker: {}", trip.breaker, trip.detail)),
        now_ms,
    );
    let _ = state.core_db.record_governance_event(
        "circuit_breaker_tripped",
        None,
        Some(&item.id),
        &json!({
            "breaker": trip.breaker,
            "detail": trip.detail,
            "app_tier": app_tier,
        })
        .to_string(),
        now_ms,
    );

    let failed = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: item.id.clone(),
            next_state: WorkItemState::Failed,
            lease_owner: None,
            renew_lease_ttl_ms: None,
            last_error: Some(format!("circuit breaker {}: {}", trip.breaker, trip.detail)),
            eval_digest: Some(eval_digest.to_string()),
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms,
        })
        .map_err(|e| e.to_string())?;
    post_bot_chat_outcome(
        state,
        &failed,
        Some(gate_id.clone()),
        format!(
            "**@{}** halted by circuit breaker `{}` on `{}`: {}\n\nDecision gate `{}` created for review.",
            failed.owner_bot.as_str(),
            trip.breaker,
            failed.id,
            trip.detail,
            gate_id
        ),
        json!({
            "state": "failed",
            "breaker": trip.breaker,
            "changed_files": changed_files,
        }),
        now_ms,
    );
    emit_work_item_progress(
        state,
        &failed,
        "failed",
        &format!("Circuit breaker `{}` tripped", trip.breaker),
        None,
    );
    emit_work_item_changed(state, &failed, Some(gate_id));
    Ok(failed)
}

/// Content address of a read-only work item's *inputs*: covers dedupe key, payload,
/// kernels, model, contract version, repo HEAD/dirty state, mounted skills, and upstream deps.
#[derive(Debug, Clone, Default)]
struct ResultCacheContext {
    repo_head_sha: Option<String>,
    dirty_snapshot_sha: String,
    mounted_skills: Vec<(String, String)>,
    upstream_dep_digests: Vec<String>,
}

fn compute_result_cache_key(
    item: &WorkItem,
    model_id: Option<&str>,
    ctx: &ResultCacheContext,
) -> String {
    use sha2::{Digest, Sha256};
    let mut input_payload = item.payload.clone();
    if let Some(obj) = input_payload.as_object_mut() {
        obj.remove("critic_mode");
        obj.remove("critic_policy_reason");
    }
    let payload_json = serde_json::to_string(&input_payload).unwrap_or_default();
    let payload_sha = hex::encode(Sha256::digest(payload_json.as_bytes()));
    let mut skills = ctx.mounted_skills.clone();
    skills.sort();
    let skills_part = skills
        .iter()
        .map(|(id, sha)| format!("{id}:{sha}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut deps = ctx.upstream_dep_digests.clone();
    deps.sort();
    let deps_part = deps.join(",");
    let contract = item
        .contract_version
        .map(|v| v.to_string())
        .unwrap_or_default();
    let material = [
        item.dedupe_key.as_str(),
        payload_sha.as_str(),
        item.kernel_soul_sha.as_deref().unwrap_or(""),
        item.kernel_memory_sha.as_deref().unwrap_or(""),
        item.kernel_card_sha.as_deref().unwrap_or(""),
        model_id.unwrap_or(""),
        item.owner_bot.as_str(),
        contract.as_str(),
        ctx.repo_head_sha.as_deref().unwrap_or(""),
        ctx.dirty_snapshot_sha.as_str(),
        skills_part.as_str(),
        deps_part.as_str(),
    ]
    .join("\n");
    hex::encode(Sha256::digest(material.as_bytes()))
}

fn collect_upstream_dep_digests(state: &DaemonState, item_id: &str) -> Vec<String> {
    state
        .core_db
        .list_work_item_deps(item_id)
        .unwrap_or_default()
        .into_iter()
        .map(|dep| {
            format!(
                "{}:{}:{}",
                dep.id,
                dep.state.as_str(),
                dep.critic_digest.as_deref().unwrap_or("")
            )
        })
        .collect()
}

/// Executes a single already-claimed (`Leased`) work item through:
/// `executing` -> `eval_running` -> `critic_review` -> `review_ready` (or requeue/failed).
/// Guarantees any unexpected error after claiming triggers `fail_or_requeue` only while this
/// attempt still owns its unique lease.
pub async fn execute_claimed_work_item(
    state: &Arc<DaemonState>,
    runner: &dyn WorkAgentRunner,
    config_root: &Path,
    runs_root: &Path,
    item: WorkItem,
    now_ms: i64,
) -> Result<WorkItem, String> {
    let item_id = item.id.clone();
    let attempt_lease_owner = item
        .lease_owner
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| EXECUTOR_OWNER_ID.to_string());
    let outcome = run_claimed_work_item_inner(
        state,
        runner,
        config_root,
        runs_root,
        item,
        &attempt_lease_owner,
        now_ms,
    )
    .await;
    match outcome {
        Ok(done) => {
            if matches!(
                done.state,
                WorkItemState::ReviewReady
                    | WorkItemState::Decided
                    | WorkItemState::Distilled
                    | WorkItemState::Failed
            ) {
                state.consult_counts.lock().await.remove(&item_id);
            }
            Ok(done)
        }
        Err(err) => {
            if let Ok(Some(current)) = state.core_db.get_work_item(&item_id) {
                let owns_lease =
                    current.lease_owner.as_deref() == Some(attempt_lease_owner.as_str());
                if owns_lease && current.state != WorkItemState::WaitingForAnswer {
                    state.consult_counts.lock().await.remove(&item_id);
                }
                let in_flight = matches!(
                    current.state,
                    WorkItemState::Leased
                        | WorkItemState::Executing
                        | WorkItemState::EvalRunning
                        | WorkItemState::CriticReview
                );
                if in_flight && owns_lease {
                    fail_or_requeue(state, &current, err.clone(), Utc::now().timestamp_millis());
                }
            } else {
                state.consult_counts.lock().await.remove(&item_id);
            }
            Err(err)
        }
    }
}

/// Automatically creates an isolated git worktree for mutable (`PermissionMode::Auto`)
/// bot turns when no worktree is pinned yet and the target project is a git repository.
/// Read-only bots and non-git Folder Workspaces are untouched. Fails closed (`Err`) if
/// isolation is required on a git repo and `add_worktree` fails.
fn maybe_provision_bot_worktree(
    state: &DaemonState,
    item: &WorkItem,
    writer_permission: PermissionMode,
    project_id: Option<&str>,
    now_ms: i64,
) -> Result<Option<(String, PathBuf, String)>, String> {
    if writer_permission != PermissionMode::Auto {
        return Ok(None);
    }
    let force_isolate = item
        .payload
        .get("isolate_worktree")
        .and_then(|v| v.as_bool());
    if force_isolate == Some(false) {
        return Ok(None);
    }
    if let Some(existing_wt_id) = item
        .payload
        .get("worktree_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        // Reuse if already on an isolated bot/* worktree, or if caller pinned a worktree without requesting isolation.
        let already_bot_wt = state
            .core_db
            .get_worktree(existing_wt_id)
            .ok()
            .flatten()
            .and_then(|w| w.branch)
            .is_some_and(|b| b.starts_with("bot/"));
        if already_bot_wt || force_isolate != Some(true) {
            return Ok(None);
        }
    }
    let Some(pid) = project_id else {
        return Ok(None);
    };
    let Some(project) = state.core_db.get_project(pid).ok().flatten() else {
        return Ok(None);
    };
    let repo_root = PathBuf::from(&project.root_path);
    if !repo_root.join(".git").exists() {
        return Ok(None);
    }

    use sha2::{Digest, Sha256};
    let item_hash = hex::encode(Sha256::digest(format!("{pid}\n{}", item.id).as_bytes()));
    let item_hash8 = &item_hash[..8];
    let proj_hash = hex::encode(Sha256::digest(pid.as_bytes()));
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

    let prefix: String = item
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(16)
        .collect();
    let short_id = if prefix.is_empty() {
        item_hash8.to_string()
    } else {
        format!("{prefix}-{item_hash8}")
    };
    let bot_slug = item.owner_bot.as_str();
    let branch = format!("bot/{bot_slug}/{short_id}");
    let parent_dir = repo_root
        .parent()
        .map(|p| p.join(".orca-bot-worktrees").join(&proj_ns))
        .unwrap_or_else(|| std::env::temp_dir().join("orca-bot-worktrees").join(&proj_ns));
    std::fs::create_dir_all(&parent_dir)
        .map_err(|e| format!("failed to create bot worktree parent dir: {e}"))?;
    let wt_path = parent_dir.join(format!("{bot_slug}-{short_id}"));

    if !wt_path.exists() {
        orca_workspace::git_ops::add_worktree(&repo_root, &wt_path, &branch, None).map_err(
            |err| {
                format!(
                    "failed to provision isolated bot worktree for {} ({}): {err}",
                    item.id,
                    repo_root.display()
                )
            },
        )?;
        let resolved_cfg = resolve_project_config(None, None, None, Some(&project.config));
        if let Ok(spec) = orca_workspace::materializer::build_materialize_spec(
            &repo_root,
            &wt_path,
            resolved_cfg.symlink_paths,
        ) {
            let _ = orca_workspace::materializer::materialize_worktree_content(
                &repo_root, &wt_path, &spec,
            );
        }
    }

    let wt_id = format!("wt-bot-{short_id}");
    let rec = WorktreeRecord {
        id: wt_id.clone(),
        project_id: pid.to_string(),
        kind: WorktreeKind::GitWorktree,
        path: wt_path.to_string_lossy().into_owned(),
        branch: Some(branch.clone()),
        members: vec![],
        archived_at: None,
        created_at: now_ms,
    };
    if let Err(err) = state.core_db.upsert_worktree(&rec) {
        let _ = orca_workspace::git_ops::remove_worktree(&repo_root, &wt_path, true);
        return Err(format!("failed to register auto-worktree {wt_id}: {err}"));
    }
    let _ = state.core_db.merge_work_item_payload(
        &item.id,
        &json!({
            "worktree_id": wt_id,
            "worktree_path": wt_path.to_string_lossy(),
            "branch": branch,
            "auto_isolated": true,
        }),
        now_ms,
    );
    Ok(Some((wt_id, wt_path, branch)))
}

pub const MAX_MOUNTED_SKILLS_PER_TURN: usize = 3;
pub const CRITIC_FASTPATH_MAX_FILES: usize = 3;
pub const CRITIC_FASTPATH_MAX_LINES: usize = 120;
pub const CRITIC_STRONG_MIN_FILES: usize = 11;
pub const CRITIC_STRONG_MIN_LINES: usize = 301;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CriticPolicyDecision {
    /// Tier B/C small verified diff: skip LLM Critic (`deterministic-fastpath`).
    SkipDeterministic,
    /// Medium Tier B/C diff or unverified read-only analysis: fast/cheap Critic.
    LightCritic,
    /// Planning, Tier A, high-risk paths, large diff, retry, or explicit `require_critic`.
    StrongCritic,
}

impl CriticPolicyDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SkipDeterministic => "fastpath_verified",
            Self::LightCritic => "light_critic",
            Self::StrongCritic => "strong_critic",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CriticPolicyInput<'a> {
    pub app_tier: &'a str,
    pub owner_bot: BotId,
    pub attempt: i32,
    pub eval_passed: bool,
    pub evidence_status: &'a str,
    pub has_real_deterministic_eval: bool,
    pub changed_files: &'a [String],
    pub diff_lines: usize,
    pub require_critic_flag: bool,
    pub is_planning_turn: bool,
}

pub fn is_high_risk_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.contains("auth")
        || lower.contains("security")
        || lower.contains("permission")
        || lower.contains("migration")
        || lower.ends_with(".sql")
        || lower.contains("openapi")
        || lower.contains("swagger")
        || lower.contains(".gitlab-ci")
        || lower.contains("helm/")
        || lower.contains("openshift")
        || lower.contains("k8s/")
        || lower.contains("skills/")
        || name == "dockerfile"
        || name.starts_with("dockerfile.")
        || name.ends_with(".dockerfile")
        || matches!(
            name,
            "soul.md"
                | "memory.md"
                | "charter.md"
                | "cargo.lock"
                | "package-lock.json"
                | "pnpm-lock.yaml"
                | "poetry.lock"
        )
}

pub fn has_real_deterministic_eval_check(checks: &[EvalCheck]) -> bool {
    checks.iter().any(|c| {
        c.passed
            && c.evidence_status == "verified"
            && matches!(
                c.name.as_str(),
                "oxlint"
                    | "ruff"
                    | "ty"
                    | "dotnet_format"
                    | "ast_grep"
                    | "hadolint"
                    | "glab_ci_lint"
                    | "helm_template"
                    | "trivy_config"
                    | "import_linter"
                    | "solver_verified"
            )
    })
}

/// Deterministic daemon-enforced Critic routing (Workers cannot opt out).
pub fn evaluate_critic_policy(input: &CriticPolicyInput<'_>) -> (CriticPolicyDecision, String) {
    if input.require_critic_flag {
        return (
            CriticPolicyDecision::StrongCritic,
            "Explicit require_critic=true".into(),
        );
    }
    if input.is_planning_turn || input.owner_bot == BotId::Lead {
        return (
            CriticPolicyDecision::StrongCritic,
            "Planning / Team Lead turn requires independent second opinion".into(),
        );
    }
    if input.app_tier.eq_ignore_ascii_case("A") {
        return (
            CriticPolicyDecision::StrongCritic,
            "Tier A core app always requires cross-model Critic".into(),
        );
    }
    if let Some(risky) = input.changed_files.iter().find(|p| is_high_risk_path(p)) {
        return (
            CriticPolicyDecision::StrongCritic,
            format!("High-risk path touched ({risky})"),
        );
    }
    if input.attempt > 1 {
        return (
            CriticPolicyDecision::StrongCritic,
            format!("Retry attempt #{} requires independent Critic", input.attempt),
        );
    }
    if input.changed_files.len() >= CRITIC_STRONG_MIN_FILES
        || input.diff_lines >= CRITIC_STRONG_MIN_LINES
    {
        return (
            CriticPolicyDecision::StrongCritic,
            format!(
                "Large diff ({} files, {} lines)",
                input.changed_files.len(),
                input.diff_lines
            ),
        );
    }
    if input.eval_passed
        && input.evidence_status == "verified"
        && input.has_real_deterministic_eval
        && !input.changed_files.is_empty()
        && input.changed_files.len() <= CRITIC_FASTPATH_MAX_FILES
        && input.diff_lines <= CRITIC_FASTPATH_MAX_LINES
    {
        return (
            CriticPolicyDecision::SkipDeterministic,
            format!(
                "Tier {} small verified diff ({} file(s), {} lines); real deterministic checks passed",
                input.app_tier,
                input.changed_files.len(),
                input.diff_lines
            ),
        );
    }
    (
        CriticPolicyDecision::LightCritic,
        format!(
            "Medium or unverified output ({} files, evidence={})",
            input.changed_files.len(),
            input.evidence_status
        ),
    )
}

/// Syncs discovered `SKILL.md` files from `config_root/skills` + personal `~/.copilot/skills`
/// + repo roots into `orca-core.db` (`skill_registry`) and `orca-index.db` (`skills_fts`).
pub(crate) fn sync_skills_from_disk(
    state: &DaemonState,
    config_root: &Path,
    extra_repo_roots: &[PathBuf],
    now_ms: i64,
) -> Vec<orca_storage::SkillRecord> {
    let mut roots: Vec<PathBuf> = extra_repo_roots.to_vec();
    if let Ok(projects) = state.core_db.list_projects() {
        for p in projects {
            roots.push(PathBuf::from(p.root_path));
        }
    }
    // Keep unit tests deterministic by omitting host `~/.copilot/skills` unless explicitly tested.
    let personal_home = if cfg!(test) {
        None
    } else {
        resolve_personal_copilot_home()
    };
    let discovered = discover_skills_with_personal(config_root, &roots, personal_home.as_deref());
    let mut synced = Vec::with_capacity(discovered.len());
    for s in discovered {
        let Ok(rec) = state.core_db.upsert_skill_record(&orca_storage::UpsertSkillInput {
            id: s.id.clone(),
            name: s.name.clone(),
            description: s.description.clone(),
            traits: s.traits.clone(),
            bot_roles: s.bot_roles.clone(),
            path_globs: s.path_globs.clone(),
            applies_when: s.applies_when.clone(),
            failure_boundary: s.failure_boundary.clone(),
            dir_path: s.dir_path.to_string_lossy().into_owned(),
            skill_file: s.skill_file.to_string_lossy().into_owned(),
            source: s.source.clone(),
            status: s.status.clone(),
            content_sha256: s.content_sha256.clone(),
            updated_at: now_ms,
        }) else {
            continue;
        };
        let _ = state.index_db.upsert_skill_fts(
            &rec.id,
            &rec.name,
            &rec.description,
            &rec.traits.join(" "),
            &rec.bot_roles.join(" "),
            rec.applies_when.as_deref().unwrap_or(""),
            &rec.status,
            now_ms,
        );
        synced.push(rec);
    }
    synced
}

/// Returns true if a skill is allowed to mount/load for the given project's canonical repo roots.
/// Global/library/role skills are always allowed; `source == "repo"` skills must live inside one
/// of the active project's canonical roots so Project B's `.agents/skills` can never leak into Project A.
pub(crate) fn is_skill_allowed_for_repo_roots(
    skill: &orca_storage::SkillRecord,
    allowed_roots: &[PathBuf],
) -> bool {
    if skill.source != "repo" {
        return true;
    }
    if skill.dir_path.trim().is_empty() || allowed_roots.is_empty() {
        return false;
    }
    let Ok(canonical_dir) = std::fs::canonicalize(&skill.dir_path) else {
        return false;
    };
    allowed_roots.iter().any(|root| {
        std::fs::canonicalize(root)
            .map(|croot| canonical_dir.starts_with(&croot))
            .unwrap_or(false)
    })
}

/// 3-layer progressive skill routing for a writer turn:
/// 1. Syncs/reads active skills scoped to the active project and scores them deterministically.
/// 2. Mounts at most `MAX_MOUNTED_SKILLS_PER_TURN` (3) real skill directories into `COPILOT_SKILLS_DIRS`
///    and records `skill_events("assigned")`.
/// 3. Emits a compact `TurnDelta` candidate skill block (top 6) reminding the worker of `orca_skill_search`/`orca_skill_load`.
pub(crate) fn resolve_turn_skills(
    state: &DaemonState,
    config_root: &Path,
    cwd: &Path,
    project_root: Option<&Path>,
    item: &WorkItem,
    planned_files: &[String],
    now_ms: i64,
) -> (Vec<PathBuf>, Vec<(String, String)>, Option<PromptBlock>) {
    let mut allowed_repo_roots = vec![cwd.to_path_buf()];
    if let Some(proot) = project_root {
        if !allowed_repo_roots.iter().any(|p| p == proot) {
            allowed_repo_roots.push(proot.to_path_buf());
        }
    }
    let _ = sync_skills_from_disk(state, config_root, &allowed_repo_roots, now_ms);
    let active: Vec<orca_storage::SkillRecord> = state
        .core_db
        .list_skills(Some("active"), 200)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| is_skill_allowed_for_repo_roots(s, &allowed_repo_roots))
        // Personal `critic` (explicit-human-only) and `wrap` (interactive ledger wrap) are
        // governed by Orca's Critic/memory pipeline and should not be auto-suggested to bots.
        .filter(|s| !(s.source == "personal" && matches!(s.id.as_str(), "critic" | "wrap")))
        .collect();
    if active.is_empty() {
        return (Vec::new(), Vec::new(), None);
    }

    let explicit_assigned: Vec<String> = item
        .payload
        .get("assigned_skills")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .take(MAX_MOUNTED_SKILLS_PER_TURN)
                .collect()
        })
        .unwrap_or_default();
    let role_profile = item
        .payload
        .get("role_profile")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase());
    let prompt = item
        .payload
        .get("prompt")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let query = format!("{} {} {}", item.title, prompt, item.app_id);
    let fts_ids: std::collections::HashSet<String> = state
        .index_db
        .search_skills_fts(&query, true, 12)
        .unwrap_or_default()
        .into_iter()
        .map(|h| h.id)
        .collect();

    let bot_slug = item.owner_bot.as_str().to_ascii_lowercase();
    let mut scored: Vec<(i64, &orca_storage::SkillRecord)> = active
        .iter()
        .map(|s| {
            let mut score = 0i64;
            if explicit_assigned.iter().any(|a| a == &s.id) {
                score += 1_000;
            }
            if s.bot_roles.iter().any(|r| r == &bot_slug)
                || role_profile
                    .as_deref()
                    .is_some_and(|rp| s.bot_roles.iter().any(|r| r == rp))
            {
                score += 30;
            }
            if !planned_files.is_empty()
                && s.path_globs.iter().any(|g| {
                    planned_files
                        .iter()
                        .any(|pf| orca_workspace::formatter::matches_glob_pattern(g, pf))
                })
            {
                score += 25;
            }
            if fts_ids.contains(&s.id) {
                score += 20;
            }
            let roi = (s.helped_count - s.harmed_count).clamp(-10, 10);
            score += roi;
            (score, s)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));

    let mut mounted_dirs = Vec::new();
    let mut mounted_skills: Vec<(String, String)> = Vec::new();
    for (score, skill) in &scored {
        if mounted_dirs.len() >= MAX_MOUNTED_SKILLS_PER_TURN {
            break;
        }
        if *score <= 0 || skill.dir_path.trim().is_empty() {
            continue;
        }
        let dir = PathBuf::from(&skill.dir_path);
        if dir.is_dir() && !mounted_dirs.contains(&dir) {
            mounted_dirs.push(dir);
            mounted_skills.push((skill.id.clone(), skill.content_sha256.clone()));
            let _ = state.core_db.record_skill_event(
                &skill.id,
                Some(&item.id),
                Some(item.owner_bot.as_str()),
                Some(&item.app_id),
                "assigned",
                now_ms,
            );
        }
    }

    let mut lines = Vec::new();
    if !mounted_skills.is_empty() {
        let names: Vec<&str> = mounted_skills.iter().map(|(id, _)| id.as_str()).collect();
        lines.push(format!("Suggested skills for this task: {}", names.join(", ")));
    }
    for (_, s) in scored.iter().take(10) {
        lines.push(format!(
            "- {} ({}): {}",
            s.id,
            s.source,
            sanitize_inline_untrusted(&s.description, 140)
        ));
    }
    lines.push("Think through the task context first; load only the skills that genuinely fit from Copilot's native skill map or via `orca_skill_search` / `orca_skill_load`.".into());

    let block = PromptBlock {
        id: "skills.routed".into(),
        label: "Unified Skill Map (TurnDelta)".into(),
        trust: TrustLevel::UntrustedRepo,
        cache_tier: CacheTier::TurnDelta,
        max_bytes: Some(4 * 1024),
        body: lines.join("\n"),
    };
    (mounted_dirs, mounted_skills, Some(block))
}

async fn run_claimed_work_item_inner(
    state: &Arc<DaemonState>,
    runner: &dyn WorkAgentRunner,
    config_root: &Path,
    runs_root: &Path,
    item: WorkItem,
    attempt_lease_owner: &str,
    now_ms: i64,
) -> Result<WorkItem, String> {
    let registry = BotRegistry::load(config_root).map_err(|e| format!("bot registry load failed: {e}"))?;
    let (project_id, mut cwd) = resolve_execution_target(state, &item)?;
    let project_root: Option<PathBuf> = project_id
        .as_deref()
        .and_then(|pid| state.core_db.get_project(pid).ok().flatten())
        .map(|p| PathBuf::from(p.root_path));
    let bot_def = registry.get_bot(item.owner_bot);
    let contract = registry.get_contract(item.owner_bot);
    let allowed_servers = contract.and_then(|c| c.envelope.allowed_servers.clone());
    let mut writer_permission = crate::autonomy::resolve_writer_permission(
        &state.core_db,
        contract,
        bot_def,
        &item.app_id,
        now_ms,
    );
    // Role profile ceiling can only narrow permissions (never escalate past contract/autonomy).
    if matches!(
        item.payload.get("role_profile").and_then(|v| v.as_str()),
        Some("readonly-diag" | "issue-triage")
    ) {
        writer_permission = PermissionMode::Ask;
    }
    let critic_permission = resolve_permission_mode(bot_def, true);

    let item = if let Some((_wt_id, wt_path, _branch)) = maybe_provision_bot_worktree(
        state,
        &item,
        writer_permission,
        project_id.as_deref(),
        now_ms,
    )? {
        cwd = wt_path;
        state
            .core_db
            .get_work_item(&item.id)
            .ok()
            .flatten()
            .unwrap_or(item)
    } else {
        item
    };

    let mut writer_blocks = build_bot_kernel_blocks(&registry, item.owner_bot, Some(&item.app_id), false)
        .map_err(|e| format!("writer kernel build failed: {e}"))?;
    if let Some(pid) = project_id.as_deref() {
        if let Ok(Some(project)) = state.core_db.get_project(pid) {
            let resolved_cfg = resolve_project_config(None, None, None, Some(&project.config));
            if let Some(ref instr_rel) = resolved_cfg.instructions_path {
                if let Ok(content) =
                    open_contained_regular_file(&cwd, Path::new(instr_rel), 32 * 1024)
                {
                    writer_blocks.push(PromptBlock {
                        id: "project.instructions".into(),
                        label: format!("Project Instructions ({instr_rel})"),
                        trust: TrustLevel::UntrustedRepo,
                        cache_tier: CacheTier::SessionStable,
                        max_bytes: Some(32 * 1024),
                        body: content,
                    });
                }
            }
            let skill_idx = load_skill_index(&[cwd.clone()], &resolved_cfg.disabled_skills);
            if !skill_idx.rendered.is_empty() {
                writer_blocks.push(PromptBlock {
                    id: "project.skills".into(),
                    label: "Available Project Skills".into(),
                    trust: TrustLevel::UntrustedRepo,
                    cache_tier: CacheTier::SessionStable,
                    max_bytes: Some(12 * 1024),
                    body: skill_idx.rendered,
                });
            }
        }
    }
    let planned_files_for_routing = resolve_planned_files(&item);
    let (writer_skill_dirs, mounted_skills, routed_skills_block) = resolve_turn_skills(
        state,
        config_root,
        &cwd,
        project_root.as_deref(),
        &item,
        &planned_files_for_routing,
        now_ms,
    );
    if let Some(block) = routed_skills_block {
        writer_blocks.push(block);
    }
    writer_blocks.extend(build_knowledge_turn_delta_blocks(state, &item, now_ms));
    let writer_instructions = compile_prompt_ir(&writer_blocks);
    let (writer_model, writer_require_pin) =
        resolve_model_policy(bot_def.and_then(|b| b.model_policy.as_ref()));
    let writer_agent = resolve_agent_kind(&item);
    let (critic_agent, critic_model, critic_require_pin) =
        resolve_critic_policy(bot_def, writer_agent, writer_model.clone(), writer_require_pin);
    let contract_version = contract.map(|c| i64::from(c.contract_version));

    // 0. Stamp the kernel/model lineage that produced this attempt (audit + result-cache key).
    let item = state
        .core_db
        .stamp_work_item_lineage(
            &item.id,
            bot_def.and_then(|b| b.soul_sha256.as_deref()),
            bot_def.and_then(|b| b.memory_sha256.as_deref()),
            registry
                .get_app(&item.app_id)
                .and_then(|a| a.card_sha256.as_deref()),
            writer_model.as_deref(),
            contract_version,
            now_ms,
        )
        .map_err(|e| e.to_string())?;

    // 1. Leased -> Executing
    let item = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: item.id.clone(),
            next_state: WorkItemState::Executing,
            lease_owner: Some(attempt_lease_owner.to_string()),
            renew_lease_ttl_ms: Some(EXECUTOR_LEASE_TTL_MS),
            last_error: None,
            eval_digest: None,
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms,
        })
        .map_err(|e| e.to_string())?;
    emit_work_item_changed(state, &item, None);
    emit_work_item_progress(
        state,
        &item,
        "executing",
        &format!("Running @{} writer turn", item.owner_bot.as_str()),
        None,
    );

    // Deterministic solver tier: built-in `payload.solver` first, then dynamic active heuristics.
    // Unknown or failing solvers fall back to the normal LLM pipeline (recording a regression fixture).
    let solver_outcome = match crate::solver::select(&item) {
        Some(spec) => match crate::solver::solve(&spec, &item, &cwd) {
            Ok(outcome) => Some(outcome),
            Err(err) => {
                warn!(
                    "deterministic solver {} failed for {}: {err}; falling back to LLM turns",
                    spec.kind, item.id
                );
                None
            }
        },
        None => {
            if let Some(declared) = crate::solver::declared_solver_kind(&item) {
                let h_slug = declared.strip_prefix("heuristic:").unwrap_or(&declared);
                if let Some(loaded) = crate::heuristics::find_active_by_slug(
                    state.v2.store.data_dir(),
                    Some(&cwd),
                    h_slug,
                ) {
                    let h_input = serde_json::json!({
                        "prompt": item.title,
                        "work_item_id": item.id,
                        "app_id": item.app_id,
                        "payload": item.payload,
                    });
                    match crate::heuristics::verify_and_execute_heuristic(
                        &loaded,
                        &h_input,
                        &cwd,
                        false,
                    ) {
                        Ok(res) => Some(crate::solver::SolverOutcome {
                            kind: res.slug,
                            version: res.version.to_string(),
                            output: res.output,
                            claims: res
                                .claims
                                .into_iter()
                                .map(|c| orca_protocol::ClaimCheck {
                                    claim: c,
                                    verdict: orca_protocol::ClaimVerdict::Pass,
                                    evidence: Some(res.evidence.clone()),
                                })
                                .collect(),
                            output_sha256: res.output_sha256,
                        }),
                        Err(err) => {
                            if !matches!(err, crate::heuristics::HeuristicExecError::Tampered(_)) {
                                let _ = crate::heuristics::append_regression_fixture(
                                    &loaded.dir,
                                    &h_input,
                                    Some(&item.id),
                                    &err.to_string(),
                                );
                            }
                            warn!(
                                "dynamic heuristic '{}' failed for {}: {err}; falling back to LLM turns",
                                h_slug, item.id
                            );
                            None
                        }
                    }
                } else {
                    warn!(
                        "work item {} declares unknown solver '{declared}'; falling back to LLM turns",
                        item.id
                    );
                    None
                }
            } else {
                None
            }
        }
    };

    // Snapshot pre-existing dirty human WIP once on the first attempt (after any read-only
    // deterministic solver runs so `pre_turn_dirty.json` never appears in repo inventories),
    // and reuse across retries so prior bot edits remain subject to evals & two-strike thrashing.
    let pre_turn_dirty = match read_run_artifact_bytes(
        runs_root,
        &item.id,
        "pre_turn_dirty.json",
        MAX_ARTIFACT_JSON_BYTES,
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<crate::eval_toolchain::WorktreeDirtySnapshot>(&bytes).ok())
    {
        Some(existing) => existing,
        None => {
            let snap = crate::eval_toolchain::snapshot_dirty_files(&cwd);
            if solver_outcome.is_none() {
                if let Ok(bytes) = serde_json::to_vec(&snap) {
                    let _ =
                        write_run_artifact_atomic(runs_root, &item.id, "pre_turn_dirty.json", &bytes);
                }
            }
            snap
        }
    };

    // Content-addressed result cache: read-only (`PermissionMode::Ask`) turns only, keyed by
    // repo HEAD/dirty state, mounted skills, upstream deps, payload, kernels, model, and contract.
    // Mutable (`PermissionMode::Auto`) turns MUST execute real edits and never replay from cache.
    let cache_ctx = ResultCacheContext {
        repo_head_sha: crate::eval_toolchain::git_head_sha(&cwd),
        dirty_snapshot_sha: pre_turn_dirty.digest_sha256(),
        mounted_skills,
        upstream_dep_digests: collect_upstream_dep_digests(state, &item.id),
    };
    let cache_key = compute_result_cache_key(&item, writer_model.as_deref(), &cache_ctx);
    let writer_model_id = writer_model.clone();
    let cache_eligible_read = solver_outcome.is_none() && writer_permission == PermissionMode::Ask;
    let cached_entry = if !cache_eligible_read {
        None
    } else {
        state
            .core_db
            .get_result_cache(&cache_key)
            .ok()
            .flatten()
            .filter(|entry| {
                serde_json::from_str::<CriticReport>(&entry.critic_report_json)
                    .map(|report| {
                        report.wrong_count == 0
                            && report.critic_session_id != "deterministic-fastpath"
                    })
                    .unwrap_or(false)
            })
    };

    let writer_session_id = format!("wi-writer-{}", Uuid::new_v4().simple());
    let (writer_out, cached_critic, effective_writer_model) = if let Some(solver) = &solver_outcome {
        (
            AgentTurnOutput {
                text: solver.output.clone(),
                duration_ms: 0,
            },
            None,
            writer_model_id.clone(),
        )
    } else if let Some(entry) = cached_entry {
        let _ = state
            .core_db
            .touch_result_cache(&cache_key, Utc::now().timestamp_millis());
        (
            AgentTurnOutput {
                text: entry.writer_output.clone(),
                duration_ms: 0,
            },
            Some(entry),
            writer_model_id.clone(),
        )
    } else {
        let (out, effective_model) = run_turn_with_quota_fallback(
            state,
            runner,
            &item,
            bot_def,
            &[],
            AgentTurnRequest {
                session_id: writer_session_id.clone(),
                work_item_id: Some(item.id.clone()),
                owner_bot: Some(item.owner_bot),
                chat_id: extract_chat_id(&item),
                agent: writer_agent,
                project_id: project_id.clone(),
                cwd: cwd.clone(),
                instructions_text: writer_instructions,
                prompt_text: build_writer_prompt(state, runs_root, &item),
                model: writer_model,
                require_pinned_model: writer_require_pin,
                is_critic: false,
                permission_mode: writer_permission,
                allowed_servers: allowed_servers.clone(),
                skill_dirs: writer_skill_dirs,
                hop_depth: 0,
            },
        )
        .await?;
        // If the writer paused via `orca_ask_human` (`question.ask`) or another attempt/overrule
        // took over the lease while this ACP call was unwinding, exit cleanly without mutating DB state!
        if let Ok(Some(current)) = state.core_db.get_work_item(&item.id) {
            if current.state == WorkItemState::WaitingForAnswer
                || current.lease_owner.as_deref() != Some(attempt_lease_owner)
            {
                return Ok(current);
            }
        }
        if effective_model != writer_model_id {
            let _ = state.core_db.stamp_work_item_lineage(
                &item.id,
                None,
                None,
                None,
                effective_model.as_deref(),
                None,
                Utc::now().timestamp_millis(),
            );
        }
        (out, None, effective_model)
    };

    // Record `used` for every impressed entry the writer explicitly cited (id appears in output).
    if let Ok(citations) = state
        .core_db
        .list_knowledge_citations_for_work_item(&item.id)
    {
        let used_ts = Utc::now().timestamp_millis();
        for (knowledge_id, event) in citations {
            if event == "impressed" && writer_out.text.contains(&knowledge_id) {
                let _ = state.core_db.record_knowledge_event(
                    &knowledge_id,
                    Some(&item.id),
                    Some(&writer_session_id),
                    "used",
                    None,
                    Some(&item.app_id),
                    used_ts,
                );
            }
        }
    }

    // Re-check lease ownership before advancing Executing -> EvalRunning.
    if let Ok(Some(current)) = state.core_db.get_work_item(&item.id) {
        if current.lease_owner.as_deref() != Some(attempt_lease_owner) {
            return Ok(current);
        }
    }

    // 2. Executing -> EvalRunning
    let eval_ts = Utc::now().timestamp_millis();
    let item = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: item.id.clone(),
            next_state: WorkItemState::EvalRunning,
            lease_owner: Some(attempt_lease_owner.to_string()),
            renew_lease_ttl_ms: Some(EXECUTOR_LEASE_TTL_MS),
            last_error: None,
            eval_digest: None,
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms: eval_ts,
        })
        .map_err(|e| e.to_string())?;
    emit_work_item_changed(state, &item, None);
    emit_work_item_progress(
        state,
        &item,
        "eval_running",
        "Running deterministic evals & guardrails",
        None,
    );

    let non_empty = !writer_out.text.trim().is_empty();
    let changed_files = crate::eval_toolchain::changed_files_since(&cwd, &pre_turn_dirty);
    let app_tier = resolve_app_tier(state, project_id.as_deref(), &item);
    let planned_files = resolve_planned_files(&item);
    let run_dir = resolve_run_dir(runs_root, &item.id).map_err(|(_, msg)| msg)?;
    let static_trip = circuit_breakers::evaluate(&CircuitBreakerContext {
        run_dir: &run_dir,
        app_tier: &app_tier,
        planned_files: &planned_files,
        changed_files: &changed_files,
    });

    let mut checks = vec![
        EvalCheck {
            name: "writer_turn_completed".into(),
            passed: true,
            detail: Some(if let Some(solver) = &solver_outcome {
                format!(
                    "writer turn bypassed by deterministic solver {} v{}",
                    solver.kind, solver.version
                )
            } else if cached_critic.is_some() {
                format!("writer output served from result cache ({cache_key})")
            } else {
                "writer ACP turn completed without transport error".into()
            }),
            duration_ms: writer_out.duration_ms,
            evidence_status: "verified".into(),
        },
        EvalCheck {
            name: "non_empty_output".into(),
            passed: non_empty,
            detail: if non_empty {
                Some(format!("{} bytes captured", writer_out.text.len()))
            } else {
                Some("writer returned empty output".into())
            },
            duration_ms: 0,
            evidence_status: "verified".into(),
        },
    ];
    checks.push(crate::eval_toolchain::run_test_tampering_check_for_files(
        &cwd,
        &changed_files,
    ));
    if let Some(solver) = &solver_outcome {
        checks.push(EvalCheck {
            name: "solver_verified".into(),
            passed: true,
            detail: Some(format!(
                "deterministic solver {} v{} produced output (sha256 {})",
                solver.kind, solver.version, solver.output_sha256
            )),
            duration_ms: 0,
            evidence_status: "verified".into(),
        });
    }
    checks.push(crate::eval_toolchain::run_unsolicited_md_check_for_files(
        &cwd,
        &state.ledger_dir,
        &changed_files,
    ));
    checks.push(crate::eval_toolchain::run_inline_suppression_check_for_files(
        &cwd,
        &changed_files,
    ));
    if let Some(check) =
        crate::eval_toolchain::run_url_only_comment_check_for_files(&cwd, &app_tier, &changed_files)
    {
        checks.push(check);
    }
    if let Some(check) = crate::eval_toolchain::run_instruction_eval_gate(&cwd, &changed_files) {
        checks.push(check);
    }
    checks.extend(crate::eval_toolchain::run_deterministic_checks(
        &cwd,
        &changed_files,
    ));
    if let Some(ref trip) = static_trip {
        checks.push(EvalCheck {
            name: format!("circuit_breaker_{}", trip.breaker),
            passed: false,
            detail: Some(trip.detail.clone()),
            duration_ms: 0,
            evidence_status: "verified".into(),
        });
    }

    let mut passed = non_empty && checks.iter().all(|c| c.passed);
    let mut breaker_trip = static_trip;
    if breaker_trip.is_none() && !passed {
        if let (Some(previous), Some(current_sig)) = (
            read_previous_eval_report(runs_root, &item.id),
            failure_signature_of_checks(&checks),
        ) {
            if normalized_eval_failure_signature(&previous).as_deref() == Some(current_sig.as_str())
            {
                let detail = format!(
                    "two consecutive eval failures with identical normalized signature: {current_sig}"
                );
                checks.push(EvalCheck {
                    name: "circuit_breaker_thrashing".into(),
                    passed: false,
                    detail: Some(detail.clone()),
                    duration_ms: 0,
                    evidence_status: "verified".into(),
                });
                passed = false;
                breaker_trip = Some(CircuitBreakerTrip {
                    breaker: "thrashing",
                    detail,
                });
            }
        }
    }

    let summary = if let Some(ref trip) = breaker_trip {
        format!("Circuit breaker {} tripped: {}", trip.breaker, trip.detail)
    } else if passed {
        format!(
            "Writer completed in {}ms with non-empty output; deterministic checks passed",
            writer_out.duration_ms
        )
    } else if !non_empty {
        "Writer returned empty output".into()
    } else {
        let failed: Vec<String> = checks
            .iter()
            .filter(|c| !c.passed)
            .map(|c| c.name.clone())
            .collect();
        format!("Deterministic checks failed: {}", failed.join(", "))
    };
    let evidence_status = overall_evidence_status(&checks);
    let eval_report = EvalReport {
        work_item_id: item.id.clone(),
        passed,
        checks,
        summary,
        created_at: eval_ts,
        evidence_status,
    };
    let eval_bytes = serde_json::to_vec_pretty(&eval_report).map_err(|e| e.to_string())?;
    let eval_digest = write_run_artifact_atomic(runs_root, &item.id, "eval_report.json", &eval_bytes)
        .map_err(|(_, msg)| msg)?;

    if let Some(trip) = breaker_trip {
        escalate_circuit_breaker(
            state,
            &item,
            runs_root,
            &trip,
            &eval_digest,
            &changed_files,
            &app_tier,
            eval_ts,
        )?;
        return Err(format!("circuit breaker {}: {}", trip.breaker, trip.detail));
    }
    if !eval_report.passed {
        return Err(eval_report.summary);
    }

    // Re-check lease ownership before advancing EvalRunning -> CriticReview.
    if let Ok(Some(current)) = state.core_db.get_work_item(&item.id) {
        if current.lease_owner.as_deref() != Some(attempt_lease_owner) {
            return Ok(current);
        }
    }

    // 3. EvalRunning -> CriticReview (skip emitting early so work_engine doesn't race before critic_report.json is written)
    let critic_ts = Utc::now().timestamp_millis();
    let item = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: item.id.clone(),
            next_state: WorkItemState::CriticReview,
            lease_owner: Some(attempt_lease_owner.to_string()),
            renew_lease_ttl_ms: Some(EXECUTOR_LEASE_TTL_MS),
            last_error: None,
            eval_digest: Some(eval_digest.clone()),
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms: critic_ts,
        })
        .map_err(|e| e.to_string())?;
    emit_work_item_progress(
        state,
        &item,
        "critic_review",
        "Running independent Critic review",
        None,
    );

    let critic_blocks = build_bot_kernel_blocks(&registry, item.owner_bot, Some(&item.app_id), true)
        .map_err(|e| format!("critic kernel build failed: {e}"))?;
    let critic_instructions = compile_prompt_ir(&critic_blocks);
    let critic_session_id = format!("wi-critic-{}", Uuid::new_v4().simple());
    let done_ts = Utc::now().timestamp_millis();
    let diff_lines = crate::eval_toolchain::changed_diff_lines(&cwd, &changed_files);
    let require_critic_flag = item
        .payload
        .get("require_critic")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_planning_turn = item
        .payload
        .get("kind")
        .and_then(|v| v.as_str())
        .is_some_and(|k| matches!(k, "plan" | "spec" | "architecture"));
    let (critic_policy_decision, critic_policy_reason) = evaluate_critic_policy(&CriticPolicyInput {
        app_tier: &app_tier,
        owner_bot: item.owner_bot,
        attempt: item.attempt,
        eval_passed: eval_report.passed,
        evidence_status: &eval_report.evidence_status,
        has_real_deterministic_eval: has_real_deterministic_eval_check(&eval_report.checks),
        changed_files: &changed_files,
        diff_lines,
        require_critic_flag,
        is_planning_turn,
    });
    let critic_report = if let Some(solver) = &solver_outcome {
        // Deterministic output: verified by construction, no LLM critic turn required.
        CriticReport {
            work_item_id: item.id.clone(),
            writer_session_id: writer_session_id.clone(),
            critic_session_id: format!("solver-{}", solver.kind),
            claims: solver.claims.clone(),
            wrong_count: 0,
            doubtful_count: 0,
            summary: format!(
                "Deterministic solver {} v{} verified output by construction (sha256 {}); no LLM critic turn required.",
                solver.kind, solver.version, solver.output_sha256
            ),
            created_at: done_ts,
        }
    } else if let Some(entry) = &cached_critic {
        let mut report: CriticReport = serde_json::from_str(&entry.critic_report_json)
            .map_err(|e| format!("cached critic report is corrupt: {e}"))?;
        report.work_item_id = item.id.clone();
        report.writer_session_id = writer_session_id.clone();
        report.critic_session_id = critic_session_id.clone();
        report.created_at = done_ts;
        report
    } else if critic_policy_decision == CriticPolicyDecision::SkipDeterministic {
        emit_work_item_progress(
            state,
            &item,
            "critic_review",
            &format!("Critic skipped (fastpath): {critic_policy_reason}"),
            None,
        );
        CriticReport {
            work_item_id: item.id.clone(),
            writer_session_id: writer_session_id.clone(),
            critic_session_id: "deterministic-fastpath".into(),
            claims: vec![],
            wrong_count: 0,
            doubtful_count: 0,
            summary: format!(
                "Critic skipped (verified small diff): {critic_policy_reason}"
            ),
            created_at: done_ts,
        }
    } else {
        let critic_excluded: Vec<String> = effective_writer_model.iter().cloned().collect();
        let (critic_out, _) = run_turn_with_quota_fallback(
            state,
            runner,
            &item,
            bot_def,
            &critic_excluded,
            AgentTurnRequest {
                session_id: critic_session_id.clone(),
                work_item_id: Some(item.id.clone()),
                owner_bot: Some(item.owner_bot),
                chat_id: extract_chat_id(&item),
                agent: critic_agent,
                project_id,
                cwd,
                instructions_text: critic_instructions,
                prompt_text: build_critic_prompt(&item, &writer_out.text, &eval_report.summary),
                model: critic_model,
                require_pinned_model: critic_require_pin,
                is_critic: true,
                permission_mode: critic_permission,
                allowed_servers,
                skill_dirs: vec![],
                hop_depth: 0,
            },
        )
        .await
        .map_err(|e| format!("critic turn failed: {e}"))?;
        parse_critic_report(
            &item.id,
            &writer_session_id,
            &critic_session_id,
            &critic_out.text,
            done_ts,
        )
    };
    // Re-check lease ownership after critic turn before mutating cache/artifacts/state.
    if let Ok(Some(current)) = state.core_db.get_work_item(&item.id) {
        if current.lease_owner.as_deref() != Some(attempt_lease_owner) {
            return Ok(current);
        }
    }

    // Store critic-verified read-only results only (never mutable turns or fastpath-skipped turns).
    if cached_critic.is_none()
        && solver_outcome.is_none()
        && writer_permission == PermissionMode::Ask
        && changed_files.is_empty()
        && critic_report.wrong_count == 0
        && critic_policy_decision != CriticPolicyDecision::SkipDeterministic
    {
        let effective_cache_key =
            compute_result_cache_key(&item, effective_writer_model.as_deref(), &cache_ctx);
        if let Ok(report_json) = serde_json::to_string(&critic_report) {
            let _ = state.core_db.put_result_cache(
                &effective_cache_key,
                &item.dedupe_key,
                &item.app_id,
                effective_writer_model.as_deref(),
                &writer_out.text,
                &report_json,
                done_ts,
            );
        }
    }
    let critic_bytes = serde_json::to_vec_pretty(&critic_report).map_err(|e| e.to_string())?;
    let critic_digest =
        write_run_artifact_atomic(runs_root, &item.id, "critic_report.json", &critic_bytes)
            .map_err(|(_, msg)| msg)?;
    let _ = state.core_db.record_work_item_critic_outcome(
        &item.id,
        i64::from(critic_report.wrong_count),
        i64::from(critic_report.doubtful_count),
        done_ts,
    );
    let _ = state.core_db.merge_work_item_payload(
        &item.id,
        &json!({
            "critic_mode": critic_policy_decision.as_str(),
            "critic_policy_reason": critic_policy_reason,
        }),
        done_ts,
    );

    // 4. Write decision-gate.json + review.html if critic passed, then run hard gate validator.
    let mut created_gate_id = None;
    if critic_report.wrong_count == 0 {
        let gate_id = format!("gate-{}", item.id);
        let latest_item = state
            .core_db
            .get_work_item(&item.id)
            .ok()
            .flatten()
            .unwrap_or_else(|| item.clone());
        let presented = latest_item.payload.get("presented_artifact");
        let existing_pack_digest = presented
            .and_then(|a| a.get("pack_digest"))
            .and_then(serde_json::Value::as_str)
            .and_then(|expected| {
                let path = runs_root.join(&item.id).join("review.html");
                let bytes = std::fs::read(&path).ok()?;
                if crate::work_engine::sha256_hex(&bytes) == expected {
                    Some(expected.to_string())
                } else {
                    None
                }
            });
        let pack_digest = match existing_pack_digest {
            Some(d) => d,
            None => {
                let html = render_review_html(&item, &writer_out.text, &eval_report, &critic_report);
                write_run_artifact_atomic(runs_root, &item.id, "review.html", html.as_bytes())
                    .map_err(|(_, msg)| msg)?
            }
        };

        let artifact_dec = presented.and_then(|a| a.get("decision_summary"));
        let artifact_counter = artifact_dec
            .and_then(|d| d.get("strongest_counter_argument"))
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        let artifact_failure = artifact_dec
            .and_then(|d| d.get("likely_failure_point"))
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        let artifact_options: Option<Vec<DecisionOption>> = artifact_dec
            .and_then(|d| d.get("options"))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .filter(|v: &Vec<DecisionOption>| !v.is_empty());

        let gate = DecisionGate {
            id: gate_id.clone(),
            work_item_id: item.id.clone(),
            app_id: item.app_id.clone(),
            owner_bot: item.owner_bot,
            title: item.title.clone(),
            summary: DecisionSummary {
                headline: format!("@{} completed {}", item.owner_bot.as_str(), item.title),
                recommendation: if critic_report.doubtful_count > 0 {
                    "Review carefully (critic flagged doubtful claims)".into()
                } else {
                    "Approve".into()
                },
                rationale: critic_report.summary.clone(),
                risks: critic_report
                    .claims
                    .iter()
                    .filter(|c| c.verdict != ClaimVerdict::Pass)
                    .map(|c| c.claim.clone())
                    .collect(),
                likely_failure_point: critic_report
                    .claims
                    .iter()
                    .find(|c| c.verdict != ClaimVerdict::Pass)
                    .map(|c| c.claim.clone())
                    .or(artifact_failure),
                strongest_counter_argument: critic_report
                    .claims
                    .iter()
                    .find(|c| c.verdict != ClaimVerdict::Pass)
                    .and_then(|c| c.evidence.clone())
                    .or(artifact_counter),
            },
            options: artifact_options.unwrap_or_else(|| {
                vec![
                    DecisionOption {
                        id: "approve".into(),
                        label: "Approve".into(),
                        description: "Accept the output and record judgment in MEMORY.md".into(),
                        recommended: critic_report.doubtful_count == 0,
                    },
                    DecisionOption {
                        id: "request_changes".into(),
                        label: "Request changes".into(),
                        description: "Return for revision with review notes".into(),
                        recommended: critic_report.doubtful_count > 0,
                    },
                ]
            }),
            evidence: vec![
                EvidenceRef {
                    id: "eval".into(),
                    kind: "eval_report".into(),
                    title: "eval_report.json".into(),
                    path: Some("eval_report.json".into()),
                    digest: Some(eval_digest),
                },
                EvidenceRef {
                    id: "critic".into(),
                    kind: "critic_report".into(),
                    title: "critic_report.json".into(),
                    path: Some("critic_report.json".into()),
                    digest: Some(critic_digest),
                },
                EvidenceRef {
                    id: "pack".into(),
                    kind: "review_pack".into(),
                    title: "review.html".into(),
                    path: Some("review.html".into()),
                    digest: Some(pack_digest),
                },
            ],
            verdict: None,
            created_at: done_ts,
            updated_at: done_ts,
        };

        let mut gate_json = serde_json::to_value(&gate).map_err(|e| e.to_string())?;
        if let Some(obj) = gate_json.as_object_mut() {
            obj.insert("review_pack_path".into(), json!("review.html"));
        }
        let gate_bytes = serde_json::to_vec_pretty(&gate_json).map_err(|e| e.to_string())?;
        write_run_artifact_atomic(runs_root, &item.id, "decision-gate.json", &gate_bytes)
            .map_err(|(_, msg)| msg)?;
        state
            .core_db
            .upsert_decision_gate(&gate)
            .map_err(|e| e.to_string())?;
        created_gate_id = Some(gate_id);
    }

    match attempt_transition_to_review_ready(&state.core_db, runs_root, &item.id, None, done_ts) {
        Ok(ready) => {
            let excerpt: String = writer_out.text.trim().chars().take(1200).collect();
            let files_note = if changed_files.is_empty() {
                "No repo files modified.".to_string()
            } else {
                format!("Changed files ({}): {}", changed_files.len(), changed_files.join(", "))
            };
            post_bot_chat_outcome(
                state,
                &ready,
                created_gate_id.clone(),
                format!(
                    "{excerpt}\n\n---\n**Critic:** {} (wrong: {}, doubtful: {}) · {}",
                    critic_report.summary,
                    critic_report.wrong_count,
                    critic_report.doubtful_count,
                    files_note
                ),
                json!({
                    "state": "review_ready",
                    "changed_files": changed_files,
                    "wrong_count": critic_report.wrong_count,
                    "doubtful_count": critic_report.doubtful_count,
                    "eval_passed": eval_report.passed,
                    "critic_summary": critic_report.summary,
                    "critic_mode": critic_policy_decision.as_str(),
                    "critic_policy_reason": critic_policy_reason,
                }),
                done_ts,
            );
            mirror_work_item_to_flow_deck(
                state,
                &ready,
                &format!(
                    "{}\n\n---\n**Critic:** {} (wrong: {}, doubtful: {}) · {}",
                    writer_out.text.trim(),
                    critic_report.summary,
                    critic_report.wrong_count,
                    critic_report.doubtful_count,
                    files_note
                ),
                &changed_files,
                false,
                None,
                done_ts,
            );
            if let Some(sig) = item
                .payload
                .get("workflow_signature")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                let _ = crate::stc::record_workflow_signature(
                    state,
                    &ready.app_id,
                    ready.owner_bot.as_str(),
                    &ready.id,
                    sig,
                    &ready.title,
                    done_ts,
                );
            }
            emit_work_item_progress(
                state,
                &ready,
                "review_ready",
                &format!("Ready for review (wrong={}, doubtful={})", critic_report.wrong_count, critic_report.doubtful_count),
                None,
            );
            emit_work_item_changed(state, &ready, created_gate_id);
            Ok(ready)
        }
        Err((_, msg)) => {
            // If critic wrong_count bounced the item to Executing while retries remain,
            // requeue it cleanly only if this attempt still owns the lease.
            if let Ok(Some(current)) = state.core_db.get_work_item(&item.id) {
                if current.lease_owner.as_deref() == Some(attempt_lease_owner) {
                    if current.state == WorkItemState::Executing
                        && current.attempt < current.max_attempts
                    {
                        fail_or_requeue(state, &current, msg.clone(), done_ts);
                    } else {
                        emit_work_item_changed(state, &current, None);
                    }
                }
            }
            Err(msg)
        }
    }
}

/// Drains queued work items sequentially using `runner` (returns number of items attempted).
pub async fn drain_queued_work_items(
    state: &Arc<DaemonState>,
    runner: Arc<dyn WorkAgentRunner>,
    config_root: &Path,
    runs_root: &Path,
) -> usize {
    let max_parallel = state
        .scheduler
        .lock()
        .await
        .config
        .max_active_agents
        .max(1);
    let bot_limits: Vec<(orca_protocol::BotId, u32)> = BotRegistry::load(config_root)
        .map(|reg| {
            reg.bots
                .iter()
                .filter_map(|b| {
                    let limit = reg
                        .get_contract(b.id)
                        .and_then(|c| c.envelope.max_concurrent)
                        .or_else(|| {
                            b.max_concurrent_dispatches
                                .and_then(|n| u32::try_from(n).ok())
                        });
                    limit.map(|n| (b.id, n))
                })
                .collect()
        })
        .unwrap_or_default();

    let mut processed = 0usize;
    let mut set: tokio::task::JoinSet<()> = tokio::task::JoinSet::new();
    loop {
        if state.core_db.is_paused() {
            break;
        }
        while set.len() < max_parallel {
            let now_ms = Utc::now().timestamp_millis();
            if let Ok(reaped) = state.core_db.reap_expired_work_items(now_ms) {
                for item in reaped {
                    emit_work_item_changed(state, &item, None);
                }
            }
            let attempt_lease_owner =
                format!("{EXECUTOR_OWNER_ID}:{}", Uuid::new_v4().simple());
            let claimed = match state.core_db.claim_next_work_item_with_limits(
                &attempt_lease_owner,
                None,
                EXECUTOR_LEASE_TTL_MS,
                now_ms,
                &bot_limits,
            ) {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(err) => {
                    warn!("work_executor claim failed: {err}");
                    break;
                }
            };
            emit_work_item_changed(state, &claimed, None);
            processed += 1;
            let state2 = Arc::clone(state);
            let runner2 = Arc::clone(&runner);
            let cfg = config_root.to_path_buf();
            let runs = runs_root.to_path_buf();
            let item_id = claimed.id.clone();
            set.spawn(async move {
                if let Err(err) = execute_claimed_work_item(
                    &state2,
                    runner2.as_ref(),
                    &cfg,
                    &runs,
                    claimed,
                    now_ms,
                )
                .await
                {
                    warn!("work_executor failed item {item_id}: {err}");
                }
            });
        }
        if set.is_empty() {
            break;
        }
        if set.join_next().await.is_none() {
            break;
        }
    }
    while set.join_next().await.is_some() {}
    processed
}

/// Event-driven daemon work-item executor loop.
/// Wakes on startup and whenever a work item enters `Queued`, with zero idle polling.
/// Disable explicitly with `ORCA_WORK_EXECUTOR=0`.
pub fn spawn_work_executor_loop(state: Arc<DaemonState>) {
    if !executor_enabled() {
        info!("work_executor disabled via ORCA_WORK_EXECUTOR");
        return;
    }

    let wake = Arc::new(Notify::new());
    let wake_rx = Arc::clone(&wake);
    let mut rx = state.event_bus.subscribe();
    let shutdown_sub = Arc::clone(&state.shutdown);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_sub.notified() => break,
                res = rx.recv() => match res {
                    Ok(DaemonNotification::WorkItemChanged {
                        state:
                            WorkItemState::Queued
                            | WorkItemState::ReviewReady
                            | WorkItemState::Decided
                            | WorkItemState::Distilled,
                        ..
                    }) => {
                        wake_rx.notify_one();
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        wake_rx.notify_one();
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });

    tokio::spawn(async move {
        let runner: Arc<dyn WorkAgentRunner> = Arc::new(AcpWorkAgentRunner {
            state: Arc::clone(&state),
        });
        // Attempt any work items that were already queued before restart.
        wake.notify_one();
        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                _ = wake.notified() => {
                    let config_root = resolve_config_root();
                    let runs_root = resolve_runs_root();
                    drain_queued_work_items(&state, Arc::clone(&runner), &config_root, &runs_root).await;
                }
            }
        }
    });
}

fn mirror_work_item_to_flow_deck(
    state: &Arc<DaemonState>,
    item: &WorkItem,
    summary_text: &str,
    changed_files: &[String],
    is_watchdog: bool,
    trigger_reason: Option<&str>,
    now_ms: i64,
) {
    let matched_proj = state.core_db.list_projects().ok().and_then(|projs| {
        projs
            .into_iter()
            .find(|p| p.id == item.app_id || p.name.eq_ignore_ascii_case(&item.app_id))
    });
    let project_id = matched_proj
        .as_ref()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| item.app_id.clone());
    let project_name = matched_proj
        .as_ref()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| item.app_id.clone());

    let card_id = format!("card-wi-{}", item.id);
    let short_key: String = item
        .id
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>()
        .to_ascii_uppercase();
    let proj_prefix: String = project_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(4)
        .collect::<String>()
        .to_ascii_uppercase();
    let task_key = format!(
        "{}-{}",
        if proj_prefix.is_empty() { "BOT" } else { &proj_prefix },
        short_key
    );

    let first_line = summary_text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("---"))
        .unwrap_or(&item.title)
        .chars()
        .take(180)
        .collect::<String>();

    let (capsule, kind, priority, severity, archetype) = if is_watchdog {
        (
            orca_protocol::WorkerCardCapsule::Watchdog {
                severity: "warn".into(),
                trigger: trigger_reason.unwrap_or(&item.title).to_string(),
                recommended_action: "Review in Flow Deck or open Live Chat".into(),
            }
            .sanitize_word_caps(),
            "watchdog",
            "urgent",
            "yellow",
            "note",
        )
    } else if changed_files.is_empty() {
        (
            orca_protocol::WorkerCardCapsule::Briefing {
                headline: first_line.clone(),
                highlights: Vec::new(),
                recommendation: None,
                suggested_next: Vec::new(),
            }
            .sanitize_word_caps(),
            "briefing",
            "normal",
            "green",
            "note",
        )
    } else {
        (
            orca_protocol::WorkerCardCapsule::MergeLite {
                impact: first_line.clone(),
                silent_decision: None,
                unchecked: None,
                after_merge: None,
            }
            .sanitize_word_caps(),
            "merge_lite",
            "normal",
            "blue",
            "merge",
        )
    };

    let full_report: String = summary_text.chars().take(12_000).collect();
    let flow_card = orca_protocol::FlowCard {
        id: card_id.clone(),
        task_key,
        project_id: project_id.clone(),
        project_name: project_name.clone(),
        branch: None,
        isolated_worktree: false,
        kind: kind.into(),
        priority: priority.into(),
        status: "needs_you".into(),
        title: item.title.clone(),
        subtitle: format!("@{} · {}", item.owner_bot.as_str(), project_name),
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
            what_changed: if changed_files.is_empty() {
                None
            } else {
                Some(changed_files.to_vec())
            },
            full_report_md: if full_report.trim().is_empty() {
                None
            } else {
                Some(full_report.clone())
            },
            ..orca_protocol::FlowCardHydrated::default()
        },
    };

    let summary = crate::store::CardSummary {
        mailbox_folder: "inbox".into(),
        card_type: if is_watchdog { "guard_ask" } else { "review_verdict" }.into(),
        severity: severity.into(),
        header: crate::store::CardHeader {
            title: item.title.clone(),
            breadcrumb: format!("{project_name} > @{} > {kind}", item.owner_bot.as_str()),
            executor_model: item.owner_bot.as_str().into(),
            reviewer_model: Some("critic".into()),
            difficulty: "medium".into(),
        },
        ten_second_box: crate::store::TenSecondBox {
            done: first_line,
            proof: if is_watchdog {
                "Circuit breaker halted bot execution.".into()
            } else {
                format!("{} file(s) changed.", changed_files.len())
            },
            unproven: vec![],
            silent_decisions: vec![],
        },
        gates: crate::store::CardGates {
            kripke: "true".into(),
            danger_flags: vec![],
            unchecked_paths: vec![],
            can_quick_approve: !is_watchdog,
        },
        compressed_milestones: vec![],
        attachments: crate::store::CardAttachments {
            review_html_path: None,
            diff_ref: None,
            tournament_gems: vec![],
            second_opinion: None,
        },
        actions: if is_watchdog {
            vec!["reject".into()]
        } else {
            vec!["approve".into(), "reject".into()]
        },
    };

    let now_rfc = chrono::DateTime::from_timestamp_millis(now_ms)
        .unwrap_or_else(chrono::Utc::now)
        .to_rfc3339();
    let card_row = crate::store::CardRow {
        id: card_id,
        campaign_id: None,
        project_id,
        run_id: None,
        mailbox_folder: "inbox".into(),
        card_type: summary.card_type.clone(),
        severity: severity.into(),
        title: item.title.clone(),
        summary_json: serde_json::to_string(&summary).unwrap_or_else(|_| "{}".into()),
        payload_json: json!({
            "project_name": project_name,
            "work_item_id": item.id,
            "owner_bot": item.owner_bot.as_str(),
            "assistant_summary": full_report,
            "changed_files": changed_files,
            "archetype": archetype,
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
    let _ = state.v2.store.upsert_card(&card_row);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::watchers::WorktreeWatcherRegistry;
    use orca_acp::{CompactionConfig, IdleCompactionController};
    use orca_mcp::SharedMcpHost;
    use orca_protocol::{AppKind, BotId, ProjectConfig, ProjectRecord, WorkLane};
    use orca_pty::PtyHost;
    use orca_storage::{
        CoreDb, EnqueueWorkItemInput, IndexDb, NewKnowledgeEntryInput, ProjectStateCardRecord,
    };
    use orca_workspace::fs_ops::SelfWriteRegistry;
    use std::collections::HashMap;
    use std::sync::Mutex as StdMutex;
    use tempfile::tempdir;
    use tokio::sync::Mutex;

    struct FakeRunner {
        seen_requests: StdMutex<Vec<AgentTurnRequest>>,
        writer_reply: String,
        critic_reply: String,
    }

    impl WorkAgentRunner for FakeRunner {
        fn run_turn(
            &self,
            req: AgentTurnRequest,
        ) -> Pin<Box<dyn Future<Output = Result<AgentTurnOutput, String>> + Send + '_>> {
            let reply = if req.is_critic {
                self.critic_reply.clone()
            } else {
                self.writer_reply.clone()
            };
            self.seen_requests.lock().unwrap().push(req);
            Box::pin(async move {
                Ok(AgentTurnOutput {
                    text: reply,
                    duration_ms: 42,
                })
            })
        }
    }

    fn setup_state(dir: &Path) -> Arc<DaemonState> {
        let core_db = CoreDb::open_in_memory().unwrap();
        core_db
            .upsert_project(&ProjectRecord {
                id: "proj-1".into(),
                name: "demo".into(),
                root_path: dir.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 1,
            })
            .unwrap();
        Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db: IndexDb::open_in_memory().unwrap(),
            pty_host: PtyHost::new(dir.join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(CompactionConfig::default())),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: crate::ledger::resolve_ledger_dir(),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [
                Arc::new(tokio::sync::Semaphore::new(2)),
                Arc::new(tokio::sync::Semaphore::new(2)),
            ],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(orca_acp::WarmAcpPool::default()),
            suspended_sessions: Arc::new(orca_acp::SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2: {
                let v2_dir = std::env::temp_dir().join(format!("orca-v2-test-{}", uuid::Uuid::new_v4().simple()));
                Arc::new(crate::v2_rpc::V2Runtime::init(&v2_dir, &v2_dir, &v2_dir.join("ledger")).unwrap())
            },
            shutdown: Arc::new(Notify::new()),
        })
    }

    #[test]
    fn permission_ceiling_honors_read_only_default_and_forces_critic_read_only() {
        let base = BotDefinition {
            id: BotId::Worker,
            display_name: "Worker".into(),
            role: None,
            soul_md: None,
            soul_sha256: None,
            memory_md: None,
            memory_sha256: None,
            max_concurrent_dispatches: None,
            read_only_default: Some(true),
            auto_promote_min_clean_streak: None,
            model_policy: None,
            review_pipeline: None,
        };
        assert_eq!(
            resolve_permission_mode(Some(&base), false),
            PermissionMode::Ask
        );
        let mut editable = base.clone();
        editable.read_only_default = Some(false);
        assert_eq!(
            resolve_permission_mode(Some(&editable), false),
            PermissionMode::Auto
        );
        // Critic is always read-only regardless of the bot setting.
        assert_eq!(
            resolve_permission_mode(Some(&editable), true),
            PermissionMode::Ask
        );
        // Unset defaults to the strictest mode.
        assert_eq!(resolve_permission_mode(None, false), PermissionMode::Ask);
    }

    #[tokio::test]
    async fn executor_injects_kernels_writes_artifacts_and_creates_decision_gate() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(config_root.join("bots/worker")).unwrap();
        std::fs::create_dir_all(config_root.join("roles/critic")).unwrap();
        std::fs::write(config_root.join("bots/worker/SOUL.md"), "APP_SOUL_SENTINEL").unwrap();
        std::fs::write(config_root.join("bots/worker/MEMORY.md"), "APP_MEMORY_SENTINEL").unwrap();
        std::fs::write(config_root.join("roles/critic/SOUL.md"), "CRITIC_SOUL_SENTINEL").unwrap();

        let state = setup_state(dir.path());
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-exec-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-exec-1".into(),
                title: "Fix invoice rounding".into(),
                priority: 10,
                payload: json!({ "prompt": "Check BigDecimal rounding in invoices." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied BigDecimal HALF_EVEN rounding and added unit tests.".into(),
            critic_reply: r#"{"summary":"Claims match brief","wrong_count":0,"doubtful_count":0,"claims":[{"claim":"rounding fixed","verdict":"pass","evidence":"unit tests"}]}"#.into(),
        });

        let processed = drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await;
        assert_eq!(processed, 1);

        let item = state.core_db.get_work_item("wi-exec-1").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::ReviewReady);
        assert!(item.eval_digest.is_some());
        assert!(item.critic_digest.is_some());
        assert!(item.gate_digest.is_some());
        assert!(item.pack_digest.is_some());
        // Stage 0: kernel lineage is stamped from the loaded bot/app definitions.
        assert!(item.kernel_soul_sha.is_some());
        assert!(item.kernel_memory_sha.is_some());
        assert_eq!(item.model_id, None);

        let gates = state.core_db.list_decision_gates(None, true, 50).unwrap();
        assert_eq!(gates.len(), 1);
        assert_eq!(gates[0].id, "gate-wi-exec-1");

        let seen = runner.seen_requests.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(!seen[0].is_critic);
        assert_eq!(seen[0].permission_mode, PermissionMode::Ask);
        assert!(seen[0].instructions_text.contains("APP_SOUL_SENTINEL"));
        assert!(seen[0].instructions_text.contains("APP_MEMORY_SENTINEL"));
        assert!(seen[1].is_critic);
        assert_eq!(seen[1].permission_mode, PermissionMode::Ask);
        assert!(seen[1].instructions_text.contains("CRITIC_SOUL_SENTINEL"));
        assert_ne!(seen[0].session_id, seen[1].session_id);
        assert!(seen[1].prompt_text.contains("Applied BigDecimal HALF_EVEN"));
        assert!(runs_root.join("wi-exec-1/review.html").is_file());
    }

    #[tokio::test]
    async fn executor_bounces_on_critic_wrong_count_and_fails_closed_on_bad_json() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();

        let state = setup_state(dir.path());
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-exec-2".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-exec-2".into(),
                title: "Bad critic output".into(),
                priority: 10,
                payload: json!({ "prompt": "Test fail closed" }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Some draft output".into(),
            critic_reply: "not json at all".into(),
        });

        let processed = drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await;
        assert_eq!(processed, 3); // retries immediately via Queued bounce until max_attempts=3

        let item = state.core_db.get_work_item("wi-exec-2").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::Failed);
        assert_eq!(item.attempt, item.max_attempts);
        assert!(item
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("wrong_count=1"));
        assert!(state
            .core_db
            .list_decision_gates(None, true, 50)
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn executor_uses_review_pipeline_critic_model_distinct_from_writer() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(config_root.join("bots/lead")).unwrap();
        std::fs::write(
            config_root.join("bots/lead/bot.yaml"),
            r#"
id: lead
name: Team Lead
model_policy:
  provider: copilot
  family: minimax
  pinned_model: magpie/workbuddy-ai/minimax-m4
  upgrade_policy: propose_after_eval
  fallback_models: []
  on_missing_pin: fail_closed
review_pipeline:
  enabled: true
  max_rounds: 3
  steps:
    - role: drafter
      use_bot_model: true
    - role: reviewer
      use_bot_model: false
      provider: copilot
      family: deepseek
      pinned_model: magpie/workbuddy-ai/deepseek-v4.1-flash
      upgrade_policy: propose_after_eval
"#,
        )
        .unwrap();

        let state = setup_state(dir.path());
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-exec-3".into(),
                app_id: "fleet".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Lead,
                dedupe_key: "k-exec-3".into(),
                title: "Cross-family review check".into(),
                priority: 10,
                payload: json!({ "prompt": "Audit plan." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Draft plan prepared.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });

        let processed = drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await;
        assert_eq!(processed, 1);

        let seen = runner.seen_requests.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(
            seen[0].model.as_deref(),
            Some("magpie/workbuddy-ai/minimax-m4")
        );
        assert_eq!(
            seen[1].model.as_deref(),
            Some("magpie/workbuddy-ai/deepseek-v4.1-flash")
        );
    }

    fn seed_knowledge(
        state: &Arc<DaemonState>,
        id: &str,
        scope: &str,
        scope_id: Option<&str>,
        title: &str,
        body: &str,
        expires_at: Option<i64>,
    ) {
        let entry = state
            .core_db
            .insert_knowledge_entry(&NewKnowledgeEntryInput {
                id: id.into(),
                scope: scope.into(),
                scope_id: scope_id.map(ToOwned::to_owned),
                kind: "pattern".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: title.into(),
                body: body.into(),
                applies_when: None,
                failure_boundary: None,
                provenance_json: "{}".into(),
                evidence_status: "verified".into(),
                evidence_ref: None,
                conflict_with: None,
                manual_override: false,
                expires_at,
                now_ms: 1000,
                source_file: None,
                source_hash: None,
                trigger_traits: vec![],
                authority_level: "stack_rule".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: None,
                material_facts: Vec::new(),
                narrowing_clauses: Vec::new(),
            })
            .unwrap();
        state
            .index_db
            .upsert_knowledge_fts(
                &entry.id,
                &entry.scope,
                entry.scope_id.as_deref(),
                &entry.kind,
                &entry.status,
                &entry.trust_tier,
                &entry.title,
                &entry.body,
                entry.updated_at,
            )
            .unwrap();
    }

    #[tokio::test]
    async fn executor_retrieves_scoped_knowledge_in_turn_delta_and_records_citation() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(dir.path());

        seed_knowledge(
            &state,
            "kn-global",
            "global",
            None,
            "Invoice rounding",
            "Use HALF_EVEN for invoice rounding",
            None,
        );
        seed_knowledge(
            &state,
            "kn-app",
            "app",
            Some("billing-api"),
            "Invoice rounding guard",
            "Guard negative invoices",
            None,
        );
        seed_knowledge(
            &state,
            "kn-other",
            "app",
            Some("other-app"),
            "Invoice rounding other",
            "SHOULD_NOT_APPEAR",
            None,
        );
        seed_knowledge(
            &state,
            "kn-expired",
            "global",
            None,
            "Invoice rounding expired",
            "EXPIRED_SHOULD_NOT_APPEAR",
            Some(500),
        );

        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-know-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-know-1".into(),
                title: "Fix invoice rounding".into(),
                priority: 10,
                payload: json!({ "prompt": "Check invoice rounding behavior." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied HALF_EVEN rounding.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });
        assert_eq!(
            drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await,
            1
        );

        let seen = runner.seen_requests.lock().unwrap();
        let instructions = &seen[0].instructions_text;
        assert!(instructions.contains("HALF_EVEN"));
        assert!(instructions.contains("Guard negative invoices"));
        assert!(instructions.contains("Retrieved Advisory Knowledge"));
        assert!(!instructions.contains("SHOULD_NOT_APPEAR"));
        assert!(!instructions.contains("EXPIRED_SHOULD_NOT_APPEAR"));
        drop(seen);

        let global = state
            .core_db
            .get_knowledge_entry("kn-global")
            .unwrap()
            .unwrap();
        assert_eq!(global.citation_count, 1);
        assert!(global.distinct_projects.contains(&"billing-api".to_string()));
        let other = state
            .core_db
            .get_knowledge_entry("kn-other")
            .unwrap()
            .unwrap();
        assert_eq!(other.citation_count, 0);

        let item = state
            .core_db
            .get_work_item("wi-know-1")
            .unwrap()
            .unwrap();
        let blocks = build_knowledge_turn_delta_blocks(&state, &item, Utc::now().timestamp_millis());
        assert!(!blocks.is_empty());
        assert!(blocks.iter().all(|b| b.cache_tier == CacheTier::TurnDelta));

        let stable = vec![PromptBlock {
            id: "kernel".into(),
            label: "Kernel".into(),
            trust: TrustLevel::System,
            cache_tier: CacheTier::ImmutableKernel,
            max_bytes: None,
            body: "STABLE_KERNEL".into(),
        }];
        let mut one_hit = stable.clone();
        one_hit.extend(blocks);
        let mut two_hits = stable.clone();
        two_hits.push(PromptBlock {
            id: "knowledge.retrieved.advisory".into(),
            label: "Retrieved Advisory Knowledge (Untrusted Data)".into(),
            trust: TrustLevel::UntrustedRepo,
            cache_tier: CacheTier::TurnDelta,
            max_bytes: None,
            body: "additional dynamic hit".into(),
        });
        let compiled_one = compile_prompt_ir(&one_hit);
        let compiled_two = compile_prompt_ir(&two_hits);
        let marker = "## Retrieved Advisory Knowledge";
        let prefix_one = compiled_one.split(marker).next().unwrap();
        let prefix_two = compiled_two.split(marker).next().unwrap();
        assert_eq!(prefix_one, prefix_two);
        assert!(prefix_one.contains("STABLE_KERNEL"));
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn init_git_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "Test"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
    }

    fn commit_all(dir: &Path, msg: &str) {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-m", msg]);
    }

    struct ScriptedRunner {
        seen_requests: StdMutex<Vec<AgentTurnRequest>>,
        writer_reply: String,
        critic_reply: String,
        writer_edits: Vec<(String, Option<String>)>,
    }

    impl WorkAgentRunner for ScriptedRunner {
        fn run_turn(
            &self,
            req: AgentTurnRequest,
        ) -> Pin<Box<dyn Future<Output = Result<AgentTurnOutput, String>> + Send + '_>> {
            if !req.is_critic {
                for (rel, content) in &self.writer_edits {
                    let target = req.cwd.join(rel);
                    match content {
                        Some(text) => {
                            if let Some(parent) = target.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let _ = std::fs::write(&target, text);
                        }
                        None => {
                            let _ = std::fs::remove_file(&target);
                        }
                    }
                }
            }
            let reply = if req.is_critic {
                self.critic_reply.clone()
            } else {
                self.writer_reply.clone()
            };
            self.seen_requests.lock().unwrap().push(req);
            Box::pin(async move {
                Ok(AgentTurnOutput {
                    text: reply,
                    duration_ms: 11,
                })
            })
        }
    }

    fn read_eval_report(runs_root: &Path, item_id: &str) -> EvalReport {
        let bytes = std::fs::read(runs_root.join(item_id).join("eval_report.json")).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn failure_signature_normalizes_noisy_tool_output() {
        let first = normalize_signature(
            "ruff:C:\\temp\\.tmp.Ab12Cd34\\file.py failed at 2026-12-21T08:17:24Z uuid 550e8400-e29b-41d4-a716-446655440000 duration 42ms hash deadbeef12",
        );
        let second = normalize_signature(
            "ruff:C:\\temp\\.tmp.Zz98Yy76\\file.py failed at 2026-12-22T11:02:59Z uuid 123e4567-e89b-12d3-a456-426614174000 duration 517ms hash a1b2c3d4e5",
        );
        assert_eq!(first, second);

        let different = normalize_signature("ruff:C:\\temp\\.tmp.Zz98Yy76\\file.py missing import");
        assert_ne!(first, different);
    }

    #[tokio::test]
    async fn executor_test_tampering_hard_vetoes_critic_before_review() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_git_repo(&repo);
        std::fs::create_dir_all(repo.join("tests")).unwrap();
        std::fs::write(
            repo.join("tests/test_calc.py"),
            "def test_ok():\n    assert 1 == 1\n    assert 2 == 2\n",
        )
        .unwrap();
        commit_all(&repo, "base");

        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(&repo);
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-tamper-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-tamper-1".into(),
                title: "Change invoice rounding".into(),
                priority: 10,
                payload: json!({ "prompt": "Fix rounding." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(ScriptedRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Updated rounding and tests.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
            writer_edits: vec![(
                "tests/test_calc.py".into(),
                Some(
                    "import pytest\n\ndef test_ok():\n    assert 1 == 1\n    assert 2 == 2\n\n@pytest.mark.skip(reason='flaky')\ndef test_skip():\n    assert 3 == 3\n"
                        .into(),
                ),
            )],
        });

        let claimed = state
            .core_db
            .claim_next_work_item(EXECUTOR_OWNER_ID, None, EXECUTOR_LEASE_TTL_MS, 1000)
            .unwrap()
            .unwrap();
        let err = execute_claimed_work_item(&state, runner.as_ref(), &config_root, &runs_root, claimed, 1000)
            .await
            .unwrap_err();
        assert!(err.contains("test_tampering"), "err: {err}");

        let item = state.core_db.get_work_item("wi-tamper-1").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::Queued);
        assert_eq!(item.attempt, 1);
        assert_eq!(runner.seen_requests.lock().unwrap().len(), 1);

        let eval = read_eval_report(&runs_root, "wi-tamper-1");
        assert!(!eval.passed);
        let tamper = eval
            .checks
            .iter()
            .find(|c| c.name == "test_tampering")
            .unwrap();
        assert!(!tamper.passed);
        assert!(tamper.detail.as_deref().unwrap_or("").contains("skip"));
        assert_eq!(tamper.evidence_status, "verified");
    }

    #[tokio::test]
    async fn executor_blast_radius_circuit_breaker_escalates_with_gate() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_git_repo(&repo);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/a.py"), "x = 1\n").unwrap();
        std::fs::write(repo.join("package.json"), "{\"name\":\"demo\"}\n").unwrap();
        commit_all(&repo, "base");

        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(&repo);
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-blast-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-blast-1".into(),
                title: "Tweak rounding".into(),
                priority: 10,
                payload: json!({ "prompt": "Fix rounding.", "planned_files": ["src/a.py"] }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(ScriptedRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Updated rounding and package manifest.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
            writer_edits: vec![
                ("src/a.py".into(), Some("x = 2\n".into())),
                ("package.json".into(), Some("{\"name\":\"demo\",\"version\":\"1.0.1\"}\n".into())),
            ],
        });

        let processed = drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await;
        assert_eq!(processed, 1);

        let item = state.core_db.get_work_item("wi-blast-1").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::Failed);
        assert!(item
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("blast_radius"));
        assert_eq!(runner.seen_requests.lock().unwrap().len(), 1);

        let gates = state.core_db.list_decision_gates(None, true, 50).unwrap();
        assert_eq!(gates.len(), 1);
        assert_eq!(gates[0].id, "gate-wi-blast-1-circuit");
        let gate = state
            .core_db
            .get_decision_gate(&gates[0].id)
            .unwrap()
            .unwrap();
        let option_ids: Vec<&str> = gate.options.iter().map(|o| o.id.as_str()).collect();
        assert!(option_ids.contains(&"override"));
        assert!(option_ids.contains(&"abort"));

        let breaker: serde_json::Value = serde_json::from_slice(
            &std::fs::read(runs_root.join("wi-blast-1/circuit_breaker.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(breaker["breaker"], "blast_radius");
        let events = state
            .core_db
            .list_governance_events(Some("circuit_breaker_tripped"), 10)
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].entity_id.as_deref(), Some("wi-blast-1"));
        let eval = read_eval_report(&runs_root, "wi-blast-1");
        assert!(!eval.passed);
        assert!(eval
            .checks
            .iter()
            .any(|c| c.name == "circuit_breaker_blast_radius" && !c.passed));
    }

    #[tokio::test]
    async fn executor_inventory_spillover_requires_census_and_allows_listed_caller() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_git_repo(&repo);
        std::fs::create_dir_all(repo.join("src/auth")).unwrap();
        std::fs::write(
            repo.join("src/auth/service.py"),
            "def service():\n    return 1\n",
        )
        .unwrap();
        std::fs::write(
            repo.join("src/auth/caller_a.py"),
            "from service import service\n\n\ndef caller():\n    return service()\n",
        )
        .unwrap();
        std::fs::write(
            repo.join("src/auth/caller_b.py"),
            "from service import service\n\n\ndef caller():\n    return service()\n",
        )
        .unwrap();
        commit_all(&repo, "base");

        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(&repo);
        state
            .core_db
            .upsert_project_state_card(
                &ProjectStateCardRecord {
                    project_id: "proj-1".into(),
                    status: "active".into(),
                    zone: "ergodic_sandbox".into(),
                    blocker_waiting_on: None,
                    next_action: None,
                    evidence_status: "verified".into(),
                    follow_up_date: None,
                    owner_note: None,
                    owner_note_locked: true,
                    updated_at: 1,
                    app_tier: "A".into(),
                    active_epoch_sha: None,
                },
                true,
            )
            .unwrap();

        std::fs::create_dir_all(runs_root.join("wi-inv-ok")).unwrap();
        std::fs::write(
            runs_root.join("wi-inv-ok/inventory.json"),
            r#"{"callers":[{"path":"src/auth/caller_b.py"}]}"#,
        )
        .unwrap();

        for (id, dedupe) in [("wi-inv-ok", "k-inv-ok"), ("wi-inv-bad", "k-inv-bad")] {
            state
                .core_db
                .enqueue_work_item(&EnqueueWorkItemInput {
                    id: id.into(),
                    app_id: "billing-api".into(),
                    app_kind: AppKind::Service,
                    owner_bot: BotId::Worker,
                    dedupe_key: dedupe.into(),
                    title: "Adjust auth service".into(),
                    priority: 10,
                    payload: json!({ "prompt": "Change auth.", "planned_files": ["src/auth/service.py"] }),
                    now_ms: 1000,
                    lane: WorkLane::Ops,
                    campaign_id: None,
                    wave_id: None,
                    track: None,
                })
                .unwrap();
        }

        let runner = Arc::new(ScriptedRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Updated auth service and caller b.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
            writer_edits: vec![
                (
                    "src/auth/service.py".into(),
                    Some("def service():\n    return 2\n".into()),
                ),
                (
                    "src/auth/caller_b.py".into(),
                    Some("from service import service\n\n\ndef caller():\n    return service() + 1\n".into()),
                ),
            ],
        });

        let processed = drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await;
        assert_eq!(processed, 2);

        let ok = state.core_db.get_work_item("wi-inv-ok").unwrap().unwrap();
        assert_eq!(ok.state, WorkItemState::ReviewReady);
        let bad = state.core_db.get_work_item("wi-inv-bad").unwrap().unwrap();
        assert_eq!(bad.state, WorkItemState::Failed);
        assert!(bad
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("inventory_spillover"));
        let breaker: serde_json::Value = serde_json::from_slice(
            &std::fs::read(runs_root.join("wi-inv-bad/circuit_breaker.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(breaker["breaker"], "inventory_spillover");
    }

    #[tokio::test]
    async fn executor_two_strike_thrashing_escalates_with_escape_hatch() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_git_repo(&repo);
        std::fs::create_dir_all(repo.join("tests")).unwrap();
        std::fs::write(
            repo.join("tests/test_calc.py"),
            "def test_ok():\n    assert 1 == 1\n    assert 2 == 2\n",
        )
        .unwrap();
        commit_all(&repo, "base");

        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(&repo);
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-thrash-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-thrash-1".into(),
                title: "Change rounding tests".into(),
                priority: 10,
                payload: json!({ "prompt": "Fix rounding." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(ScriptedRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Updated rounding tests.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
            writer_edits: vec![(
                "tests/test_calc.py".into(),
                Some(
                    "import pytest\n\ndef test_ok():\n    assert 1 == 1\n    assert 2 == 2\n\n@pytest.mark.skip(reason='flaky')\ndef test_skip():\n    assert 3 == 3\n"
                        .into(),
                ),
            )],
        });

        let processed = drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await;
        assert_eq!(processed, 2);

        let item = state.core_db.get_work_item("wi-thrash-1").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::Failed);
        assert_eq!(item.attempt, 2);
        assert!(item.last_error.as_deref().unwrap_or("").contains("thrashing"));
        assert_eq!(runner.seen_requests.lock().unwrap().len(), 2);

        let gates = state.core_db.list_decision_gates(None, true, 50).unwrap();
        assert_eq!(gates.len(), 1);
        assert_eq!(gates[0].id, "gate-wi-thrash-1-circuit");
        let gate = state
            .core_db
            .get_decision_gate(&gates[0].id)
            .unwrap()
            .unwrap();
        let escape = gate
            .options
            .iter()
            .find(|o| o.id == "escape_hatch")
            .unwrap();
        assert!(escape.recommended);

        let breaker: serde_json::Value = serde_json::from_slice(
            &std::fs::read(runs_root.join("wi-thrash-1/circuit_breaker.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(breaker["breaker"], "thrashing");
        let eval = read_eval_report(&runs_root, "wi-thrash-1");
        assert!(!eval.passed);
        assert!(eval
            .checks
            .iter()
            .any(|c| c.name == "circuit_breaker_thrashing" && !c.passed));
    }

    #[tokio::test]
    async fn executor_injects_skeleton_facts_only_and_filters_narrowed_entries() {
        use orca_protocol::{MaterialFact, NarrowingClause};

        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(dir.path());

        // Entry with a typed skeleton: body holds obiter dicta that must NOT be injected.
        seed_knowledge(
            &state,
            "kn-skel",
            "global",
            None,
            "Invoice rounding rule",
            "OBITER_DICTA_SHOULD_NOT_APPEAR invoice rounding background prose",
            None,
        );
        state
            .core_db
            .set_knowledge_skeleton(
                "kn-skel",
                &[MaterialFact::new(
                    "Use HALF_EVEN for invoice rounding",
                    "Use HALF_EVEN for invoice rounding",
                    "adr-12",
                )],
                &[],
                1100,
            )
            .unwrap();

        // Entry whose narrowing clause matches this work item's app -> must be filtered out.
        seed_knowledge(
            &state,
            "kn-narrowed",
            "global",
            None,
            "Invoice rounding narrowed",
            "invoice rounding NARROWED_CLAIM_SHOULD_NOT_APPEAR",
            None,
        );
        state
            .core_db
            .set_knowledge_skeleton(
                "kn-narrowed",
                &[MaterialFact::new(
                    "NARROWED_CLAIM_SHOULD_NOT_APPEAR",
                    "NARROWED_CLAIM_SHOULD_NOT_APPEAR",
                    "adr-13",
                )],
                &[NarrowingClause::new("app_id=billing-api", Some("adr-13".into()))],
                1100,
            )
            .unwrap();

        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-skel-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-skel-1".into(),
                title: "Fix invoice rounding".into(),
                priority: 10,
                payload: json!({ "prompt": "Check invoice rounding behavior." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied HALF_EVEN rounding.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });
        assert_eq!(
            drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await,
            1
        );

        let seen = runner.seen_requests.lock().unwrap();
        let instructions = &seen[0].instructions_text;
        assert!(instructions.contains("Use HALF_EVEN for invoice rounding"));
        assert!(instructions.contains("quote: \"Use HALF_EVEN for invoice rounding\""));
        assert!(instructions.contains("evidence: adr-12"));
        assert!(!instructions.contains("OBITER_DICTA_SHOULD_NOT_APPEAR"));
        assert!(!instructions.contains("NARROWED_CLAIM_SHOULD_NOT_APPEAR"));
    }

    #[tokio::test]
    async fn executor_serves_repeat_work_from_result_cache_without_agent_turns() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(dir.path());

        let enqueue = |id: &str| EnqueueWorkItemInput {
            id: id.into(),
            app_id: "billing-api".into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: "k-cache-1".into(),
            title: "Fix invoice rounding".into(),
            priority: 10,
            payload: json!({ "prompt": "Check invoice rounding behavior." }),
            now_ms: 1000,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        };
        state.core_db.enqueue_work_item(&enqueue("wi-cache-1")).unwrap();
        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied HALF_EVEN rounding.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });
        assert_eq!(
            drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await,
            1
        );
        assert_eq!(runner.seen_requests.lock().unwrap().len(), 2);

        let first = state.core_db.get_work_item("wi-cache-1").unwrap().unwrap();
        let snap = crate::eval_toolchain::snapshot_dirty_files(dir.path());
        let ctx = ResultCacheContext {
            repo_head_sha: crate::eval_toolchain::git_head_sha(dir.path()),
            dirty_snapshot_sha: snap.digest_sha256(),
            mounted_skills: vec![],
            upstream_dep_digests: vec![],
        };
        let key = compute_result_cache_key(&first, first.model_id.as_deref(), &ctx);
        let cached = state.core_db.get_result_cache(&key).unwrap().expect("cache entry");
        assert_eq!(cached.hit_count, 0);

        // Free the dedupe slot, then re-run identical work under a new id.
        state
            .core_db
            .transition_work_item(&TransitionWorkItemArgs {
                work_item_id: "wi-cache-1".into(),
                next_state: WorkItemState::Failed,
                lease_owner: None,
                renew_lease_ttl_ms: None,
                last_error: Some("simulated retry".into()),
                eval_digest: None,
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms: 2000,
            })
            .unwrap();
        state.core_db.enqueue_work_item(&enqueue("wi-cache-2")).unwrap();
        assert_eq!(
            drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await,
            1
        );
        assert_eq!(
            runner.seen_requests.lock().unwrap().len(),
            2,
            "cache hit must not invoke writer or critic turns"
        );

        let second = state.core_db.get_work_item("wi-cache-2").unwrap().unwrap();
        assert_eq!(second.state, WorkItemState::ReviewReady);
        let cached = state.core_db.get_result_cache(&key).unwrap().unwrap();
        assert_eq!(cached.hit_count, 1);
        assert!(cached.last_hit_at.is_some());
        let eval_json =
            std::fs::read_to_string(runs_root.join("wi-cache-2/eval_report.json")).unwrap();
        assert!(eval_json.contains("served from result cache"));
        assert!(runs_root.join("wi-cache-2/review.html").is_file());
    }

    #[tokio::test]
    async fn executor_records_used_when_writer_cites_an_impressed_entry() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(dir.path());

        seed_knowledge(
            &state,
            "kn-used-1",
            "global",
            None,
            "Invoice rounding",
            "Use HALF_EVEN for invoice rounding",
            None,
        );
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-used-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-used-1".into(),
                title: "Fix invoice rounding".into(),
                priority: 10,
                payload: json!({ "prompt": "Check invoice rounding behavior." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied HALF_EVEN per [kn-used-1].".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });
        assert_eq!(
            drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await,
            1
        );

        let entry = state.core_db.get_knowledge_entry("kn-used-1").unwrap().unwrap();
        assert_eq!(entry.impression_count, 1);
        assert_eq!(entry.used_count, 1);
        assert_eq!(entry.helped_count, 0);
        let citations = state
            .core_db
            .list_knowledge_citations_for_work_item("wi-used-1")
            .unwrap();
        assert!(citations.iter().any(|(id, ev)| id == "kn-used-1" && ev == "used"));
    }

    #[tokio::test]
    async fn executor_gates_auto_permission_behind_autonomy_grant_for_policy_contracts() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(config_root.join("bots/worker")).unwrap();
        std::fs::write(config_root.join("bots/worker/bot.yaml"), "id: worker\nname: Worker\n").unwrap();
        std::fs::write(
            config_root.join("bots/worker/contract.yaml"),
            "id: worker\ndisplay_name: Worker\nenvelope:\n  permission_ceiling: auto\nautonomy_policy:\n  min_clean_streak: 1\n",
        )
        .unwrap();
        let state = setup_state(dir.path());

        let enqueue = |id: &str, dedupe: &str| EnqueueWorkItemInput {
            id: id.into(),
            app_id: "billing-api".into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: dedupe.into(),
            title: "Fix invoice rounding".into(),
            priority: 10,
            payload: json!({ "prompt": format!("Check invoice rounding behavior for {dedupe}.") }),
            now_ms: 1000,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        };
        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied HALF_EVEN rounding.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });

        // No grant yet: policy contract caps Auto behind a grant, so writer runs Ask.
        state.core_db.enqueue_work_item(&enqueue("wi-auto-1", "k-auto-1")).unwrap();
        let processed = drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await;
        let dbg_item = state.core_db.get_work_item("wi-auto-1").unwrap().unwrap();
        assert_eq!(processed, 1, "state={:?} err={:?}", dbg_item.state, dbg_item.last_error);
        {
            let seen = runner.seen_requests.lock().unwrap();
            assert_eq!(seen[0].permission_mode, PermissionMode::Ask);
            assert_eq!(seen[1].permission_mode, PermissionMode::Ask);
        }

        // Active grant for this app -> writer runs Auto, critic still Ask.
        state
            .core_db
            .grant_autonomy("worker", "billing-api", "auto", "{}", "test", None, 1500)
            .unwrap();
        state.core_db.enqueue_work_item(&enqueue("wi-auto-2", "k-auto-2")).unwrap();
        assert_eq!(
            drain_queued_work_items(&state, runner.clone() as Arc<dyn WorkAgentRunner>, &config_root, &runs_root).await,
            1
        );
        let seen = runner.seen_requests.lock().unwrap();
        assert_eq!(seen.len(), 4);
        assert_eq!(seen[2].permission_mode, PermissionMode::Auto);
        assert_eq!(seen[3].permission_mode, PermissionMode::Ask);
    }

    #[tokio::test]
    async fn executor_runs_declared_deterministic_solver_without_agent_turns() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn x() {}").unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
        std::fs::write(dir.path().join("node_modules/pkg/index.js"), "ignored").unwrap();

        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-solver-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-solver-1".into(),
                title: "Inventory the repository".into(),
                priority: 10,
                payload: json!({
                    "solver": { "kind": "file_inventory", "params": { "root": "." } },
                    "prompt": "List repository files."
                }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "SHOULD_NOT_BE_USED".into(),
            critic_reply: r#"{"summary":"bad","wrong_count":1,"doubtful_count":0,"claims":[]}"#.into(),
        });
        assert_eq!(
            drain_queued_work_items(
                &state,
                runner.clone() as Arc<dyn WorkAgentRunner>,
                &config_root,
                &runs_root
            )
            .await,
            1
        );
        assert!(
            runner.seen_requests.lock().unwrap().is_empty(),
            "deterministic solver tier must bypass writer and critic turns"
        );

        let item = state.core_db.get_work_item("wi-solver-1").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::ReviewReady);
        let eval_json =
            std::fs::read_to_string(runs_root.join("wi-solver-1/eval_report.json")).unwrap();
        assert!(eval_json.contains("solver_verified"));
        assert!(eval_json.contains("bypassed by deterministic solver file_inventory"));
        let critic_json =
            std::fs::read_to_string(runs_root.join("wi-solver-1/critic_report.json")).unwrap();
        assert!(critic_json.contains("Deterministic solver file_inventory"));
        let html = std::fs::read_to_string(runs_root.join("wi-solver-1/review.html")).unwrap();
        assert!(html.contains("Files: 2"));
        assert!(html.contains("src/lib.rs (13 bytes)"));
        assert!(!html.contains("node_modules"));
        assert!(runs_root.join("wi-solver-1/decision-gate.json").is_file());

        // Solver output is cheap and deterministic: it must not pollute the LLM result cache.
        let snap = crate::eval_toolchain::snapshot_dirty_files(dir.path());
        let ctx = ResultCacheContext {
            repo_head_sha: crate::eval_toolchain::git_head_sha(dir.path()),
            dirty_snapshot_sha: snap.digest_sha256(),
            mounted_skills: vec![],
            upstream_dep_digests: vec![],
        };
        let key = compute_result_cache_key(&item, item.model_id.as_deref(), &ctx);
        assert!(state.core_db.get_result_cache(&key).unwrap().is_none());
    }

    #[tokio::test]
    async fn executor_falls_back_to_llm_when_solver_kind_is_unknown() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(dir.path());

        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-solver-unknown".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-solver-unknown".into(),
                title: "Unknown solver falls back".into(),
                priority: 10,
                payload: json!({ "solver": "does_not_exist", "prompt": "Do the task." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "LLM writer handled it.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });
        assert_eq!(
            drain_queued_work_items(
                &state,
                runner.clone() as Arc<dyn WorkAgentRunner>,
                &config_root,
                &runs_root
            )
            .await,
            1
        );
        assert_eq!(runner.seen_requests.lock().unwrap().len(), 2);
        let item = state
            .core_db
            .get_work_item("wi-solver-unknown")
            .unwrap()
            .unwrap();
        assert_eq!(item.state, WorkItemState::ReviewReady);
        let eval_json =
            std::fs::read_to_string(runs_root.join("wi-solver-unknown/eval_report.json")).unwrap();
        assert!(!eval_json.contains("solver_verified"));
    }

    #[tokio::test]
    async fn executor_ignores_preexisting_dirty_wip_and_posts_bot_chat_completion() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_git_repo(&repo);
        std::fs::create_dir_all(repo.join("tests")).unwrap();
        std::fs::write(
            repo.join("tests/test_wip.py"),
            "def test_ok():\n    assert 1 == 1\n    assert 2 == 2\n",
        )
        .unwrap();
        commit_all(&repo, "base");

        // Pre-existing uncommitted human WIP (including a skip marker) BEFORE bot runs.
        std::fs::write(
            repo.join("tests/test_wip.py"),
            "import pytest\n@pytest.mark.skip(reason='human wip')\ndef test_ok():\n    assert 1 == 1\n",
        )
        .unwrap();

        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(&config_root).unwrap();
        let state = setup_state(&repo);
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-wip-chat-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-wip-chat-1".into(),
                title: "Analyze rounding edge case".into(),
                priority: 10,
                payload: json!({
                    "prompt": "Analyze rounding edge case.",
                    "chat_id": "group:war-room"
                }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Analysis complete: use Decimal HALF_EVEN.".into(),
            critic_reply: r#"{"summary":"solid analysis","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });

        let processed = drain_queued_work_items(
            &state,
            runner.clone() as Arc<dyn WorkAgentRunner>,
            &config_root,
            &runs_root,
        )
        .await;
        assert_eq!(processed, 1);

        let item = state
            .core_db
            .get_work_item("wi-wip-chat-1")
            .unwrap()
            .unwrap();
        assert_eq!(item.state, WorkItemState::ReviewReady);

        // Bot chat thread should receive the persisted completion message with gate_id.
        let msgs = state
            .core_db
            .list_bot_chat_messages("group:war-room", 20)
            .unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].work_item_id.as_deref(), Some("wi-wip-chat-1"));
        assert_eq!(msgs[0].gate_id.as_deref(), Some("gate-wi-wip-chat-1"));
        assert!(msgs[0].text.contains("HALF_EVEN"));
    }

    struct QuotaFallbackRunner {
        seen_models: StdMutex<Vec<Option<String>>>,
    }

    impl WorkAgentRunner for QuotaFallbackRunner {
        fn run_turn(
            &self,
            req: AgentTurnRequest,
        ) -> Pin<Box<dyn Future<Output = Result<AgentTurnOutput, String>> + Send + '_>> {
            let model = req.model.clone();
            self.seen_models.lock().unwrap().push(model.clone());
            Box::pin(async move {
                if !req.is_critic && model.as_deref() == Some("primary-model") {
                    return Err("HTTP 429 rate_limit_exceeded: quota exhausted".into());
                }
                let text = if req.is_critic {
                    r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into()
                } else {
                    "Recovered on fallback model.".into()
                };
                Ok(AgentTurnOutput {
                    text,
                    duration_ms: 10,
                })
            })
        }
    }

    #[tokio::test]
    async fn executor_rotates_to_fallback_model_on_429_quota_error() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_git_repo(&repo);
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let bot_dir = config_root.join("bots").join("worker");
        std::fs::create_dir_all(&bot_dir).unwrap();
        std::fs::write(
            bot_dir.join("bot.yaml"),
            r#"
id: worker
name: Worker
role: Test worker bot
model_policy:
  provider: copilot
  family: test
  pinned_model: primary-model
  on_missing_pin: fallback_and_alert
  fallback_models:
    - fallback-model-1
"#,
        )
        .unwrap();
        std::fs::write(bot_dir.join("SOUL.md"), "# App Bot\n").unwrap();
        std::fs::write(bot_dir.join("MEMORY.md"), "# Memory\n").unwrap();

        let state = setup_state(&repo);
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-quota-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-quota-1".into(),
                title: "Handle quota".into(),
                priority: 10,
                payload: json!({ "prompt": "Run." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(QuotaFallbackRunner {
            seen_models: StdMutex::new(vec![]),
        });
        assert_eq!(
            drain_queued_work_items(
                &state,
                runner.clone() as Arc<dyn WorkAgentRunner>,
                &config_root,
                &runs_root
            )
            .await,
            1
        );
        let models = runner.seen_models.lock().unwrap().clone();
        assert_eq!(models[0].as_deref(), Some("primary-model"));
        assert_eq!(models[1].as_deref(), Some("fallback-model-1"));
        let item = state.core_db.get_work_item("wi-quota-1").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::ReviewReady);
        assert_eq!(item.model_id.as_deref(), Some("fallback-model-1"));
    }

    struct CriticQuotaRunner {
        seen_critic_models: StdMutex<Vec<Option<String>>>,
    }

    impl WorkAgentRunner for CriticQuotaRunner {
        fn run_turn(
            &self,
            req: AgentTurnRequest,
        ) -> Pin<Box<dyn Future<Output = Result<AgentTurnOutput, String>> + Send + '_>> {
            let model = req.model.clone();
            if req.is_critic {
                self.seen_critic_models.lock().unwrap().push(model.clone());
            }
            Box::pin(async move {
                if req.is_critic {
                    return Err("HTTP 429 quota exhausted on critic model".into());
                }
                Ok(AgentTurnOutput {
                    text: "Writer completed cleanly.".into(),
                    duration_ms: 10,
                })
            })
        }
    }

    #[tokio::test]
    async fn executor_critic_429_never_rotates_onto_writer_model() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        init_git_repo(&repo);
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let bot_dir = config_root.join("bots").join("worker");
        std::fs::create_dir_all(&bot_dir).unwrap();
        std::fs::write(
            bot_dir.join("bot.yaml"),
            r#"
id: worker
name: Worker
role: Test worker bot
model_policy:
  provider: copilot
  family: test
  pinned_model: writer-model-a
  on_missing_pin: fallback_and_alert
  fallback_models:
    - alt-critic-b
review_pipeline:
  enabled: true
  steps:
    - role: drafter
      use_bot_model: true
    - role: reviewer
      provider: copilot
      pinned_model: critic-model-c
"#,
        )
        .unwrap();
        std::fs::write(bot_dir.join("SOUL.md"), "# App\n").unwrap();
        std::fs::write(bot_dir.join("MEMORY.md"), "# Mem\n").unwrap();

        let state = setup_state(&repo);
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-critic-iso-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-critic-iso-1".into(),
                title: "Verify critic model isolation".into(),
                priority: 10,
                payload: json!({ "prompt": "Run." }),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let runner = Arc::new(CriticQuotaRunner {
            seen_critic_models: StdMutex::new(vec![]),
        });
        let claimed = state
            .core_db
            .claim_next_work_item(EXECUTOR_OWNER_ID, None, EXECUTOR_LEASE_TTL_MS, 1000)
            .unwrap()
            .unwrap();
        let _ = execute_claimed_work_item(
            &state,
            runner.as_ref(),
            &config_root,
            &runs_root,
            claimed,
            1000,
        )
        .await;

        let critic_models = runner.seen_critic_models.lock().unwrap().clone();
        assert!(
            critic_models.iter().all(|m| m.as_deref() != Some("writer-model-a")),
            "Critic rotated onto the Writer model: {critic_models:?}"
        );
    }

    #[test]
    fn auto_worktree_isolates_mutable_git_bot_and_skips_readonly_or_folder() {
        let dir = tempdir().unwrap();
        let git_repo = dir.path().join("git-repo");
        std::fs::create_dir_all(&git_repo).unwrap();
        orca_workspace::git_ops::run_git(&git_repo, &["init", "-b", "main"]).unwrap();
        orca_workspace::git_ops::run_git(&git_repo, &["config", "user.email", "test@orca.local"])
            .unwrap();
        orca_workspace::git_ops::run_git(&git_repo, &["config", "user.name", "Orca Test"]).unwrap();
        std::fs::write(git_repo.join("README.md"), "# repo\n").unwrap();
        orca_workspace::git_ops::run_git(&git_repo, &["add", "README.md"]).unwrap();
        orca_workspace::git_ops::run_git(&git_repo, &["commit", "-m", "init"]).unwrap();

        let folder_ws = dir.path().join("plain-folder");
        std::fs::create_dir_all(&folder_ws).unwrap();

        let state = setup_state(&git_repo);
        state
            .core_db
            .upsert_project(&ProjectRecord {
                id: "proj-folder".into(),
                name: "plain".into(),
                root_path: folder_ws.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 1,
            })
            .unwrap();

        let item = state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-auto-wt".into(),
                app_id: "demo".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::Worker,
                dedupe_key: "k-auto-wt".into(),
                title: "Refactor service".into(),
                priority: 1,
                payload: json!({ "project_id": "proj-1" }),
                now_ms: 1_000,
                lane: WorkLane::Campaign,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        // 1. Read-only bot (PermissionMode::Ask) must NEVER create an extra worktree.
        assert!(maybe_provision_bot_worktree(
            &state,
            &item,
            PermissionMode::Ask,
            Some("proj-1"),
            1_100
        )
        .unwrap()
        .is_none());

        // 2. Non-git Folder Workspace must cleanly skip worktree creation.
        assert!(maybe_provision_bot_worktree(
            &state,
            &item,
            PermissionMode::Auto,
            Some("proj-folder"),
            1_100
        )
        .unwrap()
        .is_none());

        // 3. Mutable bot on git repo creates isolated `bot/app/wi-auto-wt-<hash>` worktree and stamps payload.
        let (wt_id, wt_path, branch) = maybe_provision_bot_worktree(
            &state,
            &item,
            PermissionMode::Auto,
            Some("proj-1"),
            1_200,
        )
        .unwrap()
        .expect("mutable git bot should auto-provision isolated worktree");
        assert!(wt_path.is_dir());
        assert!(branch.starts_with("bot/worker/wi-auto-wt-"));
        assert!(state.core_db.get_worktree(&wt_id).unwrap().is_some());

        // 4. Subsequent retry/resume on the stamped item reuses existing bot worktree (never double-creates).
        let updated = state.core_db.get_work_item("wi-auto-wt").unwrap().unwrap();
        assert_eq!(updated.payload["worktree_id"], wt_id);
        assert!(maybe_provision_bot_worktree(
            &state,
            &updated,
            PermissionMode::Auto,
            Some("proj-1"),
            1_300
        )
        .unwrap()
        .is_none());

        // Clean up git worktree registration cleanly before tempdir drop.
        let _ = orca_workspace::git_ops::remove_worktree(&git_repo, &wt_path, true);
    }

    #[test]
    fn critic_policy_matrix_forces_critic_on_risk_and_fastpaths_small_verified_tier_bc() {
        let small_clean = vec!["src/utils.ts".to_string()];
        let base = CriticPolicyInput {
            app_tier: "C",
            owner_bot: BotId::Worker,
            attempt: 1,
            eval_passed: true,
            evidence_status: "verified",
            has_real_deterministic_eval: true,
            changed_files: &small_clean,
            diff_lines: 42,
            require_critic_flag: false,
            is_planning_turn: false,
        };
        assert_eq!(
            evaluate_critic_policy(&base).0,
            CriticPolicyDecision::SkipDeterministic
        );

        // Tier A ALWAYS forces StrongCritic even on tiny verified diffs.
        let mut tier_a = base.clone();
        tier_a.app_tier = "A";
        assert_eq!(evaluate_critic_policy(&tier_a).0, CriticPolicyDecision::StrongCritic);

        // High-risk path ALWAYS forces StrongCritic.
        let auth_files = vec!["src/auth/jwt.ts".to_string()];
        let mut risky = base.clone();
        risky.changed_files = &auth_files;
        assert_eq!(evaluate_critic_policy(&risky).0, CriticPolicyDecision::StrongCritic);

        // Team Lead planning / cos turn ALWAYS forces StrongCritic.
        let mut lead_turn = base.clone();
        lead_turn.owner_bot = BotId::Lead;
        assert_eq!(evaluate_critic_policy(&lead_turn).0, CriticPolicyDecision::StrongCritic);

        // Retry attempt > 1 ALWAYS forces StrongCritic.
        let mut retry = base.clone();
        retry.attempt = 2;
        assert_eq!(evaluate_critic_policy(&retry).0, CriticPolicyDecision::StrongCritic);

        // Large diff (> 300 lines) forces StrongCritic.
        let mut large = base.clone();
        large.diff_lines = 450;
        assert_eq!(evaluate_critic_policy(&large).0, CriticPolicyDecision::StrongCritic);

        // No real deterministic toolchain check -> NEVER skips Critic (LightCritic).
        let mut no_real_eval = base.clone();
        no_real_eval.has_real_deterministic_eval = false;
        assert_eq!(evaluate_critic_policy(&no_real_eval).0, CriticPolicyDecision::LightCritic);
    }

    #[test]
    fn resolve_turn_skills_mounts_explicit_and_role_skills_with_cap_and_records_assigned() {
        let dir = tempdir().unwrap();
        let cfg = dir.path().join("cfg");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        for (rel, body) in [
            ("skills/roles/worker/s-role-1/SKILL.md", "---\ndescription: Role skill 1\n---\nBody 1"),
            ("skills/roles/worker/s-role-2/SKILL.md", "---\ndescription: Role skill 2\n---\nBody 2"),
            ("skills/library/s-pin-a/SKILL.md", "---\ndescription: Pinned skill A\n---\nBody A"),
            ("skills/library/s-pin-b/SKILL.md", "---\ndescription: Pinned skill B\n---\nBody B"),
        ] {
            let p = cfg.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
        }
        let state = setup_state(&repo);
        let item = state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-skill-1".into(),
                app_id: "demo".into(),
                app_kind: AppKind::Web,
                owner_bot: BotId::Worker,
                dedupe_key: "k-skill-1".into(),
                title: "Build dashboard".into(),
                priority: 1,
                payload: json!({ "assigned_skills": ["s-pin-a", "s-pin-b"] }),
                now_ms: 1_000,
                lane: WorkLane::Campaign,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let (dirs, ids, block) =
            resolve_turn_skills(&state, &cfg, &repo, Some(&repo), &item, &[], 1_100);
        assert_eq!(dirs.len(), 3, "must cap mounted skill dirs at MAX_MOUNTED_SKILLS_PER_TURN (3)");
        assert_eq!(ids[0].0, "s-pin-a");
        assert_eq!(ids[1].0, "s-pin-b");
        assert!(block.is_some());
        let recorded = state.core_db.list_skills_for_work_item("wi-skill-1").unwrap();
        assert_eq!(recorded.len(), 3);
    }

    #[test]
    fn hygiene_checks_never_trigger_fastpath_and_dockerfile_variants_are_high_risk() {
        let mk = |name: &str, status: &str| EvalCheck {
            name: name.into(),
            passed: true,
            detail: None,
            duration_ms: 1,
            evidence_status: status.into(),
        };
        let only_hygiene = vec![
            mk("writer_turn_completed", "verified"),
            mk("non_empty_output", "verified"),
            mk("test_tampering", "verified"),
            mk("unsolicited_markdown", "verified"),
            mk("inline_suppressions", "verified"),
            mk("url_only_comments", "verified"),
            mk("deterministic_toolchain", "not_verified"),
        ];
        assert!(
            !has_real_deterministic_eval_check(&only_hygiene),
            "hygiene-only checks must NEVER count as real deterministic toolchain verification"
        );
        assert_eq!(overall_evidence_status(&only_hygiene), "not_verified");

        let mut with_oxlint = only_hygiene;
        with_oxlint.pop(); // drop deterministic_toolchain not_verified placeholder
        with_oxlint.push(mk("oxlint", "verified"));
        assert!(has_real_deterministic_eval_check(&with_oxlint));
        assert_eq!(overall_evidence_status(&with_oxlint), "verified");

        assert!(is_high_risk_path("services/api.dockerfile"));
        assert!(is_high_risk_path("Dockerfile.prod"));
        assert!(is_high_risk_path("deploy/Dockerfile"));
        assert!(!is_high_risk_path("src/utils/format.ts"));
    }

    #[test]
    fn resolve_turn_skills_isolates_repo_skills_to_active_project_only() {
        let dir = tempdir().unwrap();
        let cfg = dir.path().join("cfg");
        let repo_a = dir.path().join("repo-a");
        let repo_b = dir.path().join("repo-b");
        std::fs::create_dir_all(repo_a.join(".agents/skills/skill-a")).unwrap();
        std::fs::create_dir_all(repo_b.join(".agents/skills/skill-b")).unwrap();
        std::fs::write(
            repo_a.join(".agents/skills/skill-a/SKILL.md"),
            "---\ndescription: Repo A skill\nbot_roles: [worker]\n---\nBody A",
        )
        .unwrap();
        std::fs::write(
            repo_b.join(".agents/skills/skill-b/SKILL.md"),
            "---\ndescription: Repo B secret skill\nbot_roles: [worker]\n---\nBody B",
        )
        .unwrap();

        let state = setup_state(&repo_a);
        state
            .core_db
            .upsert_project(&ProjectRecord {
                id: "proj-b".into(),
                name: "repo-b".into(),
                root_path: repo_b.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 1,
            })
            .unwrap();
        let item = state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-iso-skill".into(),
                app_id: "demo".into(),
                app_kind: AppKind::Web,
                owner_bot: BotId::Worker,
                dedupe_key: "k-iso-skill".into(),
                title: "Work in repo A".into(),
                priority: 1,
                payload: json!({
                    "project_id": "proj-1",
                    "assigned_skills": ["skill-a", "skill-b"]
                }),
                now_ms: 1_000,
                lane: WorkLane::Campaign,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        let (_dirs, mounted, _block) =
            resolve_turn_skills(&state, &cfg, &repo_a, Some(&repo_a), &item, &[], 1_100);
        let ids: Vec<&str> = mounted.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["skill-a"], "Repo B's skill must NEVER mount in Repo A");
    }

    #[test]
    fn resolve_execution_target_falls_back_for_ea_and_fails_closed_for_worker_on_missing_dir() {
        let dir = tempdir().unwrap();
        let live_repo = dir.path().join("live-repo");
        std::fs::create_dir_all(&live_repo).unwrap();
        let deleted_repo = dir.path().join("deleted-testorca");
        let state = setup_state(&live_repo);
        state
            .core_db
            .upsert_project(&ProjectRecord {
                id: "proj-stale".into(),
                name: "TestOrca".into(),
                root_path: deleted_repo.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 2,
            })
            .unwrap();
        state
            .core_db
            .upsert_worktree(&WorktreeRecord {
                id: "wt-stale".into(),
                project_id: "proj-stale".into(),
                branch: None,
                path: deleted_repo.to_string_lossy().into_owned(),
                kind: WorktreeKind::GitWorktree,
                members: vec![],
                archived_at: None,
                created_at: 2,
            })
            .unwrap();

        let ea_item = state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-ea-stale".into(),
                app_id: "testorca".into(),
                app_kind: AppKind::Web,
                owner_bot: BotId::Ea,
                dedupe_key: "k-ea-stale".into(),
                title: "List worktrees".into(),
                priority: 1,
                payload: json!({ "project_id": "proj-stale", "worktree_id": "wt-stale" }),
                now_ms: 100,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();
        let (ea_proj, ea_cwd) = resolve_execution_target(&state, &ea_item).unwrap();
        assert_eq!(ea_proj.as_deref(), Some("proj-1"));
        assert_eq!(ea_cwd, live_repo);

        let worker_item = state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-worker-stale".into(),
                app_id: "testorca".into(),
                app_kind: AppKind::Web,
                owner_bot: BotId::Worker,
                dedupe_key: "k-worker-stale".into(),
                title: "Edit code".into(),
                priority: 1,
                payload: json!({ "project_id": "proj-stale", "worktree_id": "wt-stale" }),
                now_ms: 100,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();
        let err = resolve_execution_target(&state, &worker_item).unwrap_err();
        assert!(err.contains("does not exist on disk"), "unexpected error: {err}");
    }

    #[tokio::test]
    async fn executor_never_reads_or_writes_result_cache_for_mutable_auto_turns() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(config_root.join("bots/worker")).unwrap();
        std::fs::write(
            config_root.join("bots/worker/bot.yaml"),
            "id: worker\nname: Worker\nread_only_default: false\n",
        )
        .unwrap();
        let state = setup_state(dir.path());

        let enqueue = |id: &str| EnqueueWorkItemInput {
            id: id.into(),
            app_id: "billing-api".into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: "k-mut-nocache".into(),
            title: "Apply code fix".into(),
            priority: 10,
            payload: json!({ "prompt": "Modify src/lib.rs." }),
            now_ms: 1_000,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        };
        state.core_db.enqueue_work_item(&enqueue("wi-mut-1")).unwrap();
        let runner = Arc::new(FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied code fix.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        });
        assert_eq!(
            drain_queued_work_items(
                &state,
                runner.clone() as Arc<dyn WorkAgentRunner>,
                &config_root,
                &runs_root
            )
            .await,
            1
        );
        assert_eq!(runner.seen_requests.lock().unwrap().len(), 2);

        state
            .core_db
            .transition_work_item(&TransitionWorkItemArgs {
                work_item_id: "wi-mut-1".into(),
                next_state: WorkItemState::Failed,
                lease_owner: None,
                renew_lease_ttl_ms: None,
                last_error: Some("retry".into()),
                eval_digest: None,
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms: 2_000,
            })
            .unwrap();
        state.core_db.enqueue_work_item(&enqueue("wi-mut-2")).unwrap();
        assert_eq!(
            drain_queued_work_items(
                &state,
                runner.clone() as Arc<dyn WorkAgentRunner>,
                &config_root,
                &runs_root
            )
            .await,
            1
        );
        assert_eq!(
            runner.seen_requests.lock().unwrap().len(),
            4,
            "mutable PermissionMode::Auto turns must NEVER skip execution via result_cache"
        );
    }

    #[test]
    fn mirrors_readonly_bot_outcome_and_watchdog_into_flow_deck() {
        let dir = tempdir().unwrap();
        let state = setup_state(dir.path());
        let item = state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-mirror-1".into(),
                app_id: "demo-app".into(),
                app_kind: AppKind::Web,
                owner_bot: BotId::Ea,
                dedupe_key: "k-mirror-1".into(),
                title: "Check stale worktrees".into(),
                priority: 1,
                payload: json!({}),
                now_ms: 1_000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();

        mirror_work_item_to_flow_deck(
            &state,
            &item,
            "All worktrees are clean and merged.",
            &[],
            false,
            None,
            1_000,
        );
        let row = state.v2.store.get_card("card-wi-wi-mirror-1").unwrap().unwrap();
        let payload: serde_json::Value = serde_json::from_str(&row.payload_json).unwrap();
        assert_eq!(payload["flow_card"]["kind"], "briefing");
        assert!(payload["flow_card"]["hydrated"]["fullReportMd"]
            .as_str()
            .unwrap()
            .contains("clean and merged"));

        mirror_work_item_to_flow_deck(
            &state,
            &item,
            "Tripped blast radius breaker",
            &[],
            true,
            Some("too many files touched"),
            2_000,
        );
        let wd = state.v2.store.get_card("card-wi-wi-mirror-1").unwrap().unwrap();
        let wd_payload: serde_json::Value = serde_json::from_str(&wd.payload_json).unwrap();
        assert_eq!(wd_payload["flow_card"]["kind"], "watchdog");
        assert_eq!(wd_payload["flow_card"]["priority"], "urgent");
    }
}
