use crate::git_ops::run_git;
use crate::{WorkspaceError, WorkspaceResult};
use orca_protocol::{GitBlameLine, GitRefEntry};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Component, Path};
use std::process::{Command, Stdio};

pub const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024; // 2 MiB

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFileStatus {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orig_path: Option<String>,
    pub index_status: String,
    pub worktree_status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatusReport {
    pub worktree_id: String,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<GitFileStatus>,
    pub unstaged: Vec<GitFileStatus>,
    pub untracked: Vec<String>,
    pub conflicted: Vec<GitFileStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub additions: u32,
    pub deletions: u32,
    pub is_binary: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffResult {
    pub files: Vec<GitDiffFile>,
    pub raw_unified: String,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_base_sha: Option<String>,
}

/// Validates that `rel` is a strictly worktree-contained relative path (no `..`, no absolute/prefix escapes, no symlink escape).
pub fn validate_contained_rel_path(worktree_path: &Path, rel: &str) -> WorkspaceResult<String> {
    if rel.is_empty() || rel.contains('\0') {
        return Err(WorkspaceError::Containment(
            "empty or NUL path rejected".into(),
        ));
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(WorkspaceError::Containment(format!(
            "absolute path rejected: {rel}"
        )));
    }
    // Reject Windows drive-letter paths even on non-Windows hosts.
    let bytes = rel.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(WorkspaceError::Containment(format!(
            "drive-prefixed path rejected: {rel}"
        )));
    }

    let p = Path::new(rel);
    if p.is_absolute() {
        return Err(WorkspaceError::Containment(format!(
            "absolute path rejected: {rel}"
        )));
    }
    for comp in p.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(WorkspaceError::Containment(format!(
                "path traversal component rejected: {rel}"
            )));
        }
    }

    if let Ok(canonical_root) = fs::canonicalize(worktree_path) {
        let candidate = canonical_root.join(p);
        if candidate.exists() {
            if let Ok(canonical_candidate) = fs::canonicalize(&candidate) {
                if !canonical_candidate.starts_with(&canonical_root) {
                    return Err(WorkspaceError::Containment(format!(
                        "path escapes worktree root: {rel}"
                    )));
                }
            }
        }
    }

    Ok(rel.replace('\\', "/"))
}

fn split_n_fields(s: &str, n: usize) -> Option<(Vec<&str>, &str)> {
    let mut fields = Vec::with_capacity(n);
    let mut rest = s;
    for _ in 0..n {
        let idx = rest.find(' ')?;
        fields.push(&rest[..idx]);
        rest = &rest[idx + 1..];
    }
    Some((fields, rest))
}

/// Parses `git status --porcelain=v2 --branch -z` output into a structured `GitStatusReport`.
pub fn parse_porcelain_v2_z(worktree_id: &str, raw: &[u8]) -> GitStatusReport {
    let mut report = GitStatusReport {
        worktree_id: worktree_id.to_string(),
        ..Default::default()
    };

    let mut iter = raw.split(|&b| b == 0).peekable();
    while let Some(entry_bytes) = iter.next() {
        if entry_bytes.is_empty() {
            continue;
        }
        let entry = String::from_utf8_lossy(entry_bytes);

        if let Some(rest) = entry.strip_prefix("# ") {
            if let Some(oid) = rest.strip_prefix("branch.oid ") {
                if oid != "(initial)" {
                    report.head_sha = Some(oid.to_string());
                }
            } else if let Some(head) = rest.strip_prefix("branch.head ") {
                if head != "(detached)" {
                    report.branch = Some(head.to_string());
                }
            } else if let Some(ab) = rest.strip_prefix("branch.ab ") {
                for tok in ab.split_whitespace() {
                    if let Some(a) = tok.strip_prefix('+') {
                        report.ahead = a.parse().unwrap_or(0);
                    } else if let Some(b) = tok.strip_prefix('-') {
                        report.behind = b.parse().unwrap_or(0);
                    }
                }
            }
        } else if let Some(path) = entry.strip_prefix("? ") {
            report.untracked.push(path.to_string());
        } else if entry.starts_with("! ") {
            // Ignored entry; skip.
        } else if entry.starts_with("1 ") {
            // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
            if let Some((fields, path)) = split_n_fields(&entry, 8) {
                let xy = fields[1];
                let mut chars = xy.chars();
                let x = chars.next().unwrap_or('.');
                let y = chars.next().unwrap_or('.');
                let status = GitFileStatus {
                    path: path.to_string(),
                    orig_path: None,
                    index_status: x.to_string(),
                    worktree_status: y.to_string(),
                };
                if x != '.' {
                    report.staged.push(status.clone());
                }
                if y != '.' {
                    report.unstaged.push(status);
                }
            }
        } else if entry.starts_with("2 ") {
            // 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\0<origPath>\0
            if let Some((fields, path)) = split_n_fields(&entry, 9) {
                let orig_path = iter
                    .next()
                    .map(|b| String::from_utf8_lossy(b).into_owned());
                let xy = fields[1];
                let mut chars = xy.chars();
                let x = chars.next().unwrap_or('.');
                let y = chars.next().unwrap_or('.');
                let status = GitFileStatus {
                    path: path.to_string(),
                    orig_path,
                    index_status: x.to_string(),
                    worktree_status: y.to_string(),
                };
                if x != '.' {
                    report.staged.push(status.clone());
                }
                if y != '.' {
                    report.unstaged.push(status);
                }
            }
        } else if entry.starts_with("u ") {
            // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
            if let Some((fields, path)) = split_n_fields(&entry, 10) {
                let xy = fields[1];
                let mut chars = xy.chars();
                let x = chars.next().unwrap_or('U');
                let y = chars.next().unwrap_or('U');
                report.conflicted.push(GitFileStatus {
                    path: path.to_string(),
                    orig_path: None,
                    index_status: x.to_string(),
                    worktree_status: y.to_string(),
                });
            }
        }
    }

    report
}

