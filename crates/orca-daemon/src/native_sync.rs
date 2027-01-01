use chrono::{DateTime, Utc};
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use orca_acp::{AcpEvent, AcpToolLocation, ORCA_PROMPT_BOUNDARY};
use orca_protocol::{AcpEventNotification, AgentKind, ContextUsage, DaemonNotification};
use orca_storage::{CoreDb, NativeSyncCheckpoint, PendingJournalEvent};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, SystemTime};
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::dispatch::DaemonState;

const MAX_INPUT_BYTES: usize = 4_096;
const MAX_OUTPUT_BYTES: usize = 8_192;
const MAX_DIFF_BYTES: usize = 16_384;
const WATCH_DEBOUNCE_WINDOW: Duration = Duration::from_millis(250);

static ACP_FILE_WATERMARKS: OnceLock<StdMutex<HashMap<String, u64>>> = OnceLock::new();
static ACTIVE_ACP_TURNS: OnceLock<StdMutex<HashMap<String, usize>>> = OnceLock::new();
static SESSION_SYNC_LOCKS: OnceLock<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>> =
    OnceLock::new();
static WORKSPACE_META_CACHE: OnceLock<
    StdMutex<HashMap<PathBuf, (Option<SystemTime>, u64, Option<SystemTime>, CachedCliEntry)>>,
> = OnceLock::new();
static NATIVE_OBSERVERS: OnceLock<StdMutex<HashMap<String, CopilotNativeObserver>>> =
    OnceLock::new();

#[derive(Debug, Clone)]
struct CachedCliEntry {
    native_session_id: String,
    cwd: String,
    name: Option<String>,
    client_name: Option<String>,
    last_client_name: Option<String>,
    updated_at: Option<String>,
    updated_at_ms: i64,
    events_size_bytes: u64,
}

fn watermarks() -> &'static StdMutex<HashMap<String, u64>> {
    ACP_FILE_WATERMARKS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn active_turns() -> &'static StdMutex<HashMap<String, usize>> {
    ACTIVE_ACP_TURNS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn sync_locks() -> &'static StdMutex<HashMap<String, Arc<AsyncMutex<()>>>> {
    SESSION_SYNC_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn ws_cache() -> &'static StdMutex<
    HashMap<PathBuf, (Option<SystemTime>, u64, Option<SystemTime>, CachedCliEntry)>,
> {
    WORKSPACE_META_CACHE.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn observers() -> &'static StdMutex<HashMap<String, CopilotNativeObserver>> {
    NATIVE_OBSERVERS.get_or_init(|| StdMutex::new(HashMap::new()))
}

/// Returns a per-session async mutex so concurrent `session.sync_native` / watcher / prompt
/// calls can never race at `start_offset = 0` and duplicate `journal_events`.
pub fn session_sync_lock(session_id: &str) -> Arc<AsyncMutex<()>> {
    let mut guard = sync_locks().lock().expect("sync_locks poisoned");
    Arc::clone(
        guard
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
    )
}

/// RAII guard marking an ACP turn active for `session_id`.
/// Suppresses concurrent `native_sync` / stale-ACP detachment while the turn streams,
/// and unconditionally updates the native file watermark on Drop (including errors & cancels).
pub struct AcpTurnGuard {
    session_id: String,
    native_session_id: Option<String>,
}

impl Drop for AcpTurnGuard {
    fn drop(&mut self) {
        if let Some(ref nid) = self.native_session_id {
            record_acp_watermark(&self.session_id, nid);
        }
        if let Ok(mut guard) = active_turns().lock() {
            if let Some(cnt) = guard.get_mut(&self.session_id) {
                if *cnt <= 1 {
                    guard.remove(&self.session_id);
                } else {
                    *cnt -= 1;
                }
            }
        }
    }
}

pub fn begin_acp_turn(session_id: &str, native_session_id: Option<String>) -> AcpTurnGuard {
    if let Ok(mut guard) = active_turns().lock() {
        *guard.entry(session_id.to_string()).or_insert(0) += 1;
    }
    AcpTurnGuard {
        session_id: session_id.to_string(),
        native_session_id,
    }
}

pub fn is_acp_turn_active(session_id: &str) -> bool {
    active_turns()
        .lock()
        .ok()
        .and_then(|g| g.get(session_id).copied())
        .unwrap_or(0)
        > 0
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NativeSyncReport {
    pub imported: usize,
    pub healed_tools: usize,
    pub healed_unanswered: bool,
    pub file_size: u64,
    pub synced_offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_imported_ts: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seq: Option<i64>,
    pub last_client_name: Option<String>,
    pub model: Option<String>,
    pub stale_acp_detached: bool,
    pub skipped_active_acp: bool,
}

#[derive(Debug, Clone)]
pub struct SyncedEmission {
    pub seq: i64,
    pub epoch: i64,
    pub turn_id: Option<String>,
    pub event_type: String,
    pub payload: Value,
    pub created_at: i64,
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

/// Strict allowlist for Copilot native session IDs.
/// Rejects leading `.` (e.g. `.session-operation-locks`), path separators, and shell metacharacters.
pub fn is_safe_native_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id != ".."
        && !id.contains("..")
        && id.len() <= 128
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

/// Tests whether an external Copilot CLI process currently holds an active OS file lock
/// on `~/.copilot/session-state/.session-operation-locks/<native_session_id>.lock`.
/// Returns `false` for stale 0-byte leftover lockfiles left behind by exited sessions.
pub fn is_copilot_cli_session_locked(native_session_id: &str) -> bool {
    let Some(root) = resolve_copilot_session_state_root() else {
        return false;
    };
    is_copilot_cli_session_locked_in_root(&root, native_session_id)
}

fn is_copilot_cli_session_locked_in_root(root: &Path, native_session_id: &str) -> bool {
    if !is_safe_native_id(native_session_id) {
        return false;
    }
    let lock_path = root
        .join(".session-operation-locks")
        .join(format!("{native_session_id}.lock"));
    if !lock_path.is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Request exclusive share mode (0): if another process holds the file open,
        // Windows returns ERROR_SHARING_VIOLATION (32) or ERROR_LOCK_VIOLATION (33).
        match OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&lock_path)
        {
            Ok(_handle) => false,
            Err(err) => matches!(err.raw_os_error(), Some(32) | Some(33)),
        }
    }
    #[cfg(not(windows))]
    {
        // On POSIX, advisory flock requires checking via libc; avoid false positives when unavailable.
        let _ = lock_path;
        false
    }
}

