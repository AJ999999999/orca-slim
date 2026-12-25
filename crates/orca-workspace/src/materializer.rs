use crate::formatter::matches_glob_pattern;
use crate::fs_ops::{
    create_dir_link, create_file_link, open_contained_regular_file, remove_symlink_or_junction,
};
use crate::git_ops::{add_worktree, delete_branch_force, remove_worktree};
use crate::hooks::load_orca_yaml;
use crate::{WorkspaceError, WorkspaceResult};
use orca_protocol::TaskFolderMemberRecord;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

fn validate_safe_rel(rel: &str) -> WorkspaceResult<PathBuf> {
    if rel.trim().is_empty() || rel.contains('\0') {
        return Err(WorkspaceError::Containment(format!(
            "empty or NUL materialize path rejected: {rel}"
        )));
    }
    let bytes = rel.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(WorkspaceError::Containment(format!(
            "drive-prefixed materialize path rejected: {rel}"
        )));
    }
    let pb = PathBuf::from(rel);
    if pb.is_absolute() {
        return Err(WorkspaceError::Containment(format!(
            "absolute materialize path rejected: {rel}"
        )));
    }
    for comp in pb.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(WorkspaceError::Containment(format!(
                "path traversal rejected in materialize path: {rel}"
            )));
        }
    }
    Ok(pb)
}

fn is_symlink_or_reparse_point(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn ensure_contained_no_symlink(base: &Path, rel: &Path) -> WorkspaceResult<Option<PathBuf>> {
    let mut cur = base.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if is_symlink_or_reparse_point(&meta) {
                    return Err(WorkspaceError::Containment(format!(
                        "symlink or junction rejected during worktree materialization: {}",
                        cur.display()
                    )));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(WorkspaceError::Io(e)),
        }
    }
    let canonical_base = fs::canonicalize(base)?;
    let canonical_src = fs::canonicalize(&cur)?;
    if !canonical_src.starts_with(&canonical_base) {
        return Err(WorkspaceError::Containment(format!(
            "materialize source escaped base repo: {}",
            canonical_src.display()
        )));
    }
    Ok(Some(canonical_src))
}

pub const DEFAULT_COPY_BUDGET_BYTES: u64 = 50 * 1024 * 1024; // 50 MiB
pub const MAX_WORKTREEINCLUDE_BYTES: usize = 64 * 1024;
const MAX_GLOB_WALK_DEPTH: usize = 16;
const MAX_GLOB_WALK_ENTRIES: usize = 50_000;

