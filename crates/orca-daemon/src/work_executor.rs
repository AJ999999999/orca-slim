use crate::dispatch::DaemonState;
use crate::work_engine::{
    attempt_transition_to_review_ready, emit_work_item_changed, resolve_config_root,
    resolve_runs_root, write_run_artifact_atomic,
};
use chrono::Utc;
use orca_acp::{AcpEvent, AcpLaunchOptions, AcpTransportSession};
use orca_context::{
    build_bot_kernel_blocks, compile_prompt_ir, load_skill_index, resolve_project_config,
    sanitize_inline_untrusted, BotDefinition, BotRegistry, CacheTier, PromptBlock, TrustLevel,
};
use orca_workspace::fs_ops::open_contained_regular_file;
use orca_protocol::{
    AgentKind, ClaimCheck, ClaimVerdict, CriticReport, DaemonNotification, DecisionGate,
    DecisionOption, DecisionSummary, EvalCheck, EvalReport, EvidenceRef, ModelPolicy, WorkItem,
    WorkItemState,
};
use orca_storage::{KnowledgeFtsHit, TransitionWorkItemArgs};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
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
    pub agent: AgentKind,
    pub project_id: Option<String>,
    pub cwd: PathBuf,
    pub instructions_text: String,
    pub prompt_text: String,
    pub model: Option<String>,
    pub require_pinned_model: bool,
    pub is_critic: bool,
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

            let (mcp_servers, project_env) = match req.project_id.as_deref() {
                Some(pid) => {
                    let servers = crate::dispatch_mcp::resolve_mcp_servers_for_project(&state, pid).await;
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

            let sess = AcpTransportSession::start(
                AcpLaunchOptions {
                    session_id: req.session_id,
                    agent: req.agent,
                    cwd: req.cwd,
                    additional_dirs: vec![],
                    skill_dirs: vec![],
                    permission_mode: orca_protocol::PermissionMode::Ask,
                    model: req.model,
                    effort: None,
                    context_window: None,
                    instructions_text: Some(req.instructions_text),
                    resume_native_id: None,
                    project_env,
                    mcp_servers,
                    require_pinned_model: req.require_pinned_model,
                    command_override: None,
                },
                ev_tx,
            )
            .await
            .map_err(|e| format!("failed to start ACP session: {e}"))?;

            let sess_reader = Arc::clone(&sess);
            let reader = tokio::spawn(async move {
                let mut text = String::new();
                while let Some(ev) = ev_rx.recv().await {
                    match ev {
                        AcpEvent::TextDelta { text: chunk } => {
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

            let prompt_res = sess.prompt(&req.prompt_text).await;
            let _ = sess.close().await;
            drop(sess);

            let captured = reader.await.unwrap_or_default();
            let duration_ms = started.elapsed().as_millis() as u64;

            if let Err(err) = prompt_res {
                return Err(format!("ACP prompt failed: {err}"));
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

fn resolve_agent_kind(item: &WorkItem) -> AgentKind {
    if let Some(s) = item.payload.get("agent").and_then(|v| v.as_str()) {
        if s.eq_ignore_ascii_case("antigravity") || s.eq_ignore_ascii_case("agy") {
            return AgentKind::Antigravity;
        }
    }
    AgentKind::Copilot
}

fn resolve_execution_target(
    state: &DaemonState,
    item: &WorkItem,
) -> Result<(Option<String>, PathBuf), String> {
    if let Some(wt_id) = item.payload.get("worktree_id").and_then(|v| v.as_str()) {
        if let Ok(Some(wt)) = state.core_db.get_worktree(wt_id) {
            return Ok((Some(wt.project_id), PathBuf::from(wt.path)));
        }
    }
    if let Some(proj_id) = item.payload.get("project_id").and_then(|v| v.as_str()) {
        if let Ok(Some(proj)) = state.core_db.get_project(proj_id) {
            return Ok((Some(proj.id), PathBuf::from(proj.root_path)));
        }
    }
    if let Ok(wts) = state.core_db.list_worktrees(None) {
        if let Some(wt) = wts.into_iter().find(|w| w.archived_at.is_none()) {
            return Ok((Some(wt.project_id), PathBuf::from(wt.path)));
        }
    }
    if let Ok(projects) = state.core_db.list_projects() {
        if let Some(proj) = projects.into_iter().next() {
            return Ok((Some(proj.id), PathBuf::from(proj.root_path)));
        }
    }
    Err("no registered project or worktree available for work item execution".into())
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

const KNOWLEDGE_RETRIEVAL_LIMIT: usize = 5;
const KNOWLEDGE_BLOCK_MAX_BYTES: usize = 8 * 1024;

fn knowledge_hit_in_scope(hit: &KnowledgeFtsHit, item: &WorkItem) -> bool {
    match hit.scope.as_str() {
        "global" => true,
        "app" => hit.scope_id.as_deref() == Some(item.app_id.as_str()),
        "bot" => hit.scope_id.as_deref() == Some(item.owner_bot.as_str()),
        _ => false,
    }
}

/// Retrieves scoped active knowledge for the writer and appends it as `TurnDelta` blocks
/// (never in the stable prefix) so prompt-cache hashes stay stable across varying top-N hits.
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
    let Ok(hits) = state
        .index_db
        .search_knowledge_fts_terms(&query, true, 25)
    else {
        return Vec::new();
    };
    let mut trusted = Vec::new();
    let mut advisory = Vec::new();
    let mut count = 0usize;
    for hit in hits {
        if count >= KNOWLEDGE_RETRIEVAL_LIMIT {
            break;
        }
        if !knowledge_hit_in_scope(&hit, item) {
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
        let line = format!(
            "- [{}|{}] {}: {}",
            entry.id,
            entry.kind,
            sanitize_inline_untrusted(&entry.title, 160),
            sanitize_inline_untrusted(&entry.body, 600)
        );
        if entry.trust_tier == "trusted_kernel" {
            trusted.push(line);
        } else {
            advisory.push(line);
        }
        count += 1;
        let _ = state
            .core_db
            .record_knowledge_citation(&entry.id, &item.app_id, now_ms);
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

fn build_writer_prompt(item: &WorkItem) -> String {
    let user_prompt = item
        .payload
        .get("prompt")
        .and_then(|v| v.as_str())
        .unwrap_or(&item.title);
    format!(
        "Work Item ID: {}\nApp: {} ({})\nLane: {}\nTitle: {}\n\nTask:\n{}\n\nProvide a concise, evidence-backed response summarizing your analysis, proposed changes or actions, and concrete verification steps.",
        item.id,
        item.app_id,
        item.app_kind.as_str(),
        item.lane.as_str(),
        item.title,
        user_prompt,
    )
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
        emit_work_item_changed(state, &updated, None);
    }
}

/// Executes a single already-claimed (`Leased`) work item through:
/// `executing` -> `eval_running` -> `critic_review` -> `review_ready` (or requeue/failed).
/// Guarantees any unexpected error after claiming triggers `fail_or_requeue` so nothing stalls.
pub async fn execute_claimed_work_item(
    state: &Arc<DaemonState>,
    runner: &dyn WorkAgentRunner,
    config_root: &Path,
    runs_root: &Path,
    item: WorkItem,
    now_ms: i64,
) -> Result<WorkItem, String> {
    let item_id = item.id.clone();
    match run_claimed_work_item_inner(state, runner, config_root, runs_root, item, now_ms).await {
        Ok(done) => Ok(done),
        Err(err) => {
            if let Ok(Some(current)) = state.core_db.get_work_item(&item_id) {
                let in_flight = matches!(
                    current.state,
                    WorkItemState::Leased
                        | WorkItemState::Executing
                        | WorkItemState::EvalRunning
                        | WorkItemState::CriticReview
                );
                if in_flight && current.lease_owner.as_deref() == Some(EXECUTOR_OWNER_ID) {
                    fail_or_requeue(state, &current, err.clone(), Utc::now().timestamp_millis());
                }
            }
            Err(err)
        }
    }
}

async fn run_claimed_work_item_inner(
    state: &Arc<DaemonState>,
    runner: &dyn WorkAgentRunner,
    config_root: &Path,
    runs_root: &Path,
    item: WorkItem,
    now_ms: i64,
) -> Result<WorkItem, String> {
    let registry = BotRegistry::load(config_root).map_err(|e| format!("bot registry load failed: {e}"))?;
    let (project_id, cwd) = resolve_execution_target(state, &item)?;
    let bot_def = registry.get_bot(item.owner_bot);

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
    writer_blocks.extend(build_knowledge_turn_delta_blocks(state, &item, now_ms));
    let writer_instructions = compile_prompt_ir(&writer_blocks);
    let (writer_model, writer_require_pin) =
        resolve_model_policy(bot_def.and_then(|b| b.model_policy.as_ref()));
    let writer_agent = resolve_agent_kind(&item);
    let (critic_agent, critic_model, critic_require_pin) =
        resolve_critic_policy(bot_def, writer_agent, writer_model.clone(), writer_require_pin);

    // 1. Leased -> Executing
    let item = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: item.id.clone(),
            next_state: WorkItemState::Executing,
            lease_owner: Some(EXECUTOR_OWNER_ID.into()),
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

    let writer_session_id = format!("wi-writer-{}", Uuid::new_v4().simple());
    let writer_out = runner
        .run_turn(AgentTurnRequest {
            session_id: writer_session_id.clone(),
            agent: writer_agent,
            project_id: project_id.clone(),
            cwd: cwd.clone(),
            instructions_text: writer_instructions,
            prompt_text: build_writer_prompt(&item),
            model: writer_model,
            require_pinned_model: writer_require_pin,
            is_critic: false,
        })
        .await?;

    // 2. Executing -> EvalRunning
    let eval_ts = Utc::now().timestamp_millis();
    let item = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: item.id.clone(),
            next_state: WorkItemState::EvalRunning,
            lease_owner: Some(EXECUTOR_OWNER_ID.into()),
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

    let non_empty = !writer_out.text.trim().is_empty();
    let eval_report = EvalReport {
        work_item_id: item.id.clone(),
        passed: non_empty,
        checks: vec![
            EvalCheck {
                name: "writer_turn_completed".into(),
                passed: true,
                detail: Some("writer ACP turn completed without transport error".into()),
                duration_ms: writer_out.duration_ms,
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
            },
        ],
        summary: if non_empty {
            format!("Writer completed in {}ms with non-empty output", writer_out.duration_ms)
        } else {
            "Writer returned empty output".into()
        },
        created_at: eval_ts,
    };
    let eval_bytes = serde_json::to_vec_pretty(&eval_report).map_err(|e| e.to_string())?;
    let eval_digest = write_run_artifact_atomic(runs_root, &item.id, "eval_report.json", &eval_bytes)
        .map_err(|(_, msg)| msg)?;

    if !eval_report.passed {
        return Err(eval_report.summary);
    }

    // 3. EvalRunning -> CriticReview (skip emitting early so work_engine doesn't race before critic_report.json is written)
    let critic_ts = Utc::now().timestamp_millis();
    let item = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: item.id.clone(),
            next_state: WorkItemState::CriticReview,
            lease_owner: Some(EXECUTOR_OWNER_ID.into()),
            renew_lease_ttl_ms: Some(EXECUTOR_LEASE_TTL_MS),
            last_error: None,
            eval_digest: Some(eval_digest.clone()),
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms: critic_ts,
        })
        .map_err(|e| e.to_string())?;

    let critic_blocks = build_bot_kernel_blocks(&registry, item.owner_bot, Some(&item.app_id), true)
        .map_err(|e| format!("critic kernel build failed: {e}"))?;
    let critic_instructions = compile_prompt_ir(&critic_blocks);
    let critic_session_id = format!("wi-critic-{}", Uuid::new_v4().simple());
    let critic_out = runner
        .run_turn(AgentTurnRequest {
            session_id: critic_session_id.clone(),
            agent: critic_agent,
            project_id,
            cwd,
            instructions_text: critic_instructions,
            prompt_text: build_critic_prompt(&item, &writer_out.text, &eval_report.summary),
            model: critic_model,
            require_pinned_model: critic_require_pin,
            is_critic: true,
        })
        .await
        .map_err(|e| format!("critic turn failed: {e}"))?;

    let done_ts = Utc::now().timestamp_millis();
    let critic_report = parse_critic_report(
        &item.id,
        &writer_session_id,
        &critic_session_id,
        &critic_out.text,
        done_ts,
    );
    let critic_bytes = serde_json::to_vec_pretty(&critic_report).map_err(|e| e.to_string())?;
    let critic_digest =
        write_run_artifact_atomic(runs_root, &item.id, "critic_report.json", &critic_bytes)
            .map_err(|(_, msg)| msg)?;

    // 4. Write decision-gate.json + review.html if critic passed, then run hard gate validator.
    let mut created_gate_id = None;
    if critic_report.wrong_count == 0 {
        let gate_id = format!("gate-{}", item.id);
        let html = render_review_html(&item, &writer_out.text, &eval_report, &critic_report);
        let pack_digest =
            write_run_artifact_atomic(runs_root, &item.id, "review.html", html.as_bytes())
                .map_err(|(_, msg)| msg)?;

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
            },
            options: vec![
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
            ],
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
            emit_work_item_changed(state, &ready, created_gate_id);
            Ok(ready)
        }
        Err((_, msg)) => {
            // If critic wrong_count bounced the item to Executing while retries remain,
            // requeue it cleanly so the executor loop picks up the retry right away.
            if let Ok(Some(current)) = state.core_db.get_work_item(&item.id) {
                if current.state == WorkItemState::Executing && current.attempt < current.max_attempts {
                    fail_or_requeue(state, &current, msg.clone(), done_ts);
                } else {
                    emit_work_item_changed(state, &current, None);
                }
            }
            Err(msg)
        }
    }
}

/// Drains queued work items sequentially using `runner` (returns number of items attempted).
pub async fn drain_queued_work_items(
    state: &Arc<DaemonState>,
    runner: &dyn WorkAgentRunner,
    config_root: &Path,
    runs_root: &Path,
) -> usize {
    let mut processed = 0usize;
    loop {
        if state.core_db.is_paused() {
            break;
        }
        let now_ms = Utc::now().timestamp_millis();
        if let Ok(reaped) = state.core_db.reap_expired_work_items(now_ms) {
            for item in reaped {
                emit_work_item_changed(state, &item, None);
            }
        }
        let claimed = match state.core_db.claim_next_work_item(
            EXECUTOR_OWNER_ID,
            None,
            EXECUTOR_LEASE_TTL_MS,
            now_ms,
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
        if let Err(err) =
            execute_claimed_work_item(state, runner, config_root, runs_root, claimed.clone(), now_ms)
                .await
        {
            warn!("work_executor failed item {}: {err}", claimed.id);
        }
    }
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
                    Ok(DaemonNotification::WorkItemChanged { state: WorkItemState::Queued, .. }) => {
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
        let runner = AcpWorkAgentRunner {
            state: Arc::clone(&state),
        };
        // Attempt any work items that were already queued before restart.
        wake.notify_one();
        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                _ = wake.notified() => {
                    let config_root = resolve_config_root();
                    let runs_root = resolve_runs_root();
                    drain_queued_work_items(&state, &runner, &config_root, &runs_root).await;
                }
            }
        }
    });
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
    use orca_storage::{CoreDb, EnqueueWorkItemInput, IndexDb, NewKnowledgeEntryInput};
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
            hmac_secret: b"secret".to_vec(),
            shutdown: Arc::new(Notify::new()),
        })
    }

    #[tokio::test]
    async fn executor_injects_kernels_writes_artifacts_and_creates_decision_gate() {
        let dir = tempdir().unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        std::fs::create_dir_all(config_root.join("bots/app")).unwrap();
        std::fs::create_dir_all(config_root.join("roles/critic")).unwrap();
        std::fs::write(config_root.join("bots/app/SOUL.md"), "APP_SOUL_SENTINEL").unwrap();
        std::fs::write(config_root.join("bots/app/MEMORY.md"), "APP_MEMORY_SENTINEL").unwrap();
        std::fs::write(config_root.join("roles/critic/SOUL.md"), "CRITIC_SOUL_SENTINEL").unwrap();

        let state = setup_state(dir.path());
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-exec-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::App,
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

        let runner = FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied BigDecimal HALF_EVEN rounding and added unit tests.".into(),
            critic_reply: r#"{"summary":"Claims match brief","wrong_count":0,"doubtful_count":0,"claims":[{"claim":"rounding fixed","verdict":"pass","evidence":"unit tests"}]}"#.into(),
        };

        let processed = drain_queued_work_items(&state, &runner, &config_root, &runs_root).await;
        assert_eq!(processed, 1);

        let item = state.core_db.get_work_item("wi-exec-1").unwrap().unwrap();
        assert_eq!(item.state, WorkItemState::ReviewReady);
        assert!(item.eval_digest.is_some());
        assert!(item.critic_digest.is_some());
        assert!(item.gate_digest.is_some());
        assert!(item.pack_digest.is_some());

        let gates = state.core_db.list_decision_gates(None, true, 50).unwrap();
        assert_eq!(gates.len(), 1);
        assert_eq!(gates[0].id, "gate-wi-exec-1");

        let seen = runner.seen_requests.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(!seen[0].is_critic);
        assert!(seen[0].instructions_text.contains("APP_SOUL_SENTINEL"));
        assert!(seen[0].instructions_text.contains("APP_MEMORY_SENTINEL"));
        assert!(seen[1].is_critic);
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
                owner_bot: BotId::App,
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

        let runner = FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Some draft output".into(),
            critic_reply: "not json at all".into(),
        };

        let processed = drain_queued_work_items(&state, &runner, &config_root, &runs_root).await;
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
        std::fs::create_dir_all(config_root.join("bots/cos")).unwrap();
        std::fs::write(
            config_root.join("bots/cos/bot.yaml"),
            r#"
id: cos
name: Chief of Staff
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
                owner_bot: BotId::Cos,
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

        let runner = FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Draft plan prepared.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        };

        let processed = drain_queued_work_items(&state, &runner, &config_root, &runs_root).await;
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
                owner_bot: BotId::App,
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

        let runner = FakeRunner {
            seen_requests: StdMutex::new(vec![]),
            writer_reply: "Applied HALF_EVEN rounding.".into(),
            critic_reply: r#"{"summary":"ok","wrong_count":0,"doubtful_count":0,"claims":[]}"#.into(),
        };
        assert_eq!(
            drain_queued_work_items(&state, &runner, &config_root, &runs_root).await,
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
}
