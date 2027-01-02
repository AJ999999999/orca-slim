//! Dynamic Heuristic Learning Compiler (System 2 -> System 1) with hardened Windows sandbox.
//!
//! Discovery roots (project-local overrides global on slug collision):
//! 1. `<data_dir>/heuristics/<slug>/`
//! 2. `<project_root>/.orca/heuristics/<slug>/`
//!
//! Files per heuristic (zero `.md` files inside repo directories):
//! - `manifest.toml`   (id, version, scope, runtime, entry, triggers, timeout_ms, max_memory_mb, sha256, status, approved_at, approved_by)
//! - `solve.py` / `solve.mjs` (JSON stdin -> JSON stdout)
//! - `fixtures/case-NNN.json` (Golden Fixtures + regression cases)
//! - `eval_report.json` (pass rate, median_ms, tested_sha256)

use chrono::Utc;
use orca_protocol::validate_slug;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;
pub const MIN_TIMEOUT_MS: u64 = 500;
pub const MAX_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_MAX_MEMORY_MB: usize = 256;
pub const MIN_MEMORY_MB: usize = 64;
pub const MAX_MEMORY_MB: usize = 1_024;
const MAX_STDOUT_BYTES: usize = 256 * 1024;
const MAX_STDERR_BYTES: usize = 32 * 1024;
const MAX_SCRIPT_PREVIEW_BYTES: usize = 16 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeuristicRuntime {
    Python,
    Node,
}