/// Runs `git --no-optional-locks status --porcelain=v2 --branch -z` in `worktree_path`.
pub fn git_status(worktree_id: &str, worktree_path: &Path) -> WorkspaceResult<GitStatusReport> {
    let mut cmd = Command::new("git");
    cmd.current_dir(worktree_path)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "status", "--porcelain=v2", "--branch", "-z"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(WorkspaceError::Git(format!("git status failed: {stderr}")));
    }
    Ok(parse_porcelain_v2_z(worktree_id, &output.stdout))
}

fn parse_diff_files(unified: &str) -> Vec<GitDiffFile> {
    let mut files: Vec<GitDiffFile> = Vec::new();
    let mut current: Option<GitDiffFile> = None;

    for line in unified.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(prev) = current.take() {
                files.push(prev);
            }
            // Extract `a/<old> b/<new>` best-effort; updated by `rename from`/`+++ b/` if present.
            let (old_p, new_p) = parse_diff_git_header(rest);
            let old_path = if old_p != new_p { Some(old_p) } else { None };
            current = Some(GitDiffFile {
                path: new_p,
                old_path,
                additions: 0,
                deletions: 0,
                is_binary: false,
            });
        } else if let Some(cur) = current.as_mut() {
            if let Some(from) = line.strip_prefix("rename from ") {
                cur.old_path = Some(from.to_string());
            } else if let Some(to) = line.strip_prefix("rename to ") {
                cur.path = to.to_string();
            } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
                cur.is_binary = true;
            } else if line.starts_with('+') && !line.starts_with("+++ ") {
                cur.additions += 1;
            } else if line.starts_with('-') && !line.starts_with("--- ") {
                cur.deletions += 1;
            }
        }
    }
    if let Some(last) = current {
        files.push(last);
    }
    files
}

fn parse_diff_git_header(rest: &str) -> (String, String) {
    if let Some(idx) = rest.find(" b/") {
        let a = rest[..idx].trim_start_matches("a/").trim_matches('"');
        let b = rest[idx + 3..].trim_matches('"');
        return (a.to_string(), b.to_string());
    }
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() >= 2 {
        (
            parts[0].trim_start_matches("a/").to_string(),
            parts[1].trim_start_matches("b/").to_string(),
        )
    } else {
        (rest.to_string(), rest.to_string())
    }
}

fn run_git_diff_raw(
    worktree_path: &Path,
    args: &[String],
    base_ref: Option<String>,
    merge_base_sha: Option<String>,
) -> WorkspaceResult<GitDiffResult> {
    let mut cmd = Command::new("git");
    cmd.current_dir(worktree_path)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("--no-optional-locks")
        .args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(WorkspaceError::Git(format!("git diff failed: {stderr}")));
    }

    let truncated = output.stdout.len() > MAX_DIFF_BYTES;
    let slice = if truncated {
        &output.stdout[..MAX_DIFF_BYTES]
    } else {
        &output.stdout[..]
    };
    let raw_unified = String::from_utf8_lossy(slice).into_owned();
    let files = parse_diff_files(&raw_unified);

    Ok(GitDiffResult {
        files,
        raw_unified,
        truncated,
        base_ref,
        merge_base_sha,
    })
}

