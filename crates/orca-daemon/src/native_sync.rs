use chrono::{DateTime, Utc};
use orca_acp::AcpEvent;
use orca_protocol::{AgentKind, ContextUsage};
use orca_storage::CoreDb;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex as StdMutex, OnceLock};

static ACP_FILE_WATERMARKS: OnceLock<StdMutex<HashMap<String, u64>>> = OnceLock::new();

fn watermarks() -> &'static StdMutex<HashMap<String, u64>> {
    ACP_FILE_WATERMARKS.get_or_init(|| StdMutex::new(HashMap::new()))
}

pub fn record_acp_watermark(session_id: &str, native_session_id: &str) {
    if let Some(size) = copilot_events_file_size(native_session_id) {
        if let Ok(mut guard) = watermarks().lock() {
            guard.insert(session_id.to_string(), size);
        }
    }
}

pub fn clear_acp_watermark(session_id: &str) {
    if let Ok(mut guard) = watermarks().lock() {
        guard.remove(session_id);
    }
}

pub fn is_acp_watermark_stale(session_id: &str, file_size: u64) -> bool {
    if let Ok(guard) = watermarks().lock() {
        if let Some(&prev) = guard.get(session_id) {
            return file_size > prev;
        }
    }
    false
}

const MAX_INPUT_BYTES: usize = 4_096;
const MAX_OUTPUT_BYTES: usize = 8_192;
const MAX_DIFF_BYTES: usize = 16_384;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NativeSyncReport {
    pub imported: usize,
    pub healed_tools: usize,
    pub file_size: u64,
    pub synced_offset: u64,
    pub last_client_name: Option<String>,
    pub model: Option<String>,
    pub stale_acp_detached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeCliSessionInfo {
    pub native_session_id: String,
    pub cwd: String,
    pub name: Option<String>,
    pub client_name: Option<String>,
    pub last_client_name: Option<String>,
    pub updated_at: Option<String>,
    pub updated_at_ms: i64,
    pub events_size_bytes: u64,
    pub linked_session_id: Option<String>,
}

pub fn resolve_copilot_session_state_root() -> Option<PathBuf> {
    let base = std::env::var("COPILOT_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| PathBuf::from(h).join(".copilot"))
        })?;
    Some(base.join("session-state"))
}

fn is_safe_native_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn copilot_events_path(native_session_id: &str) -> Option<PathBuf> {
    if !is_safe_native_id(native_session_id) {
        return None;
    }
    Some(
        resolve_copilot_session_state_root()?
            .join(native_session_id)
            .join("events.jsonl"),
    )
}

pub fn copilot_events_file_size(native_session_id: &str) -> Option<u64> {
    let path = copilot_events_path(native_session_id)?;
    std::fs::metadata(path).ok().map(|m| m.len())
}

#[derive(Debug, Default)]
struct WorkspaceMeta {
    id: Option<String>,
    cwd: Option<String>,
    name: Option<String>,
    client_name: Option<String>,
    last_client_name: Option<String>,
    updated_at: Option<String>,
}

fn parse_workspace_yaml(path: &Path) -> Option<WorkspaceMeta> {
    let raw = std::fs::read_to_string(path).ok()?;
    let mut meta = WorkspaceMeta::default();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
        if val.is_empty() {
            continue;
        }
        match key {
            "id" => meta.id = Some(val),
            "cwd" => meta.cwd = Some(val),
            "name" => meta.name = Some(val),
            "client_name" => meta.client_name = Some(val),
            "last_client_name" => meta.last_client_name = Some(val),
            "updated_at" => meta.updated_at = Some(val),
            _ => {}
        }
    }
    Some(meta)
}

fn normalize_path_key(p: &str) -> String {
    let mut s = p.trim().replace('/', "\\");
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s.replace('\\', "/")
    }
}

pub fn list_all_native_cli_sessions(
    linked_by_native: &HashMap<String, String>,
) -> Vec<NativeCliSessionInfo> {
    let Some(root) = resolve_copilot_session_state_root() else {
        return Vec::new();
    };
    list_all_native_cli_sessions_in_root(&root, linked_by_native)
}

