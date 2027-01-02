use crate::dispatch::DaemonState;
use crate::native_sync::{
    is_safe_native_id, list_all_native_cli_sessions_in_root, normalize_path_key,
    resolve_copilot_session_state_root, strip_orca_kernel_prefix,
};
use crate::working_state::{persist_working_state, project_slug, WorkingStateSnapshot};
use chrono::{DateTime, Utc};
use orca_protocol::{AgentKind, InsightKind, ProjectRecord};
use orca_storage::{
    CoreDb, HarvestedSignalRecord, IndexDb, InsightRecord, PendingVaultMessage, VaultStats,
};
use orca_workspace::fs_ops::SelfWriteRegistry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Duration;
use tracing::{info, warn};

static HARVEST_LOCK: OnceLock<StdMutex<()>> = OnceLock::new();

fn harvest_lock() -> &'static StdMutex<()> {
    HARVEST_LOCK.get_or_init(|| StdMutex::new(()))
}

const MIN_HARVEST_EVENTS_BYTES: u64 = 4_096;
const MAX_VAULT_MSG_BYTES: usize = 4_096;
const MAX_QUOTE_BYTES: usize = 400;
const HARVESTER_INITIAL_DELAY: Duration = Duration::from_secs(3);
const HARVESTER_PERIODIC_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HarvestReport {
    pub sessions_scanned: usize,
    pub sessions_skipped_unchanged: usize,
    pub sessions_skipped_noise: usize,
    pub vault_messages_indexed: usize,
    pub signals_extracted: usize,
    pub skill_events_recorded: usize,
    pub state_cards_updated: usize,
    pub ledger_dir: String,
    pub vault_stats: VaultStats,
}

fn sha256_short(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())[..16].to_string()
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

fn one_line(s: &str, max_bytes: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8(collapsed.trim(), max_bytes)
}

fn parse_iso_ts_ms(ts: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn fast_harvest_event_type(line: &[u8]) -> Option<&'static str> {
    const PATS: &[(&[u8], &[u8], &str)] = &[
        (
            br#""type":"user.message""#,
            br#""type": "user.message""#,
            "user.message",
        ),
        (
            br#""type":"assistant.message""#,
            br#""type": "assistant.message""#,
            "assistant.message",
        ),
        (
            br#""type":"tool.execution_start""#,
            br#""type": "tool.execution_start""#,
            "tool.execution_start",
        ),
        (
            br#""type":"tool.execution_complete""#,
            br#""type": "tool.execution_complete""#,
            "tool.execution_complete",
        ),
        (
            br#""type":"subagent.started""#,
            br#""type": "subagent.started""#,
            "subagent.started",
        ),
        (
            br#""type":"session.shutdown""#,
            br#""type": "session.shutdown""#,
            "session.shutdown",
        ),
    ];
    for &(compact, spaced, label) in PATS {
        if contains_subslice(line, compact) || contains_subslice(line, spaced) {
            return Some(label);
        }
    }
    None
}

/// Filters out temp/scratchpad harness clutter while keeping real workspaces AND
/// substantial engineering harness sessions (e.g. `.af/harness/rhythm-runner`, `trademind-sim`).
pub fn is_noise_harvest_cwd(cwd: &str) -> bool {
    let norm = cwd.replace('\\', "/").to_ascii_lowercase();
    if norm.is_empty() {
        return true;
    }
    if norm.ends_with("/testorca") || norm.contains("/testorca/") {
        return true;
    }
    if norm.ends_with("/.orca-slim") || norm.contains("/.orca-slim/") {
        return true;
    }
    [
        "/appdata/local/temp/",
        "/tmp/",
        "/temp/",
        "/scratchpad",
        "fusion-runtime-",
        "af-replay-exec",
        "orca-slim-probe",
        "/probe-1-",
    ]
    .iter()
    .any(|seg| norm.contains(seg))
}

/// Detects throwaway benchmark / single-slice worktree directories (e.g. `.../wt/currencies-1-025b71-1`)
/// so we never create hundreds of ephemeral `STATE.md` folders for one-off eval slices.
fn is_ephemeral_slice_slug(slug: &str) -> bool {
    let parts: Vec<&str> = slug.split('-').collect();
    if parts.len() >= 3 {
        let last = parts[parts.len() - 1];
        let prev = parts[parts.len() - 2];
        if last.chars().all(|c| c.is_ascii_digit())
            && prev.len() == 6
            && prev.chars().all(|c| c.is_ascii_hexdigit())
        {
            return true;
        }
    }
    // UUID-shaped folder names
    slug.len() == 36 && slug.chars().filter(|c| *c == '-').count() == 4
}

fn is_trivial_probe_prompt(text: &str) -> bool {
    let trimmed = text.trim().to_ascii_lowercase();
    trimmed.len() < 12
        || matches!(
            trimmed.as_str(),
            "hi" | "hello" | "ping" | "test" | "who are you" | "who are you?" | "who are yo"
        )
}

fn is_human_correction_prompt(text: &str, user_turn_index: usize) -> bool {
    // Turn 1 is always an initial task/brief (e.g. .af/harness specs), never a correction.
    if user_turn_index < 2 {
        return false;
    }
    let trimmed = text.trim();
    if trimmed.len() < 6 || trimmed.len() > 280 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    // Skip automated hook / harness prompt injections
    if lower.starts_with("stop gate:")
        || lower.contains("phase: no open assumptions")
        || lower.contains("riskiest open assumption")
    {
        return false;
    }
    const MARKERS: &[&str] = &[
        "where is the final",
        "where is final",
        "don't ",
        "do not ",
        "never ",
        "wrong",
        "not what i",
        "instead",
        "revert",
        "why did you",
        "stop ",
        "fix encoding",
        "you forgot",
        "still broken",
        "still not",
        "不对",
        "错了",
        "不要",
        "别再",
        "重来",
    ];
    MARKERS.iter().any(|m| lower.contains(m))
}