/// Safely deletes `~/.copilot/session-state/<native_session_id>/` from disk.
/// Refuses unsafe IDs, active CLI locks, symlinks, non-directories, and any path escaping `root`.
pub fn delete_copilot_session_folder(native_session_id: &str) -> Result<Option<PathBuf>, String> {
    if !is_safe_native_id(native_session_id) {
        return Err(format!("Refusing unsafe native_session_id: {native_session_id}"));
    }
    let Some(root) = resolve_copilot_session_state_root() else {
        return Ok(None);
    };
    delete_copilot_session_folder_under(&root, native_session_id)
}

fn delete_copilot_session_folder_under(
    root: &Path,
    native_session_id: &str,
) -> Result<Option<PathBuf>, String> {
    if !is_safe_native_id(native_session_id) {
        return Err(format!("Refusing unsafe native_session_id: {native_session_id}"));
    }
    if is_copilot_cli_session_locked_in_root(root, native_session_id) {
        return Err(format!(
            "Session {native_session_id} is currently locked by an active Copilot CLI process"
        ));
    }
    if !root.exists() {
        return Ok(None);
    }
    let target = root.join(native_session_id);
    let lock_path = root
        .join(".session-operation-locks")
        .join(format!("{native_session_id}.lock"));
    let evict_cache = || {
        if let Ok(mut cache) = ws_cache().lock() {
            cache.retain(|path, entry| {
                entry.3.native_session_id != native_session_id
                    && !path.starts_with(&target)
            });
        }
    };
    let meta = match std::fs::symlink_metadata(&target) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::remove_file(&lock_path);
            evict_cache();
            return Ok(None);
        }
        Err(err) => {
            return Err(format!(
                "Failed to inspect session folder {}: {err}",
                target.display()
            ));
        }
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing to delete symlinked session folder: {}",
            target.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!(
            "Refusing to delete non-directory session path: {}",
            target.display()
        ));
    }
    let canon_root = std::fs::canonicalize(root)
        .map_err(|err| format!("Failed to canonicalize session-state root: {err}"))?;
    let canon_target = std::fs::canonicalize(&target)
        .map_err(|err| format!("Failed to canonicalize session folder: {err}"))?;
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return Err(format!(
            "Refusing to delete path outside session-state root: {}",
            canon_target.display()
        ));
    }
    std::fs::remove_dir_all(&canon_target)
        .map_err(|err| format!("Failed to delete session folder {}: {err}", canon_target.display()))?;
    let _ = std::fs::remove_file(&lock_path);
    evict_cache();
    Ok(Some(canon_target))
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

fn unquote_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        if let Ok(unescaped) = serde_json::from_str::<String>(trimmed) {
            return unescaped;
        }
        return trimmed[1..trimmed.len() - 1].to_string();
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return trimmed[1..trimmed.len() - 1].replace("''", "'");
    }
    trimmed.to_string()
}

fn is_yaml_block_scalar_header(raw: &str) -> Option<bool> {
    let trimmed = raw.trim();
    let head = trimmed.split('#').next().unwrap_or("").trim();
    let mut chars = head.chars();
    let first = chars.next()?;
    if first != '|' && first != '>' {
        return None;
    }
    if chars.all(|c| c.is_ascii_digit() || matches!(c, '-' | '+')) {
        Some(first == '>')
    } else {
        None
    }
}

fn clean_workspace_name(raw: &str) -> Option<String> {
    let stripped = strip_orca_kernel_prefix(raw);
    let trimmed = stripped.trim();
    if trimmed.is_empty() || trimmed.starts_with("## Orca Workspace Context") {
        return None;
    }
    let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(truncate_str(&collapsed, 180))
}

fn parse_workspace_yaml_str(raw: &str) -> WorkspaceMeta {
    let mut meta = WorkspaceMeta::default();
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        // Only inspect top-level unindented key: value pairs.
        if line.starts_with(' ') || line.starts_with('\t') || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = if let Some(is_folded) = is_yaml_block_scalar_header(v) {
            let mut block_lines: Vec<&str> = Vec::new();
            while i < lines.len() {
                let next = lines[i];
                if next.starts_with(' ') || next.starts_with('\t') || next.trim().is_empty() {
                    block_lines.push(next);
                    i += 1;
                } else {
                    break;
                }
            }
            while block_lines.last().is_some_and(|l| l.trim().is_empty()) {
                block_lines.pop();
            }
            let min_indent = block_lines
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.bytes().take_while(|b| *b == b' ' || *b == b'\t').count())
                .min()
                .unwrap_or(0);
            let dedented: Vec<&str> = block_lines
                .into_iter()
                .map(|l| {
                    if l.len() >= min_indent {
                        &l[min_indent..]
                    } else {
                        l.trim_start()
                    }
                })
                .collect();
            if is_folded {
                dedented
                    .iter()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                dedented.join("\n")
            }
        } else {
            unquote_yaml_scalar(v)
        };

        if val.is_empty() || val == "null" || val == "~" {
            continue;
        }
        match key {
            "id" => meta.id = Some(val),
            "cwd" => meta.cwd = Some(val),
            "name" => meta.name = clean_workspace_name(&val),
            "client_name" => meta.client_name = Some(val),
            "last_client_name" => meta.last_client_name = Some(val),
            "updated_at" => meta.updated_at = Some(val),
            _ => {}
        }
    }
    meta
}

fn parse_workspace_yaml(path: &Path) -> Option<WorkspaceMeta> {
    let raw = std::fs::read_to_string(path).ok()?;
    Some(parse_workspace_yaml_str(&raw))
}

