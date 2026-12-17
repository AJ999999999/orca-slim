use crate::{CoreDb, StorageError, StorageResult};
use chrono::Utc;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub project_id: String,
    pub worktree_id: String,
    pub goal_text: String,
    pub status: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub run_id: String,
    pub parent_task_id: Option<String>,
    pub assigned_agent: String,
    pub spec: serde_json::Value,
    pub status: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DispatchCreated {
    pub dispatch_id: String,
    pub task_id: String,
    /// Single-use capability token embedded in `orca brief <dispatch_id> --nonce <nonce>`.
    pub nonce: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DispatchBrief {
    pub dispatch_id: String,
    pub task_id: String,
    pub handoff_packet: serde_json::Value,
    pub brief_fetched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailboxMessageRecord {
    pub seq: i64,
    pub run_id: String,
    pub from_session_id: Option<String>,
    pub to_session_id: Option<String>,
    pub kind: String,
    pub body: serde_json::Value,
    pub created_at: i64,
}

/// RFC 2104 HMAC-SHA256 over `dispatch_id || ':' || nonce` using a per-daemon secret.
pub fn compute_dispatch_nonce_hmac(secret: &[u8], dispatch_id: &str, nonce: &str) -> String {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if secret.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(secret);
        key_block[..hashed.len()].copy_from_slice(&hashed);
    } else {
        key_block[..secret.len()].copy_from_slice(secret);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(dispatch_id.as_bytes());
    inner.update(b":");
    inner.update(nonce.as_bytes());
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    hex::encode(outer.finalize())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl CoreDb {
    pub fn create_run(
        &self,
        project_id: &str,
        worktree_id: &str,
        goal_text: &str,
    ) -> StorageResult<RunRecord> {
        self.assert_active()?;
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO runs (id, project_id, worktree_id, goal_text, status, created_at)
             VALUES (?1, ?2, ?3, ?4, 'active', ?5)",
            params![id, project_id, worktree_id, goal_text, now],
        )?;
        tx.commit()?;
        Ok(RunRecord {
            id,
            project_id: project_id.to_string(),
            worktree_id: worktree_id.to_string(),
            goal_text: goal_text.to_string(),
            status: "active".into(),
            created_at: now,
        })
    }

    pub fn create_task(
        &self,
        run_id: &str,
        parent_task_id: Option<&str>,
        assigned_agent: &str,
        spec: &serde_json::Value,
    ) -> StorageResult<TaskRecord> {
        self.assert_active()?;
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let spec_json = serde_json::to_string(spec)?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO tasks (id, run_id, parent_task_id, assigned_agent, spec_json, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6)",
            params![id, run_id, parent_task_id, assigned_agent, spec_json, now],
        )?;
        tx.commit()?;
        Ok(TaskRecord {
            id,
            run_id: run_id.to_string(),
            parent_task_id: parent_task_id.map(ToOwned::to_owned),
            assigned_agent: assigned_agent.to_string(),
            spec: spec.clone(),
            status: "queued".into(),
            updated_at: now,
        })
    }

    /// Creates a dispatch with a single-use HMAC-SHA256 fetch nonce (fail-closed P0-1 fix).
    pub fn create_dispatch(
        &self,
        task_id: &str,
        session_id: Option<&str>,
        handoff_packet: &serde_json::Value,
        hmac_secret: &[u8],
        ttl_ms: i64,
    ) -> StorageResult<DispatchCreated> {
        self.assert_active()?;
        let dispatch_id = Uuid::new_v4().to_string();
        let nonce = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let nonce_hash = compute_dispatch_nonce_hmac(hmac_secret, &dispatch_id, &nonce);
        let packet_json = serde_json::to_string(handoff_packet)?;
        let expires_at = Utc::now().timestamp_millis() + ttl_ms.max(1_000);

        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO dispatches (id, task_id, session_id, handoff_packet_json, nonce_hash, brief_fetched_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)",
            params![dispatch_id, task_id, session_id, packet_json, nonce_hash, expires_at],
        )?;
        tx.commit()?;

        Ok(DispatchCreated {
            dispatch_id,
            task_id: task_id.to_string(),
            nonce,
            expires_at,
        })
    }

    /// Fail-closed dispatch brief fetch:
    /// - Requires valid non-empty HMAC nonce matching `nonce_hash`.
    /// - Rejects expired nonces and single-use replays (`brief_fetched_at IS NOT NULL`).
    /// - NEVER mutates `brief_fetched_at` on rejection.
    pub fn fetch_dispatch_brief(
        &self,
        dispatch_id: &str,
        nonce: &str,
        hmac_secret: &[u8],
        now_ms: i64,
    ) -> StorageResult<DispatchBrief> {
        self.assert_active()?;
        if nonce.trim().is_empty() {
            return Err(StorageError::Forbidden("missing dispatch nonce".into()));
        }

        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(String, String, String, Option<i64>, i64)> = tx
            .query_row(
                "SELECT task_id, handoff_packet_json, nonce_hash, brief_fetched_at, expires_at
                 FROM dispatches WHERE id = ?1",
                params![dispatch_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;

        let Some((task_id, packet_json, stored_hash, fetched_at, expires_at)) = row else {
            return Err(StorageError::Forbidden("invalid dispatch".into()));
        };

        let expected = compute_dispatch_nonce_hmac(hmac_secret, dispatch_id, nonce);
        if !constant_time_eq(expected.as_bytes(), stored_hash.as_bytes()) {
            return Err(StorageError::Forbidden("invalid dispatch nonce".into()));
        }
        if now_ms > expires_at {
            return Err(StorageError::Forbidden("dispatch nonce expired".into()));
        }
        if fetched_at.is_some() {
            return Err(StorageError::Forbidden(
                "dispatch nonce already consumed".into(),
            ));
        }

        let updated = tx.execute(
            "UPDATE dispatches SET brief_fetched_at = ?1 WHERE id = ?2 AND brief_fetched_at IS NULL",
            params![now_ms, dispatch_id],
        )?;
        if updated != 1 {
            return Err(StorageError::Forbidden(
                "dispatch nonce already consumed".into(),
            ));
        }
        tx.commit()?;

        Ok(DispatchBrief {
            dispatch_id: dispatch_id.to_string(),
            task_id,
            handoff_packet: serde_json::from_str(&packet_json)?,
            brief_fetched_at: now_ms,
        })
    }

    pub fn post_mailbox_message(
        &self,
        run_id: &str,
        from_session_id: Option<&str>,
        to_session_id: Option<&str>,
        kind: &str,
        body: &serde_json::Value,
    ) -> StorageResult<MailboxMessageRecord> {
        self.assert_active()?;
        let body_json = serde_json::to_string(body)?;
        let now = Utc::now().timestamp_millis();
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO mailbox_messages (run_id, from_session_id, to_session_id, kind, body_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![run_id, from_session_id, to_session_id, kind, body_json, now],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(MailboxMessageRecord {
            seq,
            run_id: run_id.to_string(),
            from_session_id: from_session_id.map(ToOwned::to_owned),
            to_session_id: to_session_id.map(ToOwned::to_owned),
            kind: kind.to_string(),
            body: body.clone(),
            created_at: now,
        })
    }

    pub fn read_mailbox_messages(
        &self,
        run_id: &str,
        since_seq: i64,
    ) -> StorageResult<Vec<MailboxMessageRecord>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT seq, run_id, from_session_id, to_session_id, kind, body_json, created_at
             FROM mailbox_messages WHERE run_id = ?1 AND seq > ?2 ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map(params![run_id, since_seq], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, run_id, from_session_id, to_session_id, kind, body_json, created_at) = row?;
            out.push(MailboxMessageRecord {
                seq,
                run_id,
                from_session_id,
                to_session_id,
                kind,
                body: serde_json::from_str(&body_json)?,
                created_at,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{ProjectConfig, ProjectRecord, WorktreeKind, WorktreeRecord};

    #[test]
    fn dispatch_brief_auth_fails_closed_on_bad_expired_and_replayed_nonces() {
        let db = CoreDb::open_in_memory().unwrap();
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
            path: "/tmp/demo".into(),
            branch: Some("main".into()),
            members: vec![],
            archived_at: None,
            created_at: 1,
        })
        .unwrap();

        let run = db.create_run("p1", "wt1", "Ship M4").unwrap();
        let task = db
            .create_task(&run.id, None, "antigravity", &serde_json::json!({ "step": 1 }))
            .unwrap();
        let secret = b"test-daemon-hmac-secret";
        let disp = db
            .create_dispatch(
                &task.id,
                None,
                &serde_json::json!({ "goal": "Ship M4" }),
                secret,
                60_000,
            )
            .unwrap();
        let now = disp.expires_at - 30_000;

        // 1. Missing nonce -> forbidden (and does NOT stamp brief_fetched_at)
        assert!(matches!(
            db.fetch_dispatch_brief(&disp.dispatch_id, "", secret, now),
            Err(StorageError::Forbidden(_))
        ));
        // 2. Wrong nonce -> forbidden (and does NOT stamp brief_fetched_at)
        assert!(matches!(
            db.fetch_dispatch_brief(&disp.dispatch_id, "wrong-nonce", secret, now),
            Err(StorageError::Forbidden(_))
        ));
        // 3. Expired nonce -> forbidden
        assert!(matches!(
            db.fetch_dispatch_brief(&disp.dispatch_id, &disp.nonce, secret, disp.expires_at + 1),
            Err(StorageError::Forbidden(_))
        ));
        // 4. Valid first fetch -> succeeds!
        let brief = db
            .fetch_dispatch_brief(&disp.dispatch_id, &disp.nonce, secret, now)
            .unwrap();
        assert_eq!(brief.handoff_packet["goal"], "Ship M4");
        // 5. Single-use replay -> forbidden!
        assert!(matches!(
            db.fetch_dispatch_brief(&disp.dispatch_id, &disp.nonce, secret, now + 1),
            Err(StorageError::Forbidden(_))
        ));
    }
}
