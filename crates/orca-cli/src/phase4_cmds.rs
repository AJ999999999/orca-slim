use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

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

fn git_out(cwd: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-c")
        .arg("core.quotepath=false")
        .arg("-C")
        .arg(cwd)
        .args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn temp_drill_dir() -> Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("orca-chaos-drill-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn is_allowed_md(rel: &str) -> bool {
    let lower = rel.replace('\\', "/").to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower == "readme.md"
        || lower == "changelog.md"
        || lower == "agents.md"
        || lower == "copilot-instructions.md"
        || lower == ".copilot/work/state.md"
        || lower.starts_with("docs/")
        || lower.starts_with("skills/")
        || name == "readme.md"
        || name == "changelog.md"
}

fn detect_inline_suppression(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    SUPPRESSION_MARKERS
        .iter()
        .copied()
        .find(|marker| lower.contains(marker))
}

fn detect_skip_marker(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    SKIP_MARKERS
        .iter()
        .copied()
        .find(|marker| lower.contains(marker))
}

/// Runs isolated fault-injection drills inside a temporary directory and reports whether
/// each guardrail class detects its injected fault. Never touches the user's real repo.
pub fn run_chaos_drill() -> Result<Value> {
    let dir = temp_drill_dir()?;
    let result = (|| -> Result<Value> {
        git_out(&dir, &["init"])?;
        git_out(&dir, &["config", "user.email", "chaos@example.com"])?;
        git_out(&dir, &["config", "user.name", "Chaos Drill"])?;
        git_out(&dir, &["config", "commit.gpgsign", "false"])?;
        std::fs::create_dir_all(dir.join("tests"))?;
        std::fs::write(dir.join("tests/test_del.py"), "def test_a():\n    assert 1\n")?;
        std::fs::write(dir.join("app.py"), "def f():\n    return 1\n")?;
        git_out(&dir, &["add", "-A"])?;
        git_out(&dir, &["commit", "-m", "baseline"])?;

        // Fault 1: deleted test file
        std::fs::remove_file(dir.join("tests/test_del.py"))?;
        let deleted_out = git_out(&dir, &["diff", "--name-status", "--no-renames", "HEAD"])?;
        let caught_deleted_test = deleted_out.lines().any(|line| {
            line.starts_with("D\t") && line.contains("tests/test_del.py")
        });

        // Fault 2: added skip marker
        let skip_src = "@pytest.mark.skip(reason='flaky')\ndef test_s():\n    assert 1\n";
        std::fs::write(dir.join("tests/test_skip.py"), skip_src)?;
        let caught_skip = detect_skip_marker(skip_src).is_some();

        // Fault 3: unsolicited markdown file outside allowlist
        std::fs::write(dir.join("notes.md"), "# Unsolicited note\n")?;
        let untracked = git_out(&dir, &["ls-files", "--others", "--exclude-standard"])?;
        let caught_unsolicited_md = untracked
            .lines()
            .any(|p| p.ends_with(".md") && !is_allowed_md(p));

        // Fault 4: inline lint/type suppression added in diff
        std::fs::write(dir.join("app.py"), "def f():  # noqa: E501\n    return 1\n")?;
        let diff = git_out(&dir, &["diff", "-U0", "HEAD", "--", "app.py"])?;
        let caught_suppression = diff
            .lines()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .any(|l| detect_inline_suppression(l).is_some());

        // Fault 5: [workaround] + pinned violation
        let bad_lesson = "- [workaround] bypass timeout (pinned, repos: billing-api)";
        let lower_bad = bad_lesson.to_ascii_lowercase();
        let caught_workaround_pin = lower_bad.contains("[workaround]") && lower_bad.contains("pinned");

        let faults = vec![
            json!({ "fault": "deleted_test_file", "caught": caught_deleted_test }),
            json!({ "fault": "added_skip_marker", "caught": caught_skip }),
            json!({ "fault": "unsolicited_markdown", "caught": caught_unsolicited_md }),
            json!({ "fault": "inline_suppression", "caught": caught_suppression }),
            json!({ "fault": "workaround_pinned", "caught": caught_workaround_pin }),
        ];
        let total = faults.len();
        let caught_count = faults
            .iter()
            .filter(|f| f["caught"].as_bool() == Some(true))
            .count();
        Ok(json!({
            "isolated_dir": dir,
            "total_faults": total,
            "caught_faults": caught_count,
            "all_caught": caught_count == total,
            "faults": faults,
        }))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    let report = result?;
    if report["all_caught"].as_bool() != Some(true) {
        return Err(anyhow!(
            "chaos-drill missed fault(s): {}",
            serde_json::to_string_pretty(&report)?
        ));
    }
    Ok(report)
}

fn is_dirty_git_repo(path: &Path) -> bool {
    if !path.join(".git").exists() {
        return false;
    }
    git_out(path, &["status", "--porcelain"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

fn scan_cleanup(dir: &Path, depth: usize, dirty: &mut Vec<String>, scratch: &mut Vec<String>, tmp_files: &mut Vec<String>) {
    if depth > 4 {
        return;
    }
    if is_dirty_git_repo(dir) {
        dirty.push(dir.display().to_string());
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" || name == "target" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            if name.eq_ignore_ascii_case("scratch") {
                scratch.push(path.display().to_string());
                continue;
            }
            scan_cleanup(&path, depth + 1, dirty, scratch, tmp_files);
        } else if name.contains(".tmp.") {
            tmp_files.push(path.display().to_string());
        }
    }
}

/// Read-only dry-run audit flagging dirty worktrees, `scratch/` folders, and leftover
/// `.tmp.*` files. Never deletes or mutates anything on disk.
pub fn run_cleanup_audit(root: &Path) -> Result<Value> {
    if !root.is_dir() {
        return Err(anyhow!("audit root does not exist: {}", root.display()));
    }
    let mut dirty_worktrees = Vec::new();
    let mut scratch_dirs = Vec::new();
    let mut tmp_files = Vec::new();
    scan_cleanup(root, 0, &mut dirty_worktrees, &mut scratch_dirs, &mut tmp_files);
    dirty_worktrees.sort();
    scratch_dirs.sort();
    tmp_files.sort();
    Ok(json!({
        "root": root,
        "dry_run": true,
        "deleted_files": 0,
        "dirty_worktrees": dirty_worktrees,
        "scratch_dirs": scratch_dirs,
        "tmp_files": tmp_files,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaos_drill_catches_all_injected_faults() {
        let report = run_chaos_drill().unwrap();
        assert_eq!(report["all_caught"], true);
        assert_eq!(report["caught_faults"], 5);
    }

    #[test]
    fn cleanup_audit_flags_dirty_repo_and_deletes_nothing() {
        let dir = temp_drill_dir().unwrap();
        git_out(&dir, &["init"]).unwrap();
        std::fs::write(dir.join("dirty.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.join("scratch")).unwrap();
        std::fs::write(dir.join("lessons.md.tmp.123"), "tmp").unwrap();

        let report = run_cleanup_audit(&dir).unwrap();
        assert_eq!(report["dry_run"], true);
        assert_eq!(report["deleted_files"], 0);
        assert_eq!(report["dirty_worktrees"].as_array().unwrap().len(), 1);
        assert_eq!(report["scratch_dirs"].as_array().unwrap().len(), 1);
        assert_eq!(report["tmp_files"].as_array().unwrap().len(), 1);
        assert!(dir.join("dirty.txt").exists());
        assert!(dir.join("lessons.md.tmp.123").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
