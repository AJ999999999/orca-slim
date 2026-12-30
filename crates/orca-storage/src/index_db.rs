use crate::StorageResult;
use orca_protocol::InsightKind;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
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
  kind TEXT NOT NULL CHECK(kind IN ('decision', 'failure_signature', 'convention', 'artifact', 'judgment_asset')),
  summary TEXT NOT NULL,
  entities_json TEXT NOT NULL DEFAULT '[]',
  token_cost INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  seen_count INTEGER NOT NULL DEFAULT 1,
  last_seen_at INTEGER,
  expires_at INTEGER,
  salience_gate TEXT,
  promoted_at INTEGER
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

CREATE TRIGGER IF NOT EXISTS insights_ad AFTER DELETE ON insights_decisions BEGIN
  INSERT INTO insights_fts(insights_fts, rowid, summary, entities_json)
    VALUES('delete', old.rowid, old.summary, old.entities_json);
END;

CREATE TRIGGER IF NOT EXISTS insights_au AFTER UPDATE ON insights_decisions BEGIN
  INSERT INTO insights_fts(insights_fts, rowid, summary, entities_json)
    VALUES('delete', old.rowid, old.summary, old.entities_json);
  INSERT INTO insights_fts(rowid, summary, entities_json)
    VALUES (new.rowid, new.summary, new.entities_json);
END;

