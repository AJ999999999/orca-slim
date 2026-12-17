use crate::{CoreDb, StorageResult};
use chrono::Utc;
use orca_protocol::{DiffCommentRecord, ProjectConfig, RewindCheckpointRecord};
use rusqlite::{params, OptionalExtension, TransactionBehavior};

pub const DIFF_COMMENTS_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS diff_comments (
  id TEXT PRIMARY KEY,
  worktree_id TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
  file_path TEXT NOT NULL,
  side TEXT NOT NULL CHECK(side IN ('old', 'new')),
  line_number INTEGER NOT NULL,
  end_line_number INTEGER,
  body TEXT NOT NULL,
  author TEXT NOT NULL,
  resolved INTEGER NOT NULL DEFAULT 0,
  session_id TEXT REFERENCES agent_sessions(id) ON DELETE SET NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_diff_comments_wt_file ON diff_comments(worktree_id, file_path);
"#;

fn hook_trust_key(project_id: &str) -> String {
    format!("hooks.trust.{project_id}")
}

impl CoreDb {
    pub fn ensure_diff_comments_schema(&self) -> StorageResult<()> {
        let conn = self.lock_conn();
        conn.execute_batch(DIFF_COMMENTS_SCHEMA)?;
        Ok(())
    }

    pub fn create_diff_comment(&self, comment: &DiffCommentRecord) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO diff_comments
               (id, worktree_id, file_path, side, line_number, end_line_number, body, author,
                resolved, session_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                comment.id,
                comment.worktree_id,
                comment.file_path,
                comment.side,
                comment.line_number,
                comment.end_line_number,
                comment.body,
                comment.author,
                if comment.resolved { 1i64 } else { 0i64 },
                comment.session_id,
                comment.created_at,
                comment.updated_at,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_diff_comments(
        &self,
        worktree_id: &str,
        file_path: Option<&str>,
    ) -> StorageResult<Vec<DiffCommentRecord>> {
        let conn = self.lock_conn();
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<DiffCommentRecord> {
            Ok(DiffCommentRecord {
                id: r.get(0)?,
                worktree_id: r.get(1)?,
                file_path: r.get(2)?,
                side: r.get(3)?,
                line_number: r.get(4)?,
                end_line_number: r.get(5)?,
                body: r.get(6)?,
                author: r.get(7)?,
                resolved: r.get::<_, i64>(8)? != 0,
                session_id: r.get(9)?,
                created_at: r.get(10)?,
                updated_at: r.get(11)?,
            })
        };

        let mut out = Vec::new();
        match file_path {
            Some(fp) => {
                let mut stmt = conn.prepare(
                    "SELECT id, worktree_id, file_path, side, line_number, end_line_number,
                            body, author, resolved, session_id, created_at, updated_at
                     FROM diff_comments
                     WHERE worktree_id = ?1 AND file_path = ?2
                     ORDER BY line_number ASC, created_at ASC",
                )?;
                for row in stmt.query_map(params![worktree_id, fp], map_row)? {
                    out.push(row?);
                }
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, worktree_id, file_path, side, line_number, end_line_number,
                            body, author, resolved, session_id, created_at, updated_at
                     FROM diff_comments
                     WHERE worktree_id = ?1
                     ORDER BY file_path ASC, line_number ASC, created_at ASC",
                )?;
                for row in stmt.query_map(params![worktree_id], map_row)? {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    pub fn resolve_diff_comment(&self, id: &str, resolved: bool) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Utc::now().timestamp_millis();
        let affected = tx.execute(
            "UPDATE diff_comments SET resolved = ?1, updated_at = ?2 WHERE id = ?3",
            params![if resolved { 1i64 } else { 0i64 }, now, id],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn delete_diff_comment(&self, id: &str) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute("DELETE FROM diff_comments WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn get_rewind_checkpoint(&self, id: &str) -> StorageResult<Option<RewindCheckpointRecord>> {
        let conn = self.lock_conn();
        let rec = conn
            .query_row(
                "SELECT id, session_id, worktree_id, turn_id, git_tree_sha, created_at
                 FROM rewind_checkpoints WHERE id = ?1",
                params![id],
                |r| {
                    Ok(RewindCheckpointRecord {
                        id: r.get(0)?,
                        session_id: r.get(1)?,
                        worktree_id: r.get(2)?,
                        turn_id: r.get(3)?,
                        git_tree_sha: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(rec)
    }

    pub fn get_trusted_hook_hash(&self, project_id: &str) -> StorageResult<Option<String>> {
        let val = self.get_setting(&hook_trust_key(project_id))?;
        Ok(val.and_then(|v| v.as_str().map(ToOwned::to_owned)))
    }

    pub fn set_trusted_hook_hash(
        &self,
        project_id: &str,
        trust_sha256: Option<&str>,
    ) -> StorageResult<()> {
        let key = hook_trust_key(project_id);
        match trust_sha256 {
            Some(hash) => self.set_setting(&key, &serde_json::Value::String(hash.to_string())),
            None => {
                self.assert_active()?;
                let mut conn = self.lock_conn();
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
                tx.commit()?;
                Ok(())
            }
        }
    }

    pub fn update_project_config(
        &self,
        project_id: &str,
        config: &ProjectConfig,
    ) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let config_json = serde_json::to_string(config)?;
        let now = Utc::now().timestamp_millis();
        let affected = tx.execute(
            "UPDATE projects SET config_json = ?1, updated_at = ?2 WHERE id = ?3",
            params![config_json, now, project_id],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{
        AgentKind, AgentSessionRecord, PermissionMode, ProjectRecord, WorktreeKind, WorktreeRecord,
    };

    fn seed_project_worktree_session(db: &CoreDb) {
        db.ensure_diff_comments_schema().unwrap();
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
            kind: WorktreeKind::GitWorktree,
            path: "/tmp/demo-wt1".into(),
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
    }

    #[test]
    fn diff_comments_crud_and_cascade_invariants() {
        let db = CoreDb::open_in_memory().unwrap();
        seed_project_worktree_session(&db);

        let c1 = DiffCommentRecord {
            id: "c1".into(),
            worktree_id: "wt1".into(),
            file_path: "src/lib.rs".into(),
            side: "new".into(),
            line_number: 42,
            end_line_number: Some(45),
            body: "Check error handling".into(),
            author: "reviewer".into(),
            resolved: false,
            session_id: Some("s1".into()),
            created_at: 10,
            updated_at: 10,
        };
        db.create_diff_comment(&c1).unwrap();

        let listed = db.list_diff_comments("wt1", Some("src/lib.rs")).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].body, "Check error handling");
        assert!(!listed[0].resolved);

        assert!(db.resolve_diff_comment("c1", true).unwrap());
        let after_resolve = db.list_diff_comments("wt1", None).unwrap();
        assert!(after_resolve[0].resolved);

        // Deleting the session must SET NULL on session_id without deleting the comment.
        {
            let conn = db.lock_conn();
            conn.execute("DELETE FROM agent_sessions WHERE id = 's1'", [])
                .unwrap();
        }
        let after_sess_del = db.list_diff_comments("wt1", None).unwrap();
        assert_eq!(after_sess_del.len(), 1);
        assert_eq!(after_sess_del[0].session_id, None);

        // Deleting the worktree must CASCADE delete the comment.
        assert!(db.delete_worktree("wt1").unwrap());
        let after_wt_del = db.list_diff_comments("wt1", None).unwrap();
        assert!(after_wt_del.is_empty());
    }

    #[test]
    fn rewind_checkpoint_lookup_and_hook_trust_roundtrip() {
        let db = CoreDb::open_in_memory().unwrap();
        seed_project_worktree_session(&db);

        let cp = RewindCheckpointRecord {
            id: "cp1".into(),
            session_id: "s1".into(),
            worktree_id: "wt1".into(),
            turn_id: "t1".into(),
            git_tree_sha: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".into(),
            created_at: 100,
        };
        db.insert_rewind_checkpoint(&cp).unwrap();
        assert_eq!(db.get_rewind_checkpoint("cp1").unwrap(), Some(cp));
        assert_eq!(db.get_rewind_checkpoint("missing").unwrap(), None);

        assert_eq!(db.get_trusted_hook_hash("p1").unwrap(), None);
        db.set_trusted_hook_hash("p1", Some("deadbeef")).unwrap();
        assert_eq!(
            db.get_trusted_hook_hash("p1").unwrap(),
            Some("deadbeef".into())
        );
        db.set_trusted_hook_hash("p1", None).unwrap();
        assert_eq!(db.get_trusted_hook_hash("p1").unwrap(), None);
    }
}