fn is_resume_stall_prompt(text: &str) -> bool {
    let trimmed = text.trim().to_ascii_lowercase();
    trimmed == "resume"
        || trimmed == "continue"
        || trimmed.starts_with("resume ")
        || trimmed.starts_with("continue ")
        || trimmed == "继续"
}

fn tool_family(tool_name: &str) -> &'static str {
    match tool_name.to_ascii_lowercase().as_str() {
        "powershell" | "bash" | "shell" | "run_command" | "cmd" | "terminal" => "shell",
        "edit" | "create" | "write" | "apply_patch" | "replace" => "edit",
        "view" | "read" | "read_file" => "read",
        "grep" | "rg" | "glob" | "search" => "search",
        "task" | "subagent" | "agent" => "subagent",
        "skill" => "skill",
        _ => "other",
    }
}

fn extract_tool_summary(tool_name: &str, args: Option<&Value>) -> String {
    if let Some(a) = args {
        if let Some(cmd) = a
            .get("command")
            .and_then(Value::as_str)
            .and_then(|s| s.lines().find(|l| !l.trim().is_empty()))
        {
            return one_line(cmd, 140);
        }
        if let Some(path) = a
            .get("path")
            .or_else(|| a.get("file_path"))
            .and_then(Value::as_str)
        {
            return one_line(&format!("{tool_name} {path}"), 140);
        }
        if let Some(skill) = a.get("skill").or_else(|| a.get("name")).and_then(Value::as_str) {
            return one_line(&format!("{tool_name} {skill}"), 140);
        }
    }
    tool_name.to_string()
}

fn extract_skill_id_from_event(
    tool_name: &str,
    args: Option<&Value>,
    user_text: Option<&str>,
) -> Option<String> {
    if tool_name.eq_ignore_ascii_case("skill") {
        if let Some(name) = args
            .and_then(|a| a.get("skill").or_else(|| a.get("name")))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(name.to_ascii_lowercase());
        }
    }
    if let Some(path) = args
        .and_then(|a| a.get("path").or_else(|| a.get("file_path")))
        .and_then(Value::as_str)
    {
        let norm = path.replace('\\', "/");
        if norm.ends_with("/SKILL.md") {
            let parts: Vec<&str> = norm.split('/').collect();
            if parts.len() >= 2 {
                let candidate = parts[parts.len() - 2].trim();
                if !candidate.is_empty() && candidate != "skills" {
                    return Some(candidate.to_ascii_lowercase());
                }
            }
        }
    }
    if let Some(text) = user_text {
        let trimmed = text.trim();
        if let Some(rest) = trimmed.strip_prefix('/') {
            let cmd = rest
                .split(|c: char| c.is_whitespace() || c == ':')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if !cmd.is_empty()
                && cmd.len() <= 40
                && cmd
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            {
                return Some(cmd);
            }
        }
    }
    None
}

fn resolve_project_for_cwd(
    cwd: &str,
    projects_by_norm: &HashMap<String, ProjectRecord>,
    worktree_project_by_norm: &HashMap<String, ProjectRecord>,
) -> (Option<ProjectRecord>, String, String) {
    let norm = normalize_path_key(cwd);
    if !norm.is_empty() {
        if let Some(p) = worktree_project_by_norm
            .get(&norm)
            .or_else(|| projects_by_norm.get(&norm))
        {
            return (Some(p.clone()), project_slug(&p.name), p.name.clone());
        }
        // Check if cwd is a nested subdirectory of a registered project (e.g. .af/harness/<project>/wt/...)
        for (pnorm, proj) in projects_by_norm {
            if !pnorm.is_empty() && norm.starts_with(pnorm) {
                return (Some(proj.clone()), project_slug(&proj.name), proj.name.clone());
            }
        }
    }
    // Special handling for `.af/harness/<project>/wt/...` or generic `<project>/wt/<slice>`
    let slash = cwd.replace('\\', "/");
    let lower_slash = slash.to_ascii_lowercase();
    if let Some(idx) = lower_slash.find("/.af/harness/") {
        let rest = &slash[idx + "/.af/harness/".len()..];
        if let Some(proj_name) = rest.split('/').next().filter(|s| !s.is_empty()) {
            return (None, project_slug(proj_name), proj_name.to_string());
        }
    }
    if let Some(idx) = lower_slash.find("/wt/") {
        let before = &slash[..idx];
        if let Some(proj_name) = before.rsplit('/').next().filter(|s| !s.is_empty()) {
            return (None, project_slug(proj_name), proj_name.to_string());
        }
    }
    let basename = Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("workspace");
    (None, project_slug(basename), basename.to_string())
}

struct PendingToolCall {
    tool_name: String,
    family: &'static str,
    summary: String,
    edit_path: Option<String>,
}

struct RecentFailure {
    family: &'static str,
    tool_name: String,
    failed_summary: String,
    error_quote: String,
    event_id: String,
    ts_ms: i64,
    tool_completions_since: usize,
}