/// Computes a unified git diff (staged or unstaged), optionally scoped to a single contained path.
pub fn git_diff(
    worktree_path: &Path,
    path: Option<&str>,
    staged: bool,
    context_lines: Option<u32>,
) -> WorkspaceResult<GitDiffResult> {
    let ctx = context_lines.unwrap_or(3);
    let mut args = vec![
        "diff".to_string(),
        "--no-ext-diff".to_string(),
        format!("-U{ctx}"),
    ];
    if staged {
        args.push("--cached".to_string());
    }
    if let Some(p) = path {
        let clean = validate_contained_rel_path(worktree_path, p)?;
        args.push("--".to_string());
        args.push(clean);
    }
    run_git_diff_raw(worktree_path, &args, None, None)
}

/// Computes a branch diff against `git merge-base <base_ref> HEAD`.
pub fn git_branch_diff(
    worktree_path: &Path,
    base_ref: Option<&str>,
    path: Option<&str>,
    context_lines: Option<u32>,
) -> WorkspaceResult<GitDiffResult> {
    let chosen_base = match base_ref {
        Some(b) => b.to_string(),
        None => {
            if run_git(worktree_path, &["rev-parse", "--verify", "main"]).is_ok() {
                "main".to_string()
            } else if run_git(worktree_path, &["rev-parse", "--verify", "master"]).is_ok() {
                "master".to_string()
            } else {
                "HEAD".to_string()
            }
        }
    };

    let merge_base = run_git(worktree_path, &["merge-base", &chosen_base, "HEAD"])?;
    let ctx = context_lines.unwrap_or(3);
    let mut args = vec![
        "diff".to_string(),
        "--no-ext-diff".to_string(),
        format!("-U{ctx}"),
        merge_base.clone(),
    ];
    if let Some(p) = path {
        let clean = validate_contained_rel_path(worktree_path, p)?;
        args.push("--".to_string());
        args.push(clean);
    }
    run_git_diff_raw(worktree_path, &args, Some(chosen_base), Some(merge_base))
}

/// Stages validated worktree-contained paths (or all changes if `all == true`).
pub fn git_stage(
    worktree_id: &str,
    worktree_path: &Path,
    paths: &[String],
    all: bool,
) -> WorkspaceResult<GitStatusReport> {
    let mut clean_paths = Vec::with_capacity(paths.len());
    for p in paths {
        clean_paths.push(validate_contained_rel_path(worktree_path, p)?);
    }

    if all {
        run_git(worktree_path, &["add", "-A"])?;
    } else if !clean_paths.is_empty() {
        let mut args: Vec<&str> = vec!["add", "--"];
        for p in &clean_paths {
            args.push(p.as_str());
        }
        run_git(worktree_path, &args)?;
    }

    git_status(worktree_id, worktree_path)
}