CREATE TABLE IF NOT EXISTS ephemeral_cache (
  cache_key TEXT PRIMARY KEY,
  payload_json TEXT NOT NULL,
  expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS harvester_checkpoints (
  source_key TEXT PRIMARY KEY,
  byte_offset INTEGER NOT NULL DEFAULT 0,
  messages_indexed INTEGER NOT NULL DEFAULT 0,
  signals_found INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS harvested_signals (
  id TEXT PRIMARY KEY,
  source_session_id TEXT NOT NULL,
  project_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  summary TEXT NOT NULL,
  quote TEXT NOT NULL,
  evidence_ref TEXT NOT NULL,
  metadata_json TEXT NOT NULL DEFAULT '{}',
  consolidated_at INTEGER,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_harvested_signals_project
  ON harvested_signals(project_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_harvested_signals_unconsolidated
  ON harvested_signals(consolidated_at, created_at DESC);

CREATE TABLE IF NOT EXISTS knowledge_index (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL,
  scope_id TEXT,
  kind TEXT NOT NULL,
  status TEXT NOT NULL,
  trust_tier TEXT NOT NULL,
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts USING fts5(
  title,
  body,
  content='knowledge_index',
  content_rowid='rowid',
  tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS knowledge_ai AFTER INSERT ON knowledge_index BEGIN
  INSERT INTO knowledge_fts(rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;

CREATE TRIGGER IF NOT EXISTS knowledge_ad AFTER DELETE ON knowledge_index BEGIN
  INSERT INTO knowledge_fts(knowledge_fts, rowid, title, body)
    VALUES('delete', old.rowid, old.title, old.body);
END;

CREATE TRIGGER IF NOT EXISTS knowledge_au AFTER UPDATE ON knowledge_index BEGIN
  INSERT INTO knowledge_fts(knowledge_fts, rowid, title, body)
    VALUES('delete', old.rowid, old.title, old.body);
  INSERT INTO knowledge_fts(rowid, title, body)
    VALUES (new.rowid, new.title, new.body);
END;

CREATE TABLE IF NOT EXISTS skills_index (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL,
  traits TEXT NOT NULL DEFAULT '',
  bot_roles TEXT NOT NULL DEFAULT '',
  applies_when TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'active',
  updated_at INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS skills_fts USING fts5(
  name,
  description,
  traits,
  bot_roles,
  applies_when,
  content='skills_index',
  content_rowid='rowid',
  tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS skills_ai AFTER INSERT ON skills_index BEGIN
  INSERT INTO skills_fts(rowid, name, description, traits, bot_roles, applies_when)
    VALUES (new.rowid, new.name, new.description, new.traits, new.bot_roles, new.applies_when);
END;

CREATE TRIGGER IF NOT EXISTS skills_ad AFTER DELETE ON skills_index BEGIN
  INSERT INTO skills_fts(skills_fts, rowid, name, description, traits, bot_roles, applies_when)
    VALUES('delete', old.rowid, old.name, old.description, old.traits, old.bot_roles, old.applies_when);
END;

CREATE TRIGGER IF NOT EXISTS skills_au AFTER UPDATE ON skills_index BEGIN
  INSERT INTO skills_fts(skills_fts, rowid, name, description, traits, bot_roles, applies_when)
    VALUES('delete', old.rowid, old.name, old.description, old.traits, old.bot_roles, old.applies_when);
  INSERT INTO skills_fts(rowid, name, description, traits, bot_roles, applies_when)
    VALUES (new.rowid, new.name, new.description, new.traits, new.bot_roles, new.applies_when);
END;
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillFtsHit {
    pub id: String,
    pub name: String,
    pub description: String,
    pub traits: String,
    pub bot_roles: String,
    pub applies_when: String,
    pub status: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeFtsHit {
    pub id: String,
    pub scope: String,
    pub scope_id: Option<String>,
    pub kind: String,
    pub status: String,
    pub trust_tier: String,
    pub title: String,
    pub body: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarvesterCheckpoint {
    pub source_key: String,
    pub byte_offset: u64,
    pub messages_indexed: i64,
    pub signals_found: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarvestedSignalRecord {
    pub id: String,
    pub source_session_id: String,
    pub project_id: String,
    pub kind: String,
    pub summary: String,
    pub quote: String,
    pub evidence_ref: String,
    pub metadata_json: String,
    pub consolidated_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct PendingVaultMessage {
    pub role: String,
    pub content: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultStats {
    pub sessions: i64,
    pub messages: i64,
    pub signals: i64,
    pub unconsolidated_signals: i64,
    pub insights: i64,
}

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
pub struct SynapticTagRecord {
    pub insight: InsightRecord,
    pub seen_count: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    pub salience_gate: Option<String>,
    pub promoted_at: Option<i64>,
}

pub const SYNAPTIC_TAG_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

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

fn sanitize_fts5_query(raw: &str) -> String {
    raw.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '/' | '\\' | ':' | '?' | '*' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.'
            )
    })
    .map(str::trim)
    .filter(|t| !t.is_empty())
    .filter(|t| !t.chars().all(|c| !c.is_alphanumeric() && c != '_'))
    .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
    .collect::<Vec<_>>()
    .join(" ")
}

impl IndexDb {
    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let mut conn = Connection::open(path)?;
        Self::init(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            cursors: Mutex::new((VecDeque::new(), HashMap::new())),
        })
    }

    pub fn open_in_memory() -> StorageResult<Self> {
        let mut conn = Connection::open_in_memory()?;
        Self::init(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            cursors: Mutex::new((VecDeque::new(), HashMap::new())),
        })
    }

    fn init(conn: &mut Connection) -> StorageResult<()> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(INDEX_SCHEMA)?;
        Self::migrate(conn)?;
        Ok(())
    }

    fn migrate(conn: &mut Connection) -> StorageResult<()> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(
                "DROP TRIGGER IF EXISTS insights_ai;
                 DROP TRIGGER IF EXISTS insights_ad;
                 DROP TRIGGER IF EXISTS insights_au;
                 DROP TABLE IF EXISTS insights_fts;

                 CREATE TABLE insights_decisions_new (
                   id TEXT PRIMARY KEY,
                   project_id TEXT NOT NULL,
                   worktree_id TEXT,
                   session_id TEXT,
                   run_id TEXT,
                   kind TEXT NOT NULL CHECK(kind IN ('decision', 'failure_signature', 'convention', 'artifact', 'judgment_asset')),
                   summary TEXT NOT NULL,
                   entities_json TEXT NOT NULL DEFAULT '[]',
                   token_cost INTEGER NOT NULL DEFAULT 0,
                   created_at INTEGER NOT NULL
                 );

                 INSERT INTO insights_decisions_new
                   (id, project_id, worktree_id, session_id, run_id, kind, summary, entities_json, token_cost, created_at)
                 SELECT id, project_id, worktree_id, session_id, run_id, kind, summary, entities_json, token_cost, created_at
                 FROM insights_decisions;

                 DROP TABLE insights_decisions;
                 ALTER TABLE insights_decisions_new RENAME TO insights_decisions;
                 CREATE INDEX IF NOT EXISTS idx_insights_project ON insights_decisions(project_id, created_at DESC);

                 CREATE VIRTUAL TABLE insights_fts USING fts5(
                   summary,
                   entities_json,
                   content='insights_decisions',
                   content_rowid='rowid',
                   tokenize='unicode61'
                 );

                 INSERT INTO insights_fts(rowid, summary, entities_json)
                 SELECT rowid, summary, entities_json FROM insights_decisions;

                 CREATE TRIGGER insights_ai AFTER INSERT ON insights_decisions BEGIN
                   INSERT INTO insights_fts(rowid, summary, entities_json) VALUES (new.rowid, new.summary, new.entities_json);
                 END;

                 CREATE TRIGGER insights_ad AFTER DELETE ON insights_decisions BEGIN
                   INSERT INTO insights_fts(insights_fts, rowid, summary, entities_json)
                     VALUES('delete', old.rowid, old.summary, old.entities_json);
                 END;

                 CREATE TRIGGER insights_au AFTER UPDATE ON insights_decisions BEGIN
                   INSERT INTO insights_fts(insights_fts, rowid, summary, entities_json)
                     VALUES('delete', old.rowid, old.summary, old.entities_json);
                   INSERT INTO insights_fts(rowid, summary, entities_json)
                     VALUES (new.rowid, new.summary, new.entities_json);
                 END;

                 PRAGMA user_version = 1;",
            )?;
            tx.commit()?;
        }
        let mut cols = std::collections::HashSet::new();
        {
            let mut stmt = conn.prepare("PRAGMA table_info(insights_decisions)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for row in rows {
                cols.insert(row?);
            }
        }
        for (col, sql) in [
            (
                "seen_count",
                "ALTER TABLE insights_decisions ADD COLUMN seen_count INTEGER NOT NULL DEFAULT 1",
            ),
            (
                "last_seen_at",
                "ALTER TABLE insights_decisions ADD COLUMN last_seen_at INTEGER",
            ),
            (
                "expires_at",
                "ALTER TABLE insights_decisions ADD COLUMN expires_at INTEGER",
            ),
            (
                "salience_gate",
                "ALTER TABLE insights_decisions ADD COLUMN salience_gate TEXT",
            ),
            (
                "promoted_at",
                "ALTER TABLE insights_decisions ADD COLUMN promoted_at INTEGER",
            ),
        ] {
            if !cols.contains(col) {
                conn.execute_batch(sql)?;
            }
        }
        Ok(())
    }

    pub fn batch_index_vault_messages(
        &self,
        session_id: &str,
        project_id: &str,
        worktree_id: &str,
        agent_kind: &str,
        title: Option<&str>,
        messages: &[PendingVaultMessage],
    ) -> StorageResult<usize> {
        if messages.is_empty() {
            return Ok(0);
        }
        let updated_at = messages
            .iter()
            .map(|m| m.created_at)
            .max()
            .unwrap_or(0);
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO vault_sessions (session_id, project_id, worktree_id, agent_kind, title, project_rev, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)
             ON CONFLICT(session_id) DO UPDATE SET
               project_id = excluded.project_id,
               worktree_id = excluded.worktree_id,
               title = COALESCE(excluded.title, vault_sessions.title),
               project_rev = vault_sessions.project_rev + 1,
               updated_at = MAX(vault_sessions.updated_at, excluded.updated_at)",
            params![session_id, project_id, worktree_id, agent_kind, title, updated_at],
        )?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO vault_messages (session_id, project_id, role, content, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for msg in messages {
                if msg.content.trim().is_empty() {
                    continue;
                }
                stmt.execute(params![
                    session_id,
                    project_id,
                    msg.role,
                    msg.content,
                    msg.created_at
                ])?;
                inserted += 1;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn get_harvester_checkpoint(
        &self,
        source_key: &str,
    ) -> StorageResult<Option<HarvesterCheckpoint>> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let row = conn
            .query_row(
                "SELECT source_key, byte_offset, messages_indexed, signals_found, updated_at
                 FROM harvester_checkpoints WHERE source_key = ?1",
                params![source_key],
                |r| {
                    Ok(HarvesterCheckpoint {
                        source_key: r.get(0)?,
                        byte_offset: r.get::<_, i64>(1)?.max(0) as u64,
                        messages_indexed: r.get(2)?,
                        signals_found: r.get(3)?,
                        updated_at: r.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn upsert_harvester_checkpoint(
        &self,
        source_key: &str,
        byte_offset: u64,
        delta_messages: i64,
        delta_signals: i64,
        updated_at: i64,
    ) -> StorageResult<()> {
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO harvester_checkpoints
               (source_key, byte_offset, messages_indexed, signals_found, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(source_key) DO UPDATE SET
               byte_offset = excluded.byte_offset,
               messages_indexed = harvester_checkpoints.messages_indexed + excluded.messages_indexed,
               signals_found = harvester_checkpoints.signals_found + excluded.signals_found,
               updated_at = excluded.updated_at",
            params![
                source_key,
                byte_offset as i64,
                delta_messages,
                delta_signals,
                updated_at
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn insert_harvested_signals_batch(
        &self,
        signals: &[HarvestedSignalRecord],
    ) -> StorageResult<usize> {
        if signals.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO harvested_signals
                   (id, source_session_id, project_id, kind, summary, quote, evidence_ref, metadata_json, consolidated_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for s in signals {
                let n = stmt.execute(params![
                    s.id,
                    s.source_session_id,
                    s.project_id,
                    s.kind,
                    s.summary,
                    s.quote,
                    s.evidence_ref,
                    s.metadata_json,
                    s.consolidated_at,
                    s.created_at
                ])?;
                inserted += n;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_harvested_signals(
        &self,
        project_id: Option<&str>,
        unconsolidated_only: bool,
        limit: usize,
    ) -> StorageResult<Vec<HarvestedSignalRecord>> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let lim = limit.clamp(1, 500) as i64;
        let mut sql = String::from(
            "SELECT id, source_session_id, project_id, kind, summary, quote, evidence_ref, metadata_json, consolidated_at, created_at
             FROM harvested_signals WHERE 1=1",
        );
        if project_id.is_some() {
            sql.push_str(" AND project_id = ?1");
        }
        if unconsolidated_only {
            sql.push_str(" AND consolidated_at IS NULL");
        }
        sql.push_str(" ORDER BY created_at DESC LIMIT ");
        sql.push_str(&lim.to_string());
        let mut stmt = conn.prepare(&sql)?;
        let map_row = |r: &rusqlite::Row<'_>| {
            Ok(HarvestedSignalRecord {
                id: r.get(0)?,
                source_session_id: r.get(1)?,
                project_id: r.get(2)?,
                kind: r.get(3)?,
                summary: r.get(4)?,
                quote: r.get(5)?,
                evidence_ref: r.get(6)?,
                metadata_json: r.get(7)?,
                consolidated_at: r.get(8)?,
                created_at: r.get(9)?,
            })
        };
        let mut out = Vec::new();
        if let Some(pid) = project_id {
            for r in stmt.query_map(params![pid], map_row)? {
                out.push(r?);
            }
        } else {
            for r in stmt.query_map([], map_row)? {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn mark_signals_consolidated(
        &self,
        signal_ids: &[String],
        now_ms: i64,
    ) -> StorageResult<usize> {
        if signal_ids.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut updated = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE harvested_signals SET consolidated_at = ?2 WHERE id = ?1 AND consolidated_at IS NULL",
            )?;
            for id in signal_ids {
                updated += stmt.execute(params![id, now_ms])?;
            }
        }
        tx.commit()?;
        Ok(updated)
    }

    pub fn vault_stats(&self) -> StorageResult<VaultStats> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let sessions: i64 = conn.query_row("SELECT COUNT(*) FROM vault_sessions", [], |r| r.get(0))?;
        let messages: i64 = conn.query_row("SELECT COUNT(*) FROM vault_messages", [], |r| r.get(0))?;
        let signals: i64 = conn.query_row("SELECT COUNT(*) FROM harvested_signals", [], |r| r.get(0))?;
        let unconsolidated_signals: i64 = conn.query_row(
            "SELECT COUNT(*) FROM harvested_signals WHERE consolidated_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        let insights: i64 = conn.query_row("SELECT COUNT(*) FROM insights_decisions", [], |r| r.get(0))?;
        Ok(VaultStats {
            sessions,
            messages,
            signals,
            unconsolidated_signals,
            insights,
        })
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

    fn run_vault_fts_query(
        conn: &Connection,
        query: &str,
        project_id: Option<&str>,
        lim: i64,
    ) -> StorageResult<Vec<VaultHit>> {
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

    pub fn search_vault(
        &self,
        query: &str,
        project_id: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<VaultHit>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().expect("index db lock poisoned");
        let lim = limit.clamp(1, 200) as i64;
        let has_unsafe_punct = trimmed.chars().any(|c| {
            matches!(
                c,
                '-' | '/' | '\\' | ':' | '?' | '*' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.'
            )
        });
        if !has_unsafe_punct {
            if let Ok(hits) = Self::run_vault_fts_query(&conn, trimmed, project_id, lim) {
                return Ok(hits);
            }
        }
        let safe = sanitize_fts5_query(trimmed);
        if safe.is_empty() {
            return Ok(Vec::new());
        }
        Self::run_vault_fts_query(&conn, &safe, project_id, lim)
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
            let kind = InsightKind::from_db(&kind_s)
                .ok_or_else(|| crate::StorageError::InvalidEnum(format!("insights_decisions.kind={kind_s}")))?;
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

    /// Records a 30-day synaptic tag, deduplicating by `(project_id, kind, summary)`.
    pub fn record_synaptic_tag(&self, insight: &InsightRecord) -> StorageResult<SynapticTagRecord> {
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let expires_at = insight.created_at + SYNAPTIC_TAG_TTL_MS;
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM insights_decisions
                 WHERE project_id = ?1 AND kind = ?2 AND summary = ?3
                 ORDER BY created_at DESC LIMIT 1",
                params![insight.project_id, insight.kind.as_str(), insight.summary],
                |r| r.get(0),
            )
            .optional()?;
        let id = if let Some(id) = existing {
            tx.execute(
                "UPDATE insights_decisions
                   SET seen_count = seen_count + 1,
                       last_seen_at = ?2,
                       expires_at = ?3
                 WHERE id = ?1",
                params![id, insight.created_at, expires_at],
            )?;
            id
        } else {
            let entities_json = serde_json::to_string(&insight.entities)?;
            tx.execute(
                "INSERT INTO insights_decisions
                   (id, project_id, worktree_id, session_id, run_id, kind, summary, entities_json,
                    token_cost, created_at, seen_count, last_seen_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1, ?10, ?11)",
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
                    insight.created_at,
                    expires_at,
                ],
            )?;
            insight.id.clone()
        };
        let tag = tx.query_row(
            "SELECT id, project_id, worktree_id, session_id, run_id, kind, summary, entities_json,
                    token_cost, created_at, seen_count, last_seen_at, expires_at, salience_gate,
                    promoted_at
             FROM insights_decisions WHERE id = ?1",
            params![id],
            map_synaptic_row,
        )?;
        tx.commit()?;
        Ok(tag)
    }

    pub fn mark_synaptic_promoted(
        &self,
        id: &str,
        gate: &str,
        now_ms: i64,
    ) -> StorageResult<bool> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let changed = conn.execute(
            "UPDATE insights_decisions
               SET salience_gate = ?2, promoted_at = ?3
             WHERE id = ?1 AND promoted_at IS NULL",
            params![id, gate, now_ms],
        )?;
        Ok(changed > 0)
    }

    pub fn prune_expired_synaptic_tags(&self, now_ms: i64) -> StorageResult<usize> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let deleted = conn.execute(
            "DELETE FROM insights_decisions WHERE expires_at IS NOT NULL AND expires_at < ?1",
            params![now_ms],
        )?;
        Ok(deleted)
    }

    pub fn get_synaptic_tag(&self, id: &str) -> StorageResult<Option<SynapticTagRecord>> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        Ok(conn
            .query_row(
                "SELECT id, project_id, worktree_id, session_id, run_id, kind, summary, entities_json,
                        token_cost, created_at, seen_count, last_seen_at, expires_at, salience_gate,
                        promoted_at
                 FROM insights_decisions WHERE id = ?1",
                params![id],
                map_synaptic_row,
            )
            .optional()?)
    }

    pub fn get_cache(&self, key: &str, now_ms: i64) -> StorageResult<Option<serde_json::Value>> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT payload_json, expires_at FROM ephemeral_cache WHERE cache_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((payload_json, expires_at)) if expires_at > now_ms => {
                Ok(Some(serde_json::from_str(&payload_json)?))
            }
            _ => Ok(None),
        }
    }

    pub fn set_cache(
        &self,
        key: &str,
        payload: &serde_json::Value,
        expires_at: i64,
    ) -> StorageResult<()> {
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let json = serde_json::to_string(payload)?;
        tx.execute(
            "INSERT INTO ephemeral_cache (cache_key, payload_json, expires_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(cache_key) DO UPDATE SET
               payload_json = excluded.payload_json,
               expires_at = excluded.expires_at",
            params![key, json, expires_at],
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
    fn fts5_search_handles_hyphens_paths_and_jira_keys_without_syntax_errors() {
        let db = IndexDb::open_in_memory().unwrap();
        db.index_message(
            "s1",
            "proj-a",
            "wt1",
            "copilot",
            "assistant",
            "Investigated JIRA-1420 inside orca-slim and sidekick/README.md",
            100,
        )
        .unwrap();

        let jira = db.search_vault("JIRA-1420", None, 10).unwrap();
        assert_eq!(jira.len(), 1);

        let slug = db.search_vault("orca-slim", None, 10).unwrap();
        assert_eq!(slug.len(), 1);

        let path_hit = db.search_vault("sidekick/README.md", None, 10).unwrap();
        assert_eq!(path_hit.len(), 1);

        let empty = db.search_vault("/// ::: ---", None, 10).unwrap();
        assert!(empty.is_empty());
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

    #[test]
    fn v0_to_v1_migration_preserves_rows_and_supports_judgment_asset_and_fts_delete() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("index.db");

        // Create a v0 database with the old CHECK constraint and no delete trigger.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE insights_decisions (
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
                 CREATE VIRTUAL TABLE insights_fts USING fts5(
                   summary, entities_json, content='insights_decisions', content_rowid='rowid', tokenize='unicode61'
                 );
                 CREATE TRIGGER insights_ai AFTER INSERT ON insights_decisions BEGIN
                   INSERT INTO insights_fts(rowid, summary, entities_json) VALUES (new.rowid, new.summary, new.entities_json);
                 END;
                 INSERT INTO insights_decisions (id, project_id, kind, summary, entities_json, token_cost, created_at)
                 VALUES ('ins-1', 'proj-1', 'decision', 'Legacy v0 decision about rollback', '[\"rollback\"]', 12, 100);",
            )
            .unwrap();
        }

        let db = IndexDb::open(&db_path).unwrap();

        // Existing v0 row must still be queryable via FTS.
        let legacy = db.query_insights(Some("rollback"), Some("proj-1"), 1000, 10).unwrap();
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].id, "ins-1");
        assert_eq!(legacy[0].kind, InsightKind::Decision);

        // Inserting and querying judgment_asset must succeed after migration.
        db.insert_insight(&InsightRecord {
            id: "ins-2".into(),
            project_id: "proj-1".into(),
            worktree_id: None,
            session_id: None,
            run_id: None,
            kind: InsightKind::JudgmentAsset,
            summary: "Prefer blue-green cutover for payments".into(),
            entities: vec!["payments".into()],
            token_cost: 20,
            created_at: 200,
        })
        .unwrap();

        let assets = db.query_insights(Some("payments"), Some("proj-1"), 1000, 10).unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].id, "ins-2");
        assert_eq!(assets[0].kind, InsightKind::JudgmentAsset);

        // Delete trigger must keep FTS in sync when a row is deleted.
        {
            let conn = db.conn.lock().unwrap();
            conn.execute("DELETE FROM insights_decisions WHERE id = 'ins-2'", [])
                .unwrap();
        }
        let after_del = db.query_insights(Some("payments"), Some("proj-1"), 1000, 10).unwrap();
        assert!(after_del.is_empty());
    }
}

fn map_synaptic_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SynapticTagRecord> {
    let kind_s: String = r.get(5)?;
    let kind = InsightKind::from_db(&kind_s).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown insight kind: {kind_s}"),
            )),
        )
    })?;
    let entities_json: String = r.get(7)?;
    let entities: Vec<String> = serde_json::from_str(&entities_json).unwrap_or_default();
    Ok(SynapticTagRecord {
        insight: InsightRecord {
            id: r.get(0)?,
            project_id: r.get(1)?,
            worktree_id: r.get(2)?,
            session_id: r.get(3)?,
            run_id: r.get(4)?,
            kind,
            summary: r.get(6)?,
            entities,
            token_cost: r.get(8)?,
            created_at: r.get(9)?,
        },
        seen_count: r.get(10)?,
        last_seen_at: r.get::<_, Option<i64>>(11)?.unwrap_or(0),
        expires_at: r.get::<_, Option<i64>>(12)?.unwrap_or(0),
        salience_gate: r.get(13)?,
        promoted_at: r.get(14)?,
    })
}

impl IndexDb {
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_knowledge_fts(
        &self,
        id: &str,
        scope: &str,
        scope_id: Option<&str>,
        kind: &str,
        status: &str,
        trust_tier: &str,
        title: &str,
        body: &str,
        updated_at: i64,
    ) -> StorageResult<()> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        conn.execute(
            "INSERT INTO knowledge_index
               (id, scope, scope_id, kind, status, trust_tier, title, body, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               scope = excluded.scope,
               scope_id = excluded.scope_id,
               kind = excluded.kind,
               status = excluded.status,
               trust_tier = excluded.trust_tier,
               title = excluded.title,
               body = excluded.body,
               updated_at = excluded.updated_at",
            params![id, scope, scope_id, kind, status, trust_tier, title, body, updated_at],
        )?;
        Ok(())
    }

    pub fn delete_knowledge_fts(&self, id: &str) -> StorageResult<()> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        conn.execute("DELETE FROM knowledge_index WHERE id = ?1", params![id])?;
        Ok(())
    }

    fn search_knowledge_fts_raw(
        &self,
        fts_query: &str,
        active_only: bool,
        limit: usize,
    ) -> StorageResult<Vec<KnowledgeFtsHit>> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        let lim = limit.clamp(1, 50) as i64;
        let status_clause = if active_only {
            "AND k.status = 'active'"
        } else {
            ""
        };
        let sql = format!(
            "SELECT k.id, k.scope, k.scope_id, k.kind, k.status, k.trust_tier, k.title, k.body, k.updated_at
             FROM knowledge_fts f
             JOIN knowledge_index k ON k.rowid = f.rowid
             WHERE knowledge_fts MATCH ?1 {status_clause}
             ORDER BY rank
             LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![fts_query, lim], |r| {
                Ok(KnowledgeFtsHit {
                    id: r.get(0)?,
                    scope: r.get(1)?,
                    scope_id: r.get(2)?,
                    kind: r.get(3)?,
                    status: r.get(4)?,
                    trust_tier: r.get(5)?,
                    title: r.get(6)?,
                    body: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn search_knowledge_fts(
        &self,
        query: &str,
        active_only: bool,
        limit: usize,
    ) -> StorageResult<Vec<KnowledgeFtsHit>> {
        let escaped = format!("\"{}\"", query.replace('"', "\"\""));
        self.search_knowledge_fts_raw(&escaped, active_only, limit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_skill_fts(
        &self,
        id: &str,
        name: &str,
        description: &str,
        traits: &str,
        bot_roles: &str,
        applies_when: &str,
        status: &str,
        updated_at: i64,
    ) -> StorageResult<()> {
        let conn = self.conn.lock().expect("index db lock poisoned");
        conn.execute(
            "INSERT INTO skills_index
               (id, name, description, traits, bot_roles, applies_when, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               description = excluded.description,
               traits = excluded.traits,
               bot_roles = excluded.bot_roles,
               applies_when = excluded.applies_when,
               status = excluded.status,
               updated_at = excluded.updated_at",
            params![id, name, description, traits, bot_roles, applies_when, status, updated_at],
        )?;
        Ok(())
    }

    pub fn search_skills_fts(
        &self,
        query: &str,
        active_only: bool,
        limit: usize,
    ) -> StorageResult<Vec<SkillFtsHit>> {
        let tokens: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
            .filter(|t| t.len() >= 2)
            .take(10)
            .map(|t| format!("\"{}\"", t.replace('"', "")))
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let fts_query = tokens.join(" OR ");
        let conn = self.conn.lock().expect("index db lock poisoned");
        let lim = limit.clamp(1, 50) as i64;
        let status_clause = if active_only {
            "AND s.status = 'active'"
        } else {
            ""
        };
        let sql = format!(
            "SELECT s.id, s.name, s.description, s.traits, s.bot_roles, s.applies_when, s.status, s.updated_at
             FROM skills_fts f
             JOIN skills_index s ON s.rowid = f.rowid
             WHERE skills_fts MATCH ?1 {status_clause}
             ORDER BY rank
             LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![fts_query, lim], |r| {
                Ok(SkillFtsHit {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    traits: r.get(3)?,
                    bot_roles: r.get(4)?,
                    applies_when: r.get(5)?,
                    status: r.get(6)?,
                    updated_at: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Tokenizes a natural-language query into a bounded OR expression so work-item
    /// briefs retrieve relevant knowledge without requiring an exact phrase match.
    pub fn search_knowledge_fts_terms(
        &self,
        query: &str,
        active_only: bool,
        limit: usize,
    ) -> StorageResult<Vec<KnowledgeFtsHit>> {
        let terms: Vec<String> = query
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|t| t.len() >= 3)
            .take(12)
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        self.search_knowledge_fts_raw(&terms.join(" OR "), active_only, limit)
    }

    pub fn rebuild_knowledge_fts_from(&self, entries: &[crate::KnowledgeEntryRecord]) -> StorageResult<()> {
        let mut conn = self.conn.lock().expect("index db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM knowledge_index", [])?;
        for e in entries {
            tx.execute(
                "INSERT INTO knowledge_index
                   (id, scope, scope_id, kind, status, trust_tier, title, body, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    e.id,
                    e.scope,
                    e.scope_id,
                    e.kind,
                    e.status,
                    e.trust_tier,
                    e.title,
                    e.body,
                    e.updated_at
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod synaptic_tests {
    use super::*;

    fn insight(id: &str, summary: &str, created_at: i64) -> InsightRecord {
        InsightRecord {
            id: id.into(),
            project_id: "proj-1".into(),
            worktree_id: None,
            session_id: None,
            run_id: None,
            kind: InsightKind::Convention,
            summary: summary.into(),
            entities: vec!["a".into()],
            token_cost: 10,
            created_at,
        }
    }

    #[test]
    fn synaptic_tags_dedupe_extend_expiry_and_prune() {
        let db = IndexDb::open_in_memory().unwrap();
        let t0 = 1_000_000;
        let first = db
            .record_synaptic_tag(&insight("i1", "always use decimal", t0))
            .unwrap();
        assert_eq!(first.seen_count, 1);
        assert_eq!(first.expires_at, t0 + SYNAPTIC_TAG_TTL_MS);
        let second = db
            .record_synaptic_tag(&insight("i2", "always use decimal", t0 + 500))
            .unwrap();
        assert_eq!(second.insight.id, "i1");
        assert_eq!(second.seen_count, 2);
        assert_eq!(second.expires_at, t0 + 500 + SYNAPTIC_TAG_TTL_MS);
        assert!(db.mark_synaptic_promoted("i1", "seen>=2", t0 + 600).unwrap());
        assert!(!db.mark_synaptic_promoted("i1", "seen>=2", t0 + 700).unwrap());
        let tag = db.get_synaptic_tag("i1").unwrap().unwrap();
        assert_eq!(tag.salience_gate.as_deref(), Some("seen>=2"));
        assert_eq!(tag.promoted_at, Some(t0 + 600));
        assert_eq!(
            db.query_insights(Some("decimal"), Some("proj-1"), 1000, 10)
                .unwrap()
                .len(),
            1
        );

        let deleted = db
            .prune_expired_synaptic_tags(t0 + 500 + SYNAPTIC_TAG_TTL_MS + 1)
            .unwrap();
        assert_eq!(deleted, 1);
        assert!(db.get_synaptic_tag("i1").unwrap().is_none());
        assert!(db
            .query_insights(None, Some("proj-1"), 1000, 10)
            .unwrap()
            .is_empty());
    }
}
