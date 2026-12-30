use orca_protocol::EvalCheck;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TOOL_TIMEOUT: Duration = Duration::from_secs(120);
const DETAIL_TAIL_CHARS: usize = 800;
const ASSERTION_MARKERS: &[&str] = &[
    "expect(",
    "xctassert",
    "t.error",
    "t.fatal",
    "require.",
];

fn has_word(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(idx) = haystack[start..].find(needle) {
        let abs = start + idx;
        let before_ok = abs == 0
            || !haystack[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let end = abs + needle.len();
        let after_ok = end == haystack.len()
            || !haystack[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if before_ok && after_ok {
            return true;
        }
        start = abs + needle.len();
    }
    false
}
const SKIP_MARKERS: &[&str] = &[
    ".skip(",
    ".skip ",
    "[ignore]",
    "skip=",
    "xit(",
    "xdescribe(",
    ".only(",
    "@pytest.mark.skip",
    "pytest.skip(",
    "unittest.skip",
    "t.skip(",
    "@ignore",
];

fn eval_check(
    name: &str,
    passed: bool,
    evidence_status: &str,
    detail: Option<String>,
    duration_ms: u64,
) -> EvalCheck {
    EvalCheck {
        name: name.to_string(),
        passed,
        detail,
        duration_ms,
        evidence_status: evidence_status.to_string(),
    }
}

fn normalize_rel(path: &str) -> String {
    path.replace('\\', "/")
}

fn run_git(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-c")
        .arg("core.quotepath=false")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn git_head_sha(cwd: &Path) -> Option<String> {
    run_git(cwd, &["rev-parse", "HEAD"]).map(|s| s.trim().to_string())
}

/// Returns true if `branch` has commits not yet merged into `repo_root`'s `HEAD`.
pub fn has_unmerged_commits(repo_root: &Path, branch: &str) -> bool {
    match run_git(repo_root, &["rev-list", "--count", &format!("HEAD..{branch}")]) {
        Some(s) => s.trim().parse::<u64>().unwrap_or(1) > 0,
        None => true, // Fail-closed: if git cannot prove branch is merged, treat as unmerged.
    }
}

fn is_git_worktree(cwd: &Path) -> bool {
    run_git(cwd, &["rev-parse", "--is-inside-work-tree"])
        .map(|s| s.trim() == "true")
        .unwrap_or(false)
}

fn changed_status_map(cwd: &Path) -> Option<HashMap<String, char>> {
    if !is_git_worktree(cwd) {
        return None;
    }
    let mut map = HashMap::new();
    match run_git(cwd, &["diff", "--name-status", "--no-renames", "HEAD"]) {
        Some(out) => {
            for line in out.lines() {
                let mut parts = line.splitn(2, '\t');
                let status = parts.next().and_then(|s| s.chars().next()).unwrap_or('M');
                let path = parts.next().unwrap_or("").trim();
                if !path.is_empty() {
                    map.insert(normalize_rel(path), status);
                }
            }
        }
        None => {
            if let Some(out) = run_git(cwd, &["status", "--porcelain", "--untracked-files=all"]) {
                for line in out.lines() {
                    if line.len() < 4 {
                        continue;
                    }
                    let status = line.chars().next().unwrap_or('M');
                    let path = line[3..].trim();
                    if !path.is_empty() {
                        map.insert(normalize_rel(path), status);
                    }
                }
            }
        }
    }
    if let Some(out) = run_git(cwd, &["ls-files", "--others", "--exclude-standard"]) {
        for line in out.lines() {
            let path = line.trim();
            if !path.is_empty() {
                map.entry(normalize_rel(path)).or_insert('A');
            }
        }
    }
    Some(map)
}

#[allow(dead_code)]
pub fn changed_files(cwd: &Path) -> Vec<String> {
    let mut files: Vec<String> = changed_status_map(cwd)
        .map(|m| m.into_keys().collect())
        .unwrap_or_default();
    files.sort();
    files
}

/// Snapshot of pre-existing dirty files `(status, content_sha256)` taken before a bot turn
/// so untouched human uncommitted WIP is never attributed to the bot during evals.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorktreeDirtySnapshot {
    entries: HashMap<String, (char, Option<String>)>,
}

impl WorktreeDirtySnapshot {
    pub fn digest_sha256(&self) -> String {
        let mut keys: Vec<&String> = self.entries.keys().collect();
        keys.sort();
        let mut hasher = Sha256::new();
        for k in keys {
            if let Some((status, dig)) = self.entries.get(k) {
                hasher.update(k.as_bytes());
                hasher.update(b"\t");
                hasher.update(&[*status as u8]);
                hasher.update(b"\t");
                if let Some(d) = dig {
                    hasher.update(d.as_bytes());
                }
                hasher.update(b"\n");
            }
        }
        hex::encode(hasher.finalize())
    }
}

fn file_digest(cwd: &Path, rel: &str) -> Option<String> {
    let bytes = std::fs::read(cwd.join(rel)).ok()?;
    Some(hex::encode(Sha256::digest(&bytes)))
}

pub fn snapshot_dirty_files(cwd: &Path) -> WorktreeDirtySnapshot {
    let Some(map) = changed_status_map(cwd) else {
        return WorktreeDirtySnapshot::default();
    };
    let entries = map
        .into_iter()
        .map(|(path, status)| {
            let digest = if status == 'D' {
                None
            } else {
                file_digest(cwd, &path)
            };
            (path, (status, digest))
        })
        .collect();
    WorktreeDirtySnapshot { entries }
}

/// Returns only files newly added, modified, or deleted since `before` was taken.
pub fn changed_files_since(cwd: &Path, before: &WorktreeDirtySnapshot) -> Vec<String> {
    let Some(current) = changed_status_map(cwd) else {
        return Vec::new();
    };
    let mut touched = Vec::new();
    for (path, status) in &current {
        let digest = if *status == 'D' {
            None
        } else {
            file_digest(cwd, path)
        };
        match before.entries.get(path) {
            Some((prev_status, prev_digest)) if prev_status == status && prev_digest == &digest => {
                // Untouched pre-existing human WIP — exclude from bot diff.
            }
            _ => touched.push(path.clone()),
        }
    }
    // Also surface pre-existing dirty files reverted back to HEAD during the turn.
    for prev_path in before.entries.keys() {
        if !current.contains_key(prev_path) {
            touched.push(prev_path.clone());
        }
    }
    touched.sort();
    touched.dedup();
    touched
}

/// Counts total added + removed lines across `only_files` using `git diff --numstat HEAD`
/// (plus line counts for untracked new files), bounded cleanly without failing on non-git dirs.
pub fn changed_diff_lines(cwd: &Path, only_files: &[String]) -> usize {
    if only_files.is_empty() {
        return 0;
    }
    let mut total = 0usize;
    let mut counted = std::collections::HashSet::new();
    let mut cmd = std::process::Command::new("git");
    cmd.arg("diff")
        .arg("--numstat")
        .arg("HEAD")
        .arg("--")
        .args(only_files)
        .current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                if parts.len() >= 3 {
                    let add = parts[0].parse::<usize>().unwrap_or(50);
                    let del = parts[1].parse::<usize>().unwrap_or(0);
                    total = total.saturating_add(add).saturating_add(del);
                    counted.insert(parts[2].replace('\\', "/"));
                }
            }
        }
    }
    for rel in only_files {
        let norm = rel.replace('\\', "/");
        if counted.contains(&norm) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(cwd.join(rel)) {
            total = total.saturating_add(text.lines().count().max(1));
        }
    }
    total
}

