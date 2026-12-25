use crate::fs_ops::path_exists_with_wsl;
use crate::{WorkspaceError, WorkspaceResult};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct GitWorktreeEntry {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GitDirs {
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
}

pub fn run_git(cwd: &Path, args: &[&str]) -> WorkspaceResult<String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(WorkspaceError::Git(format!(
            "git {} failed: {}",
            args.join(" "),
            stderr
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Creates a new git worktree on `branch` (creating the branch from `base_ref` if provided).
pub fn add_worktree(
    repo_root: &Path,
    checkout_path: &Path,
    branch: &str,
    base_ref: Option<&str>,
) -> WorkspaceResult<()> {
    let checkout_str = checkout_path.to_string_lossy().into_owned();
    if let Some(parent) = checkout_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut args = vec!["worktree", "add", "-b", branch, "--", &checkout_str];
    if let Some(base) = base_ref {
        args.push(base);
    }
    run_git(repo_root, &args)?;
    Ok(())
}

/// Removes a linked git worktree, always passing `--` before `checkout_path`.
pub fn remove_worktree(repo_root: &Path, checkout_path: &Path, force: bool) -> WorkspaceResult<()> {
    let checkout_str = checkout_path.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push("--");
    args.push(&checkout_str);
    run_git(repo_root, &args)?;
    Ok(())
}

/// Deletes a branch forcibly (used during atomic rollback).
pub fn delete_branch_force(repo_root: &Path, branch: &str) -> WorkspaceResult<()> {
    run_git(repo_root, &["branch", "-D", "--", branch])?;
    Ok(())
}

/// Lists all registered git worktrees for `repo_root`.
pub fn list_worktrees(repo_root: &Path) -> WorkspaceResult<Vec<GitWorktreeEntry>> {
    let out = run_git(repo_root, &["worktree", "list", "--porcelain"])?;
    let mut entries = Vec::new();
    let mut current: Option<GitWorktreeEntry> = None;

    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(prev) = current.take() {
                entries.push(prev);
            }
            current = Some(GitWorktreeEntry {
                path: PathBuf::from(p.trim()),
                branch: None,
                head: None,
            });
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            if let Some(ref mut cur) = current {
                cur.head = Some(h.trim().to_string());
            }
        } else if let Some(b) = line.strip_prefix("branch ") {
            if let Some(ref mut cur) = current {
                cur.branch = Some(
                    b.trim()
                        .strip_prefix("refs/heads/")
                        .unwrap_or(b.trim())
                        .to_string(),
                );
            }
        }
    }
    if let Some(last) = current {
        entries.push(last);
    }
    Ok(entries)
}

/// Resolves per-worktree gitdir vs shared commondir.
pub fn resolve_git_dirs(worktree_path: &Path) -> WorkspaceResult<GitDirs> {
    let git_dir = PathBuf::from(run_git(worktree_path, &["rev-parse", "--git-dir"])?);
    let common_dir = PathBuf::from(run_git(worktree_path, &["rev-parse", "--git-common-dir"])?);
    let git_dir = if git_dir.is_absolute() {
        git_dir
    } else {
        worktree_path.join(git_dir)
    };
    let common_dir = if common_dir.is_absolute() {
        common_dir
    } else {
        worktree_path.join(common_dir)
    };
    Ok(GitDirs {
        git_dir,
        common_dir,
    })
}

/// Validates and archives a linked worktree checkout off-disk (WSL-aware on Windows).
pub fn archive_linked_worktree(
    repo_root: &Path,
    checkout_path: &Path,
    wsl_distro: Option<&str>,
) -> WorkspaceResult<()> {
    if !path_exists_with_wsl(checkout_path, wsl_distro) {
        return Err(WorkspaceError::InvalidArchiveTarget(format!(
            "linked worktree checkout is not on disk: {}",
            checkout_path.display()
        )));
    }
    remove_worktree(repo_root, checkout_path, false)
}