fn is_glob_pattern(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?') || pattern.contains('{')
}

fn normalize_rel_str(path: &Path) -> String {
    let mut parts = Vec::new();
    for comp in path.components() {
        if let Component::Normal(os) = comp {
            parts.push(os.to_string_lossy().into_owned());
        }
    }
    parts.join("/")
}

fn is_covered_by_linked(rel_norm: &str, linked_rels: &[String]) -> bool {
    linked_rels.iter().any(|linked| {
        rel_norm == linked
            || rel_norm
                .strip_prefix(linked.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn collect_glob_matches(
    base_repo: &Path,
    pattern: &str,
    linked_rels: &[String],
) -> WorkspaceResult<Vec<PathBuf>> {
    let mut matches = Vec::new();
    let mut visited = 0usize;

    fn walk(
        base_repo: &Path,
        dir: &Path,
        rel_prefix: &Path,
        depth: usize,
        pattern: &str,
        linked_rels: &[String],
        visited: &mut usize,
        out: &mut Vec<PathBuf>,
    ) -> WorkspaceResult<()> {
        if depth > MAX_GLOB_WALK_DEPTH || *visited >= MAX_GLOB_WALK_ENTRIES {
            return Ok(());
        }
        let mut entries: Vec<fs::DirEntry> = Vec::new();
        for entry in fs::read_dir(dir)? {
            entries.push(entry?);
        }
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            if *visited >= MAX_GLOB_WALK_ENTRIES {
                break;
            }
            *visited += 1;
            let name = entry.file_name();
            if name == ".git" {
                continue;
            }
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if is_symlink_or_reparse_point(&meta) {
                continue;
            }
            let rel = if rel_prefix.as_os_str().is_empty() {
                PathBuf::from(&name)
            } else {
                rel_prefix.join(&name)
            };
            let rel_norm = normalize_rel_str(&rel);
            if is_covered_by_linked(&rel_norm, linked_rels) {
                continue;
            }
            if meta.is_dir() {
                walk(
                    base_repo,
                    &path,
                    &rel,
                    depth + 1,
                    pattern,
                    linked_rels,
                    visited,
                    out,
                )?;
            } else if meta.is_file() && matches_glob_pattern(pattern, &rel_norm) {
                out.push(rel);
            }
        }
        Ok(())
    }

    walk(
        base_repo,
        base_repo,
        Path::new(""),
        0,
        pattern,
        linked_rels,
        &mut visited,
        &mut matches,
    )?;
    Ok(matches)
}

#[derive(Debug, Clone, Default)]
pub struct MaterializeSpec {
    /// Tier 1: `repo.symlinkPaths` (links/junctions)
    pub symlink_paths: Vec<String>,
    /// Tier 2: `orca.yaml` `worktree.sharedDirectories` (always junction/symlink)
    pub shared_directories: Vec<String>,
    /// Tier 3: `.worktreeinclude` literal files/dirs (byte-budgeted real copy)
    pub include_copies: Vec<String>,
    pub copy_budget_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct MaterializeReport {
    pub linked: Vec<PathBuf>,
    pub copied: Vec<PathBuf>,
    pub bytes_copied: u64,
}

/// Loads `.worktreeinclude` entries from `worktree_path` (fallback `repo_root`) using the
/// zero-TOCTOU contained regular file reader, ignoring blank lines and `#` comments.
pub fn load_worktree_include(
    worktree_path: &Path,
    repo_root: Option<&Path>,
) -> WorkspaceResult<Vec<String>> {
    let rel = Path::new(".worktreeinclude");
    let raw = match open_contained_regular_file(worktree_path, rel, MAX_WORKTREEINCLUDE_BYTES) {
        Ok(s) => Some(s),
        Err(WorkspaceError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(root) = repo_root {
                match open_contained_regular_file(root, rel, MAX_WORKTREEINCLUDE_BYTES) {
                    Ok(s) => Some(s),
                    Err(WorkspaceError::Io(e2)) if e2.kind() == std::io::ErrorKind::NotFound => {
                        None
                    }
                    Err(e2) => return Err(e2),
                }
            } else {
                None
            }
        }
        Err(e) => return Err(e),
    };

    let Some(content) = raw else {
        return Ok(Vec::new());
    };
    Ok(content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(ToOwned::to_owned)
        .collect())
}

/// Builds a 3-tier `MaterializeSpec` by combining project `symlink_paths`, `orca.yaml`
/// (`worktree.sharedDirectories` + `worktree.include`), and `.worktreeinclude` entries.
pub fn build_materialize_spec(
    repo_root: &Path,
    worktree_path: &Path,
    symlink_paths: Vec<String>,
) -> WorkspaceResult<MaterializeSpec> {
    let mut shared_directories = Vec::new();
    let mut include_copies = Vec::new();
    let mut seen_includes = HashSet::new();

    if let Some(loaded) = load_orca_yaml(worktree_path, Some(repo_root))? {
        shared_directories.extend(loaded.config.worktree.shared_directories);
        for item in loaded.config.worktree.include {
            let trimmed = item.trim();
            if !trimmed.is_empty() && seen_includes.insert(trimmed.to_string()) {
                include_copies.push(trimmed.to_string());
            }
        }
    }

    for item in load_worktree_include(worktree_path, Some(repo_root))? {
        if seen_includes.insert(item.clone()) {
            include_copies.push(item);
        }
    }

    Ok(MaterializeSpec {
        symlink_paths,
        shared_directories,
        include_copies,
        copy_budget_bytes: DEFAULT_COPY_BUDGET_BYTES,
    })
}

/// 3-tier content materialization from `base_repo` into `worktree_path`.
pub fn materialize_worktree_content(
    base_repo: &Path,
    worktree_path: &Path,
    spec: &MaterializeSpec,
) -> WorkspaceResult<MaterializeReport> {
    let budget = if spec.copy_budget_bytes == 0 {
        DEFAULT_COPY_BUDGET_BYTES
    } else {
        spec.copy_budget_bytes
    };
    let mut report = MaterializeReport {
        linked: Vec::new(),
        copied: Vec::new(),
        bytes_copied: 0,
    };

    // Tier 1 & Tier 2: symlink / junction / hardlink
    let mut linked_rels: Vec<String> = Vec::new();
    for rel in spec.symlink_paths.iter().chain(spec.shared_directories.iter()) {
        let rel_path = validate_safe_rel(rel)?;
        let rel_norm = normalize_rel_str(&rel_path);
        if !rel_norm.is_empty() && !linked_rels.iter().any(|l| l == &rel_norm) {
            linked_rels.push(rel_norm);
        }
        let Some(src) = ensure_contained_no_symlink(base_repo, &rel_path)? else {
            continue;
        };
        let dst = worktree_path.join(&rel_path);
        if dst.exists() {
            continue;
        }
        if src.is_dir() {
            create_dir_link(&src, &dst)?;
        } else {
            create_file_link(&src, &dst)?;
        }
        report.linked.push(dst);
    }

    // Tier 3: byte-budgeted real copy (.worktreeinclude literals and hardened globs)
    let canonical_base = fs::canonicalize(base_repo)?;
    let mut copied_rels: HashSet<String> = HashSet::new();
    for rel in &spec.include_copies {
        let rel_path = validate_safe_rel(rel)?;
        if is_glob_pattern(rel) {
            let matched = collect_glob_matches(base_repo, rel, &linked_rels)?;
            for m_rel in matched {
                let m_norm = normalize_rel_str(&m_rel);
                if m_norm.is_empty()
                    || is_covered_by_linked(&m_norm, &linked_rels)
                    || !copied_rels.insert(m_norm)
                {
                    continue;
                }
                let Some(src) = ensure_contained_no_symlink(base_repo, &m_rel)? else {
                    continue;
                };
                let dst = worktree_path.join(&m_rel);
                copy_path_with_budget(&canonical_base, &src, &dst, &mut report.bytes_copied, budget)?;
                report.copied.push(dst);
            }
        } else {
            let rel_norm = normalize_rel_str(&rel_path);
            if rel_norm.is_empty()
                || is_covered_by_linked(&rel_norm, &linked_rels)
                || !copied_rels.insert(rel_norm)
            {
                continue;
            }
            let Some(src) = ensure_contained_no_symlink(base_repo, &rel_path)? else {
                continue;
            };
            let dst = worktree_path.join(&rel_path);
            copy_path_with_budget(&canonical_base, &src, &dst, &mut report.bytes_copied, budget)?;
            report.copied.push(dst);
        }
    }

    Ok(report)
}

fn copy_path_with_budget(
    canonical_base: &Path,
    src: &Path,
    dst: &Path,
    used: &mut u64,
    limit: u64,
) -> WorkspaceResult<()> {
    let meta = fs::symlink_metadata(src)?;
    if is_symlink_or_reparse_point(&meta) {
        return Err(WorkspaceError::Containment(format!(
            "symlink or junction rejected inside copied materialize tree: {}",
            src.display()
        )));
    }
    let canonical_src = fs::canonicalize(src)?;
    if !canonical_src.starts_with(canonical_base) {
        return Err(WorkspaceError::Containment(format!(
            "copied materialize source escaped base repo: {}",
            canonical_src.display()
        )));
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_path_with_budget(
                canonical_base,
                &entry.path(),
                &dst.join(entry.file_name()),
                used,
                limit,
            )?;
        }
        return Ok(());
    }

    let size = meta.len();
    if *used + size > limit {
        return Err(WorkspaceError::CopyBudgetExceeded {
            used: *used + size,
            limit,
        });
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(src, dst)?;
    *used += size;
    Ok(())
}

#[derive(Debug)]
enum RollbackAction {
    GitWorktree {
        repo_root: PathBuf,
        checkout_path: PathBuf,
        branch: String,
    },
    DirLink(PathBuf),
}

#[derive(Debug, Clone)]
pub struct TaskFolderMemberSpec {
    pub name: String,
    pub source_path: PathBuf,
    pub relative_path: String,
    pub is_git: bool,
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    pub materialize: MaterializeSpec,
}

/// Materializes a multi-repo `TaskFolder` atomically:
/// Each `git worktree add` is registered for rollback IMMEDIATELY before any copy step,
/// ensuring zero orphaned git worktree registrations or branches if a later step throws.
pub fn materialize_task_folder(
    task_root: &Path,
    members: &[TaskFolderMemberSpec],
) -> WorkspaceResult<Vec<TaskFolderMemberRecord>> {
    fs::create_dir_all(task_root)?;
    let mut rollbacks: Vec<RollbackAction> = Vec::new();
    let mut created_records = Vec::new();

    let result: WorkspaceResult<()> = (|| {
        for m in members {
            let target = task_root.join(&m.relative_path);
            if m.is_git {
                let branch = m
                    .branch
                    .clone()
                    .unwrap_or_else(|| format!("task/{}", m.name));
                add_worktree(&m.source_path, &target, &branch, m.base_ref.as_deref())?;
                // Register rollback immediately after git worktree add succeeds!
                rollbacks.push(RollbackAction::GitWorktree {
                    repo_root: m.source_path.clone(),
                    checkout_path: target.clone(),
                    branch: branch.clone(),
                });
                materialize_worktree_content(&m.source_path, &target, &m.materialize)?;
                created_records.push(TaskFolderMemberRecord {
                    name: m.name.clone(),
                    source_path: m.source_path.to_string_lossy().into_owned(),
                    relative_path: m.relative_path.clone(),
                    is_git: true,
                    branch: Some(branch),
                });
            } else {
                create_dir_link(&m.source_path, &target)?;
                rollbacks.push(RollbackAction::DirLink(target));
                created_records.push(TaskFolderMemberRecord {
                    name: m.name.clone(),
                    source_path: m.source_path.to_string_lossy().into_owned(),
                    relative_path: m.relative_path.clone(),
                    is_git: false,
                    branch: None,
                });
            }
        }
        Ok(())
    })();

    if let Err(err) = result {
        for action in rollbacks.into_iter().rev() {
            match action {
                RollbackAction::GitWorktree {
                    repo_root,
                    checkout_path,
                    branch,
                } => {
                    let _ = remove_worktree(&repo_root, &checkout_path, true);
                    let _ = delete_branch_force(&repo_root, &branch);
                }
                RollbackAction::DirLink(link_path) => {
                    let _ = remove_symlink_or_junction(&link_path);
                }
            }
        }
        let _ = fs::remove_dir_all(task_root);
        return Err(err);
    }

    Ok(created_records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_ops::{list_worktrees, run_git};
    use tempfile::tempdir;

    fn init_test_repo(path: &Path) {
        fs::create_dir_all(path).unwrap();
        run_git(path, &["init", "-b", "main"]).unwrap();
        run_git(path, &["config", "user.email", "test@orca.local"]).unwrap();
        run_git(path, &["config", "user.name", "Orca Test"]).unwrap();
        fs::write(path.join("README.md"), "# demo\n").unwrap();
        fs::write(path.join("big.env"), vec![b'x'; 2048]).unwrap();
        run_git(path, &["add", "README.md"]).unwrap();
        run_git(path, &["commit", "-m", "init"]).unwrap();
    }

    #[test]
    fn task_folder_rolls_back_git_worktree_and_branch_on_copy_budget_failure() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo-a");
        init_test_repo(&repo);

        let task_root = dir.path().join("task-1");
        let spec = TaskFolderMemberSpec {
            name: "repo-a".into(),
            source_path: repo.clone(),
            relative_path: "repo-a".into(),
            is_git: true,
            branch: Some("feat/rollback-test".into()),
            base_ref: Some("main".into()),
            materialize: MaterializeSpec {
                include_copies: vec!["big.env".into()],
                copy_budget_bytes: 512, // force failure after git worktree add
                ..Default::default()
            },
        };

        let err = materialize_task_folder(&task_root, &[spec]).unwrap_err();
        assert!(matches!(err, WorkspaceError::CopyBudgetExceeded { .. }));

        // Verify zero orphaned git worktrees or branches remain!
        let wts = list_worktrees(&repo).unwrap();
        assert_eq!(wts.len(), 1, "only base repo worktree should remain");
        let branches = run_git(&repo, &["branch", "--list", "feat/rollback-test"]).unwrap();
        assert!(branches.is_empty(), "rolled-back branch must be deleted");
        assert!(!task_root.exists(), "task_root should be cleaned up");
    }

    #[test]
    fn build_materialize_spec_merges_orca_yaml_and_worktreeinclude_and_materializes() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        let wt = dir.path().join("wt");
        fs::create_dir_all(repo.join("shared-cache")).unwrap();
        fs::create_dir_all(&wt).unwrap();
        fs::write(repo.join("shared-cache").join("k.txt"), "cached").unwrap();
        fs::write(repo.join(".env.local"), "SECRET=1\n").unwrap();
        fs::write(repo.join("local.cfg"), "mode=dev\n").unwrap();
        fs::write(
            repo.join("orca.yaml"),
            "worktree:\n  sharedDirectories:\n    - shared-cache\n  include:\n    - .env.local\n",
        )
        .unwrap();
        fs::write(
            repo.join(".worktreeinclude"),
            "# comment line\n\n.env.local\nlocal.cfg\n",
        )
        .unwrap();

        let spec = build_materialize_spec(&repo, &wt, vec![]).unwrap();
        assert_eq!(spec.shared_directories, vec!["shared-cache"]);
        assert_eq!(spec.include_copies, vec![".env.local", "local.cfg"]);

        let report = materialize_worktree_content(&repo, &wt, &spec).unwrap();
        assert_eq!(report.linked.len(), 1);
        assert_eq!(report.copied.len(), 2);
        assert_eq!(
            fs::read_to_string(wt.join("shared-cache").join("k.txt")).unwrap(),
            "cached"
        );
        assert_eq!(fs::read_to_string(wt.join(".env.local")).unwrap(), "SECRET=1\n");
        assert_eq!(fs::read_to_string(wt.join("local.cfg")).unwrap(), "mode=dev\n");

        // Clean up junction/symlink cleanly before tempdir drop.
        remove_symlink_or_junction(&wt.join("shared-cache")).unwrap();
    }

    #[test]
    fn materialize_rejects_parent_traversal_and_absolute_paths() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        let wt = dir.path().join("wt");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&wt).unwrap();
        fs::write(dir.path().join("outside-secret.txt"), "top-secret").unwrap();

        let traversal = MaterializeSpec {
            include_copies: vec!["../outside-secret.txt".into()],
            ..Default::default()
        };
        assert!(materialize_worktree_content(&repo, &wt, &traversal).is_err());
        assert!(!wt.join("../outside-secret.txt").exists() || fs::read_to_string(dir.path().join("outside-secret.txt")).is_ok());

        let abs = MaterializeSpec {
            shared_directories: vec![if cfg!(windows) { "C:\\Windows\\System32".into() } else { "/etc/passwd".into() }],
            ..Default::default()
        };
        assert!(materialize_worktree_content(&repo, &wt, &abs).is_err());

        let glob_traversal = MaterializeSpec {
            include_copies: vec!["../*.txt".into()],
            ..Default::default()
        };
        assert!(materialize_worktree_content(&repo, &wt, &glob_traversal).is_err());
    }

    #[test]
    fn materialize_expands_worktreeinclude_globs_dedupes_shared_dirs_and_enforces_budget() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        let wt = dir.path().join("wt");
        fs::create_dir_all(repo.join("config")).unwrap();
        fs::create_dir_all(repo.join("shared-cache")).unwrap();
        fs::create_dir_all(&wt).unwrap();
        fs::write(repo.join(".env.local"), "A=1\n").unwrap();
        fs::write(repo.join("config").join("dev.local"), "B=2\n").unwrap();
        fs::write(repo.join("config").join("prod.cfg"), "C=3\n").unwrap();
        // Should NOT be copied because `shared-cache` is already linked in Tier 2!
        fs::write(repo.join("shared-cache").join("ignored.local"), "SKIP\n").unwrap();

        let spec = MaterializeSpec {
            shared_directories: vec!["shared-cache".into()],
            include_copies: vec![
                "**/*.local".into(),
                "config/*.cfg".into(),
                ".env.local".into(), // overlaps **/*.local -> must dedupe
            ],
            copy_budget_bytes: DEFAULT_COPY_BUDGET_BYTES,
            ..Default::default()
        };

        let report = materialize_worktree_content(&repo, &wt, &spec).unwrap();
        assert_eq!(report.linked.len(), 1);
        assert_eq!(report.copied.len(), 3, "expected .env.local, config/dev.local, config/prod.cfg");
        assert_eq!(fs::read_to_string(wt.join(".env.local")).unwrap(), "A=1\n");
        assert_eq!(
            fs::read_to_string(wt.join("config").join("dev.local")).unwrap(),
            "B=2\n"
        );
        assert_eq!(
            fs::read_to_string(wt.join("config").join("prod.cfg")).unwrap(),
            "C=3\n"
        );

        remove_symlink_or_junction(&wt.join("shared-cache")).unwrap();
    }
}
