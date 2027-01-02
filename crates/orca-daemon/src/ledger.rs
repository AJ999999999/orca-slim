use chrono::{NaiveDate, Utc};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use orca_storage::{CoreDb, IndexDb, NewKnowledgeEntryInput};
use orca_workspace::fs_ops::SelfWriteRegistry;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tracing::{info, warn};
use uuid::Uuid;

pub const LEDGER_WRITE_SCOPE: &str = "ledger";
const WORKAROUND_TTL_MS: i64 = 45 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSyncReport {
    pub files_scanned: usize,
    pub entries_upserted: usize,
    pub entries_deleted: usize,
    pub entries_skipped_manual_override: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerWriteReceipt {
    pub path: String,
    pub commit_sha: Option<String>,
}

pub fn resolve_ledger_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("ORCA_LEDGER_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(dir) = std::env::var("LEDGER_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    crate::work_engine::resolve_data_root().join("memory")
}

/// Ensures the local human-owned memory ledger directory and standard subdirectories exist
/// without overwriting any existing Markdown files. Returns `true` if newly initialized.
pub fn ensure_ledger_bootstrapped(ledger_dir: &Path) -> Result<bool, String> {
    let newly_created = !ledger_dir.is_dir();
    for rel in ["", "decisions", "stacks", "apps", "projects", "proposals/skills"] {
        let dir = if rel.is_empty() {
            ledger_dir.to_path_buf()
        } else {
            ledger_dir.join(rel)
        };
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("create ledger dir {} failed: {e}", dir.display()))?;
    }
    let lessons = ledger_dir.join("lessons.md");
    if !lessons.exists() {
        write_atomic(
            &lessons,
            "# Lessons\n\n<!-- Durable lessons, scar tissue, and pinned invariants. Format: - <rule> (seen: N, last: YYYY-MM-DD, verified: <ref>) -->\n",
        )?;
    }
    let proposals = ledger_dir.join("proposals.md");
    if !proposals.exists() {
        write_atomic(
            &proposals,
            "# Proposals\n\n<!-- Staged STC & experience-harvester candidates awaiting review. -->\n",
        )?;
    }
    Ok(newly_created)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn ledger_entry_id(rel: &str, key: &str) -> String {
    let digest = sha256_hex(format!("{rel}\0{key}").as_bytes());
    format!("kn-ldg-{}", &digest[..16])
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn parse_date_ms(raw: &str) -> Option<i64> {
    let date = NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok()?;
    let dt = date.and_hms_opt(0, 0, 0)?;
    Some(dt.and_utc().timestamp_millis())
}

fn parse_list(raw: &str) -> Vec<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    trimmed
        .split(|c| c == ',' || c == '|')
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn split_meta_parts(meta: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for ch in meta.chars() {
        match ch {
            '[' => {
                depth += 1;
                current.push(ch);
            }
            ']' => {
                depth -= 1;
                current.push(ch);
            }
            ',' | ';' if depth <= 0 => {
                let part = current.trim();
                if !part.is_empty() {
                    parts.push(part.to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let part = current.trim();
    if !part.is_empty() {
        parts.push(part.to_string());
    }
    parts
}

fn parse_meta(meta: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for part in split_meta_parts(meta) {
        if let Some((key, value)) = part.split_once(':') {
            out.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
        } else {
            out.insert(part.trim().to_ascii_lowercase(), String::new());
        }
    }
    out
}

fn parse_workaround_repos(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let Some(idx) = lower.find("repos:") else {
        return Vec::new();
    };
    let rest = text[idx + "repos:".len()..].trim();
    if rest.starts_with('[') {
        if let Some(end) = rest.find(']') {
            return parse_list(&rest[..=end]);
        }
    }
    let first = rest
        .split(|c: char| c.is_whitespace() || c == ',' || c == ')')
        .next()
        .unwrap_or("")
        .trim();
    if first.is_empty() {
        Vec::new()
    } else {
        vec![first.to_string()]
    }
}

pub(crate) fn parse_lessons(
    rel: &str,
    content: &str,
    now_ms: i64,
) -> (Vec<NewKnowledgeEntryInput>, Vec<String>) {
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if !trimmed.starts_with("- ") {
            continue;
        }
        let body = trimmed[2..].trim();
        if !body.ends_with(')') {
            continue;
        }
        let Some(open) = body.rfind('(') else {
            continue;
        };
        let meta_raw = &body[open + 1..body.len() - 1];
        let lower_meta = meta_raw.to_ascii_lowercase();
        if !["seen", "last", "pinned", "verified"]
            .iter()
            .any(|key| lower_meta.contains(key))
        {
            continue;
        }
        let text = body[..open].trim();
        if text.is_empty() {
            continue;
        }
        let meta = parse_meta(meta_raw);
        let lower_text = text.to_ascii_lowercase();
        let is_workaround = lower_text.starts_with("[workaround]");
        let is_pinned = meta.contains_key("pinned");
        let last_ms = meta.get("last").and_then(|s| parse_date_ms(s));
        let verified = meta
            .get("verified")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let traits = meta.get("traits").map(|s| parse_list(s)).unwrap_or_default();

        let mut scope = "global".to_string();
        let mut scope_id: Option<String> = None;
        let mut authority = if traits.is_empty() {
            "global_standard"
        } else {
            "stack_rule"
        };
        let mut expires_at = None;
        if is_workaround {
            let repos = meta
                .get("repos")
                .map(|s| parse_list(s))
                .filter(|repos| !repos.is_empty())
                .unwrap_or_else(|| parse_workaround_repos(text));
            if repos.len() != 1 {
                warnings.push(format!(
                    "{rel}:{}: [workaround] must bind to exactly one repos: app",
                    idx + 1
                ));
                continue;
            }
            if is_pinned {
                warnings.push(format!(
                    "{rel}:{}: [workaround] cannot be pinned; ignoring pinned flag",
                    idx + 1
                ));
            }
            if !traits.is_empty() {
                warnings.push(format!(
                    "{rel}:{}: [workaround] cannot declare traits:; ignoring traits",
                    idx + 1
                ));
            }
            scope = "app".into();
            scope_id = Some(repos[0].clone());
            authority = "workaround";
            expires_at = Some(last_ms.unwrap_or(now_ms) + WORKAROUND_TTL_MS);
        }
        let effective_pinned = is_pinned && !is_workaround;
        let effective_traits = if is_workaround { Vec::new() } else { traits };
        let trust_tier = if effective_pinned {
            "trusted_kernel"
        } else {
            "advisory"
        };
        if effective_pinned {
            authority = "global_standard";
        }
        let kind = if lower_text.contains("anti-pattern") {
            "anti_pattern"
        } else if lower_text.contains("[ruling]") {
            "ruling"
        } else {
            "pattern"
        };
        let is_retired = lower_text.starts_with("[retired]");
        let status = if is_retired { "retired" } else { "active" };
        let id_text = if is_retired {
            text["[retired]".len()..].trim()
        } else {
            text
        };
        let provenance = serde_json::json!({
            "source_type": "ledger_sync",
            "source_file": rel,
            "line": idx + 1,
        })
        .to_string();
        entries.push(NewKnowledgeEntryInput {
            id: ledger_entry_id(rel, id_text),
            scope,
            scope_id,
            kind: kind.into(),
            status: status.into(),
            trust_tier: trust_tier.into(),
            title: truncate_chars(text, 120),
            body: text.to_string(),
            applies_when: None,
            failure_boundary: None,
            provenance_json: provenance,
            evidence_status: if verified.is_some() {
                "verified".into()
            } else {
                "not_verified".into()
            },
            evidence_ref: verified.map(ToOwned::to_owned),
            conflict_with: None,
            manual_override: false,
            expires_at,
            now_ms,
            source_file: Some(rel.to_string()),
            source_hash: Some(sha256_hex(format!("{text}\0{meta_raw}").as_bytes())),
            trigger_traits: effective_traits,
            authority_level: authority.into(),
            superseded_by: meta
                .get("superseded_by")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            invalidates_when: None,
            last_verified_at: last_ms,
            material_facts: Vec::new(),
            narrowing_clauses: Vec::new(),
        });
    }
    (entries, warnings)
}

fn first_heading(content: &str) -> Option<String> {
    content
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("# "))
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .filter(|s| !s.is_empty())
}

fn file_stem(rel: &str) -> String {
    rel.rsplit('/')
        .next()
        .unwrap_or(rel)
        .trim_end_matches(".md")
        .to_string()
}

fn parse_kv_line(content: &str, key: &str) -> Option<String> {
    let key_lower = key.to_ascii_lowercase();
    for line in content.lines() {
        let trimmed = line
            .trim()
            .trim_start_matches("- ")
            .trim_start_matches("* ");
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix(&key_lower) {
            if rest.starts_with(':') {
                let value = trimmed[key.len() + 1..].trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn parse_markdown_entry(
    rel: &str,
    content: &str,
    scope: &str,
    scope_id: Option<String>,
    authority: &str,
    kind: &str,
    now_ms: i64,
) -> NewKnowledgeEntryInput {
    let verified = parse_kv_line(content, "verified");
    let superseded_by = parse_kv_line(content, "superseded by");
    let invalidates_when = parse_kv_line(content, "invalidates when");
    let trigger_traits = parse_kv_line(content, "traits")
        .or_else(|| parse_kv_line(content, "trigger"))
        .map(|raw| parse_list(&raw))
        .unwrap_or_default();
    let title = first_heading(content).unwrap_or_else(|| file_stem(rel));
    NewKnowledgeEntryInput {
        id: ledger_entry_id(rel, ""),
        scope: scope.into(),
        scope_id,
        kind: kind.into(),
        status: if superseded_by.is_some() {
            "retired".into()
        } else {
            "active".into()
        },
        trust_tier: "advisory".into(),
        title: truncate_chars(&title, 120),
        body: content.trim().to_string(),
        applies_when: parse_kv_line(content, "applies when"),
        failure_boundary: parse_kv_line(content, "failure boundary"),
        provenance_json: serde_json::json!({
            "source_type": "ledger_sync",
            "source_file": rel,
        })
        .to_string(),
        evidence_status: if verified.is_some() {
            "verified".into()
        } else {
            "partial_verified".into()
        },
        evidence_ref: Some(verified.unwrap_or_else(|| rel.to_string())),
        conflict_with: None,
        manual_override: false,
        expires_at: None,
        now_ms,
        source_file: Some(rel.to_string()),
        source_hash: Some(sha256_hex(content.as_bytes())),
        trigger_traits,
        authority_level: authority.into(),
        superseded_by,
        invalidates_when,
        last_verified_at: None,
        material_facts: Vec::new(),
        narrowing_clauses: Vec::new(),
    }
}

fn apply_source_entries(
    core_db: &CoreDb,
    index_db: &IndexDb,
    rel: &str,
    entries: &[NewKnowledgeEntryInput],
    report: &mut LedgerSyncReport,
) -> Result<(), String> {
    let keep: HashSet<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
    for input in entries {
        let saved = core_db
            .upsert_ledger_knowledge_entry(input, false)
            .map_err(|e| e.to_string())?;
        if saved.source_hash != input.source_hash {
            report.entries_skipped_manual_override += 1;
        } else {
            report.entries_upserted += 1;
        }
        index_db
            .upsert_knowledge_fts(
                &saved.id,
                &saved.scope,
                saved.scope_id.as_deref(),
                &saved.kind,
                &saved.status,
                &saved.trust_tier,
                &saved.title,
                &saved.body,
                saved.updated_at,
            )
            .map_err(|e| e.to_string())?;
    }
    let existing = core_db
        .list_knowledge_entries_by_source(rel)
        .map_err(|e| e.to_string())?;
    for row in existing {
        if keep.contains(row.id.as_str()) {
            continue;
        }
        if row.manual_override {
            report.entries_skipped_manual_override += 1;
            continue;
        }
        if core_db
            .delete_knowledge_entry(&row.id, false)
            .map_err(|e| e.to_string())?
        {
            index_db
                .delete_knowledge_fts(&row.id)
                .map_err(|e| e.to_string())?;
            report.entries_deleted += 1;
        }
    }
    Ok(())
}

pub fn sync_ledger(
    core_db: &CoreDb,
    index_db: &IndexDb,
    ledger_dir: &Path,
    now_ms: i64,
) -> Result<LedgerSyncReport, String> {
    if !ledger_dir.is_dir() {
        return Err(format!(
            "ledger directory not found: {}",
            ledger_dir.display()
        ));
    }
    let mut report = LedgerSyncReport::default();

    let lessons_path = ledger_dir.join("lessons.md");
    if lessons_path.is_file() {
        let content = std::fs::read_to_string(&lessons_path)
            .map_err(|e| format!("read lessons.md failed: {e}"))?;
        let (entries, warnings) = parse_lessons("lessons.md", &content, now_ms);
        report.warnings.extend(warnings);
        report.files_scanned += 1;
        apply_source_entries(core_db, index_db, "lessons.md", &entries, &mut report)?;
    }

    for dir in ["decisions", "stacks", "apps", "envs"] {
        let root = ledger_dir.join(dir);
        if !root.is_dir() {
            continue;
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&root)
            .map_err(|e| format!("read ledger dir {dir} failed: {e}"))?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("md")
            })
            .collect();
        files.sort();
        for path in files {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let rel = format!("{dir}/{name}");
            let content = std::fs::read_to_string(&path)
                .map_err(|e| format!("read {rel} failed: {e}"))?;
            let entries: Vec<NewKnowledgeEntryInput> = match dir {
                "decisions" => {
                    let scope_id = parse_kv_line(&content, "app")
                        .or_else(|| parse_kv_line(&content, "repo"));
                    if scope_id.is_some() {
                        vec![parse_markdown_entry(
                            &rel,
                            &content,
                            "app",
                            scope_id,
                            "project_adr",
                            "ruling",
                            now_ms,
                        )]
                    } else {
                        vec![parse_markdown_entry(
                            &rel,
                            &content,
                            "global",
                            None,
                            "project_adr",
                            "ruling",
                            now_ms,
                        )]
                    }
                }
                "stacks" => vec![parse_markdown_entry(
                    &rel,
                    &content,
                    "global",
                    None,
                    "stack_rule",
                    "pattern",
                    now_ms,
                )],
                "envs" => {
                    let Some(domain) =
                        orca_protocol::normalize_workspace_domain(&file_stem(&rel))
                    else {
                        report.warnings.push(format!("skipped invalid env file stem: {rel}"));
                        continue;
                    };
                    parse_env_entries(&rel, &domain, &content, now_ms)
                }
                _ => {
                    let app_id = file_stem(&rel);
                    vec![parse_markdown_entry(
                        &rel,
                        &content,
                        "app",
                        Some(app_id),
                        "project_adr",
                        "pattern",
                        now_ms,
                    )]
                }
            };
            report.files_scanned += 1;
            apply_source_entries(core_db, index_db, &rel, &entries, &mut report)?;
        }
    }

    Ok(report)
}

struct LedgerLock {
    path: PathBuf,
}

impl LedgerLock {
    fn acquire(ledger_dir: &Path) -> Result<Self, String> {
        Self::acquire_with_timeout(ledger_dir, Duration::from_secs(3))
    }

    fn acquire_with_timeout(ledger_dir: &Path, timeout: Duration) -> Result<Self, String> {
        let lock_path = ledger_dir.join(".orca-ledger.lock");
        let deadline = Instant::now() + timeout;
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut file) => {
                    use std::io::Write;
                    let _ = write!(
                        file,
                        "pid={} at={}\n",
                        std::process::id(),
                        Utc::now().to_rfc3339()
                    );
                    return Ok(Self { path: lock_path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = std::fs::metadata(&lock_path) {
                        if let Ok(modified) = meta.modified() {
                            if SystemTime::now()
                                .duration_since(modified)
                                .map(|age| age > Duration::from_secs(120))
                                .unwrap_or(false)
                            {
                                let _ = std::fs::remove_file(&lock_path);
                                continue;
                            }
                        }
                    }
                    if Instant::now() >= deadline {
                        return Err(format!("ledger lock busy: {}", lock_path.display()));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(err) => {
                    return Err(format!(
                        "failed to create ledger lock {}: {err}",
                        lock_path.display()
                    ));
                }
            }
        }
    }
}

impl Drop for LedgerLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn write_atomic(target: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {} failed: {e}", parent.display()))?;
    }
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp = target.with_file_name(format!(".{name}.tmp.{}", Uuid::new_v4().simple()));
    std::fs::write(&tmp, content).map_err(|e| format!("write temp file failed: {e}"))?;
    if let Err(err) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("rename temp file failed: {err}"));
    }
    Ok(())
}

fn git_cmd(ledger_dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(ledger_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn commit_ledger_paths(
    ledger_dir: &Path,
    rel_paths: &[&str],
    message: &str,
) -> Result<Option<String>, String> {
    if !ledger_dir.join(".git").exists() {
        return Ok(None);
    }
    let add = git_cmd(ledger_dir)
        .arg("add")
        .arg("--")
        .args(rel_paths)
        .output()
        .map_err(|e| format!("git add failed: {e}"))?;
    if !add.status.success() {
        return Err(format!(
            "git add failed: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        ));
    }
    let diff = git_cmd(ledger_dir)
        .arg("diff")
        .arg("--cached")
        .arg("--quiet")
        .arg("--")
        .args(rel_paths)
        .status()
        .map_err(|e| format!("git diff failed: {e}"))?;
    if diff.success() {
        return Ok(None);
    }
    let commit = git_cmd(ledger_dir)
        .arg("commit")
        .arg("--only")
        .arg("-m")
        .arg(message)
        .arg("--")
        .args(rel_paths)
        .output()
        .map_err(|e| format!("git commit failed: {e}"))?;
    if !commit.status.success() {
        return Err(format!(
            "git commit failed: {}",
            String::from_utf8_lossy(&commit.stderr).trim()
        ));
    }
    let rev = git_cmd(ledger_dir)
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .map_err(|e| format!("git rev-parse failed: {e}"))?;
    if !rev.status.success() {
        return Err(format!(
            "git rev-parse failed: {}",
            String::from_utf8_lossy(&rev.stderr).trim()
        ));
    }
    Ok(Some(
        String::from_utf8_lossy(&rev.stdout).trim().to_string(),
    ))
}

pub fn append_lesson_locked(
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    text: &str,
    meta: &str,
    commit_message: &str,
) -> Result<LedgerWriteReceipt, String> {
    let sanitized = text.replace(['\r', '\n'], " ").trim().to_string();
    if sanitized.is_empty() {
        return Err("lesson text cannot be empty".into());
    }
    let meta_clean = meta.replace(['\r', '\n'], " ").trim().to_string();
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let meta_line = if meta_clean.is_empty() {
        format!("seen: 1, last: {today}")
    } else {
        meta_clean
    };
    let lower_meta = meta_line.to_ascii_lowercase();
    if !["seen", "last", "pinned", "verified"]
        .iter()
        .any(|key| lower_meta.contains(key))
    {
        return Err("lesson metadata must include seen, last, pinned, or verified".into());
    }
    let _lock = LedgerLock::acquire(ledger_dir)?;
    let rel = "lessons.md";
    let target = ledger_dir.join(rel);
    let mut content =
        std::fs::read_to_string(&target).unwrap_or_else(|_| "# Lessons\n\n".to_string());
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&format!("- {sanitized} ({meta_line})\n"));
    write_atomic(&target, &content)?;
    self_writes.record_write(LEDGER_WRITE_SCOPE, rel);
    let commit_sha = commit_ledger_paths(ledger_dir, &[rel], commit_message)?;
    Ok(LedgerWriteReceipt {
        path: rel.into(),
        commit_sha,
    })
}

fn parse_env_entries(
    rel: &str,
    domain: &str,
    content: &str,
    now_ms: i64,
) -> Vec<NewKnowledgeEntryInput> {
    let scope_id = format!("env:{domain}");
    let env_trait = format!("env:{domain}");
    let mut entries = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("- ") else {
            continue;
        };
        let raw_text = rest.trim();
        if raw_text.is_empty() {
            continue;
        }
        let lower = raw_text.to_ascii_lowercase();
        let is_retired = lower.starts_with("[retired]");
        let text = if is_retired {
            raw_text["[retired]".len()..].trim()
        } else {
            raw_text
        };
        if text.is_empty() {
            continue;
        }
        entries.push(NewKnowledgeEntryInput {
            id: ledger_entry_id(rel, text),
            scope: "global".into(),
            scope_id: Some(scope_id.clone()),
            kind: "ruling".into(),
            status: if is_retired {
                "retired".into()
            } else {
                "active".into()
            },
            trust_tier: "advisory".into(),
            title: truncate_chars(text, 120),
            body: text.to_string(),
            applies_when: Some(format!("Projects tagged workspace_domain={domain}")),
            failure_boundary: None,
            provenance_json: serde_json::json!({
                "source_type": "ledger_sync",
                "source_file": rel,
                "axis": "env",
                "domain": domain,
                "line": idx + 1,
            })
            .to_string(),
            evidence_status: "verified".into(),
            evidence_ref: Some(rel.to_string()),
            conflict_with: None,
            manual_override: false,
            expires_at: None,
            now_ms,
            source_file: Some(rel.to_string()),
            source_hash: Some(sha256_hex(text.as_bytes())),
            trigger_traits: vec!["axis:env".into(), env_trait.clone()],
            authority_level: "stack_rule".into(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: Some(now_ms),
            material_facts: Vec::new(),
            narrowing_clauses: Vec::new(),
        });
    }
    if entries.is_empty() && !content.trim().is_empty() {
        let mut fallback = parse_markdown_entry(
            rel,
            content,
            "global",
            Some(scope_id),
            "stack_rule",
            "ruling",
            now_ms,
        );
        if !fallback.trigger_traits.iter().any(|t| t == "axis:env") {
            fallback.trigger_traits.push("axis:env".into());
        }
        if !fallback.trigger_traits.iter().any(|t| t == &env_trait) {
            fallback.trigger_traits.push(env_trait);
        }
        entries.push(fallback);
    }
    entries
}

/// Atomically appends an approved Work Environment rule to `~/.orca-slim/memory/envs/<domain>.md`.
pub fn write_env_rule_to_ledger(
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    domain: &str,
    title: &str,
    body: &str,
) -> Result<PathBuf, String> {
    let clean_domain = orca_protocol::normalize_workspace_domain(domain)
        .ok_or_else(|| format!("invalid workspace_domain: '{domain}'"))?;
    let clean_rule = {
        let b = body.replace(['\r', '\n'], " ").trim().to_string();
        let t = title.replace(['\r', '\n'], " ").trim().to_string();
        if b.is_empty() {
            t
        } else if t.is_empty() || b.contains(&t) {
            b
        } else {
            format!("{t}: {b}")
        }
    };
    if clean_rule.is_empty() {
        return Err("env rule text cannot be empty".into());
    }
    let _lock = LedgerLock::acquire(ledger_dir)?;
    let envs_dir = ledger_dir.join("envs");
    std::fs::create_dir_all(&envs_dir)
        .map_err(|e| format!("create envs dir failed: {e}"))?;
    let rel = format!("envs/{clean_domain}.md");
    let target = ledger_dir.join(&rel);
    let mut content = std::fs::read_to_string(&target)
        .unwrap_or_else(|_| format!("# Work Environment: {clean_domain}\n\n"));
    let target_line = format!("- {clean_rule}");
    let already_present = content
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case(&target_line));
    if !already_present {
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&target_line);
        content.push('\n');
        write_atomic(&target, &content)?;
        self_writes.record_write(LEDGER_WRITE_SCOPE, &rel);
        let _ = commit_ledger_paths(
            ledger_dir,
            &[rel.as_str()],
            &format!("orca: add env rule for {clean_domain}"),
        );
    }
    Ok(target)
}

pub fn append_proposal_locked(
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    line: &str,
    commit_message: &str,
) -> Result<LedgerWriteReceipt, String> {
    let sanitized = line.replace(['\r', '\n'], " ").trim().to_string();
    if sanitized.is_empty() {
        return Err("proposal line cannot be empty".into());
    }
    let _lock = LedgerLock::acquire(ledger_dir)?;
    let rel = "proposals.md";
    let target = ledger_dir.join(rel);
    let mut content =
        std::fs::read_to_string(&target).unwrap_or_else(|_| "# Proposals\n\n".to_string());
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&format!("- {sanitized}\n"));
    write_atomic(&target, &content)?;
    self_writes.record_write(LEDGER_WRITE_SCOPE, rel);
    let commit_sha = commit_ledger_paths(ledger_dir, &[rel], commit_message)?;
    Ok(LedgerWriteReceipt {
        path: rel.into(),
        commit_sha,
    })
}

fn lesson_line_parts(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    if !trimmed.starts_with("- ") {
        return None;
    }
    let body = trimmed[2..].trim();
    if !body.ends_with(')') {
        return None;
    }
    let open = body.rfind('(')?;
    Some((body[..open].trim(), &body[open + 1..body.len() - 1]))
}

pub fn pin_lesson_locked(
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    text: &str,
    commit_message: &str,
) -> Result<LedgerWriteReceipt, String> {
    if text.trim().to_ascii_lowercase().starts_with("[workaround]") {
        return Err("[workaround] entries cannot be pinned".into());
    }
    let _lock = LedgerLock::acquire(ledger_dir)?;
    let rel = "lessons.md";
    let target = ledger_dir.join(rel);
    let mut content =
        std::fs::read_to_string(&target).unwrap_or_else(|_| "# Lessons\n\n".to_string());
    let mut changed = false;
    let mut out_lines = Vec::new();
    for line in content.lines() {
        if let Some((line_text, meta)) = lesson_line_parts(line) {
            if line_text == text.trim() {
                if line_text.to_ascii_lowercase().starts_with("[workaround]") {
                    return Err("[workaround] entries cannot be pinned".into());
                }
                let lower = meta.to_ascii_lowercase();
                let new_meta = if lower.contains("pinned") {
                    meta.to_string()
                } else if meta.trim().is_empty() {
                    "pinned".to_string()
                } else {
                    format!("pinned, {}", meta.trim())
                };
                out_lines.push(format!("- {} ({})", line_text, new_meta));
                changed = true;
                continue;
            }
        }
        out_lines.push(line.to_string());
    }
    if changed {
        let mut new_content = out_lines.join("\n");
        if content.ends_with('\n') {
            new_content.push('\n');
        }
        write_atomic(&target, &new_content)?;
    } else {
        if !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&format!(
            "- {} (pinned, seen: 1, last: {}, verified: owner)\n",
            text.trim().replace(['\r', '\n'], " "),
            Utc::now().format("%Y-%m-%d")
        ));
        write_atomic(&target, &content)?;
    }
    self_writes.record_write(LEDGER_WRITE_SCOPE, rel);
    let commit_sha = commit_ledger_paths(ledger_dir, &[rel], commit_message)?;
    Ok(LedgerWriteReceipt {
        path: rel.into(),
        commit_sha,
    })
}

pub fn retire_ledger_entry_locked(
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    source_file: Option<&str>,
    text: &str,
    superseded_by: Option<&str>,
    commit_message: &str,
) -> Result<Option<LedgerWriteReceipt>, String> {
    let Some(source_file) = source_file else {
        return Ok(None);
    };
    let superseded_clean = superseded_by
        .map(|s| s.replace(['\r', '\n', ',', ';'], " ").trim().to_string())
        .filter(|s| !s.is_empty());
    if source_file == "lessons.md" {
        let _lock = LedgerLock::acquire(ledger_dir)?;
        let target = ledger_dir.join("lessons.md");
        let content = std::fs::read_to_string(&target)
            .map_err(|e| format!("read lessons.md failed: {e}"))?;
        let mut changed = false;
        let mut out = Vec::new();
        for line in content.lines() {
            if let Some((line_text, meta)) = lesson_line_parts(line) {
                if line_text == text.trim() {
                    let mut meta_parts: Vec<String> = split_meta_parts(meta)
                        .into_iter()
                        .filter(|part| {
                            !part.eq_ignore_ascii_case("pinned")
                                && !part.to_ascii_lowercase().starts_with("superseded_by:")
                        })
                        .collect();
                    if let Some(ref sup) = superseded_clean {
                        meta_parts.push(format!("superseded_by: {sup}"));
                    }
                    let new_meta = if meta_parts.is_empty() {
                        "seen: 1".to_string()
                    } else {
                        meta_parts.join(", ")
                    };
                    let retired_text = if line_text.to_ascii_lowercase().starts_with("[retired]") {
                        line_text.to_string()
                    } else {
                        format!("[retired] {}", line_text)
                    };
                    out.push(format!("- {} ({})", retired_text, new_meta));
                    changed = true;
                    continue;
                }
            }
            out.push(line.to_string());
        }
        if !changed {
            return Ok(None);
        }
        let mut new_content = out.join("\n");
        if content.ends_with('\n') {
            new_content.push('\n');
        }
        write_atomic(&target, &new_content)?;
        self_writes.record_write(LEDGER_WRITE_SCOPE, "lessons.md");
        let commit_sha = commit_ledger_paths(ledger_dir, &["lessons.md"], commit_message)?;
        return Ok(Some(LedgerWriteReceipt {
            path: "lessons.md".into(),
            commit_sha,
        }));
    }
    let normalized_source = source_file.replace('\\', "/");
    if normalized_source.starts_with('/')
        || Path::new(source_file).is_absolute()
        || normalized_source
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        || !(normalized_source.starts_with("decisions/")
            || normalized_source.starts_with("stacks/")
            || normalized_source.starts_with("apps/"))
    {
        return Ok(None);
    }
    let _lock = LedgerLock::acquire(ledger_dir)?;
    let target = ledger_dir.join(&normalized_source);
    let mut content = std::fs::read_to_string(&target)
        .map_err(|e| format!("read {normalized_source} failed: {e}"))?;
    if content.to_ascii_lowercase().contains("superseded by:") {
        return Ok(None);
    }
    if !content.ends_with('\n') {
        content.push('\n');
    }
    let sup_label = superseded_clean.as_deref().unwrap_or("retired");
    content.push_str(&format!("Superseded by: {sup_label}\n"));
    write_atomic(&target, &content)?;
    self_writes.record_write(LEDGER_WRITE_SCOPE, &normalized_source);
    let commit_sha = commit_ledger_paths(ledger_dir, &[normalized_source.as_str()], commit_message)?;
    Ok(Some(LedgerWriteReceipt {
        path: normalized_source,
        commit_sha,
    }))
}

pub fn export_phase1_entries_to_proposals(
    core_db: &CoreDb,
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
) -> Result<usize, String> {
    let entries = core_db
        .list_knowledge_entries(None, None, None, 500)
        .map_err(|e| e.to_string())?;
    let pending: Vec<_> = entries
        .into_iter()
        .filter(|entry| entry.source_file.is_none())
        .collect();
    if pending.is_empty() {
        return Ok(0);
    }
    let _lock = LedgerLock::acquire(ledger_dir)?;
    let rel = "proposals.md";
    let target = ledger_dir.join(rel);
    let mut content =
        std::fs::read_to_string(&target).unwrap_or_else(|_| "# Proposals\n\n".to_string());
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    let mut exported = 0usize;
    for entry in pending {
        let marker = format!("[export:{}]", entry.id);
        if content.contains(&marker) {
            continue;
        }
        let projects = if entry.distinct_projects.is_empty() {
            "none".to_string()
        } else {
            entry.distinct_projects.join("|")
        };
        let promoted = entry.promoted_by.as_deref().unwrap_or("none");
        let line = format!(
            "- {marker} {}: {} (citations: {}, projects: {}, promoted_by: {}, scope: {}, trust: {})\n",
            entry.title.replace(['\r', '\n'], " "),
            entry.body.replace(['\r', '\n'], " "),
            entry.citation_count,
            projects,
            promoted,
            entry.scope,
            entry.trust_tier
        );
        content.push_str(&line);
        exported += 1;
    }
    if exported == 0 {
        return Ok(0);
    }
    write_atomic(&target, &content)?;
    self_writes.record_write(LEDGER_WRITE_SCOPE, rel);
    commit_ledger_paths(ledger_dir, &[rel], "orca: export phase 1 knowledge proposals")?;
    Ok(exported)
}

fn is_ledger_sync_source(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower == "lessons.md" {
        return true;
    }
    (lower.starts_with("decisions/") || lower.starts_with("stacks/") || lower.starts_with("apps/"))
        && lower.ends_with(".md")
}

fn sync_from_paths(core_db_path: &Path, index_db_path: &Path, ledger_dir: &Path) {
    let result = (|| -> Result<LedgerSyncReport, String> {
        let core_db = CoreDb::open(core_db_path).map_err(|e| e.to_string())?;
        let index_db = IndexDb::open(index_db_path).map_err(|e| e.to_string())?;
        sync_ledger(&core_db, &index_db, ledger_dir, Utc::now().timestamp_millis())
    })();
    match result {
        Ok(report) => info!(
            "ledger sync complete: files={} upserted={} deleted={} manual_override_skipped={}",
            report.files_scanned,
            report.entries_upserted,
            report.entries_deleted,
            report.entries_skipped_manual_override
        ),
        Err(err) => warn!("ledger sync failed: {err}"),
    }
}

/// Watches `ledger_dir` for external Markdown edits and syncs them into `orca-core.db`
/// and `orca-index.db`, suppressing daemon self-writes via `SelfWriteRegistry`.
pub fn start_ledger_watcher(
    ledger_dir: PathBuf,
    core_db_path: PathBuf,
    index_db_path: PathBuf,
    self_writes: Arc<SelfWriteRegistry>,
) -> bool {
    if !ledger_dir.is_dir() {
        info!(
            "ledger watcher skipped: {} does not exist",
            ledger_dir.display()
        );
        return false;
    }
    let Ok(canonical_root) = std::fs::canonicalize(&ledger_dir) else {
        return false;
    };
    sync_from_paths(&core_db_path, &index_db_path, &canonical_root);

    let (raw_tx, raw_rx) = mpsc::channel::<Vec<String>>();
    let root_for_cb = canonical_root.clone();
    let watcher_res = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        let Ok(ev) = res else { return };
        match ev.kind {
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {}
            _ => return,
        }
        let mut rels = Vec::new();
        for path in ev.paths {
            let Some(rel) = path
                .strip_prefix(&root_for_cb)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
            else {
                continue;
            };
            if rel.is_empty()
                || rel.starts_with(".git/")
                || rel == ".git"
                || rel == ".orca-ledger.lock"
                || rel.contains(".tmp.")
            {
                continue;
            }
            rels.push(rel);
        }
        if !rels.is_empty() {
            let _ = raw_tx.send(rels);
        }
    });
    let Ok(mut watcher) = watcher_res else {
        return false;
    };
    if watcher
        .watch(&canonical_root, RecursiveMode::Recursive)
        .is_err()
    {
        return false;
    }

    std::thread::spawn(move || {
        let _watcher: RecommendedWatcher = watcher;
        let debounce = Duration::from_millis(250);
        let mut batch: HashSet<String> = HashSet::new();
        loop {
            match raw_rx.recv() {
                Ok(paths) => {
                    batch.extend(paths);
                    loop {
                        match raw_rx.recv_timeout(debounce) {
                            Ok(more) => batch.extend(more),
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    let relevant: Vec<String> = batch
                        .drain()
                        .filter(|rel| {
                            is_ledger_sync_source(rel)
                                && !self_writes.is_recent_self_write(LEDGER_WRITE_SCOPE, rel)
                        })
                        .collect();
                    if !relevant.is_empty() {
                        sync_from_paths(&core_db_path, &index_db_path, &canonical_root);
                    }
                }
                Err(_) => return,
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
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
    }

    fn init_git(dir: &Path) {
        git(dir, &["init"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "Test"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
    }

    fn git_output(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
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

    #[test]
    fn sync_ledger_ingests_markdown_and_preserves_telemetry() {
        let dir = tempdir().unwrap();
        let ledger = dir.path();
        std::fs::create_dir_all(ledger.join("decisions")).unwrap();
        std::fs::create_dir_all(ledger.join("stacks")).unwrap();
        std::fs::create_dir_all(ledger.join("apps")).unwrap();
        std::fs::write(
            ledger.join("lessons.md"),
            "# Lessons\n\n- Use HALF_EVEN for invoice rounding (seen: 2, last: 2026-12-01, verified: PR#12)\n- [workaround] Patch org code timeout (seen: 1, last: 2026-12-10, repos: billing-api)\n- Pinned security rule (pinned, verified: charter)\n- ghost bullet without metadata\n",
        )
        .unwrap();
        std::fs::write(
            ledger.join("decisions/2026-12-01-rounding.md"),
            "# Rounding ADR\napp: billing-api\nverified: ADR-1\n",
        )
        .unwrap();
        std::fs::write(
            ledger.join("stacks/openshift-gitlab-ci.md"),
            "# Stack: OpenShift\nverified: stack-doc\ntrigger: [\".gitlab-ci.yml\", \"openshift/\"]\n",
        )
        .unwrap();
        std::fs::write(
            ledger.join("apps/billing-api.md"),
            "# Billing API\nverified: app-doc\n",
        )
        .unwrap();

        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let report = sync_ledger(&core_db, &index_db, ledger, 1_000).unwrap();
        assert_eq!(report.files_scanned, 4);
        assert_eq!(report.entries_upserted, 6);
        assert!(report.warnings.is_empty());

        let entries = core_db
            .list_knowledge_entries(None, None, None, 100)
            .unwrap();
        let rounding = entries
            .iter()
            .find(|e| e.title.contains("HALF_EVEN"))
            .unwrap();
        assert_eq!(rounding.scope, "global");
        assert_eq!(rounding.trust_tier, "advisory");
        assert_eq!(rounding.authority_level, "global_standard");
        assert_eq!(rounding.evidence_status, "verified");
        assert_eq!(rounding.evidence_ref.as_deref(), Some("PR#12"));
        assert_eq!(rounding.source_file.as_deref(), Some("lessons.md"));
        assert!(rounding.source_hash.is_some());
        assert_eq!(
            rounding.last_verified_at,
            parse_date_ms("2026-12-01")
        );

        let workaround = entries
            .iter()
            .find(|e| e.title.contains("workaround"))
            .unwrap();
        assert_eq!(workaround.scope, "app");
        assert_eq!(workaround.scope_id.as_deref(), Some("billing-api"));
        assert_eq!(workaround.authority_level, "workaround");
        assert_eq!(
            workaround.expires_at,
            Some(parse_date_ms("2026-12-10").unwrap() + WORKAROUND_TTL_MS)
        );

        let pinned = entries
            .iter()
            .find(|e| e.title.contains("Pinned security"))
            .unwrap();
        assert_eq!(pinned.trust_tier, "trusted_kernel");
        assert_eq!(pinned.scope, "global");

        let decision = entries
            .iter()
            .find(|e| e.source_file.as_deref() == Some("decisions/2026-12-01-rounding.md"))
            .unwrap();
        assert_eq!(decision.scope, "app");
        assert_eq!(decision.scope_id.as_deref(), Some("billing-api"));
        assert_eq!(decision.authority_level, "project_adr");
        assert_eq!(decision.kind, "ruling");

        let stack = entries
            .iter()
            .find(|e| e.source_file.as_deref() == Some("stacks/openshift-gitlab-ci.md"))
            .unwrap();
        assert_eq!(stack.authority_level, "stack_rule");
        assert_eq!(
            stack.trigger_traits,
            vec![".gitlab-ci.yml".to_string(), "openshift/".to_string()]
        );

        let app = entries
            .iter()
            .find(|e| e.source_file.as_deref() == Some("apps/billing-api.md"))
            .unwrap();
        assert_eq!(app.scope, "app");
        assert_eq!(app.scope_id.as_deref(), Some("billing-api"));

        assert!(!entries.iter().any(|e| e.title.contains("ghost bullet")));

        let hits = index_db
            .search_knowledge_fts_terms("HALF_EVEN rounding", true, 10)
            .unwrap();
        assert!(hits.iter().any(|h| h.id == rounding.id));
        let stack_hits = index_db
            .search_knowledge_fts_terms("OpenShift", true, 10)
            .unwrap();
        assert!(stack_hits.iter().any(|h| h.id == stack.id));

        // Record telemetry, then edit ledger: removed line is deleted, unchanged line keeps citations.
        core_db
            .record_knowledge_citation(&rounding.id, "billing-api", 2_000)
            .unwrap();
        std::fs::write(
            ledger.join("lessons.md"),
            "# Lessons\n\n- Use HALF_EVEN for invoice rounding (seen: 3, last: 2026-12-02, verified: PR#12)\n",
        )
        .unwrap();
        let report2 = sync_ledger(&core_db, &index_db, ledger, 3_000).unwrap();
        assert_eq!(report2.entries_deleted, 2);
        let after = core_db.get_knowledge_entry(&rounding.id).unwrap().unwrap();
        assert_eq!(after.citation_count, 1);
        assert_eq!(after.distinct_projects, vec!["billing-api".to_string()]);
        assert_eq!(after.updated_at, 3_000);
        assert!(core_db
            .get_knowledge_entry(&workaround.id)
            .unwrap()
            .is_none());
        let remaining = core_db
            .list_knowledge_entries(None, None, None, 100)
            .unwrap();
        assert_eq!(remaining.len(), 4);
    }

    #[test]
    fn locked_lesson_write_records_self_write_and_commits() {
        let dir = tempdir().unwrap();
        let ledger = dir.path();
        init_git(ledger);
        std::fs::write(ledger.join("lessons.md"), "# Lessons\n\n").unwrap();
        git(ledger, &["add", "-A"]);
        git(ledger, &["commit", "-m", "init"]);

        let self_writes = SelfWriteRegistry::new();
        let receipt = append_lesson_locked(
            ledger,
            &self_writes,
            "Always verify TLS",
            "pinned, verified: charter",
            "orca: pin TLS lesson",
        )
        .unwrap();
        assert_eq!(receipt.path, "lessons.md");
        assert!(receipt.commit_sha.is_some());
        assert!(self_writes.is_recent_self_write(LEDGER_WRITE_SCOPE, "lessons.md"));
        assert!(!ledger.join(".orca-ledger.lock").exists());
        let content = std::fs::read_to_string(ledger.join("lessons.md")).unwrap();
        assert!(content.contains("- Always verify TLS (pinned, verified: charter)"));

        let log = Command::new("git")
            .arg("-C")
            .arg(ledger)
            .args(["log", "-1", "--pretty=%s"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&log.stdout).trim(),
            "orca: pin TLS lesson"
        );

        let proposal = append_proposal_locked(
            ledger,
            &self_writes,
            "Promote TLS rule to global standard",
            "orca: propose TLS rule",
        )
        .unwrap();
        assert_eq!(proposal.path, "proposals.md");
        assert!(proposal.commit_sha.is_some());
        assert!(std::fs::read_to_string(ledger.join("proposals.md"))
            .unwrap()
            .contains("- Promote TLS rule to global standard"));

        // Busy lock rejects the write and preserves file content.
        std::fs::write(ledger.join(".orca-ledger.lock"), "busy\n").unwrap();
        let err = LedgerLock::acquire_with_timeout(ledger, Duration::from_millis(50))
            .err()
            .unwrap();
        assert!(err.contains("ledger lock busy"));
        std::fs::remove_file(ledger.join(".orca-ledger.lock")).unwrap();
    }

    #[test]
    fn export_phase1_entries_to_proposals_preserves_telemetry_and_is_idempotent() {
        let dir = tempdir().unwrap();
        let ledger = dir.path();
        let core_db = CoreDb::open_in_memory().unwrap();
        let input = NewKnowledgeEntryInput {
            id: "kn-legacy-1".into(),
            scope: "global".into(),
            scope_id: None,
            kind: "pattern".into(),
            status: "active".into(),
            trust_tier: "advisory".into(),
            title: "Legacy lesson".into(),
            body: "Keep decimal math exact".into(),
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
            trigger_traits: vec![],
            authority_level: "global_standard".into(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: None,
            material_facts: Vec::new(),
            narrowing_clauses: Vec::new(),
        };
        core_db.insert_knowledge_entry(&input).unwrap();
        core_db
            .record_knowledge_citation("kn-legacy-1", "billing-api", 2_000)
            .unwrap();

        let self_writes = SelfWriteRegistry::new();
        std::fs::write(ledger.join("proposals.md"), "# Proposals").unwrap();
        let exported =
            export_phase1_entries_to_proposals(&core_db, ledger, &self_writes).unwrap();
        assert_eq!(exported, 1);
        let content = std::fs::read_to_string(ledger.join("proposals.md")).unwrap();
        assert!(content.starts_with("# Proposals\n- [export:kn-legacy-1]"));
        assert!(content.contains("[export:kn-legacy-1]"));
        assert!(content.contains("citations: 1"));
        assert!(content.contains("projects: billing-api"));
        assert!(content.contains("promoted_by: none"));
        assert!(self_writes.is_recent_self_write(LEDGER_WRITE_SCOPE, "proposals.md"));

        let again =
            export_phase1_entries_to_proposals(&core_db, ledger, &self_writes).unwrap();
        assert_eq!(again, 0);
    }

    #[test]
    fn workaround_cannot_be_pinned_or_carry_traits() {
        let dir = tempdir().unwrap();
        std::fs::write(
            dir.path().join("lessons.md"),
            "- [workaround] Hotfix timeout (pinned, traits: [openshift], repos: billing-api, seen: 1, last: 2026-12-10)\n- [workaround] Bad multi repo (repos: [a, b], seen: 1, last: 2026-12-10)\n",
        )
        .unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let report = sync_ledger(&core_db, &index_db, dir.path(), 1_000).unwrap();
        assert_eq!(report.entries_upserted, 1);
        assert_eq!(report.warnings.len(), 3, "warnings: {:?}", report.warnings);
        assert!(report
            .warnings
            .iter()
            .any(|w| w.contains("cannot be pinned")));
        assert!(report
            .warnings
            .iter()
            .any(|w| w.contains("cannot declare traits")));
        assert!(report
            .warnings
            .iter()
            .any(|w| w.contains("exactly one repos")));

        let entries = core_db
            .list_knowledge_entries(None, None, None, 10)
            .unwrap();
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.scope, "app");
        assert_eq!(entry.scope_id.as_deref(), Some("billing-api"));
        assert_eq!(entry.trust_tier, "advisory");
        assert_eq!(entry.authority_level, "workaround");
        assert!(entry.trigger_traits.is_empty());
        assert_eq!(
            entry.expires_at,
            Some(parse_date_ms("2026-12-10").unwrap() + WORKAROUND_TTL_MS)
        );
    }

    #[test]
    fn metadata_only_edit_counts_as_skipped_manual_override() {
        let dir = tempdir().unwrap();
        let lessons = dir.path().join("lessons.md");
        std::fs::write(
            &lessons,
            "- Meta lesson (seen: 1, last: 2026-12-01, verified: t1)\n",
        )
        .unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        sync_ledger(&core_db, &index_db, dir.path(), 1_000).unwrap();
        let original = core_db
            .list_knowledge_entries(None, None, None, 10)
            .unwrap()
            .remove(0);
        assert!(core_db.delete_knowledge_entry(&original.id, true).unwrap());
        let locked = NewKnowledgeEntryInput {
            id: original.id.clone(),
            scope: original.scope.clone(),
            scope_id: original.scope_id.clone(),
            kind: original.kind.clone(),
            status: original.status.clone(),
            trust_tier: original.trust_tier.clone(),
            title: "HUMAN OVERRIDE".into(),
            body: original.body.clone(),
            applies_when: None,
            failure_boundary: None,
            provenance_json: original.provenance_json.clone(),
            evidence_status: original.evidence_status.clone(),
            evidence_ref: original.evidence_ref.clone(),
            conflict_with: None,
            manual_override: true,
            expires_at: original.expires_at,
            now_ms: 1_000,
            source_file: original.source_file.clone(),
            source_hash: original.source_hash.clone(),
            trigger_traits: original.trigger_traits.clone(),
            authority_level: original.authority_level.clone(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: original.last_verified_at,
            material_facts: Vec::new(),
            narrowing_clauses: Vec::new(),
        };
        core_db.insert_knowledge_entry(&locked).unwrap();

        std::fs::write(
            &lessons,
            "- Meta lesson (seen: 2, last: 2026-12-02, verified: t1)\n",
        )
        .unwrap();
        let report = sync_ledger(&core_db, &index_db, dir.path(), 2_000).unwrap();
        assert_eq!(report.entries_skipped_manual_override, 1);
        let after = core_db.get_knowledge_entry(&original.id).unwrap().unwrap();
        assert_eq!(after.title, "HUMAN OVERRIDE");
        assert!(after.manual_override);
    }

    #[test]
    fn locked_write_does_not_sweep_unrelated_staged_files() {
        let dir = tempdir().unwrap();
        let ledger = dir.path();
        init_git(ledger);
        std::fs::write(ledger.join("lessons.md"), "# Lessons\n\n").unwrap();
        std::fs::write(ledger.join("other.md"), "v1\n").unwrap();
        git(ledger, &["add", "-A"]);
        git(ledger, &["commit", "-m", "init"]);
        std::fs::write(ledger.join("other.md"), "v2\n").unwrap();
        git(ledger, &["add", "other.md"]);

        let self_writes = SelfWriteRegistry::new();
        let receipt = append_lesson_locked(
            ledger,
            &self_writes,
            "Committed alone",
            "seen: 1, last: 2026-12-21",
            "orca: add lesson",
        )
        .unwrap();
        assert!(receipt.commit_sha.is_some());

        let names = git_output(ledger, &["show", "--name-only", "--pretty=", "HEAD"]);
        assert!(names.lines().any(|line| line.trim() == "lessons.md"));
        assert!(!names.lines().any(|line| line.trim() == "other.md"));
        let staged = git_output(ledger, &["diff", "--cached", "--name-only"]);
        assert!(staged.lines().any(|line| line.trim() == "other.md"));
    }

    #[test]
    fn write_atomic_cleans_temp_file_when_rename_fails() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir_all(&target).unwrap();
        let err = write_atomic(&target, "x").unwrap_err();
        assert!(err.contains("rename"), "err: {err}");
        let leaked: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".target.tmp."))
            .collect();
        assert!(leaked.is_empty(), "leaked: {leaked:?}");
    }

    #[test]
    fn watcher_syncs_external_ledger_edits_into_db_and_fts() {
        let dir = tempdir().unwrap();
        let ledger = dir.path().join("ledger");
        std::fs::create_dir_all(&ledger).unwrap();
        std::fs::write(
            ledger.join("lessons.md"),
            "- First ledger lesson (seen: 1, last: 2026-12-01, verified: t1)\n",
        )
        .unwrap();
        let core_path = dir.path().join("orca-core.db");
        let index_path = dir.path().join("orca-index.db");
        CoreDb::open(&core_path).unwrap();
        IndexDb::open(&index_path).unwrap();

        let self_writes = Arc::new(SelfWriteRegistry::new());
        assert!(start_ledger_watcher(
            ledger.clone(),
            core_path.clone(),
            index_path.clone(),
            Arc::clone(&self_writes),
        ));

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let core = CoreDb::open(&core_path).unwrap();
            if core
                .list_knowledge_entries(None, None, None, 100)
                .map(|rows| rows.iter().any(|r| r.title.contains("First ledger")))
                .unwrap_or(false)
            {
                break;
            }
            assert!(Instant::now() < deadline, "initial ledger sync timed out");
            std::thread::sleep(Duration::from_millis(100));
        }

        std::fs::write(
            ledger.join("lessons.md"),
            "- First ledger lesson (seen: 1, last: 2026-12-01, verified: t1)\n- Second watcher lesson (seen: 1, last: 2026-12-02, verified: t2)\n",
        )
        .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let core = CoreDb::open(&core_path).unwrap();
            let index = IndexDb::open(&index_path).unwrap();
            let has_second = core
                .list_knowledge_entries(None, None, None, 100)
                .map(|rows| rows.iter().any(|r| r.title.contains("Second watcher")))
                .unwrap_or(false);
            if has_second {
                let hits = index
                    .search_knowledge_fts_terms("watcher lesson", true, 10)
                    .unwrap();
                if hits.iter().any(|h| h.title.contains("Second watcher")) {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "watcher sync timed out");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn retire_to_rule_preserves_id_and_rejects_workaround_pin_and_traversal() {
        let dir = tempdir().unwrap();
        let ledger = dir.path();
        std::fs::write(
            ledger.join("lessons.md"),
            "# Lessons\n\n- Ban TLS bypass (seen: 2, last: 2026-12-01, verified: pr1)\n- [workaround] Temp timeout (seen: 1, last: 2026-12-01, repos: billing-api)\n",
        )
        .unwrap();
        let self_writes = SelfWriteRegistry::new();

        // Workaround cannot be pinned.
        let err = pin_lesson_locked(
            ledger,
            &self_writes,
            "[workaround] Temp timeout",
            "orca: invalid pin",
        )
        .unwrap_err();
        assert!(err.contains("cannot be pinned"), "err: {err}");

        // Path traversal is ignored.
        let traversal = retire_ledger_entry_locked(
            ledger,
            &self_writes,
            Some("decisions/../../outside.md"),
            "ignored",
            None,
            "orca: invalid retire",
        )
        .unwrap();
        assert!(traversal.is_none());

        // Retiring a lesson to a deterministic rule preserves its kn-ldg-* ID.
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        sync_ledger(&core_db, &index_db, ledger, 1_000).unwrap();
        let before = core_db
            .list_knowledge_entries(None, None, None, 100)
            .unwrap()
            .into_iter()
            .find(|e| e.body == "Ban TLS bypass")
            .unwrap();
        core_db
            .record_knowledge_citation(&before.id, "billing-api", 1_500)
            .unwrap();

        retire_ledger_entry_locked(
            ledger,
            &self_writes,
            Some("lessons.md"),
            "Ban TLS bypass",
            Some("rule:ast-grep/no-tls-bypass"),
            "orca: graduate lesson",
        )
        .unwrap()
        .unwrap();
        let content = std::fs::read_to_string(ledger.join("lessons.md")).unwrap();
        assert!(content.contains("superseded_by: rule:ast-grep/no-tls-bypass"));

        sync_ledger(&core_db, &index_db, ledger, 2_000).unwrap();
        let after = core_db.get_knowledge_entry(&before.id).unwrap().unwrap();
        assert_eq!(after.status, "retired");
        assert_eq!(after.citation_count, 1);
        assert_eq!(
            after.superseded_by.as_deref(),
            Some("rule:ast-grep/no-tls-bypass")
        );
    }

    #[test]
    fn env_rule_write_and_sync_round_trip_sets_env_scope_id() {
        let dir = tempdir().unwrap();
        let ledger = dir.path();
        ensure_ledger_bootstrapped(ledger).unwrap();
        let self_writes = SelfWriteRegistry::default();
        let target = write_env_rule_to_ledger(
            ledger,
            &self_writes,
            "env:Corp",
            "TLS proxy",
            "Use corporate CA bundle for npm and pip",
        )
        .unwrap();
        assert!(target.ends_with(Path::new("envs").join("corp.md")));
        // Duplicate append is idempotent.
        write_env_rule_to_ledger(
            ledger,
            &self_writes,
            "corp",
            "TLS proxy",
            "Use corporate CA bundle for npm and pip",
        )
        .unwrap();
        let raw = std::fs::read_to_string(&target).unwrap();
        assert_eq!(raw.matches("corporate CA bundle").count(), 1);

        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        sync_ledger(&core_db, &index_db, ledger, 5_000).unwrap();

        let personal = core_db.list_global_personal_entries(Some("active"), 50).unwrap();
        assert!(!personal.iter().any(|e| e.body.contains("corporate CA bundle")));

        let all = core_db.list_knowledge_entries(Some("global"), None, Some("active"), 50).unwrap();
        let env_entry = all
            .into_iter()
            .find(|e| e.body.contains("corporate CA bundle"))
            .expect("env entry must sync into knowledge_entries");
        assert_eq!(env_entry.scope, "global");
        assert_eq!(env_entry.scope_id.as_deref(), Some("env:corp"));
        assert_eq!(env_entry.kind, "ruling");
        assert_eq!(env_entry.authority_level, "stack_rule");
        assert!(env_entry.trigger_traits.contains(&"axis:env".to_string()));
        assert!(env_entry.trigger_traits.contains(&"env:corp".to_string()));
    }
}