fn classify_workflow_signature(
    tool_counts: &HashMap<&'static str, usize>,
    subagent_count: usize,
) -> Option<(String, String)> {
    let total_tools: usize = tool_counts.values().sum();
    if total_tools < 10 {
        return None;
    }
    let edits = tool_counts.get("edit").copied().unwrap_or(0);
    let shells = tool_counts.get("shell").copied().unwrap_or(0);
    let reads = tool_counts.get("read").copied().unwrap_or(0);
    let searches = tool_counts.get("search").copied().unwrap_or(0);
    if subagent_count >= 5 {
        return Some((
            "multi-subagent-pipeline".into(),
            format!(
                "Multi-subagent orchestration ({subagent_count} subagents, {shells} shell, {edits} edits)"
            ),
        ));
    }
    if edits >= 5 && shells >= 5 {
        return Some((
            "iterative-build-verify".into(),
            format!("Iterative edit+verify loop ({edits} edits, {shells} shell commands)"),
        ));
    }
    if reads + searches >= 15 && edits <= 2 {
        return Some((
            "deep-codebase-audit".into(),
            format!("Deep read-only audit ({reads} reads, {searches} searches, {shells} shell)"),
        ));
    }
    None
}

/// Runs one incremental 0-LLM harvest pass across `~/.copilot/session-state/` and
/// unlinked Orca `journal_events`, updating `vault_messages_fts`, `harvested_signals`,
/// `insights_decisions`, `skill_events`, and per-project `STATE.md` / `project_state_cards`.
pub fn harvest_all_sessions(state: &Arc<DaemonState>) -> HarvestReport {
    let _guard = harvest_lock().lock().expect("harvest_lock poisoned");
    let now_ms = Utc::now().timestamp_millis();
    let _ = crate::ledger::ensure_ledger_bootstrapped(&state.ledger_dir);
    let copilot_root = resolve_copilot_session_state_root();
    let mut report = match copilot_root {
        Some(ref root) if root.is_dir() => harvest_copilot_root(
            &state.core_db,
            &state.index_db,
            &state.ledger_dir,
            &state.self_writes,
            Some(state),
            root,
            now_ms,
        ),
        _ => HarvestReport::default(),
    };
    harvest_orca_only_sessions(
        &state.core_db,
        &state.index_db,
        &state.ledger_dir,
        &state.self_writes,
        &mut report,
        now_ms,
    );
    // Automatically run quote-gated signal consolidation whenever new signals were harvested.
    if report.signals_extracted > 0 {
        let _ = crate::consolidator::consolidate_harvested_signals(
            &state.core_db,
            &state.index_db,
            &state.ledger_dir,
            &state.self_writes,
            None,
            now_ms,
        );
    }
    report.ledger_dir = state.ledger_dir.display().to_string();
    report.vault_stats = state.index_db.vault_stats().unwrap_or_default();
    report
}