pub fn list_all_native_cli_sessions_in_root(
    root: &Path,
    linked_by_native: &HashMap<String, String>,
) -> Vec<NativeCliSessionInfo> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir_path = entry.path();
        if !dir_path.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if !is_safe_native_id(&dir_name) {
            continue;
        }
        let meta = parse_workspace_yaml(&dir_path.join("workspace.yaml"));
        let events_path = dir_path.join("events.jsonl");
        let events_meta = std::fs::metadata(&events_path).ok();
        let events_size_bytes = events_meta.as_ref().map(|m| m.len()).unwrap_or(0);
        if meta.is_none() && events_size_bytes == 0 {
            continue;
        }
        let updated_at_ms = meta
            .as_ref()
            .and_then(|m| m.updated_at.as_deref())
            .and_then(parse_iso_ts_ms)
            .or_else(|| {
                events_meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
            })
            .unwrap_or(0);
        let native_id = meta
            .as_ref()
            .and_then(|m| m.id.clone())
            .unwrap_or(dir_name);
        let linked_session_id = linked_by_native.get(&native_id).cloned();
        out.push(NativeCliSessionInfo {
            native_session_id: native_id,
            cwd: meta.as_ref().and_then(|m| m.cwd.clone()).unwrap_or_default(),
            name: meta.as_ref().and_then(|m| m.name.clone()),
            client_name: meta.as_ref().and_then(|m| m.client_name.clone()),
            last_client_name: meta.as_ref().and_then(|m| m.last_client_name.clone()),
            updated_at: meta.as_ref().and_then(|m| m.updated_at.clone()),
            updated_at_ms,
            events_size_bytes,
            linked_session_id,
        });
    }
    out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    out
}

pub fn read_copilot_workspace_name(native_session_id: &str) -> Option<String> {
    if !is_safe_native_id(native_session_id) {
        return None;
    }
    let root = resolve_copilot_session_state_root()?;
    parse_workspace_yaml(&root.join(native_session_id).join("workspace.yaml")).and_then(|m| m.name)
}

/// Persists a user-chosen session title back into Copilot's `workspace.yaml` (`name:` + `user_named: true`)
/// so `copilot --resume` in Terminal displays the same custom name.
pub fn update_copilot_workspace_name(native_session_id: &str, new_name: &str) -> Result<bool, String> {
    let Some(root) = resolve_copilot_session_state_root() else {
        return Ok(false);
    };
    update_copilot_workspace_name_in_root(&root, native_session_id, new_name)
}

