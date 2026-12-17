use crate::{AcpError, AcpResult};
use chrono::Utc;
use orca_protocol::RewindCheckpointRecord;
use orca_storage::CoreDb;
use orca_workspace::git_ops::run_git;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewindRestoreResult {
    pub checkpoint_id: String,
    pub worktree_id: String,
    pub restored_tree_sha: String,
    pub safety_backup_tree_sha: Option<String>,
}

/// Captures and restores per-turn git tree snapshots in a worktree, persisted in `orca-core.db`.
pub struct RewindCheckpointService;

impl RewindCheckpointService {
    pub fn capture(
        db: &CoreDb,
        session_id: &str,
        worktree_id: &str,
        worktree_path: &Path,
        turn_id: &str,
    ) -> AcpResult<RewindCheckpointRecord> {
        // `git write-tree` captures the index tree; `HEAD^{tree}` is used as clean fallback.
        let sha = run_git(worktree_path, &["write-tree"])
            .or_else(|_| run_git(worktree_path, &["rev-parse", "HEAD^{tree}"]))?;
        let rec = RewindCheckpointRecord {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            worktree_id: worktree_id.to_string(),
            turn_id: turn_id.to_string(),
            git_tree_sha: sha,
            created_at: Utc::now().timestamp_millis(),
        };
        db.insert_rewind_checkpoint(&rec)?;
        Ok(rec)
    }

    pub fn list(db: &CoreDb, session_id: &str) -> AcpResult<Vec<RewindCheckpointRecord>> {
        Ok(db.list_rewind_checkpoints(session_id)?)
    }

    /// Restores a worktree to a previously captured checkpoint tree SHA.
    /// Verifies `git cat-file -t <sha> == tree`, optionally records a pre-restore safety
    /// backup tree SHA in `journal_events`, then runs `git read-tree --reset -u <sha>`.
    pub fn restore(
        db: &CoreDb,
        checkpoint: &RewindCheckpointRecord,
        worktree_path: &Path,
        create_safety_backup: bool,
        clean_untracked: bool,
    ) -> AcpResult<RewindRestoreResult> {
        let obj_type = run_git(worktree_path, &["cat-file", "-t", &checkpoint.git_tree_sha])
            .map_err(|e| {
                AcpError::Protocol(format!(
                    "checkpoint tree '{}' not found: {e}",
                    checkpoint.git_tree_sha
                ))
            })?;
        if obj_type.trim() != "tree" {
            return Err(AcpError::Protocol(format!(
                "checkpoint object '{}' is '{}', expected 'tree'",
                checkpoint.git_tree_sha,
                obj_type.trim()
            )));
        }

        let safety_backup_tree_sha = if create_safety_backup {
            let backup_sha = run_git(worktree_path, &["write-tree"])
                .or_else(|_| run_git(worktree_path, &["rev-parse", "HEAD^{tree}"]))?;
            Some(backup_sha)
        } else {
            None
        };

        run_git(
            worktree_path,
            &["read-tree", "--reset", "-u", &checkpoint.git_tree_sha],
        )?;

        if clean_untracked {
            run_git(worktree_path, &["clean", "-fd"])?;
        }

        let epoch = db
            .get_agent_session(&checkpoint.session_id)?
            .map(|s| s.context_epoch)
            .unwrap_or(1);
        let _ = db.append_journal_event(
            &checkpoint.session_id,
            epoch,
            Some(&checkpoint.turn_id),
            "rewind.restore",
            &json!({
                "checkpoint_id": checkpoint.id,
                "worktree_id": checkpoint.worktree_id,
                "restored_tree_sha": checkpoint.git_tree_sha,
                "safety_backup_tree_sha": safety_backup_tree_sha,
                "clean_untracked": clean_untracked,
            }),
            None,
        )?;

        Ok(RewindRestoreResult {
            checkpoint_id: checkpoint.id.clone(),
            worktree_id: checkpoint.worktree_id.clone(),
            restored_tree_sha: checkpoint.git_tree_sha.clone(),
            safety_backup_tree_sha,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{
        AgentKind, AgentSessionRecord, PermissionMode, ProjectConfig, ProjectRecord, WorktreeKind,
        WorktreeRecord,
    };
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn rewind_restore_roundtrips_mutated_files_and_records_safety_backup() {
        let dir = tempdir().unwrap();
        let repo = dir.path();
        run_git(repo, &["init", "-b", "main"]).unwrap();
        run_git(repo, &["config", "user.email", "test@orca.local"]).unwrap();
        run_git(repo, &["config", "user.name", "Orca Test"]).unwrap();

        fs::write(repo.join("app.txt"), "v1\n").unwrap();
        run_git(repo, &["add", "app.txt"]).unwrap();
        run_git(repo, &["commit", "-m", "v1"]).unwrap();

        let db = CoreDb::open_in_memory().unwrap();
        db.upsert_project(&ProjectRecord {
            id: "p1".into(),
            name: "demo".into(),
            root_path: repo.to_string_lossy().into_owned(),
            config: ProjectConfig::default(),
            updated_at: 1,
        })
        .unwrap();
        db.upsert_worktree(&WorktreeRecord {
            id: "wt1".into(),
            project_id: "p1".into(),
            kind: WorktreeKind::GitWorktree,
            path: repo.to_string_lossy().into_owned(),
            branch: Some("main".into()),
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
            native_session_id: None,
            model: None,
            permission_mode: PermissionMode::Ask,
            context_epoch: 1,
            compaction_deadline_at: None,
            last_usage: None,
            status: "idle".into(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();

        // Capture checkpoint at v1
        let cp = RewindCheckpointService::capture(&db, "s1", "wt1", repo, "turn-1").unwrap();

        // Mutate tracked file and add untracked file
        fs::write(repo.join("app.txt"), "v2-broken\n").unwrap();
        run_git(repo, &["add", "app.txt"]).unwrap();
        fs::write(repo.join("temp_untracked.txt"), "junk\n").unwrap();

        // Reject non-tree SHA (e.g. commit SHA) before touching working tree
        let commit_sha = run_git(repo, &["rev-parse", "HEAD"]).unwrap();
        let bad_cp = RewindCheckpointRecord {
            git_tree_sha: commit_sha,
            ..cp.clone()
        };
        let err = RewindCheckpointService::restore(&db, &bad_cp, repo, true, false).unwrap_err();
        assert!(matches!(err, AcpError::Protocol(_)));

        // Restore valid checkpoint with safety backup and clean_untracked
        let res = RewindCheckpointService::restore(&db, &cp, repo, true, true).unwrap();
        assert_eq!(res.restored_tree_sha, cp.git_tree_sha);
        assert!(res.safety_backup_tree_sha.is_some());
        assert_eq!(fs::read_to_string(repo.join("app.txt")).unwrap(), "v1\n");
        assert!(!repo.join("temp_untracked.txt").exists());

        // Verify journal event recorded safety backup SHA
        let events = db.list_journal_events("s1", 0).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, "rewind.restore");
        assert_eq!(
            events[0].payload["safety_backup_tree_sha"].as_str(),
            res.safety_backup_tree_sha.as_deref()
        );
    }
}