pub fn harvest_copilot_root(
    core_db: &CoreDb,
    index_db: &IndexDb,
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    state_for_stc: Option<&Arc<DaemonState>>,
    copilot_root: &Path,
    now_ms: i64,
) -> HarvestReport {
    let mut report = HarvestReport::default();
    let projects = core_db.list_projects().unwrap_or_default();
    let worktrees = core_db.list_worktrees(None).unwrap_or_default();

    let proj_by_id: HashMap<String, ProjectRecord> =
        projects.iter().map(|p| (p.id.clone(), p.clone())).collect();
    let mut projects_by_norm = HashMap::new();
    for p in &projects {
        projects_by_norm.insert(normalize_path_key(&p.root_path), p.clone());
    }
    let mut wt_proj_by_norm = HashMap::new();
    for w in &worktrees {
        if let Some(p) = proj_by_id.get(&w.project_id) {
            wt_proj_by_norm.insert(normalize_path_key(&w.path), p.clone());
        }
    }

    let cli_sessions = list_all_native_cli_sessions_in_root(copilot_root, &HashMap::new());
    // Track newest working-state snapshot per project slug during this pass so STATE.md reflects latest work.
    let mut latest_state_by_project: HashMap<String, WorkingStateSnapshot> = HashMap::new();

    for info in cli_sessions {
        if !is_safe_native_id(&info.native_session_id) {
            continue;
        }
        let (matched_proj, slug, display_name) =
            resolve_project_for_cwd(&info.cwd, &projects_by_norm, &wt_proj_by_norm);
        if info.events_size_bytes < MIN_HARVEST_EVENTS_BYTES
            || (matched_proj.is_none() && is_noise_harvest_cwd(&info.cwd))
        {
            report.sessions_skipped_noise += 1;
            continue;
        }

        let source_key = format!("copilot:{}", info.native_session_id);
        let prev_cp = index_db.get_harvester_checkpoint(&source_key).ok().flatten();
        let start_offset = match prev_cp {
            Some(cp) if cp.byte_offset <= info.events_size_bytes => cp.byte_offset,
            _ => 0,
        };
        if start_offset == info.events_size_bytes {
            report.sessions_skipped_unchanged += 1;
            continue;
        }

        let events_path = copilot_root
            .join(&info.native_session_id)
            .join("events.jsonl");
        let Ok(mut file) = File::open(&events_path) else {
            continue;
        };
        if start_offset > 0 && file.seek(SeekFrom::Start(start_offset)).is_err() {
            continue;
        }

        let project_id_key = matched_proj
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| slug.clone());
        let wt_id_key = matched_proj
            .as_ref()
            .and_then(|p| {
                worktrees
                    .iter()
                    .find(|w| w.project_id == p.id)
                    .map(|w| w.id.clone())
            })
            .unwrap_or_else(|| "cli".to_string());

        let mut reader = BufReader::with_capacity(256 * 1024, file);
        let mut line_buf: Vec<u8> = Vec::with_capacity(16 * 1024);
        let mut consumed = start_offset;

        let mut messages: Vec<PendingVaultMessage> = Vec::new();
        let mut signals: Vec<HarvestedSignalRecord> = Vec::new();
        let mut pending_tools: HashMap<String, PendingToolCall> = HashMap::new();
        let mut recent_failures: VecDeque<RecentFailure> = VecDeque::new();
        let mut tool_counts: HashMap<&'static str, usize> = HashMap::new();
        let mut subagent_count = 0usize;
        let mut user_turn_count = 0usize;
        let mut resume_count = 0usize;
        let mut rate_limit_429_count = 0usize;

        let mut first_goal: Option<String> = info.name.clone();
        let mut last_user_prompt: Option<String> = None;
        let mut edited_paths: Vec<PathBuf> = Vec::new();
        let mut seen_edit_paths: HashSet<String> = HashSet::new();
        let mut open_blockers: Vec<String> = Vec::new();
        let mut last_ts_ms = info.updated_at_ms;
        let mut skills_invoked: HashSet<String> = HashSet::new();
        let mut promoted_insights: Vec<(InsightKind, String, Vec<String>)> = Vec::new();

        loop {
            line_buf.clear();
            let Ok(n) = reader.read_until(b'\n', &mut line_buf) else {
                break;
            };
            if n == 0 || !line_buf.ends_with(b"\n") {
                break;
            }
            consumed += n as u64;

            let Some(fast_type) = fast_harvest_event_type(&line_buf) else {
                continue;
            };
            let Ok(obj) = serde_json::from_slice::<Value>(&line_buf) else {
                continue;
            };
            let ev_type = obj.get("type").and_then(Value::as_str).unwrap_or(fast_type);
            let root_agent_id = obj.get("agentId").and_then(Value::as_str);
            let data = obj.get("data").unwrap_or(&Value::Null);
            let event_id = obj
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("ev")
                .to_string();
            let ts_ms = obj
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(parse_iso_ts_ms)
                .unwrap_or(now_ms);
            if ts_ms > last_ts_ms {
                last_ts_ms = ts_ms;
            }

            match ev_type {
                "user.message" if root_agent_id.is_none() => {
                    let raw = data
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    let cleaned = strip_orca_kernel_prefix(raw);
                    if cleaned.is_empty() {
                        continue;
                    }
                    user_turn_count += 1;
                    messages.push(PendingVaultMessage {
                        role: "user".into(),
                        content: truncate_utf8(&cleaned, MAX_VAULT_MSG_BYTES),
                        created_at: ts_ms,
                    });
                    if is_resume_stall_prompt(&cleaned) {
                        resume_count += 1;
                        if resume_count == 2 {
                            let quote = one_line(&cleaned, MAX_QUOTE_BYTES);
                            let sig_id = format!(
                                "sig-stall-{}",
                                sha256_short(&format!("{}:{}", info.native_session_id, event_id))
                            );
                            signals.push(HarvestedSignalRecord {
                                id: sig_id,
                                source_session_id: info.native_session_id.clone(),
                                project_id: project_id_key.clone(),
                                kind: "stall".into(),
                                summary: format!(
                                    "Repeated resume/stall loop detected in {display_name} ({resume_count}x)"
                                ),
                                quote,
                                evidence_ref: format!(
                                    "copilot_event:{}:{event_id}",
                                    info.native_session_id
                                ),
                                metadata_json: json!({ "resume_count": resume_count }).to_string(),
                                consolidated_at: None,
                                created_at: ts_ms,
                            });
                            if open_blockers.len() < 3 {
                                open_blockers
                                    .push("Session required multiple manual resume prompts".into());
                            }
                        }
                    } else {
                        if first_goal.is_none() {
                            first_goal = Some(one_line(&cleaned, 200));
                        }
                        last_user_prompt = Some(one_line(&cleaned, 200));
                    }

                    if let Some(skill_id) = extract_skill_id_from_event("", None, Some(&cleaned)) {
                        skills_invoked.insert(skill_id);
                    }

                    if is_human_correction_prompt(&cleaned, user_turn_count) {
                        let quote = one_line(&cleaned, MAX_QUOTE_BYTES);
                        let summary = format!("[collab] User steering in {display_name}: {quote}");
                        let sig_id = format!(
                            "sig-corr-{}",
                            sha256_short(&format!("{}:{}", info.native_session_id, event_id))
                        );
                        signals.push(HarvestedSignalRecord {
                            id: sig_id,
                            source_session_id: info.native_session_id.clone(),
                            project_id: project_id_key.clone(),
                            kind: "correction".into(),
                            summary: summary.clone(),
                            quote,
                            evidence_ref: format!(
                                "copilot_event:{}:{event_id}",
                                info.native_session_id
                            ),
                            metadata_json: json!({ "cwd": info.cwd }).to_string(),
                            consolidated_at: None,
                            created_at: ts_ms,
                        });
                        promoted_insights.push((
                            InsightKind::Decision,
                            summary,
                            vec![slug.clone(), "correction".into()],
                        ));
                    }
                }
                "assistant.message" if root_agent_id.is_none() => {
                    if let Some(content) = data
                        .get("content")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        messages.push(PendingVaultMessage {
                            role: "assistant".into(),
                            content: truncate_utf8(content, MAX_VAULT_MSG_BYTES),
                            created_at: ts_ms,
                        });
                    }
                }
                "subagent.started" => {
                    subagent_count += 1;
                }
                "tool.execution_start" if root_agent_id.is_none() => {
                    let Some(call_id) = data.get("toolCallId").and_then(Value::as_str) else {
                        continue;
                    };
                    let tname = data
                        .get("toolName")
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    let args = data.get("arguments");
                    let fam = tool_family(tname);
                    *tool_counts.entry(fam).or_insert(0) += 1;
                    if let Some(skill_id) = extract_skill_id_from_event(tname, args, None) {
                        skills_invoked.insert(skill_id);
                    }
                    let edit_path = if fam == "edit" {
                        args.and_then(|a| a.get("path").or_else(|| a.get("file_path")))
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned)
                    } else {
                        None
                    };
                    pending_tools.insert(
                        call_id.to_string(),
                        PendingToolCall {
                            tool_name: tname.to_string(),
                            family: fam,
                            summary: extract_tool_summary(tname, args),
                            edit_path,
                        },
                    );
                }
                "tool.execution_complete" if root_agent_id.is_none() => {
                    let Some(call_id) = data.get("toolCallId").and_then(Value::as_str) else {
                        continue;
                    };
                    let ok = data.get("success").and_then(Value::as_bool).unwrap_or(true);
                    let result_text = data
                        .pointer("/result/content")
                        .and_then(Value::as_str)
                        .or_else(|| data.pointer("/error/message").and_then(Value::as_str))
                        .unwrap_or("");
                    if result_text.contains("429") && result_text.to_ascii_lowercase().contains("limit") {
                        rate_limit_429_count += 1;
                    }
                    let call = pending_tools.remove(call_id);
                    let (tname, fam, summary, edit_path) = match call {
                        Some(c) => (c.tool_name, c.family, c.summary, c.edit_path),
                        None => (
                            data.get("toolName")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_string(),
                            "other",
                            "tool".to_string(),
                            None,
                        ),
                    };

                    for rf in &mut recent_failures {
                        rf.tool_completions_since += 1;
                    }
                    recent_failures.retain(|rf| rf.tool_completions_since <= 4);

                    if !ok {
                        let err_quote = one_line(
                            if result_text.trim().is_empty() {
                                &summary
                            } else {
                                result_text
                            },
                            MAX_QUOTE_BYTES,
                        );
                        if !err_quote.is_empty() {
                            recent_failures.push_back(RecentFailure {
                                family: fam,
                                tool_name: tname,
                                failed_summary: summary,
                                error_quote: err_quote,
                                event_id,
                                ts_ms,
                                tool_completions_since: 0,
                            });
                            if recent_failures.len() > 8 {
                                recent_failures.pop_front();
                            }
                        }
                    } else {
                        // Record verified edited file paths for Working State
                        if let Some(ep) = edit_path {
                            let resolved = if Path::new(&ep).is_absolute() {
                                PathBuf::from(&ep)
                            } else {
                                Path::new(&info.cwd).join(&ep)
                            };
                            let key = normalize_path_key(&resolved.to_string_lossy());
                            let inside_cwd = !info.cwd.is_empty()
                                && key.starts_with(&normalize_path_key(&info.cwd));
                            if (inside_cwd || !is_noise_harvest_cwd(&resolved.to_string_lossy()))
                                && seen_edit_paths.insert(key)
                            {
                                edited_paths.push(resolved);
                            }
                        }
                        // Signal B: Match Fail -> Fix recovery within <= 4 calls in same tool family
                        if let Some(pos) = recent_failures.iter().position(|rf| rf.family == fam) {
                            let rf = recent_failures.remove(pos).unwrap();
                            let sig_id = format!(
                                "sig-fix-{}",
                                sha256_short(&format!("{}:{}", info.native_session_id, rf.event_id))
                            );
                            let fix_summary = format!(
                                "Recovered {} failure in {display_name}: `{}` -> `{}`",
                                rf.tool_name,
                                one_line(&rf.failed_summary, 80),
                                one_line(&summary, 80)
                            );
                            signals.push(HarvestedSignalRecord {
                                id: sig_id,
                                source_session_id: info.native_session_id.clone(),
                                project_id: project_id_key.clone(),
                                kind: "fail_fix".into(),
                                summary: fix_summary.clone(),
                                quote: rf.error_quote.clone(),
                                evidence_ref: format!(
                                    "copilot_event:{}:{}",
                                    info.native_session_id, rf.event_id
                                ),
                                metadata_json: json!({
                                    "tool": rf.tool_name,
                                    "failed": rf.failed_summary,
                                    "recovered": summary,
                                })
                                .to_string(),
                                consolidated_at: None,
                                created_at: rf.ts_ms,
                            });
                            promoted_insights.push((
                                InsightKind::FailureSignature,
                                one_line(&format!("{}: {}", rf.tool_name, rf.error_quote), 180),
                                vec![slug.clone(), rf.tool_name],
                            ));
                        }
                    }
                }
                _ => {}
            }
        }

        if rate_limit_429_count > 0 && open_blockers.len() < 3 {
            open_blockers.push(format!(
                "Encountered {rate_limit_429_count} rate-limit (429) responses"
            ));
        }

        // Signal F: Coarse workflow signature for substantial sessions
        if let Some((wf_sig, wf_desc)) = classify_workflow_signature(&tool_counts, subagent_count) {
            let sig_id = format!(
                "sig-wf-{}",
                sha256_short(&format!("{}:{wf_sig}", info.native_session_id))
            );
            signals.push(HarvestedSignalRecord {
                id: sig_id,
                source_session_id: info.native_session_id.clone(),
                project_id: project_id_key.clone(),
                kind: "workflow".into(),
                summary: format!("[workflow:{wf_sig}] {wf_desc}"),
                quote: wf_desc.clone(),
                evidence_ref: format!("copilot_session:{}", info.native_session_id),
                metadata_json: json!({
                    "signature": wf_sig,
                    "subagents": subagent_count,
                })
                .to_string(),
                consolidated_at: None,
                created_at: last_ts_ms,
            });
            if let Some(st) = state_for_stc {
                let _ = crate::stc::record_workflow_signature(
                    st,
                    &project_id_key,
                    "copilot",
                    &info.native_session_id,
                    &wf_sig,
                    &wf_desc,
                    last_ts_ms,
                );
            }
        }

        // Persist vault messages & signals in batch transactions
        let indexed_now = index_db
            .batch_index_vault_messages(
                &info.native_session_id,
                &project_id_key,
                &wt_id_key,
                "copilot",
                info.name.as_deref(),
                &messages,
            )
            .unwrap_or(0);
        let signals_now = index_db
            .insert_harvested_signals_batch(&signals)
            .unwrap_or(0);
        let _ = index_db.upsert_harvester_checkpoint(
            &source_key,
            consumed,
            indexed_now as i64,
            signals_now as i64,
            now_ms,
        );

        // Record real skill telemetry for matched skills
        for skill_id in skills_invoked {
            if core_db
                .record_skill_event(
                    &skill_id,
                    None,
                    Some("copilot"),
                    Some(&slug),
                    "invoked",
                    last_ts_ms,
                )
                .is_ok()
            {
                report.skill_events_recorded += 1;
            }
        }

        // Feed high-signal insights into STC (capped per session to avoid noise spam)
        for (kind, summary, entities) in promoted_insights.into_iter().take(6) {
            let rec = InsightRecord {
                id: format!(
                    "ins-{}",
                    sha256_short(&format!("{}:{}:{}", project_id_key, kind.as_str(), summary))
                ),
                project_id: project_id_key.clone(),
                worktree_id: Some(wt_id_key.clone()),
                session_id: Some(info.native_session_id.clone()),
                run_id: None,
                kind,
                summary,
                entities,
                token_cost: 24,
                created_at: last_ts_ms,
            };
            if let Ok(tag) = index_db.record_synaptic_tag(&rec) {
                if let Some(st) = state_for_stc {
                    crate::stc::maybe_promote_synaptic_tag(st, &tag, now_ms);
                }
            }
        }

        // Build Working State candidate (only for registered projects or non-ephemeral workspaces,
        // and never let a trivial 1-turn probe like "who are yo" clobber a rich project STATE.md).
        let is_registered = matched_proj.is_some();
        let non_trivial_session = !edited_paths.is_empty()
            || first_goal
                .as_deref()
                .is_some_and(|g| !is_trivial_probe_prompt(g))
            || last_user_prompt
                .as_deref()
                .is_some_and(|g| !is_trivial_probe_prompt(g));
        if non_trivial_session && (is_registered || !is_ephemeral_slice_slug(&slug)) {
            let mut verified_outputs: Vec<(String, u64)> = Vec::new();
            for p in edited_paths.iter().rev() {
                if verified_outputs.len() >= 6 {
                    break;
                }
                if let Ok(meta) = std::fs::metadata(p) {
                    if meta.is_file() {
                        let display = p
                            .strip_prefix(&info.cwd)
                            .unwrap_or(p)
                            .to_string_lossy()
                            .replace('\\', "/");
                        verified_outputs.push((display, meta.len()));
                    }
                }
            }
            let client_label = info
                .last_client_name
                .clone()
                .or(info.client_name.clone())
                .unwrap_or_else(|| "copilot-cli".into());
            let candidate = WorkingStateSnapshot {
                project_slug: slug.clone(),
                project_name: display_name,
                registered_project_id: matched_proj.map(|p| p.id),
                last_session_id: info.native_session_id.clone(),
                client_label,
                active_goal: first_goal,
                verified_outputs,
                open_blockers,
                resume_next_step: last_user_prompt,
                updated_at_ms: last_ts_ms,
            };
            let should_replace = latest_state_by_project
                .get(&slug)
                .map_or(true, |prev| candidate.updated_at_ms >= prev.updated_at_ms);
            if should_replace {
                latest_state_by_project.insert(slug, candidate);
            }
        }

        report.sessions_scanned += 1;
        report.vault_messages_indexed += indexed_now;
        report.signals_extracted += signals_now;
    }

    for (_, snap) in latest_state_by_project {
        if persist_working_state(ledger_dir, self_writes, core_db, &snap).is_ok() {
            report.state_cards_updated += 1;
        }
    }

    report
}