pub fn normalize_path_key(p: &str) -> String {
    let mut s = p.trim().replace('/', "\\");
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{stripped}");
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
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

fn read_cached_cli_entry(dir_path: &Path, dir_name: &str) -> Option<CachedCliEntry> {
    let yaml_path = dir_path.join("workspace.yaml");
    let events_path = dir_path.join("events.jsonl");
    let yaml_mtime = std::fs::metadata(&yaml_path)
        .ok()
        .and_then(|m| m.modified().ok());
    let events_meta = std::fs::metadata(&events_path).ok();
    let events_size_bytes = events_meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let events_mtime = events_meta.as_ref().and_then(|m| m.modified().ok());

    if yaml_mtime.is_none() && events_size_bytes == 0 {
        return None;
    }

    if let Ok(cache) = ws_cache().lock() {
        if let Some((c_ym, c_es, c_em, entry)) = cache.get(dir_path) {
            if *c_ym == yaml_mtime && *c_es == events_size_bytes && *c_em == events_mtime {
                return Some(entry.clone());
            }
        }
    }

    let meta = parse_workspace_yaml(&yaml_path);
    if meta.is_none() && events_size_bytes == 0 {
        return None;
    }
    let updated_at_ms = meta
        .as_ref()
        .and_then(|m| m.updated_at.as_deref())
        .and_then(parse_iso_ts_ms)
        .or_else(|| {
            events_mtime
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
        })
        .unwrap_or(0);
    // Validate `meta.id` strictly before trusting it; fall back to validated `dir_name`.
    let native_id = meta
        .as_ref()
        .and_then(|m| m.id.as_deref())
        .filter(|id| is_safe_native_id(id))
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| dir_name.to_string());

    let entry = CachedCliEntry {
        native_session_id: native_id,
        cwd: meta.as_ref().and_then(|m| m.cwd.clone()).unwrap_or_default(),
        name: meta.as_ref().and_then(|m| m.name.clone()),
        client_name: meta.as_ref().and_then(|m| m.client_name.clone()),
        last_client_name: meta.as_ref().and_then(|m| m.last_client_name.clone()),
        updated_at: meta.as_ref().and_then(|m| m.updated_at.clone()),
        updated_at_ms,
        events_size_bytes,
    };

    if let Ok(mut cache) = ws_cache().lock() {
        cache.insert(
            dir_path.to_path_buf(),
            (yaml_mtime, events_size_bytes, events_mtime, entry.clone()),
        );
    }
    Some(entry)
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
        let Some(cached) = read_cached_cli_entry(&dir_path, &dir_name) else {
            continue;
        };
        let linked_session_id = linked_by_native.get(&cached.native_session_id).cloned();
        out.push(NativeCliSessionInfo {
            native_session_id: cached.native_session_id,
            cwd: cached.cwd,
            name: cached.name,
            client_name: cached.client_name,
            last_client_name: cached.last_client_name,
            updated_at: cached.updated_at,
            updated_at_ms: cached.updated_at_ms,
            events_size_bytes: cached.events_size_bytes,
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
    let dir_path = root.join(native_session_id);
    read_cached_cli_entry(&dir_path, native_session_id).and_then(|e| e.name)
}

/// Persists (or clears) a user-chosen session title in Copilot's `workspace.yaml` atomically.
/// Always serializes `name` as a JSON-quoted YAML 1.2 scalar, removes any multi-line continuation
/// lines from a prior `name:` block, and swaps via temp file + atomic `rename`.
pub fn update_copilot_workspace_name(
    native_session_id: &str,
    new_name: Option<&str>,
) -> Result<bool, String> {
    let Some(root) = resolve_copilot_session_state_root() else {
        return Ok(false);
    };
    update_copilot_workspace_name_in_root(&root, native_session_id, new_name)
}

pub fn update_copilot_workspace_name_in_root(
    root: &Path,
    native_session_id: &str,
    new_name: Option<&str>,
) -> Result<bool, String> {
    if !is_safe_native_id(native_session_id) {
        return Ok(false);
    }
    let sess_dir = root.join(native_session_id);
    let yaml_path = sess_dir.join("workspace.yaml");
    if !yaml_path.is_file() {
        return Ok(false);
    }
    let raw = std::fs::read_to_string(&yaml_path).map_err(|e| e.to_string())?;
    let clean = new_name
        .map(|s| s.replace(['\r', '\n'], " ").trim().to_string())
        .filter(|s| !s.is_empty());

    let mut lines: Vec<String> = Vec::new();
    let mut replaced_name = false;
    let mut replaced_user_named = false;
    let mut skip_indented_name_continuation = false;

    for line in raw.lines() {
        let is_indented = line.starts_with(' ') || line.starts_with('\t');
        if skip_indented_name_continuation {
            if is_indented || line.trim().is_empty() {
                continue;
            }
            skip_indented_name_continuation = false;
        }
        if !is_indented && line.starts_with("name:") {
            skip_indented_name_continuation = true;
            if let Some(ref title) = clean {
                let quoted = serde_json::to_string(title).map_err(|e| e.to_string())?;
                lines.push(format!("name: {quoted}"));
            }
            replaced_name = true;
        } else if !is_indented && line.starts_with("user_named:") {
            lines.push(format!(
                "user_named: {}",
                if clean.is_some() { "true" } else { "false" }
            ));
            replaced_user_named = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced_name {
        if let Some(ref title) = clean {
            let quoted = serde_json::to_string(title).map_err(|e| e.to_string())?;
            lines.push(format!("name: {quoted}"));
        }
    }
    if !replaced_user_named {
        lines.push(format!(
            "user_named: {}",
            if clean.is_some() { "true" } else { "false" }
        ));
    }
    let mut out = lines.join("\n");
    out.push('\n');

    // Atomic temp-file write + rename (with Windows fallback overwrite if rename collides).
    let tmp_path = sess_dir.join(format!("workspace.yaml.tmp.{}", Uuid::new_v4().simple()));
    std::fs::write(&tmp_path, &out).map_err(|e| e.to_string())?;
    if let Err(_rename_err) = std::fs::rename(&tmp_path, &yaml_path) {
        let write_res = std::fs::write(&yaml_path, &out);
        let _ = std::fs::remove_file(&tmp_path);
        write_res.map_err(|e| e.to_string())?;
    }
    if let Ok(mut cache) = ws_cache().lock() {
        cache.remove(&sess_dir);
    }
    Ok(true)
}

pub fn list_native_cli_sessions_for_cwd(
    cwd: &Path,
    linked_by_native: &HashMap<String, String>,
) -> Vec<NativeCliSessionInfo> {
    let Some(root) = resolve_copilot_session_state_root() else {
        return Vec::new();
    };
    list_native_cli_sessions_in_root(&root, cwd, linked_by_native)
}

pub fn list_native_cli_sessions_in_root(
    root: &Path,
    cwd: &Path,
    linked_by_native: &HashMap<String, String>,
) -> Vec<NativeCliSessionInfo> {
    let target_key = normalize_path_key(&cwd.to_string_lossy());
    let mut out: Vec<NativeCliSessionInfo> = list_all_native_cli_sessions_in_root(root, linked_by_native)
        .into_iter()
        .filter(|s| {
            s.events_size_bytes > 0
                && !s.cwd.is_empty()
                && normalize_path_key(&s.cwd) == target_key
        })
        .collect();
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

pub(crate) const ORCA_TURN_MEMORY_START: &str = "\n\n<!-- orca-memory-context:start -->\n";
pub(crate) const ORCA_TURN_MEMORY_END: &str = "\n<!-- orca-memory-context:end -->";

fn strip_turn_memory_envelope(content: &str) -> String {
    let mut s = content.to_string();
    while let Some(start) = s.find("<!-- orca-memory-context:start -->") {
        if let Some(end_rel) = s[start..].find("<!-- orca-memory-context:end -->") {
            let end = start + end_rel + "<!-- orca-memory-context:end -->".len();
            let prefix = s[..start].trim_end();
            let suffix = s[end..].trim_start();
            s = if suffix.is_empty() {
                prefix.to_string()
            } else if prefix.is_empty() {
                suffix.to_string()
            } else {
                format!("{prefix}\n{suffix}")
            };
        } else {
            s = s[..start].trim_end().to_string();
            break;
        }
    }
    s
}

pub(crate) fn strip_orca_kernel_prefix(content: &str) -> String {
    let without_mem = strip_turn_memory_envelope(content);
    let without_mt = crate::mindtree::strip_mindtree_context_block(&without_mem);
    let content = without_mt.as_str();
    if !content.starts_with("## Orca Workspace Context") {
        return content.to_string();
    }
    // Primary: explicit collision-free boundary emitted by Orca ACP transport.
    if let Some(idx) = content.find(ORCA_PROMPT_BOUNDARY) {
        let tail = content[idx + ORCA_PROMPT_BOUNDARY.len()..].trim();
        if !tail.is_empty() {
            return tail.to_string();
        }
    }
    // Legacy fallback: search from the END (`rfind`) so `---` inside AGENTS.md is skipped.
    if let Some(idx) = content.rfind("\n\n---\n\n") {
        let tail = content[idx + 7..].trim();
        if !tail.is_empty() {
            return tail.to_string();
        }
    }
    if let Some(idx) = content.rfind("\n---\n") {
        let tail = content[idx + 5..].trim();
        if !tail.is_empty() {
            return tail.to_string();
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

fn extract_cli_tool_locations(data: &Value) -> Vec<AcpToolLocation> {
    let Some(args) = data.get("arguments") else {
        return Vec::new();
    };
    let path = args
        .get("path")
        .or_else(|| args.get("file_path"))
        .or_else(|| args.get("filePath"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(path) = path else {
        return Vec::new();
    };
    let line = args
        .get("line")
        .or_else(|| args.get("start_line"))
        .or_else(|| args.get("startLine"))
        .and_then(Value::as_u64)
        .or_else(|| {
            args.get("view_range")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(Value::as_u64)
        })
        .and_then(|n| u32::try_from(n).ok());
    vec![AcpToolLocation {
        path: path.to_string(),
        line,
    }]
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

fn matches_json_type(line: &[u8], compact: &[u8], spaced: &[u8]) -> bool {
    contains_subslice(line, compact) || contains_subslice(line, spaced)
}

/// Pre-filters raw line bytes strictly on `"type"` (skipping ~180 MB of `permission.*`/`hook.*`
/// noise in a 244 MB `events.jsonl`). NEVER filters on `"agentId"` in raw bytes so top-level
/// tool calls carrying `"agentId"` arguments/results are never dropped.
fn classify_fast_event_type(line: &[u8]) -> Option<&'static str> {
    if matches_json_type(line, br#""type":"user.message""#, br#""type": "user.message""#) {
        return Some("user.message");
    }
    if matches_json_type(
        line,
        br#""type":"assistant.message""#,
        br#""type": "assistant.message""#,
    ) {
        return Some("assistant.message");
    }
    if matches_json_type(
        line,
        br#""type":"tool.execution_start""#,
        br#""type": "tool.execution_start""#,
    ) {
        return Some("tool.execution_start");
    }
    if matches_json_type(
        line,
        br#""type":"tool.execution_complete""#,
        br#""type": "tool.execution_complete""#,
    ) {
        return Some("tool.execution_complete");
    }
    if matches_json_type(
        line,
        br#""type":"subagent.started""#,
        br#""type": "subagent.started""#,
    ) {
        return Some("subagent.started");
    }
    if matches_json_type(
        line,
        br#""type":"subagent.completed""#,
        br#""type": "subagent.completed""#,
    ) {
        return Some("subagent.completed");
    }
    if matches_json_type(
        line,
        br#""type":"subagent.failed""#,
        br#""type": "subagent.failed""#,
    ) {
        return Some("subagent.failed");
    }
    if matches_json_type(
        line,
        br#""type":"session.shutdown""#,
        br#""type": "session.shutdown""#,
    ) {
        return Some("session.shutdown");
    }
    if matches_json_type(
        line,
        br#""type":"session.usage_checkpoint""#,
        br#""type": "session.usage_checkpoint""#,
    ) {
        return Some("session.usage_checkpoint");
    }
    None
}

/// Synchronizes externally written Copilot CLI events from `~/.copilot/session-state/<native_id>/events.jsonl`
/// into Orca Slim's `journal_events` in ONE atomic SQLite batch transaction.
pub fn sync_copilot_native_session(
    core_db: &CoreDb,
    session_id: &str,
) -> Result<(NativeSyncReport, Vec<SyncedEmission>), String> {
    let Some(root) = resolve_copilot_session_state_root() else {
        return Ok((NativeSyncReport::default(), Vec::new()));
    };
    sync_copilot_native_session_in_root(core_db, session_id, &root)
}

pub fn sync_copilot_native_session_in_root(
    core_db: &CoreDb,
    session_id: &str,
    session_state_root: &Path,
) -> Result<(NativeSyncReport, Vec<SyncedEmission>), String> {
    if is_acp_turn_active(session_id) {
        return Ok((
            NativeSyncReport {
                skipped_active_acp: true,
                ..Default::default()
            },
            Vec::new(),
        ));
    }

    let Some(mut rec) = core_db
        .get_agent_session(session_id)
        .map_err(|e| e.to_string())?
    else {
        return Err(format!("session not found: {session_id}"));
    };
    if rec.agent_kind != AgentKind::Copilot {
        return Ok((NativeSyncReport::default(), Vec::new()));
    }
    let Some(native_id) = rec.native_session_id.clone() else {
        return Ok((NativeSyncReport::default(), Vec::new()));
    };
    if !is_safe_native_id(&native_id) {
        return Ok((NativeSyncReport::default(), Vec::new()));
    }

    let sess_dir = session_state_root.join(&native_id);
    let events_path = sess_dir.join("events.jsonl");
    let Ok(meta) = std::fs::metadata(&events_path) else {
        return Ok((NativeSyncReport::default(), Vec::new()));
    };
    let file_size = meta.len();
    let ws_meta = parse_workspace_yaml(&sess_dir.join("workspace.yaml"));
    let last_client_name = ws_meta.as_ref().and_then(|m| m.last_client_name.clone());

    let prev_cp = core_db
        .get_native_sync_checkpoint(session_id)
        .map_err(|e| e.to_string())?;
    let (start_offset, mut current_interaction_id, mut current_interaction_is_acp) = match prev_cp {
        Some(cp) if cp.native_session_id == native_id && cp.synced_byte_offset <= file_size => (
            cp.synced_byte_offset,
            cp.last_interaction_id,
            cp.last_interaction_is_acp,
        ),
        _ => (0, None, false),
    };

    if start_offset == file_size {
        return Ok((
            NativeSyncReport {
                imported: 0,
                healed_tools: 0,
                healed_unanswered: false,
                file_size,
                synced_offset: start_offset,
                min_imported_ts: None,
                last_seq: None,
                last_client_name,
                model: rec.model.clone(),
                stale_acp_detached: false,
                skipped_active_acp: false,
            },
            Vec::new(),
        ));
    }

    // Fast O(1) / bounded SQL lookups instead of loading all 10,000 historical journal events.
    let mut synced_ids = core_db
        .load_synced_native_event_ids(session_id)
        .map_err(|e| e.to_string())?;
    let has_existing_orca_prompts = core_db
        .has_non_cli_user_prompts(session_id)
        .map_err(|e| e.to_string())?;
    let mut dangling_tool_ids = core_db
        .get_recent_dangling_tool_ids(session_id, 250)
        .map_err(|e| e.to_string())?;
    let trailing_unanswered = core_db
        .get_trailing_unanswered_user_prompt(session_id)
        .map_err(|e| e.to_string())?;

    let mut file = File::open(&events_path).map_err(|e| e.to_string())?;
    if start_offset > 0 {
        file.seek(SeekFrom::Start(start_offset))
            .map_err(|e| e.to_string())?;
    }
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut line_buf: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut consumed_offset = start_offset;
    let mut pending_events: Vec<PendingJournalEvent> = Vec::new();
    let mut newly_synced_ids: Vec<String> = Vec::new();
    let mut healed_tools = 0usize;
    let mut healed_unanswered = false;
    let mut healing_unanswered_acp = false;
    let mut latest_model: Option<String> = None;
    let mut latest_tokens: Option<u64> = None;
    let mut latest_window: Option<u64> = None;
    let mut min_imported_ts: Option<i64> = None;
    let epoch = rec.context_epoch;

    let mut push_pending = |ev: PendingJournalEvent| {
        min_imported_ts = Some(match min_imported_ts {
            Some(prev) => prev.min(ev.created_at),
            None => ev.created_at,
        });
        pending_events.push(ev);
    };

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
        let root_agent_id = obj.get("agentId").and_then(Value::as_str);
        let data = obj.get("data").unwrap_or(&Value::Null);
        let native_event_id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);

        let ts_ms = obj
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_iso_ts_ms)
            .unwrap_or_else(|| Utc::now().timestamp_millis());

        if let Some(ref eid) = native_event_id {
            if synced_ids.contains(eid) {
                if event_type == "user.message" && root_agent_id.is_none() {
                    let client_turn = data
                        .get("clientTurnId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    current_interaction_id = data
                        .get("interactionId")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    current_interaction_is_acp =
                        client_turn.starts_with("acp-") && has_existing_orca_prompts;
                    healing_unanswered_acp = false;
                }
                continue;
            }
        }

        let mut recorded_this_event = false;

        match event_type {
            "user.message" => {
                if root_agent_id.is_some() {
                    continue;
                }
                let client_turn = data
                    .get("clientTurnId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let interaction_id = data
                    .get("interactionId")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                current_interaction_id = interaction_id.clone();

                let raw_content = data
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let cleaned = strip_orca_kernel_prefix(raw_content);

                current_interaction_is_acp =
                    client_turn.starts_with("acp-") && has_existing_orca_prompts;
                healing_unanswered_acp = false;

                if current_interaction_is_acp {
                    // P0-7: If this ACP user.message matches an unanswered trailing Orca prompt
                    // (e.g. daemon crashed/timed out before receiving Copilot's reply), allow its
                    // assistant & tool events to be imported so the turn heals automatically.
                    if let Some((_, _, ref unanswered_text, unanswered_ts)) = trailing_unanswered {
                        let same_text = !cleaned.is_empty() && cleaned == unanswered_text.trim();
                        let close_time = (ts_ms - unanswered_ts).abs() <= 120_000;
                        if same_text || close_time {
                            healing_unanswered_acp = true;
                        }
                    }
                    continue;
                }
                if cleaned.is_empty() {
                    continue;
                }
                push_pending(PendingJournalEvent {
                    epoch,
                    turn_id: interaction_id,
                    event_type: "user.prompt".into(),
                    payload: json!({
                        "text": cleaned,
                        "source": "copilot_cli",
                        "native_event_id": native_event_id,
                    }),
                    created_at: ts_ms,
                });
                recorded_this_event = true;
            }
            "assistant.message" => {
                if root_agent_id.is_some()
                    || (current_interaction_is_acp && !healing_unanswered_acp)
                {
                    continue;
                }
                if let Some(m) = data.get("model").and_then(Value::as_str) {
                    if !m.trim().is_empty() {
                        latest_model = Some(m.trim().to_string());
                    }
                }
                let turn_id = data
                    .get("interactionId")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .or_else(|| current_interaction_id.clone());
                if let Some(reasoning) = data
                    .get("reasoningText")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let ev = AcpEvent::ThinkingDelta {
                        text: truncate_str(reasoning, MAX_OUTPUT_BYTES),
                    };
                    if let Ok(payload) = serde_json::to_value(&ev) {
                        push_pending(PendingJournalEvent {
                            epoch,
                            turn_id: turn_id.clone(),
                            event_type: "acp.event".into(),
                            payload,
                            created_at: ts_ms,
                        });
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
                        push_pending(PendingJournalEvent {
                            epoch,
                            turn_id,
                            event_type: "acp.event".into(),
                            payload,
                            created_at: ts_ms,
                        });
                        recorded_this_event = true;
                        if healing_unanswered_acp {
                            healed_unanswered = true;
                        }
                    }
                }
            }
            "tool.execution_start" => {
                if root_agent_id.is_some()
                    || (current_interaction_is_acp && !healing_unanswered_acp)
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
                let locations = extract_cli_tool_locations(data);
                let input = data
                    .get("arguments")
                    .map(|v| truncate_json_value(v, MAX_INPUT_BYTES));
                let turn_id = data
                    .get("interactionId")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .or_else(|| current_interaction_id.clone());
                let ev = AcpEvent::ToolUpdate {
                    call_id: call_id.to_string(),
                    name: title,
                    status: "running".into(),
                    kind: map_tool_kind(tool_name),
                    child_agent_id: None,
                    locations,
                    input,
                    output: None,
                    diff: None,
                };
                if let Ok(payload) = serde_json::to_value(&ev) {
                    push_pending(PendingJournalEvent {
                        epoch,
                        turn_id,
                        event_type: "acp.event".into(),
                        payload,
                        created_at: ts_ms,
                    });
                    recorded_this_event = true;
                }
            }
            "tool.execution_complete" => {
                if root_agent_id.is_some() {
                    continue;
                }
                let Some(call_id) = data.get("toolCallId").and_then(Value::as_str) else {
                    continue;
                };
                let healing = current_interaction_is_acp
                    && !healing_unanswered_acp
                    && dangling_tool_ids.remove(call_id);
                if current_interaction_is_acp && !healing_unanswered_acp && !healing {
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
                let turn_id = data
                    .get("interactionId")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .or_else(|| current_interaction_id.clone());
                let ev = AcpEvent::ToolUpdate {
                    call_id: call_id.to_string(),
                    name: String::new(),
                    status: if ok {
                        "completed".into()
                    } else {
                        "failed".into()
                    },
                    kind: None,
                    child_agent_id: None,
                    locations: Vec::new(),
                    input: None,
                    output: result_content,
                    diff: detailed,
                };
                if let Ok(payload) = serde_json::to_value(&ev) {
                    push_pending(PendingJournalEvent {
                        epoch,
                        turn_id,
                        event_type: "acp.event".into(),
                        payload,
                        created_at: ts_ms,
                    });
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
                let healing = current_interaction_is_acp
                    && !healing_unanswered_acp
                    && is_done
                    && dangling_tool_ids.remove(call_id);
                if current_interaction_is_acp && !healing_unanswered_acp && !healing {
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
                let turn_id = data
                    .get("interactionId")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .or_else(|| current_interaction_id.clone());
                let ev = AcpEvent::ToolUpdate {
                    call_id: call_id.to_string(),
                    name: if is_done { String::new() } else { name },
                    status: status.into(),
                    kind: Some("agent".into()),
                    child_agent_id: root_agent_id.map(ToOwned::to_owned),
                    locations: Vec::new(),
                    input: None,
                    output,
                    diff: None,
                };
                if let Ok(payload) = serde_json::to_value(&ev) {
                    push_pending(PendingJournalEvent {
                        epoch,
                        turn_id,
                        event_type: "acp.event".into(),
                        payload,
                        created_at: ts_ms,
                    });
                    if healing {
                        healed_tools += 1;
                    }
                    recorded_this_event = true;
                }
            }
            "session.usage_checkpoint" | "session.shutdown" => {
                if let Some(m) = data
                    .get("currentModel")
                    .or_else(|| data.get("model"))
                    .and_then(Value::as_str)
                {
                    if !m.trim().is_empty() {
                        latest_model = Some(m.trim().to_string());
                    }
                }
                if let Some(toks) = data
                    .get("currentTokens")
                    .or_else(|| data.get("totalTokens"))
                    .and_then(Value::as_u64)
                {
                    latest_tokens = Some(toks);
                }
                if let Some(cw) = data
                    .get("contextWindow")
                    .or_else(|| data.get("maxTokens"))
                    .and_then(Value::as_u64)
                {
                    latest_window = Some(cw);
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

    let checkpoint = NativeSyncCheckpoint {
        native_session_id: native_id.clone(),
        synced_byte_offset: consumed_offset,
        last_interaction_id: current_interaction_id,
        last_interaction_is_acp: current_interaction_is_acp,
    };
    let seqs = core_db
        .commit_native_sync_batch(session_id, &pending_events, &newly_synced_ids, &checkpoint)
        .map_err(|e| e.to_string())?;
    let imported = pending_events.len();
    let last_seq = seqs.last().copied();

    let emissions: Vec<SyncedEmission> = pending_events
        .into_iter()
        .zip(seqs)
        .map(|(ev, seq)| SyncedEmission {
            seq,
            epoch: ev.epoch,
            turn_id: ev.turn_id,
            event_type: ev.event_type,
            payload: ev.payload,
            created_at: ev.created_at,
        })
        .collect();

    let mut rec_changed = false;
    if let Some(ref m) = latest_model {
        if rec.model.as_deref() != Some(m.as_str()) {
            rec.model = Some(m.clone());
            rec_changed = true;
        }
    }
    if latest_tokens.is_some() || latest_window.is_some() {
        let mut usage = rec.last_usage.clone().unwrap_or_else(ContextUsage::default);
        if let Some(toks) = latest_tokens {
            usage.used_tokens = toks;
        }
        if let Some(cw) = latest_window {
            usage.context_window = Some(cw);
        }
        rec.last_usage = Some(usage);
        rec_changed = true;
    }
    if imported > 0 || rec_changed {
        rec.updated_at = Utc::now().timestamp_millis();
        let _ = core_db.upsert_agent_session(&rec);
    }

    Ok((
        NativeSyncReport {
            imported,
            healed_tools,
            healed_unanswered,
            file_size,
            synced_offset: consumed_offset,
            min_imported_ts,
            last_seq,
            last_client_name,
            model: rec.model,
            stale_acp_detached: false,
            skipped_active_acp: false,
        },
        emissions,
    ))
}

/// Debounced `notify` filesystem observer watching `~/.copilot/session-state/<native_id>/`
/// so Copilot CLI turns executed in the docked Terminal stream live into Orca Chat.
pub struct CopilotNativeObserver {
    native_session_id: String,
    _watcher: RecommendedWatcher,
    task: JoinHandle<()>,
}

impl Drop for CopilotNativeObserver {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub fn stop_watching_native_session(session_id: &str) {
    if let Ok(mut guard) = observers().lock() {
        guard.remove(session_id);
    }
}

pub fn stop_all_native_watchers() {
    if let Ok(mut guard) = observers().lock() {
        guard.clear();
    }
}

pub fn start_watching_native_session(
    state: Arc<DaemonState>,
    session_id: String,
    native_session_id: String,
) -> bool {
    if !is_safe_native_id(&native_session_id) {
        return false;
    }
    if let Ok(guard) = observers().lock() {
        if let Some(existing) = guard.get(&session_id) {
            if existing.native_session_id == native_session_id && !existing.task.is_finished() {
                return true;
            }
        }
    }
    let Some(root) = resolve_copilot_session_state_root() else {
        return false;
    };
    let target_dir = root.join(&native_session_id);
    if !target_dir.is_dir() {
        return false;
    }

    let (raw_tx, mut raw_rx) = mpsc::unbounded_channel::<()>();
    let events_file = target_dir.join("events.jsonl");

    let Ok(mut watcher) = RecommendedWatcher::new(
        move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                if event.paths.iter().any(|p| p == &events_file || p.ends_with("events.jsonl")) {
                    let _ = raw_tx.send(());
                }
            }
        },
        Config::default(),
    ) else {
        return false;
    };

    if watcher
        .watch(&target_dir, RecursiveMode::NonRecursive)
        .is_err()
    {
        return false;
    }

    let sid = session_id.clone();
    let task = tokio::spawn(async move {
        let mut dirty_since: Option<tokio::time::Instant> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(80));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                msg = raw_rx.recv() => {
                    match msg {
                        Some(()) => {
                            if dirty_since.is_none() {
                                dirty_since = Some(tokio::time::Instant::now());
                            }
                        }
                        None => break,
                    }
                }
                _ = tick.tick() => {
                    let Some(since) = dirty_since else {
                        continue;
                    };
                    if since.elapsed() < WATCH_DEBOUNCE_WINDOW {
                        continue;
                    }
                    dirty_since = None;
                    if is_acp_turn_active(&sid) {
                        continue;
                    }
                    let lock = session_sync_lock(&sid);
                    let _guard = lock.lock().await;
                    if is_acp_turn_active(&sid) {
                        continue;
                    }
                    let state_bg = Arc::clone(&state);
                    let sid_bg = sid.clone();
                    if let Ok(Ok((report, emissions))) = tokio::task::spawn_blocking(move || {
                        sync_copilot_native_session(&state_bg.core_db, &sid_bg)
                    })
                    .await
                    {
                        if report.imported > 0 || is_acp_watermark_stale(&sid, report.file_size) {
                            let stale_acp = state.active_sessions.lock().await.remove(&sid);
                            if let Some(acp) = stale_acp {
                                let _ = acp.close().await;
                                clear_acp_watermark(&sid);
                            }
                        }
                        if !emissions.is_empty() {
                            for em in emissions {
                                let event_payload = if em.event_type == "user.prompt" {
                                    json!({
                                        "type": "native_user_prompt",
                                        "text": em.payload.get("text").and_then(Value::as_str).unwrap_or(""),
                                        "created_at": em.created_at,
                                    })
                                } else {
                                    em.payload
                                };
                                state.event_bus.publish(DaemonNotification::AcpEvent(
                                    AcpEventNotification {
                                        session_id: sid.clone(),
                                        seq: em.seq,
                                        epoch: em.epoch,
                                        turn_id: em.turn_id,
                                        event: event_payload,
                                    },
                                ));
                            }
                        }
                    }
                }
            }
        }
    });

    if let Ok(mut guard) = observers().lock() {
        guard.insert(
            session_id,
            CopilotNativeObserver {
                native_session_id,
                _watcher: watcher,
                task,
            },
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{
        AgentSessionRecord, PermissionMode, ProjectConfig, ProjectRecord, WorktreeKind,
        WorktreeRecord,
    };
    use std::io::Write;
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
    fn syncs_cli_turns_preserves_interaction_checkpoint_and_handles_agent_id_arguments() {
        let dir = tempdir().unwrap();
        let native_id = "742f6508-d400-4444-b825-9882e0c0017d";
        let sess_dir = dir.path().join(native_id);
        std::fs::create_dir_all(&sess_dir).unwrap();
        std::fs::write(
            sess_dir.join("workspace.yaml"),
            format!(
                "id: {native_id}\ncwd: /tmp/demo\nclient_name: github/acp\nlast_client_name: github/cli\nname: Demo\n"
            ),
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

        // Write ONLY the ACP user.message first to test P0-3 checkpoint state persistence!
        let part1 = format!(
            "{}\n",
            serde_json::to_string(&json!({
                "id": "e1",
                "type": "user.message",
                "timestamp": "2026-12-25T19:47:59.000Z",
                "data": { "clientTurnId": "acp-abc-1", "content": "Initial ACP question", "interactionId": "i1" }
            }))
            .unwrap()
        );
        std::fs::write(sess_dir.join("events.jsonl"), &part1).unwrap();

        let (r0, _) = sync_copilot_native_session_in_root(&db, &sid, dir.path()).unwrap();
        assert_eq!(r0.imported, 0);

        // Now append ACP assistant.message (must STILL be skipped because checkpoint remembered `last_interaction_is_acp = true`!)
        // plus subagent healing + CLI turn including a top-level tool whose arguments contain `"agentId":"bot-1"` (P0-5)!
        let part2_lines = [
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
                "data": { "toolCallId": "ps_1", "toolName": "edit", "arguments": { "path": "src/main.rs", "line": 42, "agentId": "worker-1" } }
            }),
            json!({
                "id": "e8",
                "type": "tool.execution_complete",
                "timestamp": "2026-12-26T01:40:25.000Z",
                "data": { "toolCallId": "ps_1", "success": true, "result": { "content": "edited ok" } }
            }),
        ];
        let mut part2 = part2_lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        part2.push('\n');
        OpenOptions::new()
            .append(true)
            .open(sess_dir.join("events.jsonl"))
            .unwrap()
            .write_all(part2.as_bytes())
            .unwrap();

        let (report1, _) = sync_copilot_native_session_in_root(&db, &sid, dir.path()).unwrap();
        assert_eq!(report1.healed_tools, 1);
        // Healed task_1 + user.prompt + thinking + text + tool_start (with agentId arg!) + tool_complete = 6
        assert_eq!(report1.imported, 6);
        assert_eq!(report1.last_client_name.as_deref(), Some("github/cli"));

        // Verify tool_start preserved turn_id ("i2") AND extracted location (src/main.rs:42)
        let all_events = db.list_journal_events(&sid, 0).unwrap();
        let tool_ev = all_events
            .iter()
            .find(|e| e.payload.get("call_id").and_then(Value::as_str) == Some("ps_1"))
            .expect("expected ps_1 tool event with agentId argument");
        assert_eq!(tool_ev.turn_id.as_deref(), Some("i2"));
        assert_eq!(
            tool_ev.payload.pointer("/locations/0/path").and_then(Value::as_str),
            Some("src/main.rs")
        );
        assert_eq!(
            tool_ev.payload.pointer("/locations/0/line").and_then(Value::as_u64),
            Some(42)
        );
        // Confirm ACP response e2 was NOT duplicated!
        assert!(!all_events
            .iter()
            .any(|e| e.payload.get("text").and_then(Value::as_str) == Some("ACP response already in Orca")));

        // Verify hardened YAML rename handles special characters (#, [], :) & clears cleanly
        assert!(update_copilot_workspace_name_in_root(
            dir.path(),
            native_id,
            Some("[WIP] Novel #34: Final Cut"),
        )
        .unwrap());
        let all_cli = list_all_native_cli_sessions_in_root(dir.path(), &HashMap::new());
        assert_eq!(
            all_cli[0].name.as_deref(),
            Some("[WIP] Novel #34: Final Cut")
        );
    }

    #[test]
    fn rejects_dot_dirs_and_strips_kernel_boundary_safely() {
        assert!(!is_safe_native_id(".session-operation-locks"));
        assert!(!is_safe_native_id(".."));
        assert!(!is_safe_native_id("foo; calc.exe"));
        assert!(is_safe_native_id("742f6508-d400-4444-b825-9882e0c0017d"));

        let kernel_with_hr = format!(
            "## Orca Workspace Context\nRule 1\n\n---\n\nRule 2{ORCA_PROMPT_BOUNDARY}Actual user prompt"
        );
        assert_eq!(strip_orca_kernel_prefix(&kernel_with_hr), "Actual user prompt");
    }

    #[test]
    fn parses_multiline_block_scalar_name_and_strips_orca_kernel() {
        let yaml = "\
id: 13c62406-1111-2222-3333-444444444444
cwd: D:\\Workspace\\orca-slim
name: |-
  ## Orca Workspace Context
  Project: orca-slim

  ---

  who are yo
updated_at: 2026-12-26T09:00:00.000Z
";
        let meta = parse_workspace_yaml_str(yaml);
        assert_eq!(meta.name.as_deref(), Some("who are yo"));

        let truncated_kernel_only = "\
id: 54a699f7-1111-2222-3333-444444444444
name: |-
  ## Orca Workspace Context
  Project: orca-slim (truncated before user prompt)
";
        let meta2 = parse_workspace_yaml_str(truncated_kernel_only);
        assert_eq!(meta2.name, None);

        let folded = "\
id: 9c486406-1111-2222-3333-444444444444
name: >-
  Review dual-mode
  Copilot sync
";
        let meta3 = parse_workspace_yaml_str(folded);
        assert_eq!(meta3.name.as_deref(), Some("Review dual-mode Copilot sync"));
    }

    #[test]
    fn heals_crashed_acp_turn_when_trailing_user_prompt_is_unanswered() {
        let dir = tempdir().unwrap();
        let native_id = "11111111-2222-3333-4444-555555555555";
        let sess_dir = dir.path().join(native_id);
        std::fs::create_dir_all(&sess_dir).unwrap();
        let db = CoreDb::open_in_memory().unwrap();
        let sid = seed_session(&db, native_id);

        // User sent prompt via ACP, then daemon crashed before saving Copilot's reply
        db.append_journal_event_at(
            &sid,
            1,
            Some("t-crash"),
            "user.prompt",
            &json!({ "text": "compare chapter 36" }),
            None,
            1_766_714_000_000,
        )
        .unwrap();

        let lines = [
            json!({
                "id": "u1",
                "type": "user.message",
                "timestamp": "2026-12-26T01:53:20.000Z",
                "data": { "clientTurnId": "acp-crash-1", "content": "compare chapter 36", "interactionId": "icrash" }
            }),
            json!({
                "id": "a1",
                "type": "assistant.message",
                "timestamp": "2026-12-26T01:53:35.000Z",
                "data": { "content": "Healed response from Copilot disk log!", "interactionId": "icrash" }
            }),
        ];
        let body = format!(
            "{}\n{}\n",
            serde_json::to_string(&lines[0]).unwrap(),
            serde_json::to_string(&lines[1]).unwrap()
        );
        std::fs::write(sess_dir.join("events.jsonl"), body).unwrap();

        let (rep, _) = sync_copilot_native_session_in_root(&db, &sid, dir.path()).unwrap();
        assert!(rep.healed_unanswered);
        assert_eq!(rep.imported, 1);
        let events = db.list_journal_events(&sid, 0).unwrap();
        assert!(events
            .iter()
            .any(|e| e.payload.get("text").and_then(Value::as_str) == Some("Healed response from Copilot disk log!")));
    }

    #[test]
    fn delete_copilot_session_folder_enforces_safety_and_removes_dir() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("session-state");
        std::fs::create_dir_all(&root).unwrap();
        let locks = root.join(".session-operation-locks");
        std::fs::create_dir_all(&locks).unwrap();

        let nid = "aaaa1111-bbbb-2222-cccc-333333333333";
        let sess_dir = root.join(nid);
        std::fs::create_dir_all(sess_dir.join("files")).unwrap();
        std::fs::write(sess_dir.join("events.jsonl"), "{}\n").unwrap();
        let lock_file = locks.join(format!("{nid}.lock"));
        std::fs::write(&lock_file, "").unwrap();

        // Reject traversal & dotfiles
        assert!(delete_copilot_session_folder_under(&root, "../escape").is_err());
        assert!(delete_copilot_session_folder_under(&root, ".session-operation-locks").is_err());
        assert!(delete_copilot_session_folder_under(&root, "a/b").is_err());
        assert!(delete_copilot_session_folder_under(&root, "").is_err());

        // Reject non-directory file
        let file_id = "not-a-dir-id";
        std::fs::write(root.join(file_id), "x").unwrap();
        assert!(delete_copilot_session_folder_under(&root, file_id).is_err());

        // Reject symlink when OS allows creating one in tests
        #[cfg(unix)]
        {
            let outside = dir.path().join("outside-target");
            std::fs::create_dir_all(&outside).unwrap();
            let link_path = root.join("symlink-id");
            std::os::unix::fs::symlink(&outside, &link_path).unwrap();
            assert!(delete_copilot_session_folder_under(&root, "symlink-id").is_err());
            assert!(outside.exists());
        }

        // Delete real session folder and stale lockfile
        let deleted = delete_copilot_session_folder_under(&root, nid).unwrap();
        assert!(deleted.is_some());
        assert!(!sess_dir.exists());
        assert!(!lock_file.exists());

        // Missing folder is idempotent Ok(None)
        assert_eq!(delete_copilot_session_folder_under(&root, nid).unwrap(), None);
    }
}
