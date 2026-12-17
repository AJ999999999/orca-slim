use crate::StorageResult;
use orca_protocol::InsightKind;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

const INDEX_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS vault_sessions (
  session_id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  worktree_id TEXT NOT NULL,
  agent_kind TEXT NOT NULL,
  title TEXT,
  project_rev INTEGER NOT NULL DEFAULT 1,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_vault_sessions_project ON vault_sessions(project_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS vault_messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES vault_sessions(session_id) ON DELETE CASCADE,
  project_id TEXT NOT NULL,
  role TEXT NOT NULL,
  content TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_vault_messages_project ON vault_messages(project_id, session_id);

CREATE VIRTUAL TABLE IF NOT EXISTS vault_messages_fts USING fts5(
  content,
  content='vault_messages',
  content_rowid='id',
  tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS vault_messages_ai AFTER INSERT ON vault_messages BEGIN
  INSERT INTO vault_messages_fts(rowid, content) VALUES (new.id, new.content);
END;

CREATE TRIGGER IF NOT EXISTS vault_messages_ad AFTER DELETE ON vault_messages BEGIN
  INSERT INTO vault_messages_fts(vault_messages_fts, rowid, content) VALUES('delete', old.id, old.content);
END;

CREATE TABLE IF NOT EXISTS insights_decisions (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  worktree_id TEXT,
  session_id TEXT,
  run_id TEXT,
  kind TEXT NOT NULL CHECK(kind IN ('decision', 'failure_signature', 'convention', 'artifact')),
  summary TEXT NOT NULL,
  entities_json TEXT NOT NULL DEFAULT '[]',
  token_cost INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_insights_project ON insights_decisions(project_id, created_at DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS insights_fts USING fts5(
  summary,
  entities_json,
  content='insights_decisions',
  content_rowid='rowid',
  tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS insights_ai AFTER INSERT ON insights_decisions BEGIN
  INSERT INTO insights_fts(rowid, summary, entities_json) VALUES (new.rowid, new.summary, new.entities_json);
END;

CREATE TABLE IF NOT EXISTS ephemeral_cache (
  cache_key TEXT PRIMARY KEY,
  payload_json TEXT NOT NULL,
  expires_at INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultHit {
    pub message_id: i64,
    pub session_id: String,
    pub project_id: String,
    pub role: String,
    pub snippet: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsightRecord {
    pub id: String,
    pub project_id: String,
    pub worktree_id: Option<String>,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub kind: InsightKind,
    pub summary: String,
    pub entities: Vec<String>,
    pub token_cost: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultPage {
    pub hits: Vec<VaultHit>,
    pub next_cursor: Option<String>,
    pub total_in_snapshot: usize,
}

const MAX_ACTIVE_CURSORS: usize = 64;

struct CursorSnapshot {
    hits: Vec<VaultHit>,
    offset: usize,
}

/// Rebuildable search, insight-graph, and cache database (`orca-index.db`).
pub struct IndexDb {
    conn: Mutex<Connection>,
    cursors: Mutex<(VecDeque<String>, HashMap<String, CursorSnapshot>)>,
}

impl IndexDb {
    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(path)?;
        Self::init(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            cursors: Mutex::new((VecDeque::new(), HashMap::new())),
        })
    }

    pub fn open_in_memory() -> StorageResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            cursors: Mutex::new((VecDeque::new(), HashMap::new())),
        })
    }

    fn init(conn: &Connection) -> StorageResult<()> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(INDEX_SCHEMA)?;
        Ok(())
    }

    pub fn index_message(
        &self,
        session_id: &str,
        project_id: &str,
        worktree_id: &str,
        agent_kind: &str,
        role: &str,
        content: &str,
        created_at: i64,
    ) -> StorageResult<i64> {
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO vault_sessions (session_id, project_id, worktree_id, agent_kind, project_rev, updated_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)
             ON CONFLICT(session_id) DO UPDATE SET
               project_rev = vault_sessions.project_rev + 1,
               updated_at = excluded.updated_at",
            params![session_id, project_id, worktree_id, agent_kind, created_at],
        )?;
        tx.execute(
            "INSERT INTO vault_messages (session_id, project_id, role, content, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, project_id, role, content, created_at],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn search_vault(
        &self,
        query: &str,
        project_id: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<VaultHit>> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let lim = limit.clamp(1, 200) as i64;
        let mut hits = Vec::new();
        match project_id {
            Some(pid) => {
                let mut stmt = conn.prepare(
                    "SELECT m.id, m.session_id, m.project_id, m.role,
                            snippet(vault_messages_fts, 0, '[', ']', '...', 16), m.created_at
                     FROM vault_messages_fts
                     JOIN vault_messages m ON m.id = vault_messages_fts.rowid
                     WHERE vault_messages_fts MATCH ?1 AND m.project_id = ?2
                     ORDER BY bm25(vault_messages_fts)
                     LIMIT ?3",
                )?;
                let rows = stmt.query_map(params![query, pid, lim], |r| {
                    Ok(VaultHit {
                        message_id: r.get(0)?,
                        session_id: r.get(1)?,
                        project_id: r.get(2)?,
                        role: r.get(3)?,
                        snippet: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                })?;
                for row in rows {
                    hits.push(row?);
                }
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT m.id, m.session_id, m.project_id, m.role,
                            snippet(vault_messages_fts, 0, '[', ']', '...', 16), m.created_at
                     FROM vault_messages_fts
                     JOIN vault_messages m ON m.id = vault_messages_fts.rowid
                     WHERE vault_messages_fts MATCH ?1
                     ORDER BY bm25(vault_messages_fts)
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![query, lim], |r| {
                    Ok(VaultHit {
                        message_id: r.get(0)?,
                        session_id: r.get(1)?,
                        project_id: r.get(2)?,
                        role: r.get(3)?,
                        snippet: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                })?;
                for row in rows {
                    hits.push(row?);
                }
            }
        }
        Ok(hits)
    }

    /// Paginated search backed by bounded server-side snapshot cursors:
    /// - Tiny 36-byte cursor IDs (replaces 256 KiB base64url IPC cursors).
    /// - Immune to concurrent background writes across projects while paginating.
    pub fn search_vault_paged(
        &self,
        query: &str,
        project_id: Option<&str>,
        page_size: usize,
        cursor: Option<&str>,
    ) -> StorageResult<VaultPage> {
        let size = page_size.clamp(1, 100);
        if let Some(cid) = cursor {
            let mut guard = self.cursors.lock().expect("cursors lock poisoned");
            if let Some(snap) = guard.1.get_mut(cid) {
                let total = snap.hits.len();
                let start = snap.offset.min(total);
                let end = (start + size).min(total);
                let page_hits = snap.hits[start..end].to_vec();
                snap.offset = end;
                let next_cursor = if end < total {
                    Some(cid.to_string())
                } else {
                    guard.1.remove(cid);
                    None
                };
                return Ok(VaultPage {
                    hits: page_hits,
                    next_cursor,
                    total_in_snapshot: total,
                });
            }
        }

        let all_hits = self.search_vault(query, project_id, 500)?;
        let total = all_hits.len();
        let end = size.min(total);
        let page_hits = all_hits[..end].to_vec();
        let next_cursor = if end < total {
            let cid = Uuid::new_v4().to_string();
            let mut guard = self.cursors.lock().expect("cursors lock poisoned");
            while guard.0.len() >= MAX_ACTIVE_CURSORS {
                if let Some(old) = guard.0.pop_front() {
                    guard.1.remove(&old);
                }
            }
            guard.0.push_back(cid.clone());
            guard.1.insert(
                cid.clone(),
                CursorSnapshot {
                    hits: all_hits,
                    offset: end,
                },
            );
            Some(cid)
        } else {
            None
        };

        Ok(VaultPage {
            hits: page_hits,
            next_cursor,
            total_in_snapshot: total,
        })
    }

    /// Retrieves insights within a strict `max_tokens` budget (cross-project or scoped).
    pub fn query_insights(
        &self,
        query: Option<&str>,
        project_id: Option<&str>,
        max_tokens: i64,
        limit: usize,
    ) -> StorageResult<Vec<InsightRecord>> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let lim = limit.clamp(1, 100) as i64;
        let mut raw_rows = Vec::new();

        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
            String,
            String,
            i64,
            i64,
        )> {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        };

        match (query.filter(|q| !q.trim().is_empty()), project_id) {
            (Some(q), Some(pid)) => {
                let mut stmt = conn.prepare(
                    "SELECT d.id, d.project_id, d.worktree_id, d.session_id, d.run_id, d.kind,
                            d.summary, d.entities_json, d.token_cost, d.created_at
                     FROM insights_fts
                     JOIN insights_decisions d ON d.rowid = insights_fts.rowid
                     WHERE insights_fts MATCH ?1 AND d.project_id = ?2
                     ORDER BY bm25(insights_fts)
                     LIMIT ?3",
                )?;
                for r in stmt.query_map(params![q, pid, lim], map_row)? {
                    raw_rows.push(r?);
                }
            }
            (Some(q), None) => {
                let mut stmt = conn.prepare(
                    "SELECT d.id, d.project_id, d.worktree_id, d.session_id, d.run_id, d.kind,
                            d.summary, d.entities_json, d.token_cost, d.created_at
                     FROM insights_fts
                     JOIN insights_decisions d ON d.rowid = insights_fts.rowid
                     WHERE insights_fts MATCH ?1
                     ORDER BY bm25(insights_fts)
                     LIMIT ?2",
                )?;
                for r in stmt.query_map(params![q, lim], map_row)? {
                    raw_rows.push(r?);
                }
            }
            (None, Some(pid)) => {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, worktree_id, session_id, run_id, kind,
                            summary, entities_json, token_cost, created_at
                     FROM insights_decisions
                     WHERE project_id = ?1
                     ORDER BY created_at DESC
                     LIMIT ?2",
                )?;
                for r in stmt.query_map(params![pid, lim], map_row)? {
                    raw_rows.push(r?);
                }
            }
            (None, None) => {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, worktree_id, session_id, run_id, kind,
                            summary, entities_json, token_cost, created_at
                     FROM insights_decisions
                     ORDER BY created_at DESC
                     LIMIT ?1",
                )?;
                for r in stmt.query_map(params![lim], map_row)? {
                    raw_rows.push(r?);
                }
            }
        }

        let mut out = Vec::new();
        let mut used_tokens = 0i64;
        for (id, project_id, worktree_id, session_id, run_id, kind_s, summary, entities_json, token_cost, created_at) in raw_rows {
            if max_tokens > 0 && used_tokens + token_cost > max_tokens && !out.is_empty() {
                break;
            }
            let kind = match kind_s.as_str() {
                "decision" => InsightKind::Decision,
                "failure_signature" => InsightKind::FailureSignature,
                "convention" => InsightKind::Convention,
                _ => InsightKind::Artifact,
            };
            let entities: Vec<String> = serde_json::from_str(&entities_json).unwrap_or_default();
            used_tokens += token_cost;
            out.push(InsightRecord {
                id,
                project_id,
                worktree_id,
                session_id,
                run_id,
                kind,
                summary,
                entities,
                token_cost,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn insert_insight(&self, insight: &InsightRecord) -> StorageResult<()> {
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let entities_json = serde_json::to_string(&insight.entities)?;
        tx.execute(
            "INSERT INTO insights_decisions
               (id, project_id, worktree_id, session_id, run_id, kind, summary, entities_json, token_cost, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                insight.id,
                insight.project_id,
                insight.worktree_id,
                insight.session_id,
                insight.run_id,
                insight.kind.as_str(),
                insight.summary,
                entities_json,
                insight.token_cost,
                insight.created_at
            ],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fts5_search_scopes_by_indexed_project_id() {
        let db = IndexDb::open_in_memory().unwrap();
        db.index_message("s1", "proj-a", "wt1", "copilot", "assistant", "Fixed junction EPERM on Windows", 10)
            .unwrap();
        db.index_message("s2", "proj-b", "wt2", "antigravity", "assistant", "Fixed junction EPERM on Linux", 20)
            .unwrap();

        let all = db.search_vault("junction", None, 10).unwrap();
        assert_eq!(all.len(), 2);

        let scoped = db.search_vault("junction", Some("proj-a"), 10).unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].project_id, "proj-a");
    }

    #[test]
    fn server_side_snapshot_cursor_survives_concurrent_background_writes() {
        let db = IndexDb::open_in_memory().unwrap();
        for i in 0..5 {
            db.index_message(
                &format!("s-{i}"),
                "proj-a",
                "wt1",
                "copilot",
                "assistant",
                &format!("orca context benchmark item {i}"),
                100 + i,
            )
            .unwrap();
        }

        let page1 = db.search_vault_paged("benchmark", Some("proj-a"), 2, None).unwrap();
        assert_eq!(page1.hits.len(), 2);
        assert_eq!(page1.total_in_snapshot, 5);
        let cursor = page1.next_cursor.expect("expected next cursor");

        // Concurrent background write to another project AND same project!
        db.index_message("s-bg", "proj-b", "wt9", "antigravity", "assistant", "benchmark background", 999)
            .unwrap();
        db.index_message("s-bg2", "proj-a", "wt1", "copilot", "assistant", "benchmark concurrent", 1000)
            .unwrap();

        // Pagination continues cleanly with zero stale-generation failure!
        let page2 = db
            .search_vault_paged("benchmark", Some("proj-a"), 2, Some(&cursor))
            .unwrap();
        assert_eq!(page2.hits.len(), 2);
        let page3 = db
            .search_vault_paged("benchmark", Some("proj-a"), 2, page2.next_cursor.as_deref())
            .unwrap();
        assert_eq!(page3.hits.len(), 1);
        assert!(page3.next_cursor.is_none());
    }
}