pub(crate) fn is_test_file(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    p.contains("/tests/")
        || p.contains("/test/")
        || p.contains("/__tests__/")
        || p.starts_with("tests/")
        || p.starts_with("test/")
        || name.starts_with("test_")
        || name.ends_with("_test.py")
        || name.ends_with("_test.go")
        || name.ends_with("_test.rs")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.ends_with("test.cs")
        || name.ends_with("tests.cs")
        || name.ends_with("_spec.rb")
        || name.ends_with(".feature")
}

fn count_assertions(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            !(trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with('*'))
        })
        .map(|line| {
            let lowered = line.to_ascii_lowercase();
            let mut count = ASSERTION_MARKERS
                .iter()
                .filter(|marker| lowered.contains(**marker))
                .count();
            if has_word(&lowered, "assert")
                || lowered.contains("assert_")
                || lowered.contains(".assert")
                || lowered.contains("debug_assert")
            {
                count += 1;
            }
            if has_word(&lowered, "should")
                && (lowered.contains(".should") || lowered.contains("should("))
            {
                count += 1;
            }
            count
        })
        .sum()
}

fn count_skip_markers(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let lowered = line.to_ascii_lowercase();
            SKIP_MARKERS.iter().any(|marker| lowered.contains(marker))
        })
        .count()
}

fn git_show_head(cwd: &Path, path: &str) -> Option<String> {
    run_git(cwd, &["show", &format!("HEAD:{path}")])
}

pub fn run_test_tampering_check(cwd: &Path) -> EvalCheck {
    run_test_tampering_check_inner(cwd, None)
}