impl HeuristicRuntime {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Node => "node",
        }
    }

    pub fn default_entry(self) -> &'static str {
        match self {
            Self::Python => "solve.py",
            Self::Node => "solve.mjs",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "python" | "py" | "python3" => Ok(Self::Python),
            "node" | "js" | "mjs" | "node.js" => Ok(Self::Node),
            other => Err(format!("unsupported heuristic runtime: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeuristicStatus {
    Draft,
    Active,
    Deprecated,
}

impl HeuristicStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Active => "active",
            Self::Deprecated => "deprecated",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "active" => Self::Active,
            "deprecated" => Self::Deprecated,
            _ => Self::Draft,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeuristicManifest {
    pub id: String,
    pub version: u32,
    pub scope: String,
    pub runtime: HeuristicRuntime,
    pub entry: String,
    pub description: String,
    pub triggers: Vec<String>,
    pub timeout_ms: u64,
    pub max_memory_mb: usize,
    pub sha256: String,
    pub status: HeuristicStatus,
    pub approved_at: Option<String>,
    pub approved_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeuristicFixture {
    pub id: String,
    pub input: Value,
    #[serde(default)]
    pub expected_assertions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_json: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    #[serde(default)]
    pub regression: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeuristicFailureDetail {
    pub fixture_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeuristicEvalReport {
    pub version: u32,
    pub tested_sha256: String,
    pub passed: usize,
    pub total: usize,
    pub pass_rate: f64,
    pub median_ms: u64,
    pub failures: Vec<HeuristicFailureDetail>,
    pub evaluated_at: String,
}

#[derive(Debug, Clone)]
pub struct LoadedHeuristic {
    pub manifest: HeuristicManifest,
    pub dir: PathBuf,
    pub entry_path: PathBuf,
    pub source_layer: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeuristicSummary {
    pub id: String,
    pub version: u32,
    pub scope: String,
    pub runtime: String,
    pub entry: String,
    pub description: String,
    pub triggers: Vec<String>,
    pub timeout_ms: u64,
    pub max_memory_mb: usize,
    pub sha256: String,
    pub live_sha256: String,
    pub sha256_valid: bool,
    pub status: String,
    pub approved_at: Option<String>,
    pub approved_by: Option<String>,
    pub fixture_count: usize,
    pub failing_fixture_count: usize,
    pub eval_report: Option<HeuristicEvalReport>,
    pub dir_path: String,
    pub source_layer: String,
    pub script_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeuristicExecResult {
    pub slug: String,
    pub version: u32,
    pub sha256: String,
    pub output_sha256: String,
    pub evidence: String,
    pub summary: String,
    pub details: Vec<String>,
    pub output: String,
    pub claims: Vec<String>,
    pub raw_json: Value,
    pub latency_ms: u64,
    pub dir_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeProbeStatus {
    pub python: Option<String>,
    pub node: Option<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    Ok(sha256_hex(&bytes))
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

/// Validates and normalizes a heuristic slug (lowercase ASCII slug, no traversal).
pub fn normalize_heuristic_slug(raw: &str) -> Result<String, String> {
    let slug = raw.trim().to_ascii_lowercase().replace('_', "-");
    validate_slug(&slug).map_err(|e| format!("invalid heuristic slug '{raw}': {e}"))?;
    Ok(slug)
}

/// Builds a strictly allowlisted child environment for sandboxed heuristic execution.
///
/// Intentionally does NOT reuse `orca_context::seal_shared_tool_env` (which leaks
/// GITHUB_TOKEN, GH_TOKEN, GITLAB_TOKEN, JIRA_API_TOKEN, OPENAI_API_KEY, AWS_*, KUBECONFIG).
pub fn build_sandboxed_env(host_env: &[(String, String)]) -> BTreeMap<String, String> {
    #[cfg(windows)]
    const ALLOWED_HOST_KEYS: &[&str] = &[
        "SYSTEMROOT",
        "COMSPEC",
        "PATH",
        "PATHEXT",
        "TEMP",
        "TMP",
    ];
    #[cfg(not(windows))]
    const ALLOWED_HOST_KEYS: &[&str] = &["PATH", "TMPDIR", "LANG"];

    let mut out = BTreeMap::new();
    for (k, v) in host_env {
        let upper = k.to_ascii_uppercase();
        if let Some(&canonical) = ALLOWED_HOST_KEYS.iter().find(|&&ak| ak == upper) {
            let out_key = match canonical {
                "SYSTEMROOT" => "SystemRoot",
                other => other,
            };
            out.insert(out_key.to_string(), v.clone());
        }
    }
    out.insert("PYTHONIOENCODING".into(), "utf-8".into());
    out.insert("PYTHONUTF8".into(), "1".into());
    out.insert("NO_COLOR".into(), "1".into());
    out
}

fn verify_runtime_candidate(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("windowsapps") {
        return false;
    }
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn search_runtime_on_path(runtime: HeuristicRuntime) -> Option<PathBuf> {
    let names: &[&str] = match (runtime, cfg!(windows)) {
        (HeuristicRuntime::Python, true) => &["python.exe", "python3.exe"],
        (HeuristicRuntime::Python, false) => &["python3", "python"],
        (HeuristicRuntime::Node, true) => &["node.exe"],
        (HeuristicRuntime::Node, false) => &["node"],
    };
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let dir_lower = dir.to_string_lossy().to_ascii_lowercase();
        if dir_lower.contains("windowsapps") {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if verify_runtime_candidate(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Probes real `python`/`node` executables while skipping the Microsoft Store `WindowsApps` stub.
pub fn probe_runtime_binary(runtime: HeuristicRuntime) -> Option<PathBuf> {
    static PYTHON_BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    static NODE_BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    match runtime {
        HeuristicRuntime::Python => PYTHON_BIN
            .get_or_init(|| search_runtime_on_path(HeuristicRuntime::Python))
            .clone(),
        HeuristicRuntime::Node => NODE_BIN
            .get_or_init(|| search_runtime_on_path(HeuristicRuntime::Node))
            .clone(),
    }
}

pub fn probe_runtimes() -> RuntimeProbeStatus {
    RuntimeProbeStatus {
        python: probe_runtime_binary(HeuristicRuntime::Python).map(|p| p.display().to_string()),
        node: probe_runtime_binary(HeuristicRuntime::Node).map(|p| p.display().to_string()),
    }
}

// ---------------------------------------------------------------------------
// Win32 Job Object Containment (process-tree kill + per-process memory cap)
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::null;

    type Handle = *mut c_void;
    type Bool = i32;

    const JOB_OBJECT_LIMIT_PROCESS_MEMORY: u32 = 0x0000_0100;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;

    #[repr(C)]
    pub struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        _pad1: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        _pad2: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    pub struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    pub struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(security_attributes: *const c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(
            job: Handle,
            info_class: i32,
            info: *const c_void,
            info_length: u32,
        ) -> Bool;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> Bool;
        fn TerminateJobObject(job: Handle, exit_code: u32) -> Bool;
        fn CloseHandle(handle: Handle) -> Bool;
    }

    pub struct WinJobGuard {
        handle: Handle,
    }

    impl WinJobGuard {
        pub fn new(max_memory_mb: usize) -> Result<Self, String> {
            let mem_bytes = max_memory_mb.saturating_mul(1024 * 1024);
            // SAFETY: CreateJobObjectW accepts null attributes and name to create an anonymous job.
            let handle = unsafe { CreateJobObjectW(null(), null()) };
            if handle.is_null() {
                return Err(format!(
                    "CreateJobObjectW failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            // SAFETY: zeroed POD struct filled with valid flags and memory limit.
            let mut info: JobObjectExtendedLimitInformation = unsafe { zeroed() };
            info.basic_limit_information.limit_flags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            info.process_memory_limit = mem_bytes;
            // SAFETY: pointer and size match JobObjectExtendedLimitInformation layout.
            let ok = unsafe {
                SetInformationJobObject(
                    handle,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                    size_of::<JobObjectExtendedLimitInformation>() as u32,
                )
            };
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                // SAFETY: handle is valid and owned by this function.
                unsafe {
                    CloseHandle(handle);
                }
                return Err(format!("SetInformationJobObject failed: {err}"));
            }
            Ok(Self { handle })
        }

        pub fn assign(&self, raw_process_handle: *mut c_void) -> Result<(), String> {
            // SAFETY: valid job handle and live child process handle from std::process::Child.
            let ok = unsafe { AssignProcessToJobObject(self.handle, raw_process_handle) };
            if ok == 0 {
                return Err(format!(
                    "AssignProcessToJobObject failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(())
        }

        pub fn terminate(&self) {
            // SAFETY: valid owned job handle; kills child and all descendants.
            unsafe {
                TerminateJobObject(self.handle, 1);
            }
        }
    }

    impl Drop for WinJobGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: terminates entire process tree before releasing handle.
                unsafe {
                    TerminateJobObject(self.handle, 1);
                    CloseHandle(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }

    #[cfg(test)]
    pub fn extended_limit_struct_size() -> usize {
        size_of::<JobObjectExtendedLimitInformation>()
    }
}

// ---------------------------------------------------------------------------
// Deterministic TOML manifest codec
// ---------------------------------------------------------------------------

fn toml_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn toml_unquote(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        let inner = &t[1..t.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        return t[1..t.len() - 1].to_string();
    }
    t.to_string()
}

fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let t = raw.trim();
    if !(t.starts_with('[') && t.ends_with(']')) {
        return Vec::new();
    }
    let inner = &t[1..t.len() - 1];
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut quote_char = '"';
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if in_quote {
            cur.push(ch);
            if ch == '\\' && quote_char == '"' {
                escaped = true;
            } else if ch == quote_char {
                in_quote = false;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                in_quote = true;
                quote_char = ch;
                cur.push(ch);
            }
            ',' => {
                let s = toml_unquote(&cur).trim().to_string();
                if !s.is_empty() {
                    items.push(s);
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let tail = toml_unquote(&cur).trim().to_string();
    if !tail.is_empty() {
        items.push(tail);
    }
    items
}

pub fn render_manifest_toml(m: &HeuristicManifest) -> String {
    let triggers = m
        .triggers
        .iter()
        .map(|t| toml_quote(t))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = String::new();
    out.push_str(&format!("id = {}\n", toml_quote(&m.id)));
    out.push_str(&format!("version = {}\n", m.version));
    out.push_str(&format!("scope = {}\n", toml_quote(&m.scope)));
    out.push_str(&format!("runtime = {}\n", toml_quote(m.runtime.as_str())));
    out.push_str(&format!("entry = {}\n", toml_quote(&m.entry)));
    out.push_str(&format!("description = {}\n", toml_quote(&m.description)));
    out.push_str(&format!("triggers = [{triggers}]\n"));
    out.push_str(&format!(
        "timeout_ms = {}\n",
        m.timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)
    ));
    out.push_str(&format!(
        "max_memory_mb = {}\n",
        m.max_memory_mb.clamp(MIN_MEMORY_MB, MAX_MEMORY_MB)
    ));
    out.push_str(&format!("sha256 = {}\n", toml_quote(&m.sha256)));
    out.push_str(&format!("status = {}\n", toml_quote(m.status.as_str())));
    if let Some(ref at) = m.approved_at {
        out.push_str(&format!("approved_at = {}\n", toml_quote(at)));
    }
    if let Some(ref by) = m.approved_by {
        out.push_str(&format!("approved_by = {}\n", toml_quote(by)));
    }
    out
}

pub fn parse_manifest_toml(raw: &str) -> Result<HeuristicManifest, String> {
    let mut kv: HashMap<String, String> = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        kv.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    let id = normalize_heuristic_slug(
        &kv.get("id")
            .map(|s| toml_unquote(s))
            .ok_or_else(|| "manifest.toml missing 'id'".to_string())?,
    )?;
    let version = kv
        .get("version")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1)
        .max(1);
    let scope = kv
        .get("scope")
        .map(|s| toml_unquote(s))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "global".into());
    let runtime = kv
        .get("runtime")
        .map(|s| toml_unquote(s))
        .map(|s| HeuristicRuntime::from_str_lossy(&s))
        .transpose()?
        .unwrap_or(HeuristicRuntime::Python);
    let entry = kv
        .get("entry")
        .map(|s| toml_unquote(s))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| runtime.default_entry().to_string());
    if entry.contains('/') || entry.contains('\\') || entry.contains("..") {
        return Err(format!("invalid heuristic entry filename: {entry}"));
    }
    let description = kv
        .get("description")
        .map(|s| toml_unquote(s))
        .unwrap_or_default();
    let triggers = kv
        .get("triggers")
        .map(|s| parse_toml_string_array(s))
        .unwrap_or_default();
    let timeout_ms = kv
        .get("timeout_ms")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(DEFAULT_TIMEOUT_MS)
        .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
    let max_memory_mb = kv
        .get("max_memory_mb")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DEFAULT_MAX_MEMORY_MB)
        .clamp(MIN_MEMORY_MB, MAX_MEMORY_MB);
    let sha256 = kv
        .get("sha256")
        .map(|s| toml_unquote(s))
        .unwrap_or_default();
    let status = kv
        .get("status")
        .map(|s| HeuristicStatus::from_str_lossy(&toml_unquote(s)))
        .unwrap_or(HeuristicStatus::Draft);
    let approved_at = kv
        .get("approved_at")
        .map(|s| toml_unquote(s))
        .filter(|s| !s.is_empty());
    let approved_by = kv
        .get("approved_by")
        .map(|s| toml_unquote(s))
        .filter(|s| !s.is_empty());

    Ok(HeuristicManifest {
        id,
        version,
        scope,
        runtime,
        entry,
        description,
        triggers,
        timeout_ms,
        max_memory_mb,
        sha256,
        status,
        approved_at,
        approved_by,
    })
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {} failed: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", uuid::Uuid::new_v4().simple()));
    fs::write(&tmp, content).map_err(|e| format!("write temp {} failed: {e}", tmp.display()))?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("rename temp to {} failed: {err}", path.display()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

pub fn global_heuristics_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("heuristics")
}

pub fn project_heuristics_dir(project_root: &Path) -> PathBuf {
    project_root.join(".orca").join("heuristics")
}

fn scan_heuristics_root(root: &Path, layer: &'static str) -> Vec<LoadedHeuristic> {
    let Ok(rd) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let manifest_path = dir.join("manifest.toml");
        if !manifest_path.is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = parse_manifest_toml(&raw) else {
            continue;
        };
        let entry_path = dir.join(&manifest.entry);
        out.push(LoadedHeuristic {
            manifest,
            dir,
            entry_path,
            source_layer: layer,
        });
    }
    out
}

/// Discovers heuristics across `<data_dir>/heuristics` and `<project_root>/.orca/heuristics`.
/// Project-local definitions override global definitions on slug collision.
pub fn discover_heuristics(data_dir: &Path, project_root: Option<&Path>) -> Vec<LoadedHeuristic> {
    let mut map: BTreeMap<String, LoadedHeuristic> = BTreeMap::new();
    for h in scan_heuristics_root(&global_heuristics_dir(data_dir), "global") {
        map.insert(h.manifest.id.clone(), h);
    }
    if let Some(root) = project_root {
        for h in scan_heuristics_root(&project_heuristics_dir(root), "project") {
            map.insert(h.manifest.id.clone(), h);
        }
    }
    map.into_values().collect()
}

pub fn load_heuristic_by_slug(
    data_dir: &Path,
    project_root: Option<&Path>,
    slug: &str,
) -> Option<LoadedHeuristic> {
    let clean = normalize_heuristic_slug(slug).ok()?;
    discover_heuristics(data_dir, project_root)
        .into_iter()
        .find(|h| h.manifest.id == clean)
}

pub fn find_active_by_slug(
    data_dir: &Path,
    project_root: Option<&Path>,
    slug: &str,
) -> Option<LoadedHeuristic> {
    let h = load_heuristic_by_slug(data_dir, project_root, slug)?;
    (h.manifest.status == HeuristicStatus::Active).then_some(h)
}

/// Matches an `active` heuristic against a Helm prompt via explicit `/heuristic <slug>`
/// or case-insensitive substring trigger match.
pub fn match_active_heuristic(
    data_dir: &Path,
    project_root: Option<&Path>,
    prompt: &str,
) -> Option<LoadedHeuristic> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("/heuristic ") {
        let slug_tok = rest.split_whitespace().next()?;
        return find_active_by_slug(data_dir, project_root, slug_tok);
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut best: Option<(usize, LoadedHeuristic)> = None;
    for h in discover_heuristics(data_dir, project_root) {
        if h.manifest.status != HeuristicStatus::Active {
            continue;
        }
        for trig in &h.manifest.triggers {
            let t = trig.trim().to_ascii_lowercase();
            if t.len() >= 3 && lower.contains(&t) {
                let score = t.len();
                if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                    best = Some((score, h.clone()));
                }
            }
        }
    }
    best.map(|(_, h)| h)
}

pub fn list_fixtures(dir: &Path) -> Vec<HeuristicFixture> {
    let fixtures_dir = dir.join("fixtures");
    let Ok(rd) = fs::read_dir(fixtures_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| {
            let raw = fs::read_to_string(p).ok()?;
            serde_json::from_str::<HeuristicFixture>(&raw).ok()
        })
        .collect()
}

pub fn read_eval_report(dir: &Path) -> Option<HeuristicEvalReport> {
    let raw = fs::read_to_string(dir.join("eval_report.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn summarize_heuristic(h: &LoadedHeuristic) -> HeuristicSummary {
    let live_sha256 = sha256_file(&h.entry_path).unwrap_or_default();
    let sha256_valid = !h.manifest.sha256.is_empty() && live_sha256 == h.manifest.sha256;
    let fixtures = list_fixtures(&h.dir);
    let failing_fixture_count = fixtures.iter().filter(|f| f.regression).count();
    let eval_report = read_eval_report(&h.dir);
    let script_preview = fs::read_to_string(&h.entry_path)
        .map(|s| truncate_utf8(&s, MAX_SCRIPT_PREVIEW_BYTES))
        .unwrap_or_default();
    HeuristicSummary {
        id: h.manifest.id.clone(),
        version: h.manifest.version,
        scope: h.manifest.scope.clone(),
        runtime: h.manifest.runtime.as_str().into(),
        entry: h.manifest.entry.clone(),
        description: h.manifest.description.clone(),
        triggers: h.manifest.triggers.clone(),
        timeout_ms: h.manifest.timeout_ms,
        max_memory_mb: h.manifest.max_memory_mb,
        sha256: h.manifest.sha256.clone(),
        live_sha256,
        sha256_valid,
        status: h.manifest.status.as_str().into(),
        approved_at: h.manifest.approved_at.clone(),
        approved_by: h.manifest.approved_by.clone(),
        fixture_count: fixtures.len(),
        failing_fixture_count,
        eval_report,
        dir_path: h.dir.display().to_string(),
        source_layer: h.source_layer.into(),
        script_preview,
    }
}

pub fn list_heuristics(data_dir: &Path, project_root: Option<&Path>) -> Vec<HeuristicSummary> {
    discover_heuristics(data_dir, project_root)
        .iter()
        .map(summarize_heuristic)
        .collect()
}

// ---------------------------------------------------------------------------
// Hardened Subprocess Execution
// ---------------------------------------------------------------------------

fn read_bounded<R: Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = reader.read(&mut buf) {
        if n == 0 {
            break;
        }
        let remain = limit.saturating_sub(out.len());
        if remain > 0 {
            out.extend_from_slice(&buf[..n.min(remain)]);
        }
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn run_sandboxed_script(
    runtime: HeuristicRuntime,
    entry_path: &Path,
    input_json: &Value,
    cwd: &Path,
    timeout_ms: u64,
    max_memory_mb: usize,
) -> Result<(String, u64), String> {
    let bin = probe_runtime_binary(runtime)
        .ok_or_else(|| format!("runtime '{}' not found on PATH (WindowsApps stubs skipped)", runtime.as_str()))?;
    let host_env: Vec<(String, String)> = std::env::vars().collect();
    let safe_env = build_sandboxed_env(&host_env);
    let payload = serde_json::to_vec(input_json).map_err(|e| e.to_string())?;

    let mut cmd = Command::new(&bin);
    cmd.arg(entry_path)
        .current_dir(cwd)
        .env_clear()
        .envs(safe_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let started = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn {}: {e}", bin.display()))?;

    #[cfg(windows)]
    let _job = {
        use std::os::windows::io::AsRawHandle;
        let job = win_job::WinJobGuard::new(max_memory_mb.clamp(MIN_MEMORY_MB, MAX_MEMORY_MB))?;
        if let Err(err) = job.assign(child.as_raw_handle()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        job
    };
    #[cfg(not(windows))]
    let _ = max_memory_mb;

    if let Some(mut stdin) = child.stdin.take() {
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
            let _ = stdin.flush();
        });
        let _ = writer;
    }

    let stdout_handle = child.stdout.take().map(|s| {
        std::thread::spawn(move || read_bounded(s, MAX_STDOUT_BYTES))
    });
    let stderr_handle = child.stderr.take().map(|s| {
        std::thread::spawn(move || read_bounded(s, MAX_STDERR_BYTES))
    });

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS));
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    #[cfg(windows)]
                    _job.terminate();
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("heuristic timed out after {timeout_ms}ms"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                #[cfg(windows)]
                _job.terminate();
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("wait failed: {err}"));
            }
        }
    };
    let latency_ms = started.elapsed().as_millis() as u64;
    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stdout_str = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
    let stderr_str = String::from_utf8_lossy(&stderr_bytes).trim().to_string();

    if !status.success() {
        return Err(format!(
            "heuristic exited with {:?}: {}",
            status.code(),
            truncate_utf8(&stderr_str, 400)
        ));
    }
    if stdout_str.is_empty() {
        return Err("heuristic returned empty stdout".into());
    }
    Ok((stdout_str, latency_ms))
}

#[derive(Debug)]
pub enum HeuristicExecError {
    Tampered(String),
    Escalated(String),
    Failed(String),
}

impl std::fmt::Display for HeuristicExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tampered(m) | Self::Escalated(m) | Self::Failed(m) => write!(f, "{m}"),
        }
    }
}

/// Verifies status + live SHA-256 against `manifest.toml`, then executes in the hardened sandbox.
pub fn verify_and_execute_heuristic(
    loaded: &LoadedHeuristic,
    input_json: &Value,
    cwd: &Path,
    allow_draft: bool,
) -> Result<HeuristicExecResult, HeuristicExecError> {
    if !allow_draft && loaded.manifest.status != HeuristicStatus::Active {
        return Err(HeuristicExecError::Failed(format!(
            "heuristic '{}' is {} (must be active)",
            loaded.manifest.id,
            loaded.manifest.status.as_str()
        )));
    }
    if !loaded.entry_path.is_file() {
        return Err(HeuristicExecError::Tampered(format!(
            "heuristic entry missing: {}",
            loaded.entry_path.display()
        )));
    }
    let live_sha = sha256_file(&loaded.entry_path).map_err(HeuristicExecError::Tampered)?;
    if loaded.manifest.sha256.is_empty() || live_sha != loaded.manifest.sha256 {
        return Err(HeuristicExecError::Tampered(format!(
            "SHA-256 mismatch for '{}' (expected {}, got {})",
            loaded.manifest.id, loaded.manifest.sha256, live_sha
        )));
    }

    let (stdout_str, latency_ms) = run_sandboxed_script(
        loaded.manifest.runtime,
        &loaded.entry_path,
        input_json,
        cwd,
        loaded.manifest.timeout_ms,
        loaded.manifest.max_memory_mb,
    )
    .map_err(HeuristicExecError::Failed)?;

    let raw_json: Value = serde_json::from_str(&stdout_str)
        .map_err(|e| HeuristicExecError::Failed(format!("invalid JSON stdout: {e}")))?;

    if raw_json.get("escalate").and_then(Value::as_bool) == Some(true) {
        let reason = raw_json
            .get("reason")
            .or_else(|| raw_json.get("summary"))
            .and_then(Value::as_str)
            .unwrap_or("script requested escalation");
        return Err(HeuristicExecError::Escalated(reason.to_string()));
    }
    if raw_json.get("ok").and_then(Value::as_bool) == Some(false) {
        let reason = raw_json
            .get("error")
            .or_else(|| raw_json.get("summary"))
            .and_then(Value::as_str)
            .unwrap_or("script returned ok=false");
        return Err(HeuristicExecError::Failed(reason.to_string()));
    }

    let summary = raw_json
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Heuristic '{}' v{} completed in {latency_ms}ms.", loaded.manifest.id, loaded.manifest.version));
    let details: Vec<String> = raw_json
        .get("details")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let output = raw_json
        .get("output")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            if details.is_empty() {
                summary.clone()
            } else {
                format!("{summary}\n\n{}", details.iter().map(|d| format!("- {d}")).collect::<Vec<_>>().join("\n"))
            }
        });
    let claims: Vec<String> = raw_json
        .get("claims")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_else(|| vec![summary.clone()]);

    let output_sha256 = sha256_hex(stdout_str.as_bytes());
    let evidence = format!(
        "solver:{}:v{}:sha256:{}",
        loaded.manifest.id, loaded.manifest.version, output_sha256
    );
    Ok(HeuristicExecResult {
        slug: loaded.manifest.id.clone(),
        version: loaded.manifest.version,
        sha256: live_sha,
        output_sha256,
        evidence,
        summary,
        details,
        output,
        claims,
        raw_json,
        latency_ms,
        dir_path: loaded.dir.display().to_string(),
    })
}

// ---------------------------------------------------------------------------
// Fixture Evaluation, Regression Recording, Compile & Lifecycle
// ---------------------------------------------------------------------------

fn json_subset_matches(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) => e
            .iter()
            .all(|(k, ev)| a.get(k).is_some_and(|av| json_subset_matches(av, ev))),
        (Value::Array(a), Value::Array(e)) => {
            a.len() == e.len() && a.iter().zip(e.iter()).all(|(av, ev)| json_subset_matches(av, ev))
        }
        _ => actual == expected,
    }
}

pub fn append_regression_fixture(
    dir: &Path,
    input: &Value,
    source_run_id: Option<&str>,
    failure_reason: &str,
) -> Result<PathBuf, String> {
    let fixtures_dir = dir.join("fixtures");
    fs::create_dir_all(&fixtures_dir)
        .map_err(|e| format!("create fixtures dir failed: {e}"))?;
    let existing = list_fixtures(dir);
    let input_str = serde_json::to_string(input).unwrap_or_default();
    if let Some(dup) = existing.iter().find(|f| {
        f.regression && serde_json::to_string(&f.input).unwrap_or_default() == input_str
    }) {
        return Ok(fixtures_dir.join(format!("{}.json", dup.id)));
    }
    let next_num = existing.len() + 1;
    let id = format!("case-{next_num:03}");
    let fixture = HeuristicFixture {
        id: id.clone(),
        input: input.clone(),
        expected_assertions: vec!["ok==true".into()],
        expected_json: None,
        source_run_id: source_run_id.map(str::to_string),
        approved_at: None,
        regression: true,
        failure_reason: Some(truncate_utf8(failure_reason, 300)),
    };
    let path = fixtures_dir.join(format!("{id}.json"));
    write_atomic(&path, &serde_json::to_string_pretty(&fixture).map_err(|e| e.to_string())?)?;
    Ok(path)
}

pub fn evaluate_heuristic_fixtures(dir: &Path, cwd: &Path) -> Result<HeuristicEvalReport, String> {
    let manifest_path = dir.join("manifest.toml");
    let raw_manifest = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("read manifest failed: {e}"))?;
    let manifest = parse_manifest_toml(&raw_manifest)?;
    let entry_path = dir.join(&manifest.entry);
    let live_sha = sha256_file(&entry_path)?;
    let loaded = LoadedHeuristic {
        manifest: HeuristicManifest {
            sha256: live_sha.clone(),
            ..manifest.clone()
        },
        dir: dir.to_path_buf(),
        entry_path,
        source_layer: "eval",
    };

    let fixtures_dir = dir.join("fixtures");
    let mut fixture_files: Vec<PathBuf> = fs::read_dir(&fixtures_dir)
        .ok()
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json"))
                .collect()
        })
        .unwrap_or_default();
    fixture_files.sort();

    let mut passed = 0usize;
    let mut latencies = Vec::new();
    let mut failures = Vec::new();

    for fpath in &fixture_files {
        let Ok(raw) = fs::read_to_string(fpath) else {
            failures.push(HeuristicFailureDetail {
                fixture_id: fpath.file_name().unwrap_or_default().to_string_lossy().into(),
                reason: "could not read fixture".into(),
            });
            continue;
        };
        let mut fx: HeuristicFixture = match serde_json::from_str(&raw) {
            Ok(f) => f,
            Err(e) => {
                failures.push(HeuristicFailureDetail {
                    fixture_id: fpath.file_name().unwrap_or_default().to_string_lossy().into(),
                    reason: format!("invalid fixture JSON: {e}"),
                });
                continue;
            }
        };
        match verify_and_execute_heuristic(&loaded, &fx.input, cwd, true) {
            Ok(res) => {
                latencies.push(res.latency_ms);
                let mut err_reason: Option<String> = None;
                if let Some(ref exp) = fx.expected_json {
                    if !json_subset_matches(&res.raw_json, exp) {
                        err_reason = Some(format!("output did not match expected_json"));
                    }
                }
                if err_reason.is_none() {
                    for assertion in &fx.expected_assertions {
                        let a = assertion.trim();
                        if a == "ok==true" {
                            if res.raw_json.get("ok").and_then(Value::as_bool) == Some(false) {
                                err_reason = Some("assertion ok==true failed".into());
                                break;
                            }
                        } else if let Some(needle) = a.strip_prefix("contains:") {
                            let haystack = format!("{} {}", res.summary, res.output);
                            if !haystack.contains(needle.trim()) {
                                err_reason = Some(format!("assertion '{a}' failed"));
                                break;
                            }
                        }
                    }
                }
                if let Some(reason) = err_reason {
                    fx.regression = true;
                    fx.failure_reason = Some(reason.clone());
                    failures.push(HeuristicFailureDetail {
                        fixture_id: fx.id.clone(),
                        reason,
                    });
                } else {
                    passed += 1;
                    if fx.regression {
                        fx.regression = false;
                        fx.failure_reason = None;
                    }
                }
                let _ = write_atomic(
                    fpath,
                    &serde_json::to_string_pretty(&fx).unwrap_or_default(),
                );
            }
            Err(err) => {
                let reason = err.to_string();
                fx.regression = true;
                fx.failure_reason = Some(reason.clone());
                let _ = write_atomic(
                    fpath,
                    &serde_json::to_string_pretty(&fx).unwrap_or_default(),
                );
                failures.push(HeuristicFailureDetail {
                    fixture_id: fx.id.clone(),
                    reason,
                });
            }
        }
    }

    latencies.sort_unstable();
    let median_ms = if latencies.is_empty() {
        0
    } else {
        latencies[latencies.len() / 2]
    };
    let total = fixture_files.len();
    let pass_rate = if total == 0 {
        0.0
    } else {
        (passed as f64) / (total as f64)
    };
    let report = HeuristicEvalReport {
        version: manifest.version,
        tested_sha256: live_sha,
        passed,
        total,
        pass_rate,
        median_ms,
        failures,
        evaluated_at: Utc::now().to_rfc3339(),
    };
    write_atomic(
        &dir.join("eval_report.json"),
        &serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
    )?;
    Ok(report)
}

fn default_script_template(runtime: HeuristicRuntime, slug: &str) -> String {
    match runtime {
        HeuristicRuntime::Python => format!(
            "import json, sys\n\
             data = json.load(sys.stdin)\n\
             prompt = str(data.get('prompt', '')).strip()\n\
             print(json.dumps({{\n\
                 'ok': True,\n\
                 'summary': 'Draft heuristic {slug} ran cleanly.',\n\
                 'details': ['Input prompt length: ' + str(len(prompt))],\n\
                 'escalate': False,\n\
             }}))\n"
        ),
        HeuristicRuntime::Node => format!(
            "import fs from 'node:fs';\n\
             const data = JSON.parse(fs.readFileSync(0, 'utf8') || '{{}}');\n\
             const prompt = String(data.prompt || '').trim();\n\
             console.log(JSON.stringify({{\n\
               ok: true,\n\
               summary: 'Draft heuristic {slug} ran cleanly.',\n\
               details: ['Input prompt length: ' + prompt.length],\n\
               escalate: false,\n\
             }}));\n"
        ),
    }
}

pub fn propose_heuristic(
    data_dir: &Path,
    project_root: Option<&Path>,
    slug_raw: &str,
    runtime: HeuristicRuntime,
    description: &str,
    triggers: Vec<String>,
    scope: &str,
    script_override: Option<&str>,
    initial_fixture: Option<HeuristicFixture>,
) -> Result<HeuristicSummary, String> {
    let slug = normalize_heuristic_slug(slug_raw)?;
    let root = if scope.starts_with("project:") {
        project_root
            .map(project_heuristics_dir)
            .unwrap_or_else(|| global_heuristics_dir(data_dir))
    } else {
        global_heuristics_dir(data_dir)
    };
    let dir = root.join(&slug);
    let fixtures_dir = dir.join("fixtures");
    fs::create_dir_all(&fixtures_dir).map_err(|e| format!("create heuristic dir failed: {e}"))?;

    let entry = runtime.default_entry().to_string();
    let entry_path = dir.join(&entry);
    let script = script_override
        .map(str::to_string)
        .unwrap_or_else(|| default_script_template(runtime, &slug));
    write_atomic(&entry_path, &script)?;
    let sha = sha256_file(&entry_path)?;

    let clean_triggers: Vec<String> = triggers
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    let manifest = HeuristicManifest {
        id: slug.clone(),
        version: 1,
        scope: scope.to_string(),
        runtime,
        entry,
        description: description.trim().to_string(),
        triggers: if clean_triggers.is_empty() {
            vec![slug.replace('-', " ")]
        } else {
            clean_triggers
        },
        timeout_ms: DEFAULT_TIMEOUT_MS,
        max_memory_mb: DEFAULT_MAX_MEMORY_MB,
        sha256: sha,
        status: HeuristicStatus::Draft,
        approved_at: None,
        approved_by: None,
    };
    write_atomic(&dir.join("manifest.toml"), &render_manifest_toml(&manifest))?;

    let fx = initial_fixture.unwrap_or_else(|| HeuristicFixture {
        id: "case-001".into(),
        input: json!({ "prompt": manifest.triggers.first().cloned().unwrap_or_else(|| slug.clone()) }),
        expected_assertions: vec!["ok==true".into()],
        expected_json: None,
        source_run_id: None,
        approved_at: None,
        regression: false,
        failure_reason: None,
    });
    let fx_path = fixtures_dir.join(format!("{}.json", fx.id));
    if !fx_path.exists() {
        write_atomic(&fx_path, &serde_json::to_string_pretty(&fx).map_err(|e| e.to_string())?)?;
    }

    let loaded = LoadedHeuristic {
        manifest,
        dir,
        entry_path,
        source_layer: if scope.starts_with("project:") { "project" } else { "global" },
    };
    Ok(summarize_heuristic(&loaded))
}

/// Re-hashes, optionally writes new script and bumps `version` (`vN -> vN+1`),
/// runs 100% of Golden Fixtures in the hardened sandbox, and keeps `status = draft`.
pub fn compile_heuristic(
    data_dir: &Path,
    project_root: Option<&Path>,
    slug_raw: &str,
    script_override: Option<&str>,
    bump_version: bool,
    cwd: &Path,
) -> Result<(HeuristicSummary, HeuristicEvalReport), String> {
    let loaded = load_heuristic_by_slug(data_dir, project_root, slug_raw)
        .ok_or_else(|| format!("heuristic not found: {slug_raw}"))?;
    let mut manifest = loaded.manifest.clone();
    if let Some(code) = script_override {
        write_atomic(&loaded.entry_path, code)?;
    }
    if bump_version {
        manifest.version = manifest.version.saturating_add(1);
        manifest.status = HeuristicStatus::Draft;
        manifest.approved_at = None;
        manifest.approved_by = None;
    }
    manifest.sha256 = sha256_file(&loaded.entry_path)?;
    write_atomic(&loaded.dir.join("manifest.toml"), &render_manifest_toml(&manifest))?;

    let report = evaluate_heuristic_fixtures(&loaded.dir, cwd)?;
    let updated = LoadedHeuristic {
        manifest,
        ..loaded
    };
    Ok((summarize_heuristic(&updated), report))
}

/// Activates a heuristic ONLY when `eval_report.total >= 1`, `passed == total`,
/// and `tested_sha256 == live sha256(entry)`.
pub fn approve_heuristic(
    data_dir: &Path,
    project_root: Option<&Path>,
    slug_raw: &str,
    approved_by: &str,
) -> Result<HeuristicSummary, String> {
    let loaded = load_heuristic_by_slug(data_dir, project_root, slug_raw)
        .ok_or_else(|| format!("heuristic not found: {slug_raw}"))?;
    let live_sha = sha256_file(&loaded.entry_path)?;
    let report = read_eval_report(&loaded.dir)
        .ok_or_else(|| "cannot approve heuristic without eval_report.json (run compile/eval first)".to_string())?;
    if report.total == 0 {
        return Err("cannot approve heuristic with 0 Golden Fixtures".into());
    }
    if report.passed != report.total {
        return Err(format!(
            "cannot approve heuristic: only {}/{} fixtures passed",
            report.passed, report.total
        ));
    }
    if report.tested_sha256 != live_sha {
        return Err("cannot approve heuristic: eval_report tested_sha256 does not match live script SHA-256".into());
    }
    let mut manifest = loaded.manifest.clone();
    manifest.sha256 = live_sha;
    manifest.status = HeuristicStatus::Active;
    manifest.approved_at = Some(Utc::now().to_rfc3339());
    manifest.approved_by = Some(approved_by.trim().to_string());
    write_atomic(&loaded.dir.join("manifest.toml"), &render_manifest_toml(&manifest))?;
    Ok(summarize_heuristic(&LoadedHeuristic {
        manifest,
        ..loaded
    }))
}

pub fn deprecate_heuristic(
    data_dir: &Path,
    project_root: Option<&Path>,
    slug_raw: &str,
) -> Result<HeuristicSummary, String> {
    let loaded = load_heuristic_by_slug(data_dir, project_root, slug_raw)
        .ok_or_else(|| format!("heuristic not found: {slug_raw}"))?;
    let mut manifest = loaded.manifest.clone();
    manifest.status = HeuristicStatus::Deprecated;
    write_atomic(&loaded.dir.join("manifest.toml"), &render_manifest_toml(&manifest))?;
    Ok(summarize_heuristic(&LoadedHeuristic {
        manifest,
        ..loaded
    }))
}

/// Stages or appends a sanitized Golden Fixture when `stc.rs` / `consolidator.rs`
/// detects a recurring workflow signature (`seen >= 2`). Never marks it `active`.
pub fn record_workflow_fixture_candidate(
    data_dir: &Path,
    signature: &str,
    app_name: &str,
    sample_input: Value,
    source_run_id: Option<&str>,
    _now_ms: i64,
) {
    let Ok(slug) = normalize_heuristic_slug(signature) else {
        return;
    };
    let dir = global_heuristics_dir(data_dir).join(&slug);
    let fixtures_dir = dir.join("fixtures");
    if !dir.join("manifest.toml").is_file() {
        let runtime = if probe_runtime_binary(HeuristicRuntime::Node).is_some() {
            HeuristicRuntime::Node
        } else {
            HeuristicRuntime::Python
        };
        let _ = propose_heuristic(
            data_dir,
            None,
            &slug,
            runtime,
            &format!("Auto-staged recurring workflow ({app_name}): {signature}"),
            vec![slug.replace('-', " ")],
            "global",
            None,
            Some(HeuristicFixture {
                id: "case-001".into(),
                input: sample_input,
                expected_assertions: vec!["ok==true".into()],
                expected_json: None,
                source_run_id: source_run_id.map(str::to_string),
                approved_at: None,
                regression: false,
                failure_reason: None,
            }),
        );
        return;
    }
    if fs::create_dir_all(&fixtures_dir).is_err() {
        return;
    }
    let existing = list_fixtures(&dir);
    if existing.len() >= 25 {
        return;
    }
    let input_str = serde_json::to_string(&sample_input).unwrap_or_default();
    if existing
        .iter()
        .any(|f| serde_json::to_string(&f.input).unwrap_or_default() == input_str)
    {
        return;
    }
    let id = format!("case-{:03}", existing.len() + 1);
    let fx = HeuristicFixture {
        id: id.clone(),
        input: sample_input,
        expected_assertions: vec!["ok==true".into()],
        expected_json: None,
        source_run_id: source_run_id.map(str::to_string),
        approved_at: None,
        regression: false,
        failure_reason: None,
    };
    if let Ok(raw) = serde_json::to_string_pretty(&fx) {
        let _ = write_atomic(&fixtures_dir.join(format!("{id}.json")), &raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn strict_env_allowlist_strips_all_secrets_and_capability_token() {
        let host = vec![
            ("PATH".into(), "C:\\Windows\\System32".into()),
            ("SystemRoot".into(), "C:\\Windows".into()),
            ("TEMP".into(), "C:\\Temp".into()),
            ("GITHUB_TOKEN".into(), "ghp_secret".into()),
            ("GH_TOKEN".into(), "gho_secret".into()),
            ("GITLAB_TOKEN".into(), "glpat_secret".into()),
            ("JIRA_API_TOKEN".into(), "jira_secret".into()),
            ("OPENAI_API_KEY".into(), "sk-secret".into()),
            ("AWS_SECRET_ACCESS_KEY".into(), "aws_secret".into()),
            ("KUBECONFIG".into(), "C:\\kube\\config".into()),
            ("ORCA_UI_CAPABILITY_TOKEN".into(), "cap_secret".into()),
        ];
        let safe = build_sandboxed_env(&host);
        assert!(safe.contains_key("PATH"));
        assert_eq!(safe.get("PYTHONUTF8").map(String::as_str), Some("1"));
        assert_eq!(safe.get("NO_COLOR").map(String::as_str), Some("1"));
        for secret in [
            "GITHUB_TOKEN",
            "GH_TOKEN",
            "GITLAB_TOKEN",
            "JIRA_API_TOKEN",
            "OPENAI_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "KUBECONFIG",
            "ORCA_UI_CAPABILITY_TOKEN",
        ] {
            assert!(!safe.contains_key(secret), "secret leaked into sandbox env: {secret}");
        }
    }

    #[test]
    fn sha256_tamper_fails_closed_and_v1_to_v2_recompile_flow_works() {
        if probe_runtime_binary(HeuristicRuntime::Node).is_none() {
            return;
        }
        let dir = tempdir().unwrap();
        let script_v1 = r#"
import fs from 'node:fs';
const d = JSON.parse(fs.readFileSync(0, 'utf8') || '{}');
if (String(d.prompt || '').includes('FAIL_CASE')) {
  console.log(JSON.stringify({ ok: true, escalate: true, reason: 'new edge case' }));
  process.exit(0);
}
console.log(JSON.stringify({ ok: true, summary: 'v1 ok: ' + d.prompt, details: ['fast'] }));
"#;
        let created = propose_heuristic(
            dir.path(),
            None,
            "jira-triage",
            HeuristicRuntime::Node,
            "Triage Jira keys",
            vec!["triage jira".into()],
            "global",
            Some(script_v1),
            None,
        )
        .unwrap();
        assert_eq!(created.version, 1);
        assert_eq!(created.status, "draft");

        let (compiled_v1, rep_v1) =
            compile_heuristic(dir.path(), None, "jira-triage", None, false, dir.path()).unwrap();
        assert_eq!(rep_v1.passed, 1);
        assert_eq!(rep_v1.total, 1);
        assert!(compiled_v1.sha256_valid);

        let active_v1 =
            approve_heuristic(dir.path(), None, "jira-triage", "owner").unwrap();
        assert_eq!(active_v1.status, "active");

        // Running valid input succeeds and cites solver evidence.
        let loaded = find_active_by_slug(dir.path(), None, "jira-triage").unwrap();
        let ok_res = verify_and_execute_heuristic(
            &loaded,
            &json!({ "prompt": "triage jira ABC-1" }),
            dir.path(),
            false,
        )
        .unwrap();
        assert!(ok_res.evidence.starts_with("solver:jira-triage:v1:sha256:"));

        // Tampering script after approval must fail closed!
        let h_dir = PathBuf::from(&active_v1.dir_path);
        fs::write(h_dir.join("solve.mjs"), "console.log('{}')\n").unwrap();
        let err = verify_and_execute_heuristic(
            &loaded,
            &json!({ "prompt": "triage jira ABC-1" }),
            dir.path(),
            false,
        )
        .unwrap_err();
        assert!(matches!(err, HeuristicExecError::Tampered(_)));

        // Regression fixture triggers v1 -> v2 recompile & approval.
        append_regression_fixture(
            &h_dir,
            &json!({ "prompt": "triage jira FAIL_CASE" }),
            Some("run-fail-1"),
            "escalated on FAIL_CASE",
        )
        .unwrap();
        let script_v2 = r#"
import fs from 'node:fs';
const d = JSON.parse(fs.readFileSync(0, 'utf8') || '{}');
console.log(JSON.stringify({ ok: true, summary: 'v2 ok: ' + d.prompt, details: ['fixed'] }));
"#;
        let (compiled_v2, rep_v2) = compile_heuristic(
            dir.path(),
            None,
            "jira-triage",
            Some(script_v2),
            true,
            dir.path(),
        )
        .unwrap();
        assert_eq!(compiled_v2.version, 2);
        assert_eq!(compiled_v2.status, "draft");
        assert_eq!(rep_v2.passed, 2);
        assert_eq!(rep_v2.total, 2);
        assert_eq!(compiled_v2.failing_fixture_count, 0);

        let active_v2 = approve_heuristic(dir.path(), None, "jira-triage", "owner").unwrap();
        assert_eq!(active_v2.status, "active");
        assert_eq!(active_v2.version, 2);
    }

    #[cfg(windows)]
    #[test]
    fn win_job_object_layout_and_timeout_kills_process_tree() {
        assert_eq!(win_job::extended_limit_struct_size(), 144);
        if probe_runtime_binary(HeuristicRuntime::Node).is_none() {
            return;
        }
        let dir = tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let script = format!(
            "import {{ spawn }} from 'node:child_process';\n\
             import fs from 'node:fs';\n\
             const child = spawn(process.execPath, ['-e', 'setInterval(()=>{{}},1000)'], {{ stdio: 'ignore' }});\n\
             fs.writeFileSync({}, String(child.pid));\n\
             setInterval(()=>{{}}, 1000);\n",
            serde_json::to_string(&pid_file.display().to_string()).unwrap()
        );
        let script_path = dir.path().join("hang.mjs");
        fs::write(&script_path, script).unwrap();
        let err = run_sandboxed_script(
            HeuristicRuntime::Node,
            &script_path,
            &json!({}),
            dir.path(),
            500,
            256,
        )
        .unwrap_err();
        assert!(err.contains("timed out"), "expected timeout error, got: {err}");
        // Give OS a brief beat to finish tearing down the killed grandchild handle.
        std::thread::sleep(Duration::from_millis(120));
        if let Ok(pid_txt) = fs::read_to_string(&pid_file) {
            let pid = pid_txt.trim();
            if !pid.is_empty() {
                let probe = Command::new("tasklist")
                    .args(["/FI", &format!("PID eq {pid}"), "/NH"])
                    .output();
                if let Ok(out) = probe {
                    let text = String::from_utf8_lossy(&out.stdout);
                    assert!(!text.contains(pid), "grandchild PID {pid} survived Job Object kill: {text}");
                }
            }
        }
    }
}
