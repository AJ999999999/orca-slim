use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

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

#[cfg(test)]
fn temp_audit_dir() -> Result<std::path::PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("orca-cleanup-audit-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn is_dirty_git_repo(path: &Path) -> bool {
    if !path.join(".git").exists() {
        return false;
    }
    git_out(path, &["status", "--porcelain"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

fn scan_cleanup(
    dir: &Path,
    depth: usize,
    dirty: &mut Vec<String>,
    scratch: &mut Vec<String>,
    tmp_files: &mut Vec<String>,
) {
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
    fn cleanup_audit_flags_dirty_repo_and_deletes_nothing() {
        let dir = temp_audit_dir().unwrap();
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