/// Unstages validated worktree-contained paths (with unborn-HEAD fallback to `git rm --cached`).
pub fn git_unstage(
    worktree_id: &str,
    worktree_path: &Path,
    paths: &[String],
    all: bool,
) -> WorkspaceResult<GitStatusReport> {
    let mut clean_paths = Vec::with_capacity(paths.len());
    for p in paths {
        clean_paths.push(validate_contained_rel_path(worktree_path, p)?);
    }

    let has_head = run_git(worktree_path, &["rev-parse", "--verify", "HEAD"]).is_ok();
    if all {
        if has_head {
            run_git(worktree_path, &["reset", "HEAD"])?;
        } else {
            let _ = run_git(worktree_path, &["rm", "--cached", "-r", "--ignore-unmatch", "."]);
        }
    } else if !clean_paths.is_empty() {
        if has_head {
            let mut args: Vec<&str> = vec!["reset", "HEAD", "--"];
            for p in &clean_paths {
                args.push(p.as_str());
            }
            run_git(worktree_path, &args)?;
        } else {
            let mut args: Vec<&str> = vec!["rm", "--cached", "-r", "--ignore-unmatch", "--"];
            for p in &clean_paths {
                args.push(p.as_str());
            }
            run_git(worktree_path, &args)?;
        }
    }

    git_status(worktree_id, worktree_path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkApplyMode {
    Stage,
    Unstage,
    Revert,
}

/// Applies a unified diff hunk patch (`stage`, `unstage`, or `revert`) via `git apply`.
pub fn git_apply_hunk(
    worktree_id: &str,
    worktree_path: &Path,
    patch: &str,
    mode: HunkApplyMode,
) -> WorkspaceResult<GitStatusReport> {
    if patch.trim().is_empty() {
        return Err(WorkspaceError::Git("empty hunk patch".into()));
    }
    let normalized = if patch.ends_with('\n') {
        patch.to_string()
    } else {
        format!("{patch}\n")
    };

    let mut args = vec!["apply", "--unidiff-zero", "--whitespace=nowarn"];
    match mode {
        HunkApplyMode::Stage => args.push("--cached"),
        HunkApplyMode::Unstage => {
            args.push("--cached");
            args.push("-R");
        }
        HunkApplyMode::Revert => args.push("-R"),
    }

    let mut cmd = Command::new("git");
    cmd.current_dir(worktree_path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(normalized.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(WorkspaceError::Git(format!("git apply hunk failed: {stderr}")));
    }

    git_status(worktree_id, worktree_path)
}

/// Lists local branches, remote branches, and tags for base-ref picking.
pub fn git_list_refs(worktree_path: &Path) -> WorkspaceResult<Vec<GitRefEntry>> {
    let raw = run_git(
        worktree_path,
        &[
            "for-each-ref",
            "--format=%(refname)\t%(refname:short)\t%(objectname:short)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ],
    )?;
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(full), Some(short), Some(sha)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if short.ends_with("/HEAD") {
            continue;
        }
        let kind = if full.starts_with("refs/heads/") {
            "branch"
        } else if full.starts_with("refs/tags/") {
            "tag"
        } else {
            "remote"
        };
        out.push(GitRefEntry {
            name: short.to_string(),
            kind: kind.to_string(),
            sha: sha.to_string(),
        });
    }
    Ok(out)
}

/// Returns compact per-line blame metadata for a contained file.
pub fn git_blame(worktree_path: &Path, rel_path: &str) -> WorkspaceResult<Vec<GitBlameLine>> {
    let clean = validate_contained_rel_path(worktree_path, rel_path)?;
    let mut cmd = Command::new("git");
    cmd.current_dir(worktree_path)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "blame", "--line-porcelain", "--", &clean]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(WorkspaceError::Git(format!("git blame failed: {stderr}")));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = Vec::new();
    let mut cur_sha = String::new();
    let mut cur_line: u32 = 0;
    let mut cur_author = String::new();
    let mut cur_summary = String::new();
    let mut cur_ts: i64 = 0;

    for raw in text.lines() {
        if raw.starts_with('\t') {
            if !cur_sha.is_empty() && cur_line > 0 {
                lines.push(GitBlameLine {
                    line: cur_line,
                    sha: cur_sha.chars().take(7).collect(),
                    author: std::mem::take(&mut cur_author),
                    summary: std::mem::take(&mut cur_summary),
                    timestamp: cur_ts,
                });
            }
            cur_ts = 0;
            cur_line = 0;
        } else if let Some(v) = raw.strip_prefix("author ") {
            cur_author = v.to_string();
        } else if let Some(v) = raw.strip_prefix("author-time ") {
            cur_ts = v.parse().unwrap_or(0);
        } else if let Some(v) = raw.strip_prefix("summary ") {
            cur_summary = v.to_string();
        } else if cur_line == 0 {
            let mut toks = raw.split_whitespace();
            if let (Some(sha), Some(_orig), Some(final_ln)) = (toks.next(), toks.next(), toks.next())
            {
                if sha.len() >= 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    cur_sha = sha.to_string();
                    cur_line = final_ln.parse().unwrap_or(0);
                }
            }
        }
    }
    Ok(lines)
}

/// Loads file contents at a given git ref (`HEAD`, `:0`, or merge-base SHA) for editable
/// side-by-side diffs. Returns `Ok(None)` when the file did not exist at that ref.
pub fn git_show_file_at_ref(
    worktree_path: &Path,
    git_ref: &str,
    rel_path: &str,
) -> WorkspaceResult<Option<String>> {
    let clean = validate_contained_rel_path(worktree_path, rel_path)?;
    let spec = format!("{git_ref}:{clean}");
    let mut cmd = Command::new("git");
    cmd.current_dir(worktree_path)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "show", &spec]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output()?;
    if !output.status.success() {
        return Ok(None);
    }
    let slice = if output.stdout.len() > MAX_DIFF_BYTES {
        &output.stdout[..MAX_DIFF_BYTES]
    } else {
        &output.stdout[..]
    };
    Ok(Some(String::from_utf8_lossy(slice).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn init_repo(dir: &Path) {
        run_git(dir, &["init", "-b", "main"]).unwrap();
        run_git(dir, &["config", "user.email", "test@orca.local"]).unwrap();
        run_git(dir, &["config", "user.name", "Orca Test"]).unwrap();
    }

    #[test]
    fn porcelain_v2_z_parser_handles_spaces_renames_and_dual_state() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"# branch.oid 0123456789abcdef\0");
        raw.extend_from_slice(b"# branch.head feat/diff\0");
        raw.extend_from_slice(b"# branch.ab +3 -1\0");
        // Dual-state (modified in both index and worktree) with space in filename
        raw.extend_from_slice(
            b"1 MM N... 100644 100644 100644 aaa bbb dir with spaces/file one.rs\0",
        );
        // Renamed in index with space in both new and original path
        raw.extend_from_slice(
            b"2 R. N... 100644 100644 100644 aaa bbb R100 new dir/renamed file.rs\0old dir/orig file.rs\0",
        );
        // Conflicted file
        raw.extend_from_slice(
            b"u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict file.txt\0",
        );
        // Untracked file with spaces
        raw.extend_from_slice(b"? untracked file.md\0");

        let report = parse_porcelain_v2_z("wt-1", &raw);
        assert_eq!(report.branch.as_deref(), Some("feat/diff"));
        assert_eq!(report.head_sha.as_deref(), Some("0123456789abcdef"));
        assert_eq!(report.ahead, 3);
        assert_eq!(report.behind, 1);

        assert_eq!(report.staged.len(), 2);
        assert_eq!(report.staged[0].path, "dir with spaces/file one.rs");
        assert_eq!(report.staged[0].index_status, "M");
        assert_eq!(report.staged[0].worktree_status, "M");
        assert_eq!(report.staged[1].path, "new dir/renamed file.rs");
        assert_eq!(
            report.staged[1].orig_path.as_deref(),
            Some("old dir/orig file.rs")
        );

        assert_eq!(report.unstaged.len(), 1);
        assert_eq!(report.unstaged[0].path, "dir with spaces/file one.rs");
        assert_eq!(report.conflicted.len(), 1);
        assert_eq!(report.conflicted[0].path, "conflict file.txt");
        assert_eq!(report.untracked, vec!["untracked file.md"]);
    }

    #[test]
    fn stage_and_unstage_reject_traversal_and_absolute_escapes() {
        let dir = tempdir().unwrap();
        init_repo(dir.path());

        let bad_paths = [
            "../secret.txt",
            "sub/../../secret.txt",
            "/etc/passwd",
            r"C:\Windows\win.ini",
            r"\\server\share\file",
        ];

        for bad in bad_paths {
            let err1 = git_stage("wt", dir.path(), &[bad.to_string()], false).unwrap_err();
            assert!(
                matches!(err1, WorkspaceError::Containment(_)),
                "stage must reject {bad}, got {err1:?}"
            );
            let err2 = git_unstage("wt", dir.path(), &[bad.to_string()], false).unwrap_err();
            assert!(
                matches!(err2, WorkspaceError::Containment(_)),
                "unstage must reject {bad}, got {err2:?}"
            );
        }
    }

    #[test]
    fn stage_unstage_diff_and_branch_diff_roundtrip_on_real_repo() {
        let dir = tempdir().unwrap();
        init_repo(dir.path());

        // Test unborn-HEAD stage & unstage first
        fs::write(dir.path().join("first file.txt"), "hello\n").unwrap();
        let st = git_stage("wt", dir.path(), &["first file.txt".into()], false).unwrap();
        assert_eq!(st.staged.len(), 1);
        assert_eq!(st.staged[0].path, "first file.txt");

        let st2 = git_unstage("wt", dir.path(), &["first file.txt".into()], false).unwrap();
        assert!(st2.staged.is_empty());
        assert_eq!(st2.untracked, vec!["first file.txt"]);

        // Commit on main, then create feature branch
        git_stage("wt", dir.path(), &[], true).unwrap();
        run_git(dir.path(), &["commit", "-m", "initial"]).unwrap();
        run_git(dir.path(), &["checkout", "-b", "feat/demo"]).unwrap();

        fs::write(dir.path().join("first file.txt"), "hello\nworld\n").unwrap();
        let diff = git_diff(dir.path(), Some("first file.txt"), false, Some(3)).unwrap();
        assert!(!diff.truncated);
        assert_eq!(diff.files.len(), 1);
        assert_eq!(diff.files[0].additions, 1);
        assert!(diff.raw_unified.contains("+world"));

        git_stage("wt", dir.path(), &["first file.txt".into()], false).unwrap();
        run_git(dir.path(), &["commit", "-m", "feat change"]).unwrap();

        let bdiff = git_branch_diff(dir.path(), Some("main"), None, Some(3)).unwrap();
        assert_eq!(bdiff.base_ref.as_deref(), Some("main"));
        assert!(bdiff.merge_base_sha.is_some());
        assert_eq!(bdiff.files.len(), 1);
        assert_eq!(bdiff.files[0].additions, 1);
    }
}