pub fn update_copilot_workspace_name_in_root(
    root: &Path,
    native_session_id: &str,
    new_name: &str,
) -> Result<bool, String> {
    if !is_safe_native_id(native_session_id) {
        return Ok(false);
    }
    let clean = new_name.replace(['\r', '\n'], " ").trim().to_string();
    if clean.is_empty() {
        return Ok(false);
    }
    let yaml_path = root.join(native_session_id).join("workspace.yaml");
    if !yaml_path.is_file() {
        return Ok(false);
    }
    let raw = std::fs::read_to_string(&yaml_path).map_err(|e| e.to_string())?;
    let safe_val = if clean.contains(':') || clean.starts_with('"') || clean.starts_with('\'') || clean.starts_with('#') {
        format!("\"{}\"", clean.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        clean
    };
    let mut lines: Vec<String> = Vec::new();
    let mut replaced_name = false;
    let mut replaced_user_named = false;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("name:") {
            lines.push(format!("name: {safe_val}"));
            replaced_name = true;
        } else if trimmed.starts_with("user_named:") {
            lines.push("user_named: true".to_string());
            replaced_user_named = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced_name {
        lines.push(format!("name: {safe_val}"));
    }
    if !replaced_user_named {
        lines.push("user_named: true".to_string());
    }
    let mut out = lines.join("\n");
    out.push('\n');
    std::fs::write(&yaml_path, out).map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn list_native_cli_sessions_for_cwd(
    cwd: &Path,
    linked_by_native: &std::collections::HashMap<String, String>,
) -> Vec<NativeCliSessionInfo> {
    let Some(root) = resolve_copilot_session_state_root() else {
        return Vec::new();
    };
    list_native_cli_sessions_in_root(&root, cwd, linked_by_native)
}

pub fn list_native_cli_sessions_in_root(
    root: &Path,
    cwd: &Path,
    linked_by_native: &std::collections::HashMap<String, String>,
) -> Vec<NativeCliSessionInfo> {
    let target_key = normalize_path_key(&cwd.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir_path = entry.path();
        if !dir_path.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if !is_safe_native_id(&dir_name) {
            continue;
        }
        let Some(meta) = parse_workspace_yaml(&dir_path.join("workspace.yaml")) else {
            continue;
        };
        let Some(meta_cwd) = meta.cwd else {
            continue;
        };
        if normalize_path_key(&meta_cwd) != target_key {
            continue;
        }
        let events_path = dir_path.join("events.jsonl");
        let events_meta = std::fs::metadata(&events_path).ok();
        let events_size_bytes = events_meta.as_ref().map(|m| m.len()).unwrap_or(0);
        if events_size_bytes == 0 {
            continue;
        }
        let updated_at_ms = meta
            .updated_at
            .as_deref()
            .and_then(parse_iso_ts_ms)
            .or_else(|| {
                events_meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
            })
            .unwrap_or(0);
        let native_id = meta.id.unwrap_or(dir_name);
        let linked_session_id = linked_by_native.get(&native_id).cloned();
        out.push(NativeCliSessionInfo {
            native_session_id: native_id,
            cwd: meta_cwd,
            name: meta.name,
            client_name: meta.client_name,
            last_client_name: meta.last_client_name,
            updated_at: meta.updated_at,
            updated_at_ms,
            events_size_bytes,
            linked_session_id,
        });
    }
    out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    out.truncate(20);
    out
}

fn parse_iso_ts_ms(ts: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn truncate_str(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated]", &s[..end])
}

fn truncate_json_value(val: &Value, max_bytes: usize) -> Value {
    let serialized = serde_json::to_string(val).unwrap_or_default();
    if serialized.len() <= max_bytes {
        return val.clone();
    }
    Value::String(truncate_str(&serialized, max_bytes))
}

fn strip_orca_kernel_prefix(content: &str) -> String {
    if content.starts_with("## Orca Workspace Context") {
        if let Some(idx) = content.find("\n\n---\n\n") {
            let tail = content[idx + 7..].trim();
            if !tail.is_empty() {
                return tail.to_string();
            }
        }
    }
    content.to_string()
}

fn map_tool_kind(tool_name: &str) -> Option<String> {
    match tool_name.to_ascii_lowercase().as_str() {
        "powershell" | "bash" | "shell" | "run_command" | "cmd" | "terminal" => {
            Some("execute".into())
        }
        "create" | "edit" | "write" | "replace" | "apply_patch" | "delete" => {
            Some("edit".into())
        }
        "view" | "read" | "read_file" => Some("read".into()),
        "grep" | "glob" | "search" | "find" => Some("search".into()),
        "web_fetch" | "web_search" | "fetch" => Some("fetch".into()),
        "task" | "agent" | "subagent" => Some("agent".into()),
        _ => None,
    }
}

fn infer_cli_tool_title(data: &Value) -> String {
    let args = data.get("arguments");
    if let Some(desc) = args
        .and_then(|a| a.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return truncate_str(desc, 140);
    }
    if let Some(cmd) = args
        .and_then(|a| a.get("command"))
        .and_then(Value::as_str)
        .and_then(|s| s.lines().find(|l| !l.trim().is_empty()))
        .map(str::trim)
    {
        return truncate_str(cmd, 140);
    }
    if let Some(path) = args
        .and_then(|a| a.get("path").or_else(|| a.get("file_path")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let tool_name = data
            .get("toolName")
            .and_then(Value::as_str)
            .unwrap_or("file");
        return truncate_str(&format!("{tool_name} {path}"), 140);
    }
    if let Some(title) = data
        .get("toolTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("running command"))
    {
        return truncate_str(title, 140);
    }
    data.get("toolName")
        .and_then(Value::as_str)
        .unwrap_or("tool")
        .to_string()
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn classify_fast_event_type(line: &[u8]) -> Option<&'static str> {
    // Fast raw-byte pre-filter skips 90%+ of a 200MB events.jsonl without allocating/parsing JSON.
    if contains_subslice(line, br#""type":"user.message""#) {
        if contains_subslice(line, br#""agentId":""#) {
            return None;
        }
        return Some("user.message");
    }
    if contains_subslice(line, br#""type":"assistant.message""#) {
        if contains_subslice(line, br#""agentId":""#) {
            return None;
        }
        return Some("assistant.message");
    }
    if contains_subslice(line, br#""type":"tool.execution_start""#) {
        if contains_subslice(line, br#""agentId":""#) {
            return None;
        }
        return Some("tool.execution_start");
    }
    if contains_subslice(line, br#""type":"tool.execution_complete""#) {
        if contains_subslice(line, br#""agentId":""#) {
            return None;
        }
        return Some("tool.execution_complete");
    }
    if contains_subslice(line, br#""type":"subagent.started""#) {
        return Some("subagent.started");
    }
    if contains_subslice(line, br#""type":"subagent.completed""#) {
        return Some("subagent.completed");
    }
    if contains_subslice(line, br#""type":"subagent.failed""#) {
        return Some("subagent.failed");
    }
    if contains_subslice(line, br#""type":"session.shutdown""#) {
        return Some("session.shutdown");
    }
    None
}

/// Synchronizes externally written Copilot CLI events from `~/.copilot/session-state/<native_id>/events.jsonl`
/// into Orca Slim's `journal_events` for `session_id`.
///
/// - Uses byte-offset checkpointing (`native_session_sync`) so unchanged files return in <0.1ms
///   and incremental CLI turns only scan the newly appended bytes.
/// - Preserves original event timestamps so backfilled CLI turns merge chronologically.
/// - Skips ACP-originated turns already recorded in Orca's journal, while still healing any
///   dangling `running` tool calls whose completion exists in `events.jsonl`.
pub fn sync_copilot_native_session(
    core_db: &CoreDb,
    session_id: &str,
) -> Result<NativeSyncReport, String> {
    let Some(root) = resolve_copilot_session_state_root() else {
        return Ok(NativeSyncReport::default());
    };
    sync_copilot_native_session_in_root(core_db, session_id, &root)
}

pub fn sync_copilot_native_session_in_root(
    core_db: &CoreDb,
    session_id: &str,
    session_state_root: &Path,
) -> Result<NativeSyncReport, String> {
    let Some(mut rec) = core_db
        .get_agent_session(session_id)
        .map_err(|e| e.to_string())?
    else {
        return Err(format!("session not found: {session_id}"));
    };
    if rec.agent_kind != AgentKind::Copilot {
        return Ok(NativeSyncReport::default());
    }
    let Some(native_id) = rec.native_session_id.clone() else {
        return Ok(NativeSyncReport::default());
    };
    if !is_safe_native_id(&native_id) {
        return Ok(NativeSyncReport::default());
    }

    let sess_dir = session_state_root.join(&native_id);
    let events_path = sess_dir.join("events.jsonl");
    let Ok(meta) = std::fs::metadata(&events_path) else {
        return Ok(NativeSyncReport::default());
    };
    let file_size = meta.len();
    let ws_meta = parse_workspace_yaml(&sess_dir.join("workspace.yaml"));
    let last_client_name = ws_meta.as_ref().and_then(|m| m.last_client_name.clone());

    let stored_offset = core_db
        .get_native_sync_offset(session_id)
        .map_err(|e| e.to_string())?;
    let mut start_offset = match stored_offset {
        Some((ref prev_nid, off)) if prev_nid == &native_id && off <= file_size => off,
        _ => 0,
    };

    if start_offset == file_size {
        return Ok(NativeSyncReport {
            imported: 0,
            healed_tools: 0,
            file_size,
            synced_offset: start_offset,
            last_client_name,
            model: rec.model.clone(),
            stale_acp_detached: false,
        });
    }

    // Load deduplication state + inspect existing Orca journal once on initial backfill.
    let mut synced_ids = core_db
        .load_synced_native_event_ids(session_id)
        .map_err(|e| e.to_string())?;

    let existing_events = core_db
        .list_journal_events(session_id, 0)
        .map_err(|e| e.to_string())?;
    let has_existing_orca_prompts = existing_events.iter().any(|ev| {
        ev.event_type == "user.prompt"
            && ev.payload.get("source").and_then(Value::as_str) != Some("copilot_cli")
    });
    let mut dangling_tool_ids: HashSet<String> = HashSet::new();
    for ev in &existing_events {
        if ev.event_type == "acp.event"
            && ev.payload.get("type").and_then(Value::as_str) == Some("tool_update")
        {
            if let Some(cid) = ev.payload.get("call_id").and_then(Value::as_str) {
                let st = ev
                    .payload
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    st.as_str(),
                    "completed" | "ok" | "done" | "success" | "succeeded" | "failed" | "error" | "denied" | "cancelled"
                ) {
                    dangling_tool_ids.remove(cid);
                } else {
                    dangling_tool_ids.insert(cid.to_string());
                }
            }
        }
    }

    let mut file = File::open(&events_path).map_err(|e| e.to_string())?;
    if start_offset > 0 {
        file.seek(SeekFrom::Start(start_offset))
            .map_err(|e| e.to_string())?;
    }
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut line_buf: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut consumed_offset = start_offset;
    let mut current_interaction_is_acp = false;
    let mut newly_synced_ids: Vec<String> = Vec::new();
    let mut imported = 0usize;
    let mut healed_tools = 0usize;
    let mut latest_model: Option<String> = None;
    let mut latest_tokens: Option<u64> = None;
    let epoch = rec.context_epoch;

    loop {
        line_buf.clear();
        let n = reader.read_until(b'\n', &mut line_buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        // Only advance past complete newline-terminated lines so concurrent CLI writes are never half-read.
        if !line_buf.ends_with(b"\n") {
            break;
        }
        consumed_offset += n as u64;

        let Some(fast_type) = classify_fast_event_type(&line_buf) else {
            continue;
        };

        let Ok(obj) = serde_json::from_slice::<Value>(&line_buf) else {
            continue;
        };
        let event_type = obj.get("type").and_then(Value::as_str).unwrap_or(fast_type);
        let native_event_id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if let Some(ref eid) = native_event_id {
            if synced_ids.contains(eid) {
                if event_type == "user.message" {
                    let client_turn = obj
                        .pointer("/data/clientTurnId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    current_interaction_is_acp =
                        client_turn.starts_with("acp-") && has_existing_orca_prompts;
                }
                continue;
            }
        }

        let ts_ms = obj
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_iso_ts_ms)
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        let data = obj.get("data").unwrap_or(&Value::Null);

        let mut recorded_this_event = false;

        match event_type {
            "user.message" => {
                // Skip subagent internal prompts (safety net in addition to fast pre-filter).
                if obj.get("agentId").and_then(Value::as_str).is_some() {
                    continue;
                }
                let client_turn = data
                    .get("clientTurnId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                current_interaction_is_acp =
                    client_turn.starts_with("acp-") && has_existing_orca_prompts;
                if current_interaction_is_acp {
                    continue;
                }
                let raw_content = data
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let cleaned = strip_orca_kernel_prefix(raw_content);
                if cleaned.is_empty() {
                    continue;
                }
                let turn_id = data.get("interactionId").and_then(Value::as_str);
                core_db
                    .append_journal_event_at(
                        session_id,
                        epoch,
                        turn_id,
                        "user.prompt",
                        &json!({
                            "text": cleaned,
                            "source": "copilot_cli",
                            "native_event_id": native_event_id,
                        }),
                        None,
                        ts_ms,
                    )
                    .map_err(|e| e.to_string())?;
                imported += 1;
                recorded_this_event = true;
            }
            "assistant.message" => {
                if obj.get("agentId").and_then(Value::as_str).is_some()
                    || current_interaction_is_acp
                {
                    continue;
                }
                if let Some(m) = data.get("model").and_then(Value::as_str) {
                    if !m.trim().is_empty() {
                        latest_model = Some(m.trim().to_string());
                    }
                }
                let turn_id = data.get("interactionId").and_then(Value::as_str);
                if let Some(reasoning) = data
                    .get("reasoningText")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let ev = AcpEvent::ThinkingDelta {
                        text: truncate_str(reasoning, MAX_OUTPUT_BYTES),
                    };
                    if let Ok(payload) = serde_json::to_value(&ev) {
                        core_db
                            .append_journal_event_at(
                                session_id,
                                epoch,
                                turn_id,
                                "acp.event",
                                &payload,
                                None,
                                ts_ms,
                            )
                            .map_err(|e| e.to_string())?;
                        imported += 1;
                        recorded_this_event = true;
                    }
                }
                if let Some(content) = data
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let ev = AcpEvent::TextDelta {
                        text: content.to_string(),
                    };
                    if let Ok(payload) = serde_json::to_value(&ev) {
                        core_db
                            .append_journal_event_at(
                                session_id,
                                epoch,
                                turn_id,
                                "acp.event",
                                &payload,
                                None,
                                ts_ms,
                            )
                            .map_err(|e| e.to_string())?;
                        imported += 1;
                        recorded_this_event = true;
                    }
                }
            }
            "tool.execution_start" => {
                if obj.get("agentId").and_then(Value::as_str).is_some()
                    || current_interaction_is_acp
                {
                    continue;
                }
                let Some(call_id) = data.get("toolCallId").and_then(Value::as_str) else {
                    continue;
                };
                let tool_name = data
                    .get("toolName")
                    .and_then(Value::as_str)
                    .unwrap_or("tool");
                let title = infer_cli_tool_title(data);
                let input = data
                    .get("arguments")
                    .map(|v| truncate_json_value(v, MAX_INPUT_BYTES));
                let ev = AcpEvent::ToolUpdate {
                    call_id: call_id.to_string(),
                    name: title,
                    status: "running".into(),
                    kind: map_tool_kind(tool_name),
                    child_agent_id: None,
                    locations: Vec::new(),
                    input,
                    output: None,
                    diff: None,
                };
                if let Ok(payload) = serde_json::to_value(&ev) {
                    core_db
                        .append_journal_event_at(
                            session_id,
                            epoch,
                            None,
                            "acp.event",
                            &payload,
                            None,
                            ts_ms,
                        )
                        .map_err(|e| e.to_string())?;
                    imported += 1;
                    recorded_this_event = true;
                }
            }
            "tool.execution_complete" => {
                if obj.get("agentId").and_then(Value::as_str).is_some() {
                    continue;
                }
                let Some(call_id) = data.get("toolCallId").and_then(Value::as_str) else {
                    continue;
                };
                let healing = current_interaction_is_acp && dangling_tool_ids.remove(call_id);
                if current_interaction_is_acp && !healing {
                    continue;
                }
                let ok = data.get("success").and_then(Value::as_bool).unwrap_or(true);
                let result_content = data
                    .pointer("/result/content")
                    .and_then(Value::as_str)
                    .map(|s| Value::String(truncate_str(s, MAX_OUTPUT_BYTES)));
                let detailed = data
                    .pointer("/result/detailedContent")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| s.starts_with("diff --git") || s.starts_with("--- "))
                    .map(|s| truncate_str(s, MAX_DIFF_BYTES));
                let ev = AcpEvent::ToolUpdate {
                    call_id: call_id.to_string(),
                    name: String::new(),
                    status: if ok { "completed".into() } else { "failed".into() },
                    kind: None,
                    child_agent_id: None,
                    locations: Vec::new(),
                    input: None,
                    output: result_content,
                    diff: detailed,
                };
                if let Ok(payload) = serde_json::to_value(&ev) {
                    core_db
                        .append_journal_event_at(
                            session_id,
                            epoch,
                            None,
                            "acp.event",
                            &payload,
                            None,
                            ts_ms,
                        )
                        .map_err(|e| e.to_string())?;
                    imported += 1;
                    if healing {
                        healed_tools += 1;
                    }
                    recorded_this_event = true;
                }
            }
            "subagent.started" | "subagent.completed" | "subagent.failed" => {
                let Some(call_id) = data.get("toolCallId").and_then(Value::as_str) else {
                    continue;
                };
                let is_done = event_type != "subagent.started";
                let healing = current_interaction_is_acp && is_done && dangling_tool_ids.remove(call_id);
                if current_interaction_is_acp && !healing {
                    continue;
                }
                let name = data
                    .get("agentDescription")
                    .or_else(|| data.get("agentDisplayName"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let status = match event_type {
                    "subagent.started" => "running",
                    "subagent.completed" => "completed",
                    _ => "failed",
                };
                let output = if is_done {
                    let dur_ms = data.get("durationMs").and_then(Value::as_u64);
                    let calls = data.get("totalToolCalls").and_then(Value::as_u64);
                    let err = data.get("error").and_then(Value::as_str);
                    if let Some(e) = err {
                        Some(Value::String(truncate_str(e, MAX_OUTPUT_BYTES)))
                    } else if dur_ms.is_some() || calls.is_some() {
                        Some(Value::String(format!(
                            "Subagent finished ({} tool calls, {:.1}s)",
                            calls.unwrap_or(0),
                            dur_ms.unwrap_or(0) as f64 / 1000.0
                        )))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let ev = AcpEvent::ToolUpdate {
                    call_id: call_id.to_string(),
                    name: if is_done { String::new() } else { name },
                    status: status.into(),
                    kind: Some("agent".into()),
                    child_agent_id: obj.get("agentId").and_then(Value::as_str).map(ToOwned::to_owned),
                    locations: Vec::new(),
                    input: None,
                    output,
                    diff: None,
                };
                if let Ok(payload) = serde_json::to_value(&ev) {
                    core_db
                        .append_journal_event_at(
                            session_id,
                            epoch,
                            None,
                            "acp.event",
                            &payload,
                            None,
                            ts_ms,
                        )
                        .map_err(|e| e.to_string())?;
                    imported += 1;
                    if healing {
                        healed_tools += 1;
                    }
                    recorded_this_event = true;
                }
            }
            "session.shutdown" => {
                if let Some(m) = data.get("currentModel").and_then(Value::as_str) {
                    if !m.trim().is_empty() {
                        latest_model = Some(m.trim().to_string());
                    }
                }
                if let Some(toks) = data.get("currentTokens").and_then(Value::as_u64) {
                    latest_tokens = Some(toks);
                }
            }
            _ => {}
        }

        if recorded_this_event {
            if let Some(eid) = native_event_id {
                synced_ids.insert(eid.clone());
                newly_synced_ids.push(eid);
            }
        }
    }

    start_offset = consumed_offset;
    core_db
        .mark_synced_native_events(session_id, &newly_synced_ids)
        .map_err(|e| e.to_string())?;
    core_db
        .upsert_native_sync_offset(session_id, &native_id, start_offset)
        .map_err(|e| e.to_string())?;

    let mut rec_changed = false;
    if let Some(ref m) = latest_model {
        if rec.model.as_deref() != Some(m.as_str()) {
            rec.model = Some(m.clone());
            rec_changed = true;
        }
    }
    if let Some(toks) = latest_tokens {
        let mut usage = rec.last_usage.clone().unwrap_or_else(ContextUsage::default);
        usage.used_tokens = toks;
        rec.last_usage = Some(usage);
        rec_changed = true;
    }
    if imported > 0 || rec_changed {
        rec.updated_at = Utc::now().timestamp_millis();
        let _ = core_db.upsert_agent_session(&rec);
    }

    Ok(NativeSyncReport {
        imported,
        healed_tools,
        file_size,
        synced_offset: start_offset,
        last_client_name,
        model: rec.model,
        stale_acp_detached: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{AgentSessionRecord, PermissionMode, ProjectConfig, ProjectRecord, WorktreeKind, WorktreeRecord};
    use tempfile::tempdir;

    fn seed_session(db: &CoreDb, native_id: &str) -> String {
        db.upsert_project(&ProjectRecord {
            id: "p1".into(),
            name: "demo".into(),
            root_path: "/tmp/demo".into(),
            config: ProjectConfig::default(),
            updated_at: 1,
        })
        .unwrap();
        db.upsert_worktree(&WorktreeRecord {
            id: "wt1".into(),
            project_id: "p1".into(),
            kind: WorktreeKind::Folder,
            path: "/tmp/demo".into(),
            branch: None,
            members: vec![],
            archived_at: None,
            created_at: 1,
        })
        .unwrap();
        db.upsert_agent_session(&AgentSessionRecord {
            id: "s1".into(),
            project_id: "p1".into(),
            worktree_id: "wt1".into(),
            agent_kind: AgentKind::Copilot,
            native_session_id: Some(native_id.into()),
            model: None,
            permission_mode: PermissionMode::Auto,
            context_epoch: 1,
            compaction_deadline_at: None,
            last_usage: None,
            status: "live".into(),
            created_at: 1000,
            updated_at: 1000,
        })
        .unwrap();
        "s1".into()
    }

    #[test]
    fn syncs_cli_turns_skips_acp_turns_and_heals_dangling_tools_incrementally() {
        let dir = tempdir().unwrap();
        let native_id = "742f6508-d400-4444-b825-9882e0c0017d";
        let sess_dir = dir.path().join(native_id);
        std::fs::create_dir_all(&sess_dir).unwrap();
        std::fs::write(
            sess_dir.join("workspace.yaml"),
            format!("id: {native_id}\ncwd: /tmp/demo\nclient_name: github/acp\nlast_client_name: github/cli\nname: Demo\n"),
        )
        .unwrap();

        let db = CoreDb::open_in_memory().unwrap();
        let sid = seed_session(&db, native_id);

        // Existing ACP turn in Orca DB with one dangling running subagent tool
        db.append_journal_event_at(
            &sid,
            1,
            Some("t1"),
            "user.prompt",
            &json!({ "text": "Initial ACP question" }),
            None,
            1_700_000_000_000,
        )
        .unwrap();
        db.append_journal_event_at(
            &sid,
            1,
            Some("t1"),
            "acp.event",
            &json!({
                "type": "tool_update",
                "call_id": "task_1",
                "name": "Synthesize slice",
                "status": "running",
                "child_agent_id": null
            }),
            None,
            1_700_000_001_000,
        )
        .unwrap();

        // Write events.jsonl containing:
        // 1. Original ACP turn (must NOT duplicate) + subagent.completed healing task_1
        // 2. Follow-up CLI turn (MUST import!) + subagent internal noise (must skip!)
        let lines = [
            json!({
                "id": "e1",
                "type": "user.message",
                "timestamp": "2026-12-25T19:47:59.000Z",
                "data": { "clientTurnId": "acp-abc-1", "content": "Initial ACP question", "interactionId": "i1" }
            }),
            json!({
                "id": "e2",
                "type": "assistant.message",
                "timestamp": "2026-12-25T19:48:05.000Z",
                "data": { "content": "ACP response already in Orca", "interactionId": "i1" }
            }),
            json!({
                "id": "e3",
                "type": "subagent.completed",
                "agentId": "sub-1",
                "timestamp": "2026-12-25T19:48:20.000Z",
                "data": { "toolCallId": "task_1", "durationMs": 19000, "totalToolCalls": 4 }
            }),
            json!({
                "id": "e4",
                "type": "user.message",
                "timestamp": "2026-12-26T01:39:36.000Z",
                "data": { "clientTurnId": "b6054925-a7e5-4114-9884-b9e847b1394f", "content": "resume the analysis", "interactionId": "i2" }
            }),
            json!({
                "id": "e5",
                "type": "assistant.message",
                "timestamp": "2026-12-26T01:40:18.000Z",
                "data": { "model": "workbuddy-ai/kimi-k3.2-flash", "reasoningText": "Checking files", "content": "Resumed from CLI!", "interactionId": "i2" }
            }),
            json!({
                "id": "e6",
                "type": "user.message",
                "agentId": "sub-noise",
                "timestamp": "2026-12-26T01:40:19.000Z",
                "data": { "content": "Internal subagent prompt must be skipped" }
            }),
            json!({
                "id": "e7",
                "type": "tool.execution_start",
                "timestamp": "2026-12-26T01:40:20.000Z",
                "data": { "toolCallId": "ps_1", "toolName": "powershell", "arguments": { "description": "Run tests", "command": "pytest" } }
            }),
            json!({
                "id": "e8",
                "type": "tool.execution_complete",
                "timestamp": "2026-12-26T01:40:25.000Z",
                "data": { "toolCallId": "ps_1", "success": true, "result": { "content": "12 passed" } }
            }),
        ];
        let mut content = lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        content.push('\n');
        std::fs::write(sess_dir.join("events.jsonl"), &content).unwrap();

        let report1 = sync_copilot_native_session_in_root(&db, &sid, dir.path()).unwrap();
        assert_eq!(report1.healed_tools, 1);
        // Healed task_1 + user.prompt + thinking + text + tool_start + tool_complete = 6
        assert_eq!(report1.imported, 6);
        assert_eq!(report1.last_client_name.as_deref(), Some("github/cli"));
        assert_eq!(report1.model.as_deref(), Some("workbuddy-ai/kimi-k3.2-flash"));

        // Second sync with unchanged file is a zero-work no-op
        let report2 = sync_copilot_native_session_in_root(&db, &sid, dir.path()).unwrap();
        assert_eq!(report2.imported, 0);

        // Appending one more CLI turn imports ONLY the new delta
        let extra = format!(
            "{}\n",
            serde_json::to_string(&json!({
                "id": "e9",
                "type": "user.message",
                "timestamp": "2026-12-26T02:00:00.000Z",
                "data": { "clientTurnId": "uuid-2", "content": "Next CLI follow-up", "interactionId": "i3" }
            }))
            .unwrap()
        );
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(sess_dir.join("events.jsonl"))
            .unwrap()
            .write_all(extra.as_bytes())
            .unwrap();

        let report3 = sync_copilot_native_session_in_root(&db, &sid, dir.path()).unwrap();
        assert_eq!(report3.imported, 1);

        let all_events = db.list_journal_events(&sid, 0).unwrap();
        let user_texts: Vec<&str> = all_events
            .iter()
            .filter(|e| e.event_type == "user.prompt")
            .filter_map(|e| e.payload.get("text").and_then(Value::as_str))
            .collect();
        assert_eq!(
            user_texts,
            vec!["Initial ACP question", "resume the analysis", "Next CLI follow-up"]
        );

        // Verify workspace.yaml rename writes name + user_named: true cleanly
        let updated = update_copilot_workspace_name_in_root(
            dir.path(),
            native_id,
            "Novel World Model: Final Cut",
        )
        .unwrap();
        assert!(updated);
        let all_cli = list_all_native_cli_sessions_in_root(dir.path(), &HashMap::new());
        assert_eq!(all_cli.len(), 1);
        assert_eq!(
            all_cli[0].name.as_deref(),
            Some("Novel World Model: Final Cut")
        );
        let yaml_raw = std::fs::read_to_string(sess_dir.join("workspace.yaml")).unwrap();
        assert!(yaml_raw.contains("user_named: true"));
    }
}