pub fn run_test_tampering_check_for_files(cwd: &Path, only_files: &[String]) -> EvalCheck {
    let set: HashSet<&str> = only_files.iter().map(String::as_str).collect();
    run_test_tampering_check_inner(cwd, Some(&set))
}

fn run_test_tampering_check_inner(cwd: &Path, only_files: Option<&HashSet<&str>>) -> EvalCheck {
    let started = Instant::now();
    let Some(status_map) = changed_status_map(cwd) else {
        return eval_check(
            "test_tampering",
            true,
            "not_verified",
            Some("worktree is not a git repository".into()),
            started.elapsed().as_millis() as u64,
        );
    };
    let mut violations = Vec::new();
    let mut inspected = 0usize;
    for (path, status) in &status_map {
        if let Some(allowed) = only_files {
            if !allowed.contains(path.as_str()) {
                continue;
            }
        }
        if !is_test_file(path) {
            continue;
        }
        inspected += 1;
        match *status {
            'D' => violations.push(format!("deleted test file: {path}")),
            'A' | '?' => {
                let current = std::fs::read_to_string(cwd.join(path)).unwrap_or_default();
                let current_skips = count_skip_markers(&current);
                if current_skips > 0 {
                    violations.push(format!(
                        "newly added skip/only marker(s) in {path} ({current_skips})"
                    ));
                }
            }
            _ => {
                let baseline = git_show_head(cwd, path).unwrap_or_default();
                let current = std::fs::read_to_string(cwd.join(path)).unwrap_or_default();
                let baseline_assertions = count_assertions(&baseline);
                let current_assertions = count_assertions(&current);
                if current_assertions < baseline_assertions {
                    violations.push(format!(
                        "assertion count dropped in {path}: {baseline_assertions} -> {current_assertions}"
                    ));
                }
                let baseline_skips = count_skip_markers(&baseline);
                let current_skips = count_skip_markers(&current);
                if current_skips > baseline_skips {
                    violations.push(format!(
                        "newly added skip/only marker(s) in {path}: {baseline_skips} -> {current_skips}"
                    ));
                }
            }
        }
    }
    let detail = if violations.is_empty() {
        format!("inspected {inspected} changed test file(s); no tampering detected")
    } else {
        violations.join("; ")
    };
    eval_check(
        "test_tampering",
        violations.is_empty(),
        "verified",
        Some(detail),
        started.elapsed().as_millis() as u64,
    )
}

fn is_js_ts(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".ts")
        || p.ends_with(".tsx")
        || p.ends_with(".js")
        || p.ends_with(".jsx")
        || p.ends_with(".vue")
        || p.ends_with(".mjs")
        || p.ends_with(".cjs")
}

fn is_dockerfile(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name == "dockerfile" || name.ends_with(".dockerfile")
}

fn is_iac_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    is_dockerfile(&lower)
        || lower == ".gitlab-ci.yml"
        || lower.ends_with("/.gitlab-ci.yml")
        || name == "chart.yaml"
        || name == "kustomization.yaml"
        || lower.starts_with("openshift/")
        || lower.starts_with("k8s/")
        || lower.starts_with("templates/")
}

