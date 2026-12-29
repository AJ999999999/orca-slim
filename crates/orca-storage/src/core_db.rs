use crate::{StorageError, StorageResult};
use chrono::Utc;
use orca_protocol::{
    AgentKind, AgentSessionRecord, ContextUsage, JournalEventRecord, PermissionMode,
    ProjectConfig, ProjectRecord, RewindCheckpointRecord, TaskFolderMemberRecord, WorktreeKind,
    WorktreeRecord,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const CORE_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS projects (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  root_path TEXT NOT NULL,
  config_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS worktrees (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK(kind IN ('git_worktree', 'folder', 'task_folder')),
  path TEXT NOT NULL,
  branch TEXT,
  members_json TEXT NOT NULL DEFAULT '[]',
  archived_at INTEGER,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_worktrees_project ON worktrees(project_id);

CREATE TABLE IF NOT EXISTS workspace_layouts (
  worktree_id TEXT PRIMARY KEY REFERENCES worktrees(id) ON DELETE CASCADE,
  layout_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_sessions (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  worktree_id TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
  agent_kind TEXT NOT NULL CHECK(agent_kind IN ('copilot', 'antigravity')),
  native_session_id TEXT,
  model TEXT,
  permission_mode TEXT NOT NULL,
  context_epoch INTEGER NOT NULL DEFAULT 1,
  compaction_deadline_at INTEGER,
  last_usage_json TEXT,
  status TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_agent_sessions_worktree ON agent_sessions(worktree_id);

CREATE TABLE IF NOT EXISTS journal_events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
  epoch INTEGER NOT NULL,
  turn_id TEXT,
  event_type TEXT NOT NULL,
  channel TEXT NOT NULL DEFAULT 'final',
  recipient TEXT NOT NULL DEFAULT 'human',
  droppable_after_final INTEGER NOT NULL DEFAULT 0,
  payload_json TEXT NOT NULL,
  output_blob BLOB,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_journal_session_seq ON journal_events(session_id, seq);
CREATE INDEX IF NOT EXISTS idx_journal_session_created_seq ON journal_events(session_id, created_at ASC, seq ASC);

CREATE TABLE IF NOT EXISTS rewind_checkpoints (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
  worktree_id TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
  turn_id TEXT NOT NULL,
  git_tree_sha TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS runs (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  worktree_id TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
  goal_text TEXT NOT NULL,
  status TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tasks (
  id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  parent_task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
  assigned_agent TEXT NOT NULL,
  spec_json TEXT NOT NULL,
  status TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS dispatches (
  id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  session_id TEXT REFERENCES agent_sessions(id) ON DELETE SET NULL,
  handoff_packet_json TEXT NOT NULL,
  nonce_hash TEXT NOT NULL,
  brief_fetched_at INTEGER,
  expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS mailbox_messages (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  from_session_id TEXT,
  to_session_id TEXT,
  kind TEXT NOT NULL,
  body_json TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS native_session_sync (
  session_id TEXT PRIMARY KEY REFERENCES agent_sessions(id) ON DELETE CASCADE,
  native_session_id TEXT NOT NULL,
  synced_byte_offset INTEGER NOT NULL DEFAULT 0,
  last_interaction_id TEXT,
  last_interaction_is_acp INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS native_synced_events (
  session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
  native_event_id TEXT NOT NULL,
  PRIMARY KEY (session_id, native_event_id)
);

CREATE TABLE IF NOT EXISTS session_meta (
  meta_key TEXT PRIMARY KEY,
  title TEXT,
  labels_json TEXT NOT NULL DEFAULT '[]',
  hidden INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone)]
pub struct PendingJournalEvent {
    pub epoch: i64,
    pub turn_id: Option<String>,
    pub event_type: String,
    pub payload: serde_json::Value,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeSyncCheckpoint {
    pub native_session_id: String,
    pub synced_byte_offset: u64,
    pub last_interaction_id: Option<String>,
    pub last_interaction_is_acp: bool,
}

pub struct CoreDb {
    conn: Mutex<Connection>,
    paused: AtomicBool,
}

impl CoreDb {
    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(path)?;
        Self::init_connection(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            paused: AtomicBool::new(false),
        })
    }

    pub fn open_in_memory() -> StorageResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_connection(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            paused: AtomicBool::new(false),
        })
    }

    fn init_connection(conn: &Connection) -> StorageResult<()> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(CORE_SCHEMA)?;
        conn.execute_batch(crate::bot_chats::BOT_CHATS_SCHEMA)?;
        conn.execute_batch(crate::diff_comments::DIFF_COMMENTS_SCHEMA)?;
        conn.execute_batch(crate::work_items::WORK_ITEMS_SCHEMA)?;
        conn.execute_batch(crate::skills::SKILLS_SCHEMA)?;
        conn.execute_batch(crate::governance::GOVERNANCE_SCHEMA)?;
        crate::governance::migrate_governance_phase2(&conn)?;
        crate::governance::migrate_governance_phase3(&conn)?;
        crate::governance::migrate_governance_phase4(&conn)?;
        crate::governance::migrate_memory_instrumentation(&conn)?;
        crate::work_items::migrate_work_items_ontology(&conn)?;
        crate::work_items::migrate_work_item_lineage(&conn)?;
        crate::work_items::migrate_work_items_phase2_waiting_and_dag(&conn)?;
        crate::work_items::migrate_bot_ids_to_3_roles(&conn)?;
        crate::scheduler::migrate_scheduler_schema(conn)?;
        Self::migrate_session_dual_mode_columns(conn)?;
        Self::migrate_journal_channel_columns(conn)?;
        Self::migrate_session_meta_hidden_column(conn)?;
        Ok(())
    }

    fn migrate_session_meta_hidden_column(conn: &Connection) -> StorageResult<()> {
        let mut stmt = conn.prepare("PRAGMA table_info(session_meta)")?;
        let names: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        if !names.iter().any(|n| n == "hidden") {
            conn.execute(
                "ALTER TABLE session_meta ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(())
    }

    fn migrate_journal_channel_columns(conn: &Connection) -> StorageResult<()> {
        let has_col = |col: &str| -> StorageResult<bool> {
            let mut stmt = conn.prepare("PRAGMA table_info(journal_events)")?;
            let names: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<_, _>>()?;
            Ok(names.iter().any(|n| n == col))
        };
        if !has_col("channel")? {
            conn.execute(
                "ALTER TABLE journal_events ADD COLUMN channel TEXT NOT NULL DEFAULT 'final'",
                [],
            )?;
        }
        if !has_col("recipient")? {
            conn.execute(
                "ALTER TABLE journal_events ADD COLUMN recipient TEXT NOT NULL DEFAULT 'human'",
                [],
            )?;
        }
        if !has_col("droppable_after_final")? {
            conn.execute(
                "ALTER TABLE journal_events ADD COLUMN droppable_after_final INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(())
    }

    fn migrate_session_dual_mode_columns(conn: &Connection) -> StorageResult<()> {
        let has_col = |table: &str, col: &str| -> StorageResult<bool> {
            let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
            let names: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<_, _>>()?;
            Ok(names.iter().any(|n| n == col))
        };
        if !has_col("agent_sessions", "effort")? {
            conn.execute("ALTER TABLE agent_sessions ADD COLUMN effort TEXT", [])?;
        }
        if !has_col("native_session_sync", "last_interaction_id")? {
            conn.execute(
                "ALTER TABLE native_session_sync ADD COLUMN last_interaction_id TEXT",
                [],
            )?;
        }
        if !has_col("native_session_sync", "last_interaction_is_acp")? {
            conn.execute(
                "ALTER TABLE native_session_sync ADD COLUMN last_interaction_is_acp INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(())
    }

    /// Guard checked before any write so maintenance windows cannot race with writers.
    pub fn pause_for_maintenance(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume_from_maintenance(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub(crate) fn assert_active(&self) -> StorageResult<()> {
        if self.is_paused() {
            return Err(StorageError::PausedForMaintenance);
        }
        Ok(())
    }

    pub(crate) fn lock_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("core db lock poisoned")
    }

    pub fn upsert_project(&self, project: &ProjectRecord) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let config_json = serde_json::to_string(&project.config)?;
        tx.execute(
            "INSERT INTO projects (id, name, root_path, config_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               root_path = excluded.root_path,
               config_json = excluded.config_json,
               updated_at = excluded.updated_at",
            params![
                project.id,
                project.name,
                project.root_path,
                config_json,
                project.updated_at
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_project(&self, id: &str) -> StorageResult<Option<ProjectRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let row = conn
            .query_row(
                "SELECT id, name, root_path, config_json, updated_at FROM projects WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((id, name, root_path, config_json, updated_at)) => {
                let config: ProjectConfig = serde_json::from_str(&config_json)?;
                Ok(Some(ProjectRecord {
                    id,
                    name,
                    root_path,
                    config,
                    updated_at,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn list_projects(&self) -> StorageResult<Vec<ProjectRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, root_path, config_json, updated_at FROM projects ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, root_path, config_json, updated_at) = row?;
            let config: ProjectConfig = serde_json::from_str(&config_json)?;
            out.push(ProjectRecord {
                id,
                name,
                root_path,
                config,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn delete_project(&self, id: &str) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute("DELETE FROM projects WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn upsert_worktree(&self, wt: &WorktreeRecord) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let members_json = serde_json::to_string(&wt.members)?;
        tx.execute(
            "INSERT INTO worktrees (id, project_id, kind, path, branch, members_json, archived_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
               kind = excluded.kind,
               path = excluded.path,
               branch = excluded.branch,
               members_json = excluded.members_json,
               archived_at = excluded.archived_at",
            params![
                wt.id,
                wt.project_id,
                wt.kind.as_str(),
                wt.path,
                wt.branch,
                members_json,
                wt.archived_at,
                wt.created_at
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_worktree(&self, id: &str) -> StorageResult<Option<WorktreeRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let row = conn
            .query_row(
                "SELECT id, project_id, kind, path, branch, members_json, archived_at, created_at
                 FROM worktrees WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((id, project_id, kind_s, path, branch, members_json, archived_at, created_at)) => {
                let kind = WorktreeKind::from_db(&kind_s)
                    .ok_or_else(|| StorageError::InvalidEnum(kind_s))?;
                let members: Vec<TaskFolderMemberRecord> = serde_json::from_str(&members_json)?;
                Ok(Some(WorktreeRecord {
                    id,
                    project_id,
                    kind,
                    path,
                    branch,
                    members,
                    archived_at,
                    created_at,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn list_worktrees(&self, project_id: Option<&str>) -> StorageResult<Vec<WorktreeRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let mut out = Vec::new();
        let mut collect = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(
            String,
            String,
            String,
            String,
            Option<String>,
            String,
            Option<i64>,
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
            ))
        };

        let raw_rows: Vec<_> = match project_id {
            Some(pid) => {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, kind, path, branch, members_json, archived_at, created_at
                     FROM worktrees WHERE project_id = ?1 ORDER BY created_at DESC",
                )?;
                let mapped = stmt.query_map(params![pid], &mut collect)?;
                mapped.collect::<Result<Vec<_>, _>>()?
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, kind, path, branch, members_json, archived_at, created_at
                     FROM worktrees ORDER BY created_at DESC",
                )?;
                let mapped = stmt.query_map([], &mut collect)?;
                mapped.collect::<Result<Vec<_>, _>>()?
            }
        };

        for (id, project_id, kind_s, path, branch, members_json, archived_at, created_at) in raw_rows {
            let kind = WorktreeKind::from_db(&kind_s)
                .ok_or_else(|| StorageError::InvalidEnum(kind_s))?;
            let members: Vec<TaskFolderMemberRecord> = serde_json::from_str(&members_json)?;
            out.push(WorktreeRecord {
                id,
                project_id,
                kind,
                path,
                branch,
                members,
                archived_at,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn mark_worktree_archived(&self, id: &str, archived_at: Option<i64>) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute(
            "UPDATE worktrees SET archived_at = ?1 WHERE id = ?2",
            params![archived_at, id],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn delete_worktree(&self, id: &str) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute("DELETE FROM worktrees WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn set_setting(&self, key: &str, value: &serde_json::Value) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let json = serde_json::to_string(value)?;
        let now = Utc::now().timestamp_millis();
        tx.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, json, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> StorageResult<Option<serde_json::Value>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let raw: Option<String> = conn
            .query_row("SELECT value_json FROM settings WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?;
        match raw {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    pub fn upsert_agent_session(&self, sess: &AgentSessionRecord) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last_usage_json = sess
            .last_usage
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        tx.execute(
            "INSERT INTO agent_sessions
               (id, project_id, worktree_id, agent_kind, native_session_id, model, permission_mode,
                context_epoch, compaction_deadline_at, last_usage_json, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET
               native_session_id = excluded.native_session_id,
               model = excluded.model,
               permission_mode = excluded.permission_mode,
               context_epoch = excluded.context_epoch,
               compaction_deadline_at = excluded.compaction_deadline_at,
               last_usage_json = excluded.last_usage_json,
               status = excluded.status,
               updated_at = excluded.updated_at",
            params![
                sess.id,
                sess.project_id,
                sess.worktree_id,
                sess.agent_kind.as_str(),
                sess.native_session_id,
                sess.model,
                sess.permission_mode.as_str(),
                sess.context_epoch,
                sess.compaction_deadline_at,
                last_usage_json,
                sess.status,
                sess.created_at,
                sess.updated_at,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_agent_session(&self, id: &str) -> StorageResult<Option<AgentSessionRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let row = conn
            .query_row(
                "SELECT id, project_id, worktree_id, agent_kind, native_session_id, model,
                        permission_mode, context_epoch, compaction_deadline_at, last_usage_json,
                        status, created_at, updated_at
                 FROM agent_sessions WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, Option<i64>>(8)?,
                        r.get::<_, Option<String>>(9)?,
                        r.get::<_, String>(10)?,
                        r.get::<_, i64>(11)?,
                        r.get::<_, i64>(12)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((
                id,
                project_id,
                worktree_id,
                agent_s,
                native_session_id,
                model,
                perm_s,
                context_epoch,
                compaction_deadline_at,
                last_usage_json,
                status,
                created_at,
                updated_at,
            )) => {
                let agent_kind = AgentKind::from_db(&agent_s)
                    .ok_or_else(|| StorageError::InvalidEnum(agent_s))?;
                let permission_mode = PermissionMode::from_db(&perm_s)
                    .ok_or_else(|| StorageError::InvalidEnum(perm_s))?;
                let last_usage: Option<ContextUsage> = last_usage_json
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?;
                Ok(Some(AgentSessionRecord {
                    id,
                    project_id,
                    worktree_id,
                    agent_kind,
                    native_session_id,
                    model,
                    permission_mode,
                    context_epoch,
                    compaction_deadline_at,
                    last_usage,
                    status,
                    created_at,
                    updated_at,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn list_agent_sessions(&self, worktree_id: Option<&str>) -> StorageResult<Vec<AgentSessionRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(
            String,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            String,
            i64,
            Option<i64>,
            Option<String>,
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
                r.get(10)?,
                r.get(11)?,
                r.get(12)?,
            ))
        };
        let rows: Vec<_> = match worktree_id {
            Some(wt) => {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, worktree_id, agent_kind, native_session_id, model,
                            permission_mode, context_epoch, compaction_deadline_at, last_usage_json,
                            status, created_at, updated_at
                     FROM agent_sessions WHERE worktree_id = ?1 ORDER BY updated_at DESC",
                )?;
                let mapped = stmt.query_map(params![wt], map_row)?;
                mapped.collect::<Result<Vec<_>, _>>()?
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, worktree_id, agent_kind, native_session_id, model,
                            permission_mode, context_epoch, compaction_deadline_at, last_usage_json,
                            status, created_at, updated_at
                     FROM agent_sessions ORDER BY updated_at DESC",
                )?;
                let mapped = stmt.query_map([], map_row)?;
                mapped.collect::<Result<Vec<_>, _>>()?
            }
        };
        let mut out = Vec::with_capacity(rows.len());
        for (
            id,
            project_id,
            worktree_id,
            agent_s,
            native_session_id,
            model,
            perm_s,
            context_epoch,
            compaction_deadline_at,
            last_usage_json,
            status,
            created_at,
            updated_at,
        ) in rows
        {
            let agent_kind = AgentKind::from_db(&agent_s)
                .ok_or_else(|| StorageError::InvalidEnum(agent_s))?;
            let permission_mode = PermissionMode::from_db(&perm_s)
                .ok_or_else(|| StorageError::InvalidEnum(perm_s))?;
            let last_usage: Option<ContextUsage> = last_usage_json
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?;
            out.push(AgentSessionRecord {
                id,
                project_id,
                worktree_id,
                agent_kind,
                native_session_id,
                model,
                permission_mode,
                context_epoch,
                compaction_deadline_at,
                last_usage,
                status,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn get_session_effort(&self, session_id: &str) -> StorageResult<Option<String>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let val: Option<Option<String>> = conn
            .query_row(
                "SELECT effort FROM agent_sessions WHERE id = ?1",
                params![session_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(val.flatten())
    }

    pub fn set_session_effort(&self, session_id: &str, effort: Option<&str>) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let clean = effort.map(str::trim).filter(|s| !s.is_empty());
        tx.execute(
            "UPDATE agent_sessions SET effort = ?1 WHERE id = ?2",
            params![clean, session_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_agent_session(&self, id: &str) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute("DELETE FROM agent_sessions WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn append_journal_event(
        &self,
        session_id: &str,
        epoch: i64,
        turn_id: Option<&str>,
        event_type: &str,
        payload: &serde_json::Value,
        output_blob: Option<&[u8]>,
    ) -> StorageResult<i64> {
        self.append_journal_event_at(
            session_id,
            epoch,
            turn_id,
            event_type,
            payload,
            output_blob,
            Utc::now().timestamp_millis(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_journal_event_at(
        &self,
        session_id: &str,
        epoch: i64,
        turn_id: Option<&str>,
        event_type: &str,
        payload: &serde_json::Value,
        output_blob: Option<&[u8]>,
        created_at: i64,
    ) -> StorageResult<i64> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let payload_json = serde_json::to_string(payload)?;
        let (channel, recipient, droppable) =
            orca_protocol::classify_journal_event(event_type, payload);
        tx.execute(
            "INSERT INTO journal_events (session_id, epoch, turn_id, event_type, channel, recipient, droppable_after_final, payload_json, output_blob, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                session_id,
                epoch,
                turn_id,
                event_type,
                channel.as_str(),
                recipient.as_str(),
                if droppable { 1i64 } else { 0i64 },
                payload_json,
                output_blob,
                created_at
            ],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(seq)
    }

    pub fn get_native_sync_checkpoint(
        &self,
        session_id: &str,
    ) -> StorageResult<Option<NativeSyncCheckpoint>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let row = conn
            .query_row(
                "SELECT native_session_id, synced_byte_offset, last_interaction_id, last_interaction_is_acp
                 FROM native_session_sync WHERE session_id = ?1",
                params![session_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.map(|(nid, off, last_iid, is_acp)| NativeSyncCheckpoint {
            native_session_id: nid,
            synced_byte_offset: off.max(0) as u64,
            last_interaction_id: last_iid,
            last_interaction_is_acp: is_acp != 0,
        }))
    }

    /// Atomically commits a batch of synced `journal_events`, `native_synced_events`,
    /// and the `native_session_sync` byte-offset + interaction checkpoint in ONE SQLite transaction.
    pub fn commit_native_sync_batch(
        &self,
        session_id: &str,
        events: &[PendingJournalEvent],
        synced_event_ids: &[String],
        checkpoint: &NativeSyncCheckpoint,
    ) -> StorageResult<Vec<i64>> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut seqs = Vec::with_capacity(events.len());
        if !events.is_empty() {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO journal_events (session_id, epoch, turn_id, event_type, channel, recipient, droppable_after_final, payload_json, output_blob, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9)",
            )?;
            for ev in events {
                let payload_json = serde_json::to_string(&ev.payload)?;
                let (channel, recipient, droppable) =
                    orca_protocol::classify_journal_event(ev.event_type.as_str(), &ev.payload);
                stmt.execute(params![
                    session_id,
                    ev.epoch,
                    ev.turn_id.as_deref(),
                    ev.event_type.as_str(),
                    channel.as_str(),
                    recipient.as_str(),
                    if droppable { 1i64 } else { 0i64 },
                    payload_json,
                    ev.created_at
                ])?;
                seqs.push(tx.last_insert_rowid());
            }
        }
        if !synced_event_ids.is_empty() {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO native_synced_events (session_id, native_event_id) VALUES (?1, ?2)",
            )?;
            for id in synced_event_ids {
                stmt.execute(params![session_id, id])?;
            }
        }
        let now = Utc::now().timestamp_millis();
        tx.execute(
            "INSERT INTO native_session_sync
               (session_id, native_session_id, synced_byte_offset, last_interaction_id, last_interaction_is_acp, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(session_id) DO UPDATE SET
               native_session_id = excluded.native_session_id,
               synced_byte_offset = excluded.synced_byte_offset,
               last_interaction_id = excluded.last_interaction_id,
               last_interaction_is_acp = excluded.last_interaction_is_acp,
               updated_at = excluded.updated_at",
            params![
                session_id,
                checkpoint.native_session_id,
                checkpoint.synced_byte_offset as i64,
                checkpoint.last_interaction_id.as_deref(),
                if checkpoint.last_interaction_is_acp { 1i64 } else { 0i64 },
                now,
            ],
        )?;
        tx.commit()?;
        Ok(seqs)
    }

    pub fn has_non_cli_user_prompts(&self, session_id: &str) -> StorageResult<bool> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(
               SELECT 1 FROM journal_events
               WHERE session_id = ?1
                 AND event_type = 'user.prompt'
                 AND COALESCE(json_extract(payload_json, '$.source'), '') != 'copilot_cli'
               LIMIT 1
             )",
            params![session_id],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    }

    pub fn get_recent_dangling_tool_ids(
        &self,
        session_id: &str,
        recent_limit: usize,
    ) -> StorageResult<std::collections::HashSet<String>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM (
               SELECT seq, payload_json FROM journal_events
               WHERE session_id = ?1
                 AND event_type = 'acp.event'
                 AND json_extract(payload_json, '$.type') = 'tool_update'
               ORDER BY seq DESC LIMIT ?2
             ) ORDER BY seq ASC",
        )?;
        let mut dangling = std::collections::HashSet::new();
        for row in stmt.query_map(params![session_id, recent_limit as i64], |r| r.get::<_, String>(0))? {
            let raw = row?;
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(cid) = val.get("call_id").and_then(serde_json::Value::as_str) {
                    let st = val
                        .get("status")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if matches!(
                        st.as_str(),
                        "completed" | "ok" | "done" | "success" | "succeeded" | "failed" | "error" | "denied" | "cancelled"
                    ) {
                        dangling.remove(cid);
                    } else {
                        dangling.insert(cid.to_string());
                    }
                }
            }
        }
        Ok(dangling)
    }

    /// Returns `(seq, turn_id, text, created_at)` if the final `user.prompt` in `session_id`
    /// has no subsequent assistant text/tool events (e.g. crashed/timed-out ACP turn).
    pub fn get_trailing_unanswered_user_prompt(
        &self,
        session_id: &str,
    ) -> StorageResult<Option<(i64, Option<String>, String, i64)>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let last_user = conn
            .query_row(
                "SELECT seq, turn_id, payload_json, created_at FROM journal_events
                 WHERE session_id = ?1 AND event_type = 'user.prompt'
                 ORDER BY created_at DESC, seq DESC LIMIT 1",
                params![session_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((seq, turn_id, payload_json, created_at)) = last_user else {
            return Ok(None);
        };
        let has_reply: i64 = conn.query_row(
            "SELECT EXISTS(
               SELECT 1 FROM journal_events
               WHERE session_id = ?1
                 AND (created_at > ?2 OR (created_at = ?2 AND seq > ?3))
                 AND event_type = 'acp.event'
                 AND json_extract(payload_json, '$.type') IN ('text_delta', 'tool_update')
               LIMIT 1
             )",
            params![session_id, created_at, seq],
            |r| r.get(0),
        )?;
        if has_reply != 0 {
            return Ok(None);
        }
        let text = serde_json::from_str::<serde_json::Value>(&payload_json)
            .ok()
            .and_then(|v| v.get("text").and_then(serde_json::Value::as_str).map(ToOwned::to_owned))
            .unwrap_or_default();
        Ok(Some((seq, turn_id, text, created_at)))
    }

    /// Removes the trailing unanswered `user.prompt` row (if any) so editing/resending
    /// an unanswered last message does not leave ghost duplicate user rows in SQLite.
    pub fn delete_trailing_unanswered_user_prompt(&self, session_id: &str) -> StorageResult<bool> {
        self.assert_active()?;
        let Some((seq, _, _, _)) = self.get_trailing_unanswered_user_prompt(session_id)? else {
            return Ok(false);
        };
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute(
            "DELETE FROM journal_events WHERE session_id = ?1 AND seq = ?2 AND event_type = 'user.prompt'",
            params![session_id, seq],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn load_synced_native_event_ids(
        &self,
        session_id: &str,
    ) -> StorageResult<std::collections::HashSet<String>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT native_event_id FROM native_synced_events WHERE session_id = ?1",
        )?;
        let mut out = std::collections::HashSet::new();
        for row in stmt.query_map(params![session_id], |r| r.get::<_, String>(0))? {
            out.insert(row?);
        }
        Ok(out)
    }

    pub fn mark_synced_native_events(
        &self,
        session_id: &str,
        event_ids: &[String],
    ) -> StorageResult<()> {
        if event_ids.is_empty() {
            return Ok(());
        }
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO native_synced_events (session_id, native_event_id) VALUES (?1, ?2)",
            )?;
            for id in event_ids {
                stmt.execute(params![session_id, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_session_meta(
        &self,
        meta_key: &str,
    ) -> StorageResult<Option<(Option<String>, Vec<String>)>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let row = conn
            .query_row(
                "SELECT title, labels_json FROM session_meta WHERE meta_key = ?1",
                params![meta_key],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        match row {
            Some((title, labels_json)) => {
                let labels: Vec<String> = serde_json::from_str(&labels_json).unwrap_or_default();
                Ok(Some((title, labels)))
            }
            None => Ok(None),
        }
    }

    pub fn list_all_session_meta(
        &self,
    ) -> StorageResult<std::collections::HashMap<String, (Option<String>, Vec<String>)>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let mut stmt = conn.prepare("SELECT meta_key, title, labels_json FROM session_meta")?;
        let mut out = std::collections::HashMap::new();
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (key, title, labels_json) = row?;
            let labels: Vec<String> = serde_json::from_str(&labels_json).unwrap_or_default();
            out.insert(key, (title, labels));
        }
        Ok(out)
    }

    pub fn upsert_session_meta(
        &self,
        meta_key: &str,
        title: Option<&str>,
        labels: &[String],
    ) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let clean_title = title.map(str::trim).filter(|s| !s.is_empty());
        let labels_json = serde_json::to_string(labels)?;
        let now = Utc::now().timestamp_millis();
        tx.execute(
            "INSERT INTO session_meta (meta_key, title, labels_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(meta_key) DO UPDATE SET
               title = excluded.title,
               labels_json = excluded.labels_json,
               updated_at = excluded.updated_at",
            params![meta_key, clean_title, labels_json, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_session_hidden(&self, meta_key: &str, hidden: bool) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Utc::now().timestamp_millis();
        let flag: i64 = if hidden { 1 } else { 0 };
        tx.execute(
            "INSERT INTO session_meta (meta_key, title, labels_json, hidden, updated_at)
             VALUES (?1, NULL, '[]', ?2, ?3)
             ON CONFLICT(meta_key) DO UPDATE SET
               hidden = excluded.hidden,
               updated_at = excluded.updated_at",
            params![meta_key, flag, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_hidden_session_keys(&self) -> StorageResult<std::collections::HashSet<String>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let mut stmt = conn.prepare("SELECT meta_key FROM session_meta WHERE hidden != 0")?;
        let mut out = std::collections::HashSet::new();
        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
            out.insert(row?);
        }
        Ok(out)
    }

    pub fn delete_session_meta(&self, meta_key: &str) -> StorageResult<bool> {
        self.assert_active()?;
        let conn = self.conn.lock().expect("core db lock poisoned");
        let changed = conn.execute(
            "DELETE FROM session_meta WHERE meta_key = ?1",
            params![meta_key],
        )?;
        Ok(changed > 0)
    }

    pub fn latest_journal_seq(&self, session_id: &str) -> StorageResult<i64> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let seq: i64 = conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM journal_events WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )?;
        Ok(seq)
    }

    pub fn count_journal_events(&self, session_id: &str) -> StorageResult<i64> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM journal_events WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )?;
        Ok(count)
    }

    /// Coalesces consecutive `text_delta` or `thinking_delta` `acp.event` rows sharing the same
    /// `(epoch, turn_id)` into a single row in one `IMMEDIATE` transaction, deleting redundant
    /// streaming micro-chunks without crossing tool or prompt boundaries.
    pub fn compact_session_deltas(&self, session_id: &str) -> StorageResult<usize> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let rows: Vec<(i64, i64, Option<String>, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT seq, epoch, turn_id, event_type, payload_json
                 FROM journal_events
                 WHERE session_id = ?1
                 ORDER BY created_at ASC, seq ASC",
            )?;
            let mapped = stmt.query_map(params![session_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        };

        struct DeltaRun {
            keep_seq: i64,
            epoch: i64,
            turn_id: Option<String>,
            kind: &'static str,
            text: String,
            drop_seqs: Vec<i64>,
        }

        let mut updates: Vec<(i64, String)> = Vec::new();
        let mut deletes: Vec<i64> = Vec::new();
        let mut active: Option<DeltaRun> = None;

        let flush_run = |active: &mut Option<DeltaRun>,
                         updates: &mut Vec<(i64, String)>,
                         deletes: &mut Vec<i64>| {
            if let Some(run) = active.take() {
                if !run.drop_seqs.is_empty() {
                    let payload = serde_json::json!({
                        "type": run.kind,
                        "text": run.text,
                    });
                    if let Ok(json_str) = serde_json::to_string(&payload) {
                        updates.push((run.keep_seq, json_str));
                        deletes.extend(run.drop_seqs);
                    }
                }
            }
        };

        for (seq, epoch, turn_id, event_type, payload_json) in rows {
            let mut matched_delta: Option<(&'static str, String)> = None;
            if event_type == "acp.event" {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&payload_json) {
                    let kind = match val.get("type").and_then(serde_json::Value::as_str) {
                        Some("text_delta") => Some("text_delta"),
                        Some("thinking_delta") => Some("thinking_delta"),
                        _ => None,
                    };
                    if let Some(k) = kind {
                        if let Some(t) = val.get("text").and_then(serde_json::Value::as_str) {
                            matched_delta = Some((k, t.to_string()));
                        }
                    }
                }
            }

            if let Some((kind, text)) = matched_delta {
                let can_merge = active.as_ref().is_some_and(|r| {
                    r.epoch == epoch && r.turn_id == turn_id && r.kind == kind
                });
                if can_merge {
                    if let Some(ref mut run) = active {
                        run.text.push_str(&text);
                        run.drop_seqs.push(seq);
                    }
                } else {
                    flush_run(&mut active, &mut updates, &mut deletes);
                    active = Some(DeltaRun {
                        keep_seq: seq,
                        epoch,
                        turn_id,
                        kind,
                        text,
                        drop_seqs: Vec::new(),
                    });
                }
            } else {
                flush_run(&mut active, &mut updates, &mut deletes);
            }
        }
        flush_run(&mut active, &mut updates, &mut deletes);

        if deletes.is_empty() {
            tx.commit()?;
            return Ok(0);
        }

        {
            let mut upd = tx.prepare_cached(
                "UPDATE journal_events SET payload_json = ?1 WHERE seq = ?2",
            )?;
            for (seq, json_str) in updates {
                upd.execute(params![json_str, seq])?;
            }
        }
        let removed = deletes.len();
        {
            let mut del = tx.prepare_cached("DELETE FROM journal_events WHERE seq = ?1")?;
            for seq in deletes {
                del.execute(params![seq])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Harmony `auto_drop_analysis`: once a `final` ACP output lands for `session_id`,
    /// drops prior `analysis` rows marked `droppable_after_final = 1` while preserving
    /// `commentary` (for `trajectory_harvester`), `final` rows, and any in-flight `analysis`
    /// arriving after the latest `final`.
    pub fn drop_analysis_before_final(&self, session_id: &str) -> StorageResult<usize> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let max_final_seq: Option<i64> = tx.query_row(
            "SELECT MAX(seq) FROM journal_events
             WHERE session_id = ?1 AND event_type = 'acp.event' AND channel = 'final'",
            params![session_id],
            |r| r.get(0),
        )?;
        let Some(cutoff) = max_final_seq else {
            tx.commit()?;
            return Ok(0);
        };
        let removed = tx.execute(
            "DELETE FROM journal_events
             WHERE session_id = ?1
               AND channel = 'analysis'
               AND droppable_after_final = 1
               AND seq < ?2",
            params![session_id, cutoff],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    pub fn list_journal_events(&self, session_id: &str, since_seq: i64) -> StorageResult<Vec<JournalEventRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let sql = if since_seq <= 0 {
            "SELECT seq, session_id, epoch, turn_id, event_type, channel, recipient, droppable_after_final, payload_json, created_at
             FROM journal_events WHERE session_id = ?1 AND seq > ?2 ORDER BY created_at ASC, seq ASC"
        } else {
            "SELECT seq, session_id, epoch, turn_id, event_type, channel, recipient, droppable_after_final, payload_json, created_at
             FROM journal_events WHERE session_id = ?1 AND seq > ?2 ORDER BY seq ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![session_id, since_seq], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, i64>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (
                seq,
                session_id,
                epoch,
                turn_id,
                event_type,
                channel,
                recipient,
                droppable,
                payload_json,
                created_at,
            ) = row?;
            out.push(JournalEventRecord {
                seq,
                session_id,
                epoch,
                turn_id,
                event_type,
                channel: orca_protocol::OrcaChannel::from_str_lossy(&channel),
                recipient: orca_protocol::OrcaRecipient::from_str_lossy(&recipient),
                droppable_after_final: droppable != 0,
                payload: serde_json::from_str(&payload_json)?,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn insert_rewind_checkpoint(&self, cp: &RewindCheckpointRecord) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.conn.lock().expect("core db lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO rewind_checkpoints (id, session_id, worktree_id, turn_id, git_tree_sha, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![cp.id, cp.session_id, cp.worktree_id, cp.turn_id, cp.git_tree_sha, cp.created_at],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_rewind_checkpoints(&self, session_id: &str) -> StorageResult<Vec<RewindCheckpointRecord>> {
        let conn = self.conn.lock().expect("core db lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, session_id, worktree_id, turn_id, git_tree_sha, created_at
             FROM rewind_checkpoints WHERE session_id = ?1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![session_id], |r| {
            Ok(RewindCheckpointRecord {
                id: r.get(0)?,
                session_id: r.get(1)?,
                worktree_id: r.get(2)?,
                turn_id: r.get(3)?,
                git_tree_sha: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn paused_maintenance_guard_rejects_all_writes() {
        let db = CoreDb::open_in_memory().unwrap();
        let proj = ProjectRecord {
            id: "p1".into(),
            name: "demo".into(),
            root_path: "/tmp/demo".into(),
            config: ProjectConfig::default(),
            updated_at: 100,
        };
        db.upsert_project(&proj).unwrap();

        db.pause_for_maintenance();
        let err = db.upsert_project(&proj).unwrap_err();
        assert!(matches!(err, StorageError::PausedForMaintenance));
        let err2 = db.set_setting("theme", &serde_json::json!("dark")).unwrap_err();
        assert!(matches!(err2, StorageError::PausedForMaintenance));

        db.resume_from_maintenance();
        db.set_setting("theme", &serde_json::json!("dark")).unwrap();
        assert_eq!(db.get_setting("theme").unwrap(), Some(serde_json::json!("dark")));
    }

    #[test]
    fn wal_mode_and_foreign_key_cascade_hold_on_disk() {
        let dir = tempdir().unwrap();
        let db = CoreDb::open(dir.path().join("orca-core.db")).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0)).unwrap();
            assert_eq!(mode.to_lowercase(), "wal");
        }

        let proj = ProjectRecord {
            id: "p1".into(),
            name: "demo".into(),
            root_path: "/tmp/demo".into(),
            config: ProjectConfig::default(),
            updated_at: 1,
        };
        db.upsert_project(&proj).unwrap();
        db.upsert_worktree(&WorktreeRecord {
            id: "wt1".into(),
            project_id: "p1".into(),
            kind: WorktreeKind::GitWorktree,
            path: "/tmp/demo-wt1".into(),
            branch: Some("feat/x".into()),
            members: vec![],
            archived_at: None,
            created_at: 2,
        })
        .unwrap();

        assert_eq!(db.list_worktrees(Some("p1")).unwrap().len(), 1);
        assert!(db.delete_project("p1").unwrap());
        assert_eq!(db.list_worktrees(None).unwrap().len(), 0);
    }

    #[test]
    fn agent_sessions_constraint_allows_only_copilot_and_antigravity() {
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
            branch: None,
            members: vec![],
            archived_at: None,
            created_at: 1,
        })
        .unwrap();

        let conn = db.conn.lock().unwrap();
        let bad = conn.execute(
            "INSERT INTO agent_sessions (id, project_id, worktree_id, agent_kind, permission_mode, status, created_at, updated_at)
             VALUES ('s1', 'p1', 'wt1', 'pi', 'full-access', 'idle', 1, 1)",
            [],
        );
        assert!(bad.is_err(), "non-target agent_kind must be rejected by CHECK constraint");

        conn.execute(
            "INSERT INTO agent_sessions (id, project_id, worktree_id, agent_kind, permission_mode, status, created_at, updated_at)
             VALUES ('s1', 'p1', 'wt1', 'copilot', 'auto', 'idle', 1, 1)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn compact_session_deltas_merges_adjacent_chunks_across_no_boundaries() {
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
            kind: WorktreeKind::Folder,
            path: "/tmp/demo".into(),
            branch: None,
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
            permission_mode: PermissionMode::Auto,
            context_epoch: 1,
            compaction_deadline_at: None,
            last_usage: None,
            status: "live".into(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();

        db.append_journal_event_at("s1", 1, None, "user.prompt", &serde_json::json!({"text": "hi"}), None, 100).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "thinking_delta", "text": "Think "}), None, 101).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "thinking_delta", "text": "hard."}), None, 102).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "text_delta", "text": "Hello "}), None, 103).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "text_delta", "text": "world"}), None, 104).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "tool_update", "call_id": "c1", "name": "ls", "status": "completed"}), None, 105).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "text_delta", "text": "Done"}), None, 106).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "text_delta", "text": "!"}), None, 107).unwrap();

        let removed = db.compact_session_deltas("s1").unwrap();
        assert_eq!(removed, 3);
        let events = db.list_journal_events("s1", 0).unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events[1].payload["text"], "Think hard.");
        assert_eq!(events[2].payload["text"], "Hello world");
        assert_eq!(events[3].payload["type"], "tool_update");
        assert_eq!(events[4].payload["text"], "Done!");

        // Idempotent second run removes 0 rows
        assert_eq!(db.compact_session_deltas("s1").unwrap(), 0);
    }

    #[test]
    fn journal_channel_migration_and_auto_drop_analysis() {
        // (a) Verify migration upgrades a legacy journal_events table missing channel columns.
        let legacy = Connection::open_in_memory().unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE journal_events (
                   seq INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id TEXT NOT NULL,
                   epoch INTEGER NOT NULL,
                   turn_id TEXT,
                   event_type TEXT NOT NULL,
                   payload_json TEXT NOT NULL,
                   output_blob BLOB,
                   created_at INTEGER NOT NULL
                 );
                 INSERT INTO journal_events (session_id, epoch, event_type, payload_json, created_at)
                 VALUES ('s1', 1, 'user.prompt', '{\"text\":\"old\"}', 1);",
            )
            .unwrap();
        CoreDb::migrate_journal_channel_columns(&legacy).unwrap();
        let (ch, rec, drop_flag): (String, String, i64) = legacy
            .query_row(
                "SELECT channel, recipient, droppable_after_final FROM journal_events WHERE seq = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(ch, "final");
        assert_eq!(rec, "human");
        assert_eq!(drop_flag, 0);

        // (b) Verify append classification & auto_drop_analysis boundaries.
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
            kind: WorktreeKind::Folder,
            path: "/tmp/demo".into(),
            branch: None,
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
            permission_mode: PermissionMode::Auto,
            context_epoch: 1,
            compaction_deadline_at: None,
            last_usage: None,
            status: "live".into(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();

        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "thinking_delta", "text": "pre"}), None, 10).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "tool_update", "name": "cargo"}), None, 11).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "text_delta", "text": "final answer"}), None, 12).unwrap();
        db.append_journal_event_at("s1", 1, None, "acp.event", &serde_json::json!({"type": "thinking_delta", "text": "active next turn"}), None, 13).unwrap();

        let all = db.list_journal_events("s1", 0).unwrap();
        assert_eq!(all[0].channel, orca_protocol::OrcaChannel::Analysis);
        assert!(all[0].droppable_after_final);
        assert_eq!(all[1].channel, orca_protocol::OrcaChannel::Commentary);
        assert_eq!(all[1].recipient, orca_protocol::OrcaRecipient::Memory);
        assert!(!all[1].droppable_after_final);
        assert_eq!(all[2].channel, orca_protocol::OrcaChannel::Final);

        let dropped = db.drop_analysis_before_final("s1").unwrap();
        assert_eq!(dropped, 1);

        let remaining = db.list_journal_events("s1", 0).unwrap();
        assert_eq!(remaining.len(), 3);
        assert_eq!(remaining[0].payload["type"], "tool_update");
        assert_eq!(remaining[1].payload["text"], "final answer");
        assert_eq!(remaining[2].payload["text"], "active next turn");
    }

    #[test]
    fn session_meta_hidden_migration_and_latest_seq() {
        let legacy = Connection::open_in_memory().unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE session_meta (
                   meta_key TEXT PRIMARY KEY,
                   title TEXT,
                   labels_json TEXT NOT NULL DEFAULT '[]',
                   updated_at INTEGER NOT NULL
                 );
                 INSERT INTO session_meta (meta_key, title, labels_json, updated_at)
                 VALUES ('native:abc', 'Legacy Title', '[\"tag\"]', 1);",
            )
            .unwrap();
        CoreDb::migrate_session_meta_hidden_column(&legacy).unwrap();
        // Idempotent second call
        CoreDb::migrate_session_meta_hidden_column(&legacy).unwrap();
        let hidden: i64 = legacy
            .query_row(
                "SELECT hidden FROM session_meta WHERE meta_key = 'native:abc'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hidden, 0);

        let db = CoreDb::open_in_memory().unwrap();
        db.upsert_session_meta("native:s1", Some("My Session"), &["work".into()])
            .unwrap();
        db.set_session_hidden("native:s1", true).unwrap();
        assert!(db.list_hidden_session_keys().unwrap().contains("native:s1"));
        let (title, labels) = db.get_session_meta("native:s1").unwrap().unwrap();
        assert_eq!(title.as_deref(), Some("My Session"));
        assert_eq!(labels, vec!["work".to_string()]);
        // Upserting meta must preserve hidden flag
        db.upsert_session_meta("native:s1", Some("Renamed"), &["work".into()])
            .unwrap();
        assert!(db.list_hidden_session_keys().unwrap().contains("native:s1"));
        db.set_session_hidden("native:s1", false).unwrap();
        assert!(db.list_hidden_session_keys().unwrap().is_empty());
        assert!(db.delete_session_meta("native:s1").unwrap());
        assert!(!db.delete_session_meta("native:s1").unwrap());

        assert_eq!(db.latest_journal_seq("missing-session").unwrap(), 0);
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
            kind: WorktreeKind::Folder,
            path: "/tmp/demo".into(),
            branch: None,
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
            permission_mode: PermissionMode::Auto,
            context_epoch: 1,
            compaction_deadline_at: None,
            last_usage: None,
            status: "live".into(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
        let e1 = db
            .append_journal_event("s1", 1, None, "user.prompt", &serde_json::json!({"text": "hi"}), None)
            .unwrap();
        let e2 = db
            .append_journal_event("s1", 1, None, "user.prompt", &serde_json::json!({"text": "bye"}), None)
            .unwrap();
        assert!(e2 > e1);
        assert_eq!(db.latest_journal_seq("s1").unwrap(), e2);
    }
}