/// Also indexes Orca `journal_events` for sessions without a Copilot `events.jsonl`
/// (e.g. Antigravity sessions or newly created Orca sessions not yet written to Copilot CLI disk).
fn harvest_orca_only_sessions(
    core_db: &CoreDb,
    index_db: &IndexDb,
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    report: &mut HarvestReport,
    now_ms: i64,
) {
    let Ok(sessions) = core_db.list_agent_sessions(None) else {
        return;
    };
    let projects: HashMap<String, ProjectRecord> = core_db
        .list_projects()
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();

    for sess in sessions {
        // Skip Copilot sessions already covered by `copilot:<native_id>` unless their file is absent.
        if sess.agent_kind == AgentKind::Copilot {
            if let Some(ref nid) = sess.native_session_id {
                if index_db
                    .get_harvester_checkpoint(&format!("copilot:{nid}"))
                    .ok()
                    .flatten()
                    .is_some()
                {
                    continue;
                }
            }
        }
        let source_key = format!("orca:{}", sess.id);
        let since_seq = index_db
            .get_harvester_checkpoint(&source_key)
            .ok()
            .flatten()
            .map(|c| c.byte_offset as i64)
            .unwrap_or(0);
        let Ok(events) = core_db.list_journal_events(&sess.id, since_seq) else {
            continue;
        };
        if events.is_empty() {
            continue;
        }

        let mut max_seq = since_seq;
        let mut messages: Vec<PendingVaultMessage> = Vec::new();
        let mut assistant_buf = String::new();
        let mut assistant_ts = now_ms;
        let mut first_goal: Option<String> = None;
        let mut last_user: Option<String> = None;

        let flush_assistant = |buf: &mut String, ts: i64, out: &mut Vec<PendingVaultMessage>| {
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                out.push(PendingVaultMessage {
                    role: "assistant".into(),
                    content: truncate_utf8(trimmed, MAX_VAULT_MSG_BYTES),
                    created_at: ts,
                });
            }
            buf.clear();
        };

        for ev in &events {
            if ev.seq > max_seq {
                max_seq = ev.seq;
            }
            // Harmony auto_drop_analysis: keep Analysis out of AI Vault FTS5 indexing.
            if ev.channel == orca_protocol::OrcaChannel::Analysis {
                continue;
            }
            if ev.event_type == "user.prompt" {
                flush_assistant(&mut assistant_buf, assistant_ts, &mut messages);
                if let Some(txt) = ev.payload.get("text").and_then(Value::as_str) {
                    let clean = txt.trim();
                    if !clean.is_empty() {
                        if first_goal.is_none() && !is_resume_stall_prompt(clean) {
                            first_goal = Some(one_line(clean, 200));
                        }
                        if !is_resume_stall_prompt(clean) {
                            last_user = Some(one_line(clean, 200));
                        }
                        messages.push(PendingVaultMessage {
                            role: "user".into(),
                            content: truncate_utf8(clean, MAX_VAULT_MSG_BYTES),
                            created_at: ev.created_at,
                        });
                    }
                }
            } else if ev.event_type == "acp.event"
                && ev.payload.get("type").and_then(Value::as_str) == Some("text_delta")
            {
                if let Some(delta) = ev.payload.get("text").and_then(Value::as_str) {
                    if assistant_buf.len() < MAX_VAULT_MSG_BYTES {
                        assistant_buf.push_str(delta);
                    }
                    assistant_ts = ev.created_at;
                }
            }
        }
        flush_assistant(&mut assistant_buf, assistant_ts, &mut messages);

        let indexed = index_db
            .batch_index_vault_messages(
                &sess.id,
                &sess.project_id,
                &sess.worktree_id,
                sess.agent_kind.as_str(),
                None,
                &messages,
            )
            .unwrap_or(0);
        let _ = index_db.upsert_harvester_checkpoint(
            &source_key,
            max_seq.max(0) as u64,
            indexed as i64,
            0,
            now_ms,
        );
        if indexed > 0 {
            report.sessions_scanned += 1;
            report.vault_messages_indexed += indexed;
            if let Some(proj) = projects.get(&sess.project_id) {
                let snap = WorkingStateSnapshot {
                    project_slug: project_slug(&proj.name),
                    project_name: proj.name.clone(),
                    registered_project_id: Some(proj.id.clone()),
                    last_session_id: sess.id.clone(),
                    client_label: format!("{}-acp", sess.agent_kind.as_str()),
                    active_goal: first_goal,
                    verified_outputs: Vec::new(),
                    open_blockers: Vec::new(),
                    resume_next_step: last_user,
                    updated_at_ms: sess.updated_at,
                };
                if persist_working_state(ledger_dir, self_writes, core_db, &snap).is_ok() {
                    report.state_cards_updated += 1;
                }
            }
        }
    }
}