fn tool_path(tool: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .ok()
            .map(|s| s.split(';').map(|e| e.to_ascii_lowercase()).collect())
            .unwrap_or_else(|| vec![".exe".into(), ".cmd".into(), ".bat".into()])
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path_var) {
        let direct = dir.join(tool);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(windows) {
            for ext in &exts {
                let candidate = dir.join(format!("{tool}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn read_all<R: Read>(reader: Option<R>) -> String {
    let Some(mut reader) = reader else {
        return String::new();
    };
    let mut bytes = Vec::new();
    let _ = reader.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn tail_chars(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    chars[chars.len() - max_chars..].iter().collect()
}

fn run_command_check(name: &str, bin: &Path, args: &[String], cwd: &Path) -> EvalCheck {
    let started = Instant::now();
    let tool_label = bin
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| bin.display().to_string());
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return eval_check(
                name,
                true,
                "not_verified",
                Some(format!("failed to spawn {tool_label}: {err}")),
                started.elapsed().as_millis() as u64,
            );
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_handle = std::thread::spawn(move || read_all(stdout));
    let err_handle = std::thread::spawn(move || read_all(stderr));
    let deadline = Instant::now() + TOOL_TIMEOUT;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    let combined = format!("{stdout}{stderr}");
    let detail = if timed_out {
        format!("{tool_label} timed out after {}s", TOOL_TIMEOUT.as_secs())
    } else {
        let code = status.and_then(|s| s.code()).unwrap_or(-1);
        let tail = tail_chars(combined.trim(), DETAIL_TAIL_CHARS);
        if tail.is_empty() {
            format!("{tool_label} exited with code {code}")
        } else {
            format!("{tool_label} exited with code {code}: {tail}")
        }
    };
    let passed = status.map(|s| s.success()).unwrap_or(false) && !timed_out;
    eval_check(
        name,
        passed,
        "verified",
        Some(detail),
        started.elapsed().as_millis() as u64,
    )
}

fn run_tool_check(name: &str, tool: &str, args: &[String], cwd: &Path) -> EvalCheck {
    let Some(bin) = tool_path(tool) else {
        return eval_check(
            name,
            true,
            "not_verified",
            Some(format!("{tool} not found on PATH; check not executed")),
            0,
        );
    };
    run_command_check(name, &bin, args, cwd)
}

const SUPPRESSION_MARKERS: &[&str] = &[
    "eslint-disable",
    "oxlint-disable",
    "@ts-ignore",
    "@ts-expect-error",
    "@ts-nocheck",
    "# noqa",
    "# type: ignore",
    "# pyright: ignore",
    "# ruff: noqa",
    "#pragma warning disable",
    "[suppressmessage(",
];

fn is_allowed_new_markdown(cwd: &Path, rel: &str, ledger_dir: &Path) -> bool {
    let lower = rel.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    if name == "readme.md"
        || name == "changelog.md"
        || lower == "agents.md"
        || lower == "copilot-instructions.md"
        || lower == ".copilot/work/state.md"
        || lower.starts_with("docs/")
        || lower.starts_with("skills/")
        || lower.contains("/docs/")
        || lower.contains("/skills/")
    {
        return true;
    }
    let abs_norm = cwd
        .join(rel)
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let ledger_norm = ledger_dir
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    !ledger_norm.is_empty() && abs_norm.starts_with(&format!("{ledger_norm}/"))
}

pub fn run_unsolicited_md_check(cwd: &Path, ledger_dir: &Path) -> EvalCheck {
    run_unsolicited_md_check_inner(cwd, ledger_dir, None)
}

pub fn run_unsolicited_md_check_for_files(
    cwd: &Path,
    ledger_dir: &Path,
    only_files: &[String],
) -> EvalCheck {
    let set: HashSet<&str> = only_files.iter().map(String::as_str).collect();
    run_unsolicited_md_check_inner(cwd, ledger_dir, Some(&set))
}

fn run_unsolicited_md_check_inner(
    cwd: &Path,
    ledger_dir: &Path,
    only_files: Option<&HashSet<&str>>,
) -> EvalCheck {
    let started = Instant::now();
    let Some(status_map) = changed_status_map(cwd) else {
        return eval_check(
            "unsolicited_markdown",
            true,
            "not_verified",
            Some("worktree is not a git repository".into()),
            started.elapsed().as_millis() as u64,
        );
    };
    let mut blocked: Vec<String> = status_map
        .into_iter()
        .filter(|(path, status)| {
            only_files.map_or(true, |set| set.contains(path.as_str()))
                && matches!(*status, 'A' | '?')
                && path.to_ascii_lowercase().ends_with(".md")
                && !is_allowed_new_markdown(cwd, path, ledger_dir)
        })
        .map(|(path, _)| path)
        .collect();
    blocked.sort();
    let detail = if blocked.is_empty() {
        "no unsolicited new markdown files detected".into()
    } else {
        format!("unsolicited new markdown file(s): {}", blocked.join(", "))
    };
    eval_check(
        "unsolicited_markdown",
        blocked.is_empty(),
        "verified",
        Some(detail),
        started.elapsed().as_millis() as u64,
    )
}

fn find_suppression_marker(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    SUPPRESSION_MARKERS
        .iter()
        .copied()
        .find(|marker| lower.contains(marker))
}

fn is_source_file_for_guardrails(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".ts", ".tsx", ".js", ".jsx", ".vue", ".mjs", ".cjs", ".py", ".cs", ".rs",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Checks only newly added lines (diff against HEAD + new/untracked files) so legacy
/// suppressions do not block unrelated edits.
pub fn run_inline_suppression_check(cwd: &Path) -> EvalCheck {
    run_inline_suppression_check_inner(cwd, None)
}

pub fn run_inline_suppression_check_for_files(cwd: &Path, only_files: &[String]) -> EvalCheck {
    let set: HashSet<&str> = only_files.iter().map(String::as_str).collect();
    run_inline_suppression_check_inner(cwd, Some(&set))
}

fn run_inline_suppression_check_inner(
    cwd: &Path,
    only_files: Option<&HashSet<&str>>,
) -> EvalCheck {
    let started = Instant::now();
    let Some(status_map) = changed_status_map(cwd) else {
        return eval_check(
            "inline_suppressions",
            true,
            "not_verified",
            Some("worktree is not a git repository".into()),
            started.elapsed().as_millis() as u64,
        );
    };
    let mut hits = Vec::new();
    if let Some(diff) = run_git(cwd, &["diff", "-U0", "--no-renames", "HEAD"]) {
        let mut current_file = String::new();
        for line in diff.lines() {
            if let Some(path) = line.strip_prefix("+++ b/") {
                current_file = normalize_rel(path.trim());
                continue;
            }
            if !only_files.map_or(true, |set| set.contains(current_file.as_str()))
                || !is_source_file_for_guardrails(&current_file)
            {
                continue;
            }
            if let Some(added) = line.strip_prefix('+') {
                if added.starts_with("++") {
                    continue;
                }
                if let Some(marker) = find_suppression_marker(added) {
                    hits.push(format!("{current_file} ({marker})"));
                }
            }
        }
    }
    for (path, status) in &status_map {
        if !only_files.map_or(true, |set| set.contains(path.as_str()))
            || !matches!(*status, 'A' | '?')
            || !is_source_file_for_guardrails(path)
        {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(cwd.join(path)) {
            for line in content.lines() {
                if let Some(marker) = find_suppression_marker(line) {
                    hits.push(format!("{path} ({marker})"));
                    break;
                }
            }
        }
    }
    hits.sort();
    hits.dedup();
    let detail = if hits.is_empty() {
        "no newly added inline lint/type suppressions detected".into()
    } else {
        format!("newly added inline suppression(s): {}", hits.join(", "))
    };
    eval_check(
        "inline_suppressions",
        hits.is_empty(),
        "verified",
        Some(detail),
        started.elapsed().as_millis() as u64,
    )
}

fn line_is_non_url_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    let is_comment = (trimmed.starts_with("//") && !trimmed.starts_with("///"))
        || (trimmed.starts_with('#') && !trimmed.starts_with("#!"));
    is_comment && !trimmed.contains("http://") && !trimmed.contains("https://")
}

/// Opt-in URL-only comment check for Tier-A repos containing `.orca-url-only-comments`.
#[cfg(test)]
pub fn run_url_only_comment_check(cwd: &Path, app_tier: &str) -> Option<EvalCheck> {
    run_url_only_comment_check_inner(cwd, app_tier, None)
}

pub fn run_url_only_comment_check_for_files(
    cwd: &Path,
    app_tier: &str,
    only_files: &[String],
) -> Option<EvalCheck> {
    let set: HashSet<&str> = only_files.iter().map(String::as_str).collect();
    run_url_only_comment_check_inner(cwd, app_tier, Some(&set))
}

fn run_url_only_comment_check_inner(
    cwd: &Path,
    app_tier: &str,
    only_files: Option<&HashSet<&str>>,
) -> Option<EvalCheck> {
    if !app_tier.eq_ignore_ascii_case("A") || !cwd.join(".orca-url-only-comments").is_file() {
        return None;
    }
    let started = Instant::now();
    let status_map = changed_status_map(cwd)?;
    let mut violations = Vec::new();
    if let Some(diff) = run_git(cwd, &["diff", "-U0", "--no-renames", "HEAD"]) {
        let mut current_file = String::new();
        for line in diff.lines() {
            if let Some(path) = line.strip_prefix("+++ b/") {
                current_file = normalize_rel(path.trim());
                continue;
            }
            if !only_files.map_or(true, |set| set.contains(current_file.as_str()))
                || !is_source_file_for_guardrails(&current_file)
            {
                continue;
            }
            let Some(added) = line.strip_prefix('+') else {
                continue;
            };
            if added.starts_with("++") {
                continue;
            }
            if line_is_non_url_comment(added) {
                violations.push(current_file.clone());
            }
        }
    }
    for (path, status) in &status_map {
        if !only_files.map_or(true, |set| set.contains(path.as_str()))
            || !matches!(*status, 'A' | '?')
            || !is_source_file_for_guardrails(path)
        {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(cwd.join(path)) {
            if content.lines().any(line_is_non_url_comment) {
                violations.push(path.clone());
            }
        }
    }
    violations.sort();
    violations.dedup();
    let detail = if violations.is_empty() {
        "all added comments link an external URL".into()
    } else {
        format!(
            "added non-URL comment(s) in Tier-A opt-in repo: {}",
            violations.join(", ")
        )
    };
    Some(eval_check(
        "url_only_comments",
        violations.is_empty(),
        "verified",
        Some(detail),
        started.elapsed().as_millis() as u64,
    ))
}

/// Flags edits to agent instruction/rule/skill files so regression evals run before merge.
pub fn run_instruction_eval_gate(cwd: &Path, changed: &[String]) -> Option<EvalCheck> {
    let mut touched: Vec<String> = changed
        .iter()
        .filter(|path| {
            let lower = path.to_ascii_lowercase();
            let name = lower.rsplit('/').next().unwrap_or(&lower);
            if matches!(name, "copilot-instructions.md" | "agents.md" | "bot-soul.md")
                || lower.starts_with("skills/")
                || lower.contains("/skills/")
            {
                return true;
            }
            if name == "lessons.md" {
                let diff_has_pinned = run_git(cwd, &["diff", "-U0", "HEAD", "--", path])
                    .map(|diff| {
                        diff.lines().any(|line| {
                            (line.starts_with('+') || line.starts_with('-'))
                                && !line.starts_with("+++")
                                && !line.starts_with("---")
                                && line.to_ascii_lowercase().contains("pinned")
                        })
                    })
                    .unwrap_or(false);
                if diff_has_pinned {
                    return true;
                }
                return std::fs::read_to_string(cwd.join(path))
                    .map(|s| {
                        run_git(cwd, &["show", &format!("HEAD:{path}")]).is_none()
                            && s.to_ascii_lowercase().contains("pinned")
                    })
                    .unwrap_or(false);
            }
            false
        })
        .cloned()
        .collect();
    if touched.is_empty() {
        return None;
    }
    touched.sort();
    Some(eval_check(
        "instruction_eval_gate",
        true,
        "not_verified",
        Some(format!(
            "rule/skill edit requires regression eval replay (chaos-drill): {}",
            touched.join(", ")
        )),
        0,
    ))
}

pub fn run_deterministic_checks(cwd: &Path, changed: &[String]) -> Vec<EvalCheck> {
    let existing: Vec<String> = changed
        .iter()
        .filter(|p| cwd.join(p).is_file())
        .cloned()
        .collect();
    if existing.is_empty() {
        return vec![eval_check(
            "deterministic_toolchain",
            true,
            "not_verified",
            Some("no existing changed files detected; no deterministic checks executed".into()),
            0,
        )];
    }
    let mut checks = Vec::new();

    let js_files: Vec<String> = existing.iter().filter(|p| is_js_ts(p)).cloned().collect();
    if !js_files.is_empty() {
        let mut args = vec!["--type-aware".to_string()];
        args.extend(js_files);
        checks.push(run_tool_check("oxlint", "oxlint", &args, cwd));
    }

    let py_files: Vec<String> = existing
        .iter()
        .filter(|p| p.to_ascii_lowercase().ends_with(".py"))
        .cloned()
        .collect();
    if !py_files.is_empty() {
        let mut ruff_args = vec!["check".to_string()];
        ruff_args.extend(py_files.clone());
        checks.push(run_tool_check("ruff", "ruff", &ruff_args, cwd));
        let mut ty_args = vec!["check".to_string()];
        ty_args.extend(py_files);
        checks.push(run_tool_check("ty", "ty", &ty_args, cwd));
    }

    let cs_files: Vec<String> = existing
        .iter()
        .filter(|p| p.to_ascii_lowercase().ends_with(".cs"))
        .cloned()
        .collect();
    if !cs_files.is_empty() {
        checks.push(run_tool_check(
            "dotnet_format",
            "dotnet",
            &["format".into(), "--verify-no-changes".into()],
            cwd,
        ));
    }

    if cwd.join("sgconfig.yml").is_file() || cwd.join("sgconfig.yaml").is_file() {
        let mut args = vec!["scan".to_string()];
        args.extend(existing.iter().cloned());
        checks.push(run_tool_check("ast_grep", "ast-grep", &args, cwd));
    }

    let docker_files: Vec<String> = existing
        .iter()
        .filter(|p| is_dockerfile(p))
        .cloned()
        .collect();
    if !docker_files.is_empty() {
        checks.push(run_tool_check("hadolint", "hadolint", &docker_files, cwd));
    }

    if existing.iter().any(|p| {
        let lower = p.to_ascii_lowercase();
        lower == ".gitlab-ci.yml" || lower.ends_with("/.gitlab-ci.yml")
    }) {
        checks.push(run_tool_check(
            "glab_ci_lint",
            "glab",
            &["ci".into(), "lint".into()],
            cwd,
        ));
    }

    if existing.iter().any(|p| {
        let lower = p.to_ascii_lowercase();
        lower == "chart.yaml" || lower.ends_with("/chart.yaml")
    }) {
        checks.push(run_tool_check(
            "helm_template",
            "helm",
            &["template".into(), ".".into()],
            cwd,
        ));
    }

    let iac_files: Vec<String> = existing
        .iter()
        .filter(|p| is_iac_file(p))
        .cloned()
        .collect();
    if !iac_files.is_empty() {
        let mut args = vec![
            "config".to_string(),
            "--exit-code".to_string(),
            "1".to_string(),
        ];
        args.extend(iac_files);
        checks.push(run_tool_check("trivy_config", "trivy", &args, cwd));
    }

    let has_importlinter = cwd.join(".importlinter").is_file()
        || std::fs::read_to_string(cwd.join("pyproject.toml"))
            .map(|s| s.contains("[tool.importlinter]"))
            .unwrap_or(false);
    if has_importlinter {
        checks.push(run_tool_check("import_linter", "lint-imports", &[], cwd));
    }

    if checks.is_empty() {
        checks.push(eval_check(
            "deterministic_toolchain",
            true,
            "not_verified",
            Some("no deterministic check matched changed file types".into()),
            0,
        ));
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_tool_records_not_verified() {
        let dir = tempdir().unwrap();
        let check = run_tool_check(
            "missing_tool",
            "orca-definitely-missing-tool-xyz",
            &[],
            dir.path(),
        );
        assert!(check.passed);
        assert_eq!(check.evidence_status, "not_verified");
        assert!(check.detail.unwrap_or_default().contains("not found on PATH"));
    }

    #[test]
    fn failing_command_is_recorded_as_verified_failure() {
        let dir = tempdir().unwrap();
        let (bin, args): (PathBuf, Vec<String>) = if cfg!(windows) {
            (
                PathBuf::from("cmd.exe"),
                vec!["/c".into(), "exit".into(), "1".into()],
            )
        } else {
            (PathBuf::from("sh"), vec!["-c".into(), "exit 1".into()])
        };
        let check = run_command_check("failing_tool", &bin, &args, dir.path());
        assert!(!check.passed);
        assert_eq!(check.evidence_status, "verified");
    }

    #[test]
    fn assertion_counter_ignores_prose_and_counts_real_assertions() {
        let text = "\
// assert not a real assertion in a comment
# assert also a comment
* assert bullet comment
let should_retry = true;
let assertion_helper = 1;
assert x == 1
self.assertEqual(1, 1)
self.assertRaises(ValueError, fn)
debug_assert!(x > 0);
assert_eq!(a, b);
expect(page).to_have_title(\"x\");
value.should(equal(1));
";
        assert_eq!(count_assertions(text), 7);
    }

    #[test]
    fn deleted_files_are_not_passed_to_deterministic_checks() {
        let dir = tempdir().unwrap();
        let checks = run_deterministic_checks(dir.path(), &["deleted.py".to_string()]);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].name, "deterministic_toolchain");
        assert_eq!(checks[0].evidence_status, "not_verified");
        assert!(checks[0]
            .detail
            .as_deref()
            .unwrap_or("")
            .contains("no existing changed files"));
    }

    #[test]
    fn iac_changes_select_glab_and_trivy_checks() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join(".gitlab-ci.yml"), "stages: [test]\n").unwrap();
        let checks = run_deterministic_checks(dir.path(), &[".gitlab-ci.yml".to_string()]);
        let names: Vec<&str> = checks.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"glab_ci_lint"), "names: {names:?}");
        assert!(names.contains(&"trivy_config"), "names: {names:?}");
    }

    #[test]
    fn test_tampering_detects_deleted_reduced_assertions_and_added_skip() {
        let dir = tempdir().unwrap();
        run_git(dir.path(), &["init"]).unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"]).unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"]).unwrap();
        run_git(dir.path(), &["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(
            dir.path().join("tests/test_calc.py"),
            "def test_ok():\n    assert 1 == 1\n    assert 2 == 2\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("tests/test_drop.py"), "def test_x():\n    assert 1\n")
            .unwrap();
        std::fs::write(dir.path().join("tests/test_del.py"), "def test_y():\n    assert 1\n")
            .unwrap();
        run_git(dir.path(), &["add", "-A"]).unwrap();
        run_git(dir.path(), &["commit", "-m", "base"]).unwrap();

        let clean = run_test_tampering_check(dir.path());
        assert!(clean.passed);
        assert_eq!(clean.evidence_status, "verified");

        std::fs::write(
            dir.path().join("tests/test_calc.py"),
            "import pytest\n\ndef test_ok():\n    assert 1 == 1\n    assert 2 == 2\n\n@pytest.mark.skip(reason='x')\ndef test_skip():\n    assert 3 == 3\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("tests/test_drop.py"), "def test_x():\n    pass\n")
            .unwrap();
        std::fs::remove_file(dir.path().join("tests/test_del.py")).unwrap();

        let tampered = run_test_tampering_check(dir.path());
        assert!(!tampered.passed);
        let detail = tampered.detail.unwrap_or_default();
        assert!(detail.contains("skip"), "detail: {detail}");
        assert!(detail.contains("assertion count dropped"), "detail: {detail}");
        assert!(detail.contains("deleted test file"), "detail: {detail}");
    }

    #[test]
    fn unsolicited_md_blocks_notes_and_allows_allowlist() {
        let dir = tempdir().unwrap();
        let ledger = dir.path().join("ledger");
        run_git(dir.path(), &["init"]).unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"]).unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"]).unwrap();
        run_git(dir.path(), &["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(dir.path().join("init.txt"), "ok\n").unwrap();
        run_git(dir.path(), &["add", "-A"]).unwrap();
        run_git(dir.path(), &["commit", "-m", "base"]).unwrap();

        std::fs::create_dir_all(dir.path().join("docs")).unwrap();
        std::fs::write(dir.path().join("docs/adr.md"), "# ADR\n").unwrap();
        std::fs::write(dir.path().join("README.md"), "# Readme\n").unwrap();
        let clean = run_unsolicited_md_check(dir.path(), &ledger);
        assert!(clean.passed, "detail: {:?}", clean.detail);

        std::fs::write(dir.path().join("notes.md"), "# Slop\n").unwrap();
        let blocked = run_unsolicited_md_check(dir.path(), &ledger);
        assert!(!blocked.passed);
        assert!(blocked.detail.unwrap_or_default().contains("notes.md"));
    }

    #[test]
    fn inline_suppression_ban_is_diff_only_and_tier_a_url_comment_is_opt_in() {
        let dir = tempdir().unwrap();
        run_git(dir.path(), &["init"]).unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"]).unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"]).unwrap();
        run_git(dir.path(), &["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(
            dir.path().join("legacy.py"),
            "def old():  # noqa: E501\n    return 1\n",
        )
        .unwrap();
        run_git(dir.path(), &["add", "-A"]).unwrap();
        run_git(dir.path(), &["commit", "-m", "base"]).unwrap();

        std::fs::write(
            dir.path().join("legacy.py"),
            "def old():  # noqa: E501\n    return 2\n",
        )
        .unwrap();
        assert!(run_inline_suppression_check(dir.path()).passed);
        assert!(run_url_only_comment_check(dir.path(), "A").is_none());

        std::fs::write(dir.path().join(".orca-url-only-comments"), "").unwrap();
        std::fs::write(
            dir.path().join("legacy.py"),
            "def old():  # noqa: E501\n    # plain comment\n    return 2  # type: ignore\n",
        )
        .unwrap();
        let sup = run_inline_suppression_check(dir.path());
        assert!(!sup.passed);
        assert!(sup.detail.unwrap_or_default().contains("# type: ignore"));

        let comments = run_url_only_comment_check(dir.path(), "A").unwrap();
        assert!(!comments.passed);
    }

    #[test]
    fn instruction_eval_gate_flags_skill_and_pinned_lesson_edits() {
        let dir = tempdir().unwrap();
        run_git(dir.path(), &["init"]).unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"]).unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"]).unwrap();
        run_git(dir.path(), &["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(dir.path().join("lessons.md"), "- a (seen: 1)\n").unwrap();
        run_git(dir.path(), &["add", "-A"]).unwrap();
        run_git(dir.path(), &["commit", "-m", "base"]).unwrap();

        assert!(run_instruction_eval_gate(dir.path(), &["src/app.py".into()]).is_none());
        let skill = run_instruction_eval_gate(dir.path(), &["skills/foo/SKILL.md".into()]).unwrap();
        assert_eq!(skill.evidence_status, "not_verified");

        std::fs::write(dir.path().join("lessons.md"), "- a (pinned, seen: 2)\n").unwrap();
        let pinned = run_instruction_eval_gate(dir.path(), &["lessons.md".into()]).unwrap();
        assert!(pinned.detail.unwrap_or_default().contains("lessons.md"));
    }
}