/// Spawns the low-priority startup backfill + periodic 5-minute trajectory harvester loop.
pub fn spawn_harvester_loop(state: Arc<DaemonState>) {
    tokio::spawn(async move {
        tokio::select! {
            _ = state.shutdown.notified() => return,
            _ = tokio::time::sleep(HARVESTER_INITIAL_DELAY) => {}
        }

        let run_once = |state: Arc<DaemonState>| async move {
            match tokio::task::spawn_blocking(move || harvest_all_sessions(&state)).await {
                Ok(rep) => {
                    if rep.sessions_scanned > 0 || rep.vault_messages_indexed > 0 {
                        info!(
                            "trajectory harvester: scanned={} vault_msgs={} signals={} skills={} state_cards={}",
                            rep.sessions_scanned,
                            rep.vault_messages_indexed,
                            rep.signals_extracted,
                            rep.skill_events_recorded,
                            rep.state_cards_updated
                        );
                    }
                }
                Err(err) => warn!("trajectory harvester task join failed: {err}"),
            }
        };

        run_once(Arc::clone(&state)).await;

        let mut interval = tokio::time::interval(HARVESTER_PERIODIC_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                _ = interval.tick() => {
                    run_once(Arc::clone(&state)).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{ProjectConfig, ProjectRecord};
    use tempfile::tempdir;

    #[test]
    fn harvests_copilot_session_into_vault_fts_signals_and_state_md_incrementally() {
        let dir = tempdir().unwrap();
        let copilot_root = dir.path().join("session-state");
        let ledger_dir = dir.path().join("memory");
        let proj_dir = dir.path().join("localLLM");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let out_file = proj_dir.join("world_bible.md");
        std::fs::write(&out_file, "# World Bible\nChapter 1-36\n").unwrap();

        let nid = "742f6508-d400-4444-b825-9882e0c0017d";
        let sess_dir = copilot_root.join(nid);
        std::fs::create_dir_all(&sess_dir).unwrap();
        std::fs::write(
            sess_dir.join("workspace.yaml"),
            format!(
                "id: {nid}\ncwd: {}\nname: World model extraction\nlast_client_name: github/cli\nupdated_at: 2026-12-26T10:00:00Z\n",
                proj_dir.display()
            ),
        )
        .unwrap();

        // Build > 4 KB events.jsonl with user steering, fail->fix pair, edit output, and repeated resumes
        let padding = "x".repeat(3600);
        let events = [
            json!({
                "id": "e1",
                "type": "user.message",
                "timestamp": "2026-12-26T09:00:00Z",
                "data": { "content": format!("Extract complete novel world model {padding}") }
            }),
            json!({
                "id": "e2",
                "type": "tool.execution_start",
                "timestamp": "2026-12-26T09:01:00Z",
                "data": { "toolCallId": "c1", "toolName": "powershell", "arguments": { "command": "python parse.py" } }
            }),
            json!({
                "id": "e3",
                "type": "tool.execution_complete",
                "timestamp": "2026-12-26T09:01:05Z",
                "data": { "toolCallId": "c1", "toolName": "powershell", "success": false, "result": { "content": "UnicodeDecodeError: gbk codec cannot decode byte 0x80" } }
            }),
            json!({
                "id": "e4",
                "type": "tool.execution_start",
                "timestamp": "2026-12-26T09:01:10Z",
                "data": { "toolCallId": "c2", "toolName": "powershell", "arguments": { "command": "$env:PYTHONIOENCODING='utf-8'; python parse.py" } }
            }),
            json!({
                "id": "e5",
                "type": "tool.execution_complete",
                "timestamp": "2026-12-26T09:01:15Z",
                "data": { "toolCallId": "c2", "toolName": "powershell", "success": true, "result": { "content": "ok" } }
            }),
            json!({
                "id": "e6",
                "type": "tool.execution_start",
                "timestamp": "2026-12-26T09:02:00Z",
                "data": { "toolCallId": "c3", "toolName": "create", "arguments": { "path": out_file.to_string_lossy() } }
            }),
            json!({
                "id": "e7",
                "type": "tool.execution_complete",
                "timestamp": "2026-12-26T09:02:02Z",
                "data": { "toolCallId": "c3", "toolName": "create", "success": true, "result": { "content": "created" } }
            }),
            json!({
                "id": "e8",
                "type": "user.message",
                "timestamp": "2026-12-26T09:05:00Z",
                "data": { "content": "where is the final output" }
            }),
            json!({
                "id": "e9",
                "type": "assistant.message",
                "timestamp": "2026-12-26T09:05:10Z",
                "data": { "content": "Saved verified bible to world_bible.md" }
            }),
            json!({
                "id": "e10",
                "type": "user.message",
                "timestamp": "2026-12-26T09:06:00Z",
                "data": { "content": "resume" }
            }),
            json!({
                "id": "e11",
                "type": "user.message",
                "timestamp": "2026-12-26T09:07:00Z",
                "data": { "content": "resume" }
            }),
        ];
        let body = events
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(sess_dir.join("events.jsonl"), body).unwrap();

        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let self_writes = SelfWriteRegistry::new();
        core_db
            .upsert_project(&ProjectRecord {
                id: "proj-local".into(),
                name: "localLLM".into(),
                root_path: proj_dir.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 100,
            })
            .unwrap();
        crate::ledger::ensure_ledger_bootstrapped(&ledger_dir).unwrap();

        let rep1 = harvest_copilot_root(
            &core_db,
            &index_db,
            &ledger_dir,
            &self_writes,
            None,
            &copilot_root,
            2_000_000,
        );
        assert_eq!(rep1.sessions_scanned, 1);
        assert_eq!(rep1.vault_messages_indexed, 5);
        assert!(rep1.signals_extracted >= 3); // correction + fail_fix + stall
        assert_eq!(rep1.state_cards_updated, 1);

        // Vault FTS search works immediately!
        let hits = index_db
            .search_vault("world_bible", Some("proj-local"), 10)
            .unwrap();
        assert_eq!(hits.len(), 1);

        // Signals include fail_fix with verbatim error quote
        let sigs = index_db
            .list_harvested_signals(Some("proj-local"), true, 20)
            .unwrap();
        assert!(sigs.iter().any(|s| s.kind == "fail_fix" && s.quote.contains("UnicodeDecodeError")));
        assert!(sigs.iter().any(|s| s.kind == "correction"));
        assert!(sigs.iter().any(|s| s.kind == "stall"));

        // Working State STATE.md & project_state_cards updated with verified file on disk
        let state_md = std::fs::read_to_string(ledger_dir.join("projects/localllm/STATE.md")).unwrap();
        assert!(state_md.contains("world_bible.md"));
        let card = core_db.get_project_state_card("proj-local").unwrap().unwrap();
        assert_eq!(card.evidence_status, "verified");

        // Second pass skips unchanged session cleanly (0 duplicates)
        let rep2 = harvest_copilot_root(
            &core_db,
            &index_db,
            &ledger_dir,
            &self_writes,
            None,
            &copilot_root,
            2_000_001,
        );
        assert_eq!(rep2.sessions_scanned, 0);
        assert_eq!(rep2.sessions_skipped_unchanged, 1);
        assert_eq!(rep2.vault_messages_indexed, 0);
    }
}
