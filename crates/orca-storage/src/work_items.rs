use crate::{CoreDb, StorageError, StorageResult};
use orca_protocol::{
    validate_slug, AppKind, AppLock, BotId, BotMetrics, DecisionGate, DecisionGateSummary,
    DecisionOption, DecisionSummary, EvidenceRef, PendingQuestionOption, PendingQuestionRecord,
    ReviewVerdict, TrackKind, VerdictDecision, WaveRecord, WaveState, WorkItem, WorkItemState,
    WorkLane,
};
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const DEFAULT_MAX_ATTEMPTS: i32 = 3;

pub const WORK_ITEMS_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS work_items (
  id TEXT PRIMARY KEY,
  app_id TEXT NOT NULL,
  app_kind TEXT NOT NULL CHECK(app_kind IN ('web', 'service', 'etl', 'openshift')),
  owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
  dedupe_key TEXT NOT NULL,
  title TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('queued', 'leased', 'executing', 'waiting_for_answer', 'eval_running', 'critic_review', 'review_ready', 'decided', 'distilled', 'failed')),
  priority INTEGER NOT NULL DEFAULT 0,
  attempt INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 3,
  lease_owner TEXT,
  lease_expires_at INTEGER,
  last_error TEXT,
  payload_json TEXT NOT NULL DEFAULT '{}',
  eval_digest TEXT,
  critic_digest TEXT,
  gate_digest TEXT,
  pack_digest TEXT,
  kernel_soul_sha TEXT,
  kernel_memory_sha TEXT,
  kernel_card_sha TEXT,
  model_id TEXT,
  contract_version INTEGER,
  critic_wrong_count INTEGER,
  critic_doubtful_count INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_active_dedupe
  ON work_items(dedupe_key)
  WHERE state NOT IN ('decided', 'distilled', 'failed');
CREATE INDEX IF NOT EXISTS idx_work_items_queue
  ON work_items(state, priority DESC, created_at ASC);
CREATE INDEX IF NOT EXISTS idx_work_items_app
  ON work_items(app_id, state);

CREATE TABLE IF NOT EXISTS app_locks (
  app_id TEXT PRIMARY KEY,
  owner_id TEXT NOT NULL,
  work_item_id TEXT NOT NULL,
  acquired_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS decision_gates (
  id TEXT PRIMARY KEY,
  work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
  app_id TEXT NOT NULL,
  owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
  title TEXT NOT NULL,
  summary_json TEXT NOT NULL,
  options_json TEXT NOT NULL DEFAULT '[]',
  evidence_json TEXT NOT NULL DEFAULT '[]',
  verdict_json TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_decision_gates_work_item ON decision_gates(work_item_id);
CREATE INDEX IF NOT EXISTS idx_decision_gates_app ON decision_gates(app_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS waves (
  id TEXT PRIMARY KEY,
  campaign_id TEXT NOT NULL,
  name TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('planned', 'ready', 'active', 'soak', 'wave_gate', 'completed', 'rolled_back')),
  order_index INTEGER NOT NULL DEFAULT 0,
  app_ids_json TEXT NOT NULL DEFAULT '[]',
  soak_passed INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_waves_campaign ON waves(campaign_id, order_index ASC);

CREATE TABLE IF NOT EXISTS result_cache (
  cache_key TEXT PRIMARY KEY,
  dedupe_key TEXT NOT NULL,
  app_id TEXT NOT NULL,
  model_id TEXT,
  writer_output TEXT NOT NULL,
  critic_report_json TEXT NOT NULL,
  hit_count INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  last_hit_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_result_cache_dedupe ON result_cache(dedupe_key, created_at DESC);

CREATE TABLE IF NOT EXISTS pending_questions (
  id TEXT PRIMARY KEY,
  work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
  owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
  chat_id TEXT,
  question TEXT NOT NULL,
  options_json TEXT NOT NULL DEFAULT '[]',
  recommended_option TEXT,
  status TEXT NOT NULL CHECK(status IN ('open', 'answered', 'dismissed')),
  answer_text TEXT,
  answered_by TEXT,
  created_at INTEGER NOT NULL,
  answered_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_pending_questions_status
  ON pending_questions(status, created_at ASC);
CREATE INDEX IF NOT EXISTS idx_pending_questions_work_item
  ON pending_questions(work_item_id, status);

CREATE TABLE IF NOT EXISTS work_item_deps (
  work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
  depends_on_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
  PRIMARY KEY (work_item_id, depends_on_id)
);
CREATE INDEX IF NOT EXISTS idx_work_item_deps_upstream ON work_item_deps(depends_on_id);
"#;

/// Idempotently adds ontology columns (`lane`, `campaign_id`, `wave_id`, `track`) to existing DBs.
pub fn migrate_work_items_ontology(conn: &rusqlite::Connection) -> StorageResult<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(work_items)")?;
    let existing: std::collections::HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);

    let additions = [
        ("lane", "ALTER TABLE work_items ADD COLUMN lane TEXT NOT NULL DEFAULT 'ops'"),
        ("campaign_id", "ALTER TABLE work_items ADD COLUMN campaign_id TEXT"),
        ("wave_id", "ALTER TABLE work_items ADD COLUMN wave_id TEXT"),
        ("track", "ALTER TABLE work_items ADD COLUMN track TEXT"),
    ];
    for (col, sql) in additions {
        if !existing.contains(col) {
            conn.execute_batch(sql)?;
        }
    }
    Ok(())
}

/// Idempotently adds kernel/model lineage columns to `work_items`.
pub fn migrate_work_item_lineage(conn: &rusqlite::Connection) -> StorageResult<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(work_items)")?;
    let existing: std::collections::HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);

    let additions = [
        ("kernel_soul_sha", "ALTER TABLE work_items ADD COLUMN kernel_soul_sha TEXT"),
        ("kernel_memory_sha", "ALTER TABLE work_items ADD COLUMN kernel_memory_sha TEXT"),
        ("kernel_card_sha", "ALTER TABLE work_items ADD COLUMN kernel_card_sha TEXT"),
        ("model_id", "ALTER TABLE work_items ADD COLUMN model_id TEXT"),
        ("contract_version", "ALTER TABLE work_items ADD COLUMN contract_version INTEGER"),
        ("critic_wrong_count", "ALTER TABLE work_items ADD COLUMN critic_wrong_count INTEGER"),
        ("critic_doubtful_count", "ALTER TABLE work_items ADD COLUMN critic_doubtful_count INTEGER"),
    ];
    for (col, sql) in additions {
        if !existing.contains(col) {
            conn.execute_batch(sql)?;
        }
    }
    Ok(())
}

/// Phase 2 FK-safe 12-step table rebuild migration for `work_items`:
/// adds `'waiting_for_answer'` to the inline `state CHECK(...)` constraint while preserving
/// `decision_gates(work_item_id) REFERENCES work_items(id) ON DELETE CASCADE` intact.
pub fn migrate_work_items_phase2_waiting_and_dag(conn: &rusqlite::Connection) -> StorageResult<()> {
    let table_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'work_items'",
            [],
            |r| r.get(0),
        )
        .optional()?;

    let needs_rebuild = table_sql
        .as_deref()
        .is_some_and(|sql| !sql.contains("waiting_for_answer"));

    if needs_rebuild {
        // Must disable foreign keys OUTSIDE the transaction so DROP TABLE work_items does not
        // cascade-delete or reject non-empty `decision_gates`.
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let rebuild_res = conn.execute_batch(
            r#"
            BEGIN IMMEDIATE;
            CREATE TABLE work_items_new (
              id TEXT PRIMARY KEY,
              app_id TEXT NOT NULL,
              app_kind TEXT NOT NULL CHECK(app_kind IN ('web', 'service', 'etl', 'openshift')),
              owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
              dedupe_key TEXT NOT NULL,
              title TEXT NOT NULL,
              state TEXT NOT NULL CHECK(state IN ('queued', 'leased', 'executing', 'waiting_for_answer', 'eval_running', 'critic_review', 'review_ready', 'decided', 'distilled', 'failed')),
              priority INTEGER NOT NULL DEFAULT 0,
              attempt INTEGER NOT NULL DEFAULT 0,
              max_attempts INTEGER NOT NULL DEFAULT 3,
              lease_owner TEXT,
              lease_expires_at INTEGER,
              last_error TEXT,
              payload_json TEXT NOT NULL DEFAULT '{}',
              eval_digest TEXT,
              critic_digest TEXT,
              gate_digest TEXT,
              pack_digest TEXT,
              kernel_soul_sha TEXT,
              kernel_memory_sha TEXT,
              kernel_card_sha TEXT,
              model_id TEXT,
              contract_version INTEGER,
              critic_wrong_count INTEGER,
              critic_doubtful_count INTEGER,
              created_at INTEGER NOT NULL,
              updated_at INTEGER NOT NULL,
              lane TEXT NOT NULL DEFAULT 'ops',
              campaign_id TEXT,
              wave_id TEXT,
              track TEXT
            );
            INSERT INTO work_items_new (
              id, app_id, app_kind, owner_bot, dedupe_key, title, state, priority,
              attempt, max_attempts, lease_owner, lease_expires_at, last_error,
              payload_json, eval_digest, critic_digest, gate_digest, pack_digest,
              kernel_soul_sha, kernel_memory_sha, kernel_card_sha, model_id,
              contract_version, critic_wrong_count, critic_doubtful_count,
              created_at, updated_at, lane, campaign_id, wave_id, track
            )
            SELECT
              id, app_id, app_kind,
              CASE owner_bot
                WHEN 'cos' THEN 'lead'
                WHEN 'lead' THEN 'lead'
                WHEN 'ea' THEN 'ea'
                ELSE 'worker'
              END,
              dedupe_key, title, state, priority,
              attempt, max_attempts, lease_owner, lease_expires_at, last_error,
              CASE
                WHEN owner_bot IN ('sre', 'triage', 'app', 'etl', 'cicd')
                  AND json_valid(payload_json)
                  AND json_extract(payload_json, '$.role_profile') IS NULL
                THEN json_set(
                  payload_json,
                  '$.role_profile',
                  CASE owner_bot
                    WHEN 'sre' THEN 'readonly-diag'
                    WHEN 'triage' THEN 'issue-triage'
                    WHEN 'app' THEN 'code-builder'
                    WHEN 'etl' THEN 'data-builder'
                    WHEN 'cicd' THEN 'ci-builder'
                  END
                )
                ELSE payload_json
              END,
              eval_digest, critic_digest, gate_digest, pack_digest,
              kernel_soul_sha, kernel_memory_sha, kernel_card_sha, model_id,
              contract_version, critic_wrong_count, critic_doubtful_count,
              created_at, updated_at, lane, campaign_id, wave_id, track
            FROM work_items;
            DROP TABLE work_items;
            ALTER TABLE work_items_new RENAME TO work_items;
            CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_active_dedupe
              ON work_items(dedupe_key)
              WHERE state NOT IN ('decided', 'distilled', 'failed');
            CREATE INDEX IF NOT EXISTS idx_work_items_queue
              ON work_items(state, priority DESC, created_at ASC);
            CREATE INDEX IF NOT EXISTS idx_work_items_app
              ON work_items(app_id, state);
            COMMIT;
            "#,
        );
        if let Err(err) = rebuild_res {
            let _ = conn.execute_batch("ROLLBACK;");
            let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
            return Err(err.into());
        }
        let fk_check_res: Result<Vec<String>, rusqlite::Error> = (|| {
            let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check")?;
            let rows = fk_stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })();
        let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
        let fk_violations = fk_check_res?;
        if !fk_violations.is_empty() {
            return Err(StorageError::Forbidden(format!(
                "foreign key violations after work_items migration: {}",
                fk_violations.join(", ")
            )));
        }
    }

    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS pending_questions (
          id TEXT PRIMARY KEY,
          work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
          owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
          chat_id TEXT,
          question TEXT NOT NULL,
          options_json TEXT NOT NULL DEFAULT '[]',
          recommended_option TEXT,
          status TEXT NOT NULL CHECK(status IN ('open', 'answered', 'dismissed')),
          answer_text TEXT,
          answered_by TEXT,
          created_at INTEGER NOT NULL,
          answered_at INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_pending_questions_status
          ON pending_questions(status, created_at ASC);
        CREATE INDEX IF NOT EXISTS idx_pending_questions_work_item
          ON pending_questions(work_item_id, status);

        CREATE TABLE IF NOT EXISTS work_item_deps (
          work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
          depends_on_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
          PRIMARY KEY (work_item_id, depends_on_id)
        );
        CREATE INDEX IF NOT EXISTS idx_work_item_deps_upstream ON work_item_deps(depends_on_id);
        "#,
    )?;
    Ok(())
}

/// Migrates legacy 6-bot databases (`cos`, `sre`, `cicd`, `triage`, `app`, `etl`) to the
/// canonical 3-role model (`lead`, `worker`, `ea`) while preserving FKs and history.
pub fn migrate_bot_ids_to_3_roles(conn: &rusqlite::Connection) -> StorageResult<()> {
    let table_needs_rebuild = |name: &str| -> StorageResult<bool> {
        let ddl: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()?;
        Ok(ddl.as_deref().is_some_and(|s| s.contains("'sre'")))
    };

    let rebuild_wi = table_needs_rebuild("work_items")?;
    let rebuild_dg = table_needs_rebuild("decision_gates")?;
    let rebuild_pq = table_needs_rebuild("pending_questions")?;

    if rebuild_wi || rebuild_dg || rebuild_pq {
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let mut sql = String::from("BEGIN IMMEDIATE;\n");
        if rebuild_wi {
            sql.push_str(
                r#"
                CREATE TABLE work_items_3r (
                  id TEXT PRIMARY KEY,
                  app_id TEXT NOT NULL,
                  app_kind TEXT NOT NULL CHECK(app_kind IN ('web', 'service', 'etl', 'openshift')),
                  owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
                  dedupe_key TEXT NOT NULL,
                  title TEXT NOT NULL,
                  state TEXT NOT NULL CHECK(state IN ('queued', 'leased', 'executing', 'waiting_for_answer', 'eval_running', 'critic_review', 'review_ready', 'decided', 'distilled', 'failed')),
                  priority INTEGER NOT NULL DEFAULT 0,
                  attempt INTEGER NOT NULL DEFAULT 0,
                  max_attempts INTEGER NOT NULL DEFAULT 3,
                  lease_owner TEXT,
                  lease_expires_at INTEGER,
                  last_error TEXT,
                  payload_json TEXT NOT NULL DEFAULT '{}',
                  eval_digest TEXT,
                  critic_digest TEXT,
                  gate_digest TEXT,
                  pack_digest TEXT,
                  kernel_soul_sha TEXT,
                  kernel_memory_sha TEXT,
                  kernel_card_sha TEXT,
                  model_id TEXT,
                  contract_version INTEGER,
                  critic_wrong_count INTEGER,
                  critic_doubtful_count INTEGER,
                  created_at INTEGER NOT NULL,
                  updated_at INTEGER NOT NULL,
                  lane TEXT NOT NULL DEFAULT 'ops',
                  campaign_id TEXT,
                  wave_id TEXT,
                  track TEXT
                );
                INSERT INTO work_items_3r (
                  id, app_id, app_kind, owner_bot, dedupe_key, title, state, priority,
                  attempt, max_attempts, lease_owner, lease_expires_at, last_error,
                  payload_json, eval_digest, critic_digest, gate_digest, pack_digest,
                  kernel_soul_sha, kernel_memory_sha, kernel_card_sha, model_id,
                  contract_version, critic_wrong_count, critic_doubtful_count,
                  created_at, updated_at, lane, campaign_id, wave_id, track
                )
                SELECT
                  id, app_id, app_kind,
                  CASE owner_bot WHEN 'cos' THEN 'lead' WHEN 'lead' THEN 'lead' WHEN 'ea' THEN 'ea' ELSE 'worker' END,
                  dedupe_key, title, state, priority,
                  attempt, max_attempts, lease_owner, lease_expires_at, last_error,
                  CASE
                    WHEN owner_bot IN ('sre', 'triage', 'app', 'etl', 'cicd')
                      AND json_valid(payload_json)
                      AND json_extract(payload_json, '$.role_profile') IS NULL
                    THEN json_set(
                      payload_json,
                      '$.role_profile',
                      CASE owner_bot
                        WHEN 'sre' THEN 'readonly-diag'
                        WHEN 'triage' THEN 'issue-triage'
                        WHEN 'app' THEN 'code-builder'
                        WHEN 'etl' THEN 'data-builder'
                        WHEN 'cicd' THEN 'ci-builder'
                      END
                    )
                    ELSE payload_json
                  END,
                  eval_digest, critic_digest, gate_digest, pack_digest,
                  kernel_soul_sha, kernel_memory_sha, kernel_card_sha, model_id,
                  contract_version, critic_wrong_count, critic_doubtful_count,
                  created_at, updated_at, lane, campaign_id, wave_id, track
                FROM work_items;
                DROP TABLE work_items;
                ALTER TABLE work_items_3r RENAME TO work_items;
                CREATE UNIQUE INDEX IF NOT EXISTS idx_work_items_active_dedupe
                  ON work_items(dedupe_key)
                  WHERE state NOT IN ('decided', 'distilled', 'failed');
                CREATE INDEX IF NOT EXISTS idx_work_items_queue
                  ON work_items(state, priority DESC, created_at ASC);
                CREATE INDEX IF NOT EXISTS idx_work_items_app
                  ON work_items(app_id, state);
                "#,
            );
        }
        if rebuild_dg {
            sql.push_str(
                r#"
                CREATE TABLE decision_gates_3r (
                  id TEXT PRIMARY KEY,
                  work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
                  app_id TEXT NOT NULL,
                  owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
                  title TEXT NOT NULL,
                  summary_json TEXT NOT NULL,
                  options_json TEXT NOT NULL DEFAULT '[]',
                  evidence_json TEXT NOT NULL DEFAULT '[]',
                  verdict_json TEXT,
                  created_at INTEGER NOT NULL,
                  updated_at INTEGER NOT NULL
                );
                INSERT INTO decision_gates_3r (
                  id, work_item_id, app_id, owner_bot, title, summary_json,
                  options_json, evidence_json, verdict_json, created_at, updated_at
                )
                SELECT
                  id, work_item_id, app_id,
                  CASE owner_bot WHEN 'cos' THEN 'lead' WHEN 'lead' THEN 'lead' WHEN 'ea' THEN 'ea' ELSE 'worker' END,
                  title, summary_json, options_json, evidence_json, verdict_json, created_at, updated_at
                FROM decision_gates;
                DROP TABLE decision_gates;
                ALTER TABLE decision_gates_3r RENAME TO decision_gates;
                CREATE INDEX IF NOT EXISTS idx_decision_gates_work_item ON decision_gates(work_item_id);
                CREATE INDEX IF NOT EXISTS idx_decision_gates_app ON decision_gates(app_id, updated_at DESC);
                "#,
            );
        }
        if rebuild_pq {
            sql.push_str(
                r#"
                CREATE TABLE pending_questions_3r (
                  id TEXT PRIMARY KEY,
                  work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
                  owner_bot TEXT NOT NULL CHECK(owner_bot IN ('lead', 'worker', 'ea')),
                  chat_id TEXT,
                  question TEXT NOT NULL,
                  options_json TEXT NOT NULL DEFAULT '[]',
                  recommended_option TEXT,
                  status TEXT NOT NULL CHECK(status IN ('open', 'answered', 'dismissed')),
                  answer_text TEXT,
                  answered_by TEXT,
                  created_at INTEGER NOT NULL,
                  answered_at INTEGER
                );
                INSERT INTO pending_questions_3r (
                  id, work_item_id, owner_bot, chat_id, question, options_json,
                  recommended_option, status, answer_text, answered_by, created_at, answered_at
                )
                SELECT
                  id, work_item_id,
                  CASE owner_bot WHEN 'cos' THEN 'lead' WHEN 'lead' THEN 'lead' WHEN 'ea' THEN 'ea' ELSE 'worker' END,
                  chat_id, question, options_json, recommended_option, status,
                  answer_text, answered_by, created_at, answered_at
                FROM pending_questions;
                DROP TABLE pending_questions;
                ALTER TABLE pending_questions_3r RENAME TO pending_questions;
                CREATE INDEX IF NOT EXISTS idx_pending_questions_status
                  ON pending_questions(status, created_at ASC);
                CREATE INDEX IF NOT EXISTS idx_pending_questions_work_item
                  ON pending_questions(work_item_id, status);
                "#,
            );
        }
        sql.push_str("COMMIT;");

        let rebuild_res = conn.execute_batch(&sql);
        if let Err(err) = rebuild_res {
            let _ = conn.execute_batch("ROLLBACK;");
            let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
            return Err(err.into());
        }
        let fk_check_res: Result<Vec<String>, rusqlite::Error> = (|| {
            let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check")?;
            let rows = fk_stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })();
        let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
        let fk_violations = fk_check_res?;
        if !fk_violations.is_empty() {
            return Err(StorageError::Forbidden(format!(
                "foreign key violations after 3-role bot migration: {}",
                fk_violations.join(", ")
            )));
        }
    }

    let has_table = |name: &str| -> bool {
        conn.query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
    };

    if has_table("work_items") {
        conn.execute_batch(
            r#"
            UPDATE work_items
            SET payload_json = json_set(
                  payload_json,
                  '$.role_profile',
                  CASE owner_bot
                    WHEN 'sre' THEN 'readonly-diag'
                    WHEN 'triage' THEN 'issue-triage'
                    WHEN 'app' THEN 'code-builder'
                    WHEN 'etl' THEN 'data-builder'
                    WHEN 'cicd' THEN 'ci-builder'
                  END
                )
            WHERE owner_bot IN ('sre', 'triage', 'app', 'etl', 'cicd')
              AND json_valid(payload_json)
              AND json_extract(payload_json, '$.role_profile') IS NULL;
            UPDATE work_items SET owner_bot = 'lead' WHERE owner_bot = 'cos';
            UPDATE work_items SET owner_bot = 'worker' WHERE owner_bot IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("decision_gates") {
        conn.execute_batch(
            r#"
            UPDATE decision_gates SET owner_bot = 'lead' WHERE owner_bot = 'cos';
            UPDATE decision_gates SET owner_bot = 'worker' WHERE owner_bot IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("pending_questions") {
        conn.execute_batch(
            r#"
            UPDATE pending_questions SET owner_bot = 'lead' WHERE owner_bot = 'cos';
            UPDATE pending_questions SET owner_bot = 'worker' WHERE owner_bot IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("autonomy_grants") {
        conn.execute_batch(
            r#"
            UPDATE autonomy_grants
            SET status = 'revoked', revoked_reason = COALESCE(revoked_reason, 'superseded_by_3role_migration')
            WHERE status = 'active'
              AND bot_id IN ('sre', 'cicd', 'triage', 'app', 'etl', 'worker')
              AND id NOT IN (
                SELECT id FROM (
                  SELECT id, ROW_NUMBER() OVER (PARTITION BY app_id ORDER BY granted_at DESC, id DESC) AS rn
                  FROM autonomy_grants
                  WHERE status = 'active' AND bot_id IN ('sre', 'cicd', 'triage', 'app', 'etl', 'worker')
                ) WHERE rn = 1
              );
            UPDATE autonomy_grants SET bot_id = 'lead' WHERE bot_id = 'cos';
            UPDATE autonomy_grants SET bot_id = 'worker' WHERE bot_id IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("bot_schedules") {
        conn.execute_batch(
            r#"
            UPDATE bot_schedules SET bot_id = 'lead' WHERE bot_id = 'cos';
            UPDATE bot_schedules SET bot_id = 'worker' WHERE bot_id IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("action_outbox") {
        conn.execute_batch(
            r#"
            UPDATE action_outbox SET bot_id = 'lead' WHERE bot_id = 'cos';
            UPDATE action_outbox SET bot_id = 'worker' WHERE bot_id IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("knowledge_entries") {
        conn.execute_batch(
            r#"
            UPDATE knowledge_entries SET scope_id = 'lead' WHERE scope = 'bot' AND scope_id = 'cos';
            UPDATE knowledge_entries SET scope_id = 'worker' WHERE scope = 'bot' AND scope_id IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("skill_events") {
        conn.execute_batch(
            r#"
            UPDATE skill_events SET bot_id = 'lead' WHERE bot_id = 'cos';
            UPDATE skill_events SET bot_id = 'worker' WHERE bot_id IN ('sre', 'cicd', 'triage', 'app', 'etl');
            "#,
        )?;
    }
    if has_table("bot_chat_threads") && has_table("bot_chat_messages") {
        conn.execute_batch(
            r#"
            INSERT OR IGNORE INTO bot_chat_threads (id, kind, title, members_json, updated_at)
            SELECT 'bot:lead', 'bot', 'Team Lead', '["lead"]', COALESCE(MAX(updated_at), 0)
            FROM bot_chat_threads WHERE id = 'bot:cos';
            INSERT OR IGNORE INTO bot_chat_threads (id, kind, title, members_json, updated_at)
            SELECT 'bot:worker', 'bot', 'Worker', '["worker"]', COALESCE(MAX(updated_at), 0)
            FROM bot_chat_threads WHERE id IN ('bot:sre', 'bot:cicd', 'bot:triage', 'bot:app', 'bot:etl');
            UPDATE bot_chat_messages SET chat_id = 'bot:lead' WHERE chat_id = 'bot:cos';
            UPDATE bot_chat_messages SET chat_id = 'bot:worker' WHERE chat_id IN ('bot:sre', 'bot:cicd', 'bot:triage', 'bot:app', 'bot:etl');
            UPDATE bot_chat_messages SET author_bot = 'lead' WHERE author_bot = 'cos';
            UPDATE bot_chat_messages SET author_bot = 'worker' WHERE author_bot IN ('sre', 'cicd', 'triage', 'app', 'etl');
            DELETE FROM bot_chat_threads WHERE id IN ('bot:cos', 'bot:sre', 'bot:cicd', 'bot:triage', 'bot:app', 'bot:etl');
            UPDATE bot_chat_threads
            SET members_json = '["lead","worker","ea"]'
            WHERE id = 'group:war-room'
              AND (members_json LIKE '%"cos"%' OR members_json LIKE '%"sre"%' OR members_json LIKE '%"app"%');
            "#,
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct NewPendingQuestionInput {
    pub id: String,
    pub work_item_id: String,
    pub owner_bot: BotId,
    pub chat_id: Option<String>,
    pub question: String,
    pub options: Vec<PendingQuestionOption>,
    pub recommended_option: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct EnqueueWorkItemInput {
    pub id: String,
    pub app_id: String,
    pub app_kind: AppKind,
    pub owner_bot: BotId,
    pub dedupe_key: String,
    pub title: String,
    pub priority: i32,
    pub payload: Value,
    pub now_ms: i64,
    pub lane: WorkLane,
    pub campaign_id: Option<String>,
    pub wave_id: Option<String>,
    pub track: Option<TrackKind>,
}

#[derive(Debug, Clone)]
pub struct TransitionWorkItemArgs {
    pub work_item_id: String,
    pub next_state: WorkItemState,
    pub lease_owner: Option<String>,
    pub renew_lease_ttl_ms: Option<i64>,
    pub last_error: Option<String>,
    pub eval_digest: Option<String>,
    pub critic_digest: Option<String>,
    pub gate_digest: Option<String>,
    pub pack_digest: Option<String>,
    pub now_ms: i64,
}

fn map_work_item(r: &Row<'_>) -> rusqlite::Result<WorkItem> {
    let app_kind_s: String = r.get(2)?;
    let owner_bot_s: String = r.get(3)?;
    let state_s: String = r.get(6)?;
    let payload_s: String = r.get(13)?;

    let app_kind = AppKind::from_str(&app_kind_s).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidEnum(app_kind_s)),
        )
    })?;
    let owner_bot = BotId::from_str(&owner_bot_s).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidEnum(owner_bot_s)),
        )
    })?;
    let state = WorkItemState::from_str(&state_s).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidEnum(state_s)),
        )
    })?;
    let payload: Value = serde_json::from_str(&payload_s).unwrap_or(Value::Null);

    let lane_s: String = r.get(20)?;
    let campaign_id: Option<String> = r.get(21)?;
    let wave_id: Option<String> = r.get(22)?;
    let track_s: Option<String> = r.get(23)?;
    let lane = WorkLane::from_str(&lane_s).unwrap_or(WorkLane::Ops);
    let track = track_s.as_deref().and_then(TrackKind::from_str);

    Ok(WorkItem {
        id: r.get(0)?,
        app_id: r.get(1)?,
        app_kind,
        owner_bot,
        dedupe_key: r.get(4)?,
        title: r.get(5)?,
        state,
        lane,
        campaign_id,
        wave_id,
        track,
        priority: r.get(7)?,
        attempt: r.get(8)?,
        max_attempts: r.get(9)?,
        lease_owner: r.get(10)?,
        lease_expires_at: r.get(11)?,
        last_error: r.get(12)?,
        payload,
        eval_digest: r.get(14)?,
        critic_digest: r.get(15)?,
        gate_digest: r.get(16)?,
        pack_digest: r.get(17)?,
        kernel_soul_sha: r.get(24)?,
        kernel_memory_sha: r.get(25)?,
        kernel_card_sha: r.get(26)?,
        model_id: r.get(27)?,
        contract_version: r.get(28)?,
        critic_wrong_count: r.get(29)?,
        critic_doubtful_count: r.get(30)?,
        created_at: r.get(18)?,
        updated_at: r.get(19)?,
    })
}

const WORK_ITEM_COLS: &str = "id, app_id, app_kind, owner_bot, dedupe_key, title, state, \
    priority, attempt, max_attempts, lease_owner, lease_expires_at, last_error, payload_json, \
    eval_digest, critic_digest, gate_digest, pack_digest, created_at, updated_at, \
    lane, campaign_id, wave_id, track, kernel_soul_sha, kernel_memory_sha, kernel_card_sha, \
    model_id, contract_version, critic_wrong_count, critic_doubtful_count";

impl CoreDb {
    pub fn enqueue_work_item(&self, input: &EnqueueWorkItemInput) -> StorageResult<WorkItem> {
        self.assert_active()?;
        validate_slug(&input.id).map_err(StorageError::Forbidden)?;
        validate_slug(&input.app_id).map_err(StorageError::Forbidden)?;
        if input.dedupe_key.trim().is_empty() {
            return Err(StorageError::Forbidden("dedupe_key cannot be empty".into()));
        }

        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let existing_sql = format!(
            "SELECT {WORK_ITEM_COLS} FROM work_items
             WHERE dedupe_key = ?1 AND state NOT IN ('decided', 'distilled', 'failed')
             LIMIT 1"
        );
        if let Some(existing) = tx
            .query_row(&existing_sql, params![input.dedupe_key], map_work_item)
            .optional()?
        {
            tx.commit()?;
            return Ok(existing);
        }

        let payload_json = serde_json::to_string(&input.payload)?;
        let track_s = input.track.map(|t| t.as_str().to_string());
        tx.execute(
            "INSERT INTO work_items
               (id, app_id, app_kind, owner_bot, dedupe_key, title, state, priority,
                attempt, max_attempts, payload_json, created_at, updated_at,
                lane, campaign_id, wave_id, track)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued', ?7, 0, ?8, ?9, ?10, ?10, ?11, ?12, ?13, ?14)",
            params![
                input.id,
                input.app_id,
                input.app_kind.as_str(),
                input.owner_bot.as_str(),
                input.dedupe_key,
                input.title,
                input.priority,
                DEFAULT_MAX_ATTEMPTS,
                payload_json,
                input.now_ms,
                input.lane.as_str(),
                input.campaign_id,
                input.wave_id,
                track_s,
            ],
        )?;

        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let item = tx.query_row(&select_sql, params![input.id], map_work_item)?;
        tx.commit()?;
        Ok(item)
    }

    /// Transitions items whose final lease expired to `failed` and removes their expired `app_locks`.
    /// Returns the newly-failed items so callers can emit `WorkItemChanged`.
    pub fn reap_expired_work_items(&self, now_ms: i64) -> StorageResult<Vec<WorkItem>> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let reaped = Self::reap_expired_work_items_tx(&tx, now_ms)?;
        tx.commit()?;
        Ok(reaped)
    }

    fn reap_expired_work_items_tx(
        tx: &rusqlite::Transaction<'_>,
        now_ms: i64,
    ) -> StorageResult<Vec<WorkItem>> {
        let mut stmt = tx.prepare(
            "SELECT id FROM work_items
             WHERE attempt >= max_attempts
               AND state IN ('leased', 'executing', 'eval_running', 'critic_review')
               AND lease_expires_at IS NOT NULL
               AND lease_expires_at < ?1",
        )?;
        let expired_ids: Vec<String> = stmt
            .query_map(params![now_ms], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        if expired_ids.is_empty() {
            return Ok(Vec::new());
        }

        tx.execute(
            "DELETE FROM app_locks
             WHERE expires_at <= ?1
               AND work_item_id IN (
                 SELECT id FROM work_items
                 WHERE attempt >= max_attempts
                   AND state IN ('leased', 'executing', 'eval_running', 'critic_review')
                   AND lease_expires_at IS NOT NULL
                   AND lease_expires_at < ?1
               )",
            params![now_ms],
        )?;
        tx.execute(
            "UPDATE work_items
             SET state = 'failed',
                 lease_owner = NULL,
                 lease_expires_at = NULL,
                 last_error = COALESCE(last_error, 'lease expired after max attempts'),
                 updated_at = ?1
             WHERE attempt >= max_attempts
               AND state IN ('leased', 'executing', 'eval_running', 'critic_review')
               AND lease_expires_at IS NOT NULL
               AND lease_expires_at < ?1",
            params![now_ms],
        )?;

        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let mut reaped = Vec::with_capacity(expired_ids.len());
        for id in expired_ids {
            if let Some(item) = tx.query_row(&select_sql, params![id], map_work_item).optional()? {
                reaped.push(item);
            }
        }
        Ok(reaped)
    }

    pub fn claim_next_work_item(
        &self,
        owner_id: &str,
        owner_bot: Option<BotId>,
        lease_ttl_ms: i64,
        now_ms: i64,
    ) -> StorageResult<Option<WorkItem>> {
        self.claim_next_work_item_with_limits(
            owner_id,
            owner_bot,
            lease_ttl_ms,
            now_ms,
            &[],
        )
    }

    /// Claims the next eligible work item while honoring per-bot in-flight limits
    /// (`max_concurrent_dispatches`). Bots at or above their limit are excluded from selection.
    pub fn claim_next_work_item_with_limits(
        &self,
        owner_id: &str,
        owner_bot: Option<BotId>,
        lease_ttl_ms: i64,
        now_ms: i64,
        bot_limits: &[(BotId, u32)],
    ) -> StorageResult<Option<WorkItem>> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        // Reap items whose final lease expired so they transition to failed instead of stalling forever.
        let _ = Self::reap_expired_work_items_tx(&tx, now_ms)?;

        // Exclude bots currently at or above their configured in-flight limit.
        let mut excluded: Vec<String> = Vec::new();
        if !bot_limits.is_empty() {
            let mut stmt = tx.prepare(
                "SELECT owner_bot, COUNT(*) FROM work_items
                 WHERE state IN ('leased', 'executing', 'eval_running', 'critic_review')
                 GROUP BY owner_bot",
            )?;
            let counts: Vec<(String, u32)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);
            for (bot, limit) in bot_limits {
                if *limit == 0 {
                    continue;
                }
                let active = counts
                    .iter()
                    .find(|(b, _)| b == bot.as_str())
                    .map(|(_, c)| *c)
                    .unwrap_or(0);
                if active >= *limit {
                    excluded.push(bot.as_str().to_string());
                }
            }
        }

        let bot_filter = owner_bot.map(|b| b.as_str().to_string());
        let exclusion_sql = if excluded.is_empty() {
            String::new()
        } else {
            let placeholders: Vec<String> = (0..excluded.len())
                .map(|i| format!("?{}", i + 3))
                .collect();
            format!("AND w.owner_bot NOT IN ({})", placeholders.join(", "))
        };
        let candidate_sql = format!(
            "SELECT {WORK_ITEM_COLS} FROM work_items w
             WHERE w.attempt < w.max_attempts
               AND (
                 w.state = 'queued'
                 OR (
                   w.state IN ('leased', 'executing', 'eval_running', 'critic_review')
                   AND (w.lease_expires_at IS NULL OR w.lease_expires_at < ?1)
                 )
               )
               AND (?2 IS NULL OR w.owner_bot = ?2)
               AND NOT EXISTS (
                 SELECT 1 FROM app_locks l
                 WHERE l.app_id = w.app_id
                   AND l.expires_at > ?1
                   AND l.work_item_id != w.id
               )
               AND NOT EXISTS (
                 SELECT 1 FROM work_item_deps d
                 JOIN work_items dep ON dep.id = d.depends_on_id
                 WHERE d.work_item_id = w.id
                   AND dep.state NOT IN ('review_ready', 'decided', 'distilled')
               )
               {exclusion_sql}
             ORDER BY CASE WHEN w.lane = 'ops' THEN 0 ELSE 1 END ASC, w.priority DESC, w.created_at ASC, w.id ASC
             LIMIT 1"
        );

        let mut bind: Vec<rusqlite::types::Value> = vec![
            rusqlite::types::Value::Integer(now_ms),
            match &bot_filter {
                Some(b) => rusqlite::types::Value::Text(b.clone()),
                None => rusqlite::types::Value::Null,
            },
        ];
        for bot in &excluded {
            bind.push(rusqlite::types::Value::Text(bot.clone()));
        }

        let candidate: Option<WorkItem> = tx
            .query_row(
                &candidate_sql,
                rusqlite::params_from_iter(bind.iter()),
                map_work_item,
            )
            .optional()?;

        let Some(item) = candidate else {
            tx.commit()?;
            return Ok(None);
        };

        let lease_expires_at = now_ms + lease_ttl_ms.max(1);
        tx.execute(
            "INSERT INTO app_locks (app_id, owner_id, work_item_id, acquired_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(app_id) DO UPDATE SET
               owner_id = excluded.owner_id,
               work_item_id = excluded.work_item_id,
               acquired_at = excluded.acquired_at,
               expires_at = excluded.expires_at
             WHERE app_locks.expires_at <= ?4 OR app_locks.owner_id = excluded.owner_id",
            params![item.app_id, owner_id, item.id, now_ms, lease_expires_at],
        )?;

        tx.execute(
            "UPDATE work_items
             SET state = 'leased',
                 attempt = attempt + 1,
                 lease_owner = ?1,
                 lease_expires_at = ?2,
                 updated_at = ?3
             WHERE id = ?4",
            params![owner_id, lease_expires_at, now_ms, item.id],
        )?;

        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let claimed = tx.query_row(&select_sql, params![item.id], map_work_item)?;
        tx.commit()?;
        Ok(Some(claimed))
    }

    pub fn reset_work_item_escape_hatch(
        &self,
        work_item_id: &str,
        fresh_brief: Option<&str>,
        now_ms: i64,
    ) -> StorageResult<WorkItem> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let current: WorkItem = tx
            .query_row(&select_sql, params![work_item_id], map_work_item)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(work_item_id.to_string()))?;
        if !matches!(current.state, WorkItemState::Failed | WorkItemState::ReviewReady) {
            return Err(StorageError::Forbidden(format!(
                "escape hatch requires failed or review_ready work_item, got {}",
                current.state.as_str()
            )));
        }
        let mut payload = current.payload.clone();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("escape_hatch_zero_history".into(), serde_json::Value::Bool(true));
            if let Some(brief) = fresh_brief.map(str::trim).filter(|s| !s.is_empty()) {
                obj.insert("prompt".into(), serde_json::Value::String(brief.to_string()));
            }
        }
        let payload_json = serde_json::to_string(&payload)?;
        tx.execute(
            "UPDATE work_items
               SET state = 'queued',
                   attempt = 0,
                   lease_owner = NULL,
                   lease_expires_at = NULL,
                   last_error = NULL,
                   eval_digest = NULL,
                   critic_digest = NULL,
                   gate_digest = NULL,
                   pack_digest = NULL,
                   payload_json = ?2,
                   updated_at = ?3
             WHERE id = ?1",
            params![work_item_id, payload_json, now_ms],
        )?;
        let updated: WorkItem = tx.query_row(&select_sql, params![work_item_id], map_work_item)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn transition_work_item(&self, args: &TransitionWorkItemArgs) -> StorageResult<WorkItem> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let current: WorkItem = tx
            .query_row(&select_sql, params![args.work_item_id], map_work_item)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(args.work_item_id.clone()))?;

        if !current.state.can_transition_to(args.next_state) {
            return Err(StorageError::Forbidden(format!(
                "invalid work_item transition: {} -> {}",
                current.state.as_str(),
                args.next_state.as_str()
            )));
        }

        if args.next_state == WorkItemState::Queued && current.attempt >= current.max_attempts {
            return Err(StorageError::Forbidden(format!(
                "work_item {} reached max_attempts ({})",
                current.id, current.max_attempts
            )));
        }

        let is_active_lease = matches!(
            args.next_state,
            WorkItemState::Leased
                | WorkItemState::Executing
                | WorkItemState::EvalRunning
                | WorkItemState::CriticReview
        );

        let (next_lease_owner, next_lease_expires) = if is_active_lease {
            let owner = args.lease_owner.clone().or(current.lease_owner.clone());
            let exp = match args.renew_lease_ttl_ms {
                Some(ttl) => Some(args.now_ms + ttl.max(1)),
                None => current.lease_expires_at,
            };
            (owner, exp)
        } else {
            (None, None)
        };

        tx.execute(
            "UPDATE work_items
             SET state = ?1,
                 lease_owner = ?2,
                 lease_expires_at = ?3,
                 last_error = COALESCE(?4, last_error),
                 eval_digest = COALESCE(?5, eval_digest),
                 critic_digest = COALESCE(?6, critic_digest),
                 gate_digest = COALESCE(?7, gate_digest),
                 pack_digest = COALESCE(?8, pack_digest),
                 updated_at = ?9
             WHERE id = ?10",
            params![
                args.next_state.as_str(),
                next_lease_owner,
                next_lease_expires,
                args.last_error,
                args.eval_digest,
                args.critic_digest,
                args.gate_digest,
                args.pack_digest,
                args.now_ms,
                args.work_item_id,
            ],
        )?;

        if !is_active_lease {
            tx.execute(
                "DELETE FROM app_locks WHERE work_item_id = ?1",
                params![args.work_item_id],
            )?;
        }

        let updated = tx.query_row(&select_sql, params![args.work_item_id], map_work_item)?;
        tx.commit()?;
        Ok(updated)
    }

    /// Stamps the kernel/model lineage that produced this item's execution. Uses COALESCE so a
    /// later transition that passes `None` never erases already-recorded lineage.
    pub fn stamp_work_item_lineage(
        &self,
        work_item_id: &str,
        kernel_soul_sha: Option<&str>,
        kernel_memory_sha: Option<&str>,
        kernel_card_sha: Option<&str>,
        model_id: Option<&str>,
        contract_version: Option<i64>,
        now_ms: i64,
    ) -> StorageResult<WorkItem> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let _current: WorkItem = tx
            .query_row(&select_sql, params![work_item_id], map_work_item)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(work_item_id.to_string()))?;
        tx.execute(
            "UPDATE work_items
             SET kernel_soul_sha = COALESCE(?2, kernel_soul_sha),
                 kernel_memory_sha = COALESCE(?3, kernel_memory_sha),
                 kernel_card_sha = COALESCE(?4, kernel_card_sha),
                 model_id = COALESCE(?5, model_id),
                 contract_version = COALESCE(?6, contract_version),
                 updated_at = ?7
             WHERE id = ?1",
            params![
                work_item_id,
                kernel_soul_sha,
                kernel_memory_sha,
                kernel_card_sha,
                model_id,
                contract_version,
                now_ms,
            ],
        )?;
        let updated = tx.query_row(&select_sql, params![work_item_id], map_work_item)?;
        tx.commit()?;
        Ok(updated)
    }

    /// Records the critic report's `wrong_count`/`doubtful_count` on the work item so bot
    /// metrics can separate "critic passed, human rejected" from "critic flagged it".
    pub fn record_work_item_critic_outcome(
        &self,
        work_item_id: &str,
        wrong_count: i64,
        doubtful_count: i64,
        now_ms: i64,
    ) -> StorageResult<()> {
        self.assert_active()?;
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE work_items
             SET critic_wrong_count = ?2,
                 critic_doubtful_count = ?3,
                 updated_at = ?4
             WHERE id = ?1",
            params![work_item_id, wrong_count, doubtful_count, now_ms],
        )?;
        Ok(())
    }

    pub fn acquire_app_lock(
        &self,
        app_id: &str,
        owner_id: &str,
        work_item_id: &str,
        ttl_ms: i64,
        now_ms: i64,
    ) -> StorageResult<Option<AppLock>> {
        self.assert_active()?;
        validate_slug(app_id).map_err(StorageError::Forbidden)?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let existing: Option<(String, i64)> = tx
            .query_row(
                "SELECT owner_id, expires_at FROM app_locks WHERE app_id = ?1",
                params![app_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        if let Some((holder, expires_at)) = existing {
            if expires_at > now_ms && holder != owner_id {
                tx.commit()?;
                return Ok(None);
            }
        }

        let expires_at = now_ms + ttl_ms.max(1);
        tx.execute(
            "INSERT INTO app_locks (app_id, owner_id, work_item_id, acquired_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(app_id) DO UPDATE SET
               owner_id = excluded.owner_id,
               work_item_id = excluded.work_item_id,
               acquired_at = excluded.acquired_at,
               expires_at = excluded.expires_at",
            params![app_id, owner_id, work_item_id, now_ms, expires_at],
        )?;
        tx.commit()?;

        Ok(Some(AppLock {
            app_id: app_id.to_string(),
            owner_id: owner_id.to_string(),
            work_item_id: work_item_id.to_string(),
            acquired_at: now_ms,
            expires_at,
        }))
    }

    pub fn release_app_lock(&self, app_id: &str, owner_id: Option<&str>) -> StorageResult<bool> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = match owner_id {
            Some(owner) => tx.execute(
                "DELETE FROM app_locks WHERE app_id = ?1 AND owner_id = ?2",
                params![app_id, owner],
            )?,
            None => tx.execute("DELETE FROM app_locks WHERE app_id = ?1", params![app_id])?,
        };
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Releases only `app_locks` held by `work_item_id` (never clobbers another item's lock).
    pub fn release_app_lock_for_work_item(&self, work_item_id: &str) -> StorageResult<bool> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "DELETE FROM app_locks WHERE work_item_id = ?1",
            params![work_item_id],
        )?;
        Ok(changed > 0)
    }

    /// Marks any open `pending_questions` for `work_item_id` as `'dismissed'` so cancelled
    /// or overruled items never strand open questions in `review_wip` or the UI.
    pub fn dismiss_open_pending_questions(
        &self,
        work_item_id: &str,
        now_ms: i64,
    ) -> StorageResult<usize> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "UPDATE pending_questions
             SET status = 'dismissed', answered_at = ?2
             WHERE work_item_id = ?1 AND status = 'open'",
            params![work_item_id, now_ms],
        )?;
        Ok(changed)
    }

    /// Direct SQLite check (no row-limit truncation) for whether any non-terminal work item
    /// references `worktree_id` in its `payload_json`.
    pub fn has_active_work_item_for_worktree(&self, worktree_id: &str) -> StorageResult<bool> {
        let conn = self.lock_conn();
        let cnt: i64 = conn.query_row(
            "SELECT COUNT(*) FROM work_items
             WHERE state NOT IN ('decided', 'distilled', 'failed')
               AND json_extract(payload_json, '$.worktree_id') = ?1",
            params![worktree_id],
            |r| r.get(0),
        )?;
        Ok(cnt > 0)
    }

    /// Atomically rescopes an unreviewed work item back to `queued` with `attempt = 0`,
    /// merges `payload_patch`, clears any active lease (fencing off in-flight attempts),
    /// releases only this item's `app_locks`, and dismisses open `pending_questions`.
    pub fn rescope_work_item_to_queued(
        &self,
        work_item_id: &str,
        payload_patch: &Value,
        last_error: Option<&str>,
        now_ms: i64,
    ) -> StorageResult<WorkItem> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let current: WorkItem = tx
            .query_row(&select_sql, params![work_item_id], map_work_item)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(work_item_id.to_string()))?;
        if matches!(
            current.state,
            WorkItemState::ReviewReady | WorkItemState::Decided | WorkItemState::Distilled
        ) {
            return Err(StorageError::Forbidden(format!(
                "cannot rescope work_item {} in state {}",
                current.id,
                current.state.as_str()
            )));
        }
        let mut payload = current.payload;
        if !payload.is_object() {
            payload = json!({});
        }
        if let (Some(dst), Some(src)) = (payload.as_object_mut(), payload_patch.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        let payload_json = serde_json::to_string(&payload)?;
        tx.execute(
            "UPDATE work_items
             SET state = 'queued',
                 attempt = 0,
                 lease_owner = NULL,
                 lease_expires_at = NULL,
                 last_error = ?2,
                 eval_digest = NULL,
                 critic_digest = NULL,
                 gate_digest = NULL,
                 pack_digest = NULL,
                 payload_json = ?3,
                 updated_at = ?4
             WHERE id = ?1",
            params![work_item_id, last_error, payload_json, now_ms],
        )?;
        tx.execute(
            "DELETE FROM app_locks WHERE work_item_id = ?1",
            params![work_item_id],
        )?;
        tx.execute(
            "UPDATE pending_questions
             SET status = 'dismissed', answered_at = ?2
             WHERE work_item_id = ?1 AND status = 'open'",
            params![work_item_id, now_ms],
        )?;
        let updated = tx.query_row(&select_sql, params![work_item_id], map_work_item)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn get_work_item(&self, id: &str) -> StorageResult<Option<WorkItem>> {
        let conn = self.lock_conn();
        let sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let item = conn
            .query_row(&sql, params![id], map_work_item)
            .optional()?;
        Ok(item)
    }

    /// Merges top-level JSON fields from `patch` into `work_items.payload_json`.
    pub fn merge_work_item_payload(
        &self,
        work_item_id: &str,
        patch: &Value,
        now_ms: i64,
    ) -> StorageResult<WorkItem> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let current: WorkItem = tx
            .query_row(&select_sql, params![work_item_id], map_work_item)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(work_item_id.to_string()))?;
        let mut payload = current.payload;
        if !payload.is_object() {
            payload = json!({});
        }
        if let (Some(dst), Some(src)) = (payload.as_object_mut(), patch.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        let payload_json = serde_json::to_string(&payload)?;
        tx.execute(
            "UPDATE work_items SET payload_json = ?2, updated_at = ?3 WHERE id = ?1",
            params![work_item_id, payload_json, now_ms],
        )?;
        let updated = tx.query_row(&select_sql, params![work_item_id], map_work_item)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn list_work_items(
        &self,
        app_id: Option<&str>,
        state: Option<WorkItemState>,
        owner_bot: Option<BotId>,
        limit: usize,
    ) -> StorageResult<Vec<WorkItem>> {
        let conn = self.lock_conn();
        let lim = limit.clamp(1, 500) as i64;
        let state_s = state.map(|s| s.as_str().to_string());
        let bot_s = owner_bot.map(|b| b.as_str().to_string());
        let sql = format!(
            "SELECT {WORK_ITEM_COLS} FROM work_items
             WHERE (?1 IS NULL OR app_id = ?1)
               AND (?2 IS NULL OR state = ?2)
               AND (?3 IS NULL OR owner_bot = ?3)
             ORDER BY priority DESC, updated_at DESC
             LIMIT ?4"
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut out = Vec::new();
        for row in stmt.query_map(params![app_id, state_s, bot_s, lim], map_work_item)? {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_decision_gate(&self, gate: &DecisionGate) -> StorageResult<()> {
        self.assert_active()?;
        validate_slug(&gate.id).map_err(StorageError::Forbidden)?;
        validate_slug(&gate.work_item_id).map_err(StorageError::Forbidden)?;
        validate_slug(&gate.app_id).map_err(StorageError::Forbidden)?;

        let summary_json = serde_json::to_string(&gate.summary)?;
        let options_json = serde_json::to_string(&gate.options)?;
        let evidence_json = serde_json::to_string(&gate.evidence)?;
        let verdict_json = gate
            .verdict
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;

        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO decision_gates
               (id, work_item_id, app_id, owner_bot, title, summary_json,
                options_json, evidence_json, verdict_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
               title = excluded.title,
               summary_json = excluded.summary_json,
               options_json = excluded.options_json,
               evidence_json = excluded.evidence_json,
               verdict_json = COALESCE(excluded.verdict_json, decision_gates.verdict_json),
               updated_at = excluded.updated_at",
            params![
                gate.id,
                gate.work_item_id,
                gate.app_id,
                gate.owner_bot.as_str(),
                gate.title,
                summary_json,
                options_json,
                evidence_json,
                verdict_json,
                gate.created_at,
                gate.updated_at,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_decision_gate(&self, id: &str) -> StorageResult<Option<DecisionGate>> {
        let conn = self.lock_conn();
        let row: Option<(
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            Option<String>,
            i64,
            i64,
        )> = conn
            .query_row(
                "SELECT id, work_item_id, app_id, owner_bot, title, summary_json,
                        options_json, evidence_json, verdict_json, created_at, updated_at
                 FROM decision_gates WHERE id = ?1",
                params![id],
                |r| {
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
                    ))
                },
            )
            .optional()?;

        let Some((
            id,
            work_item_id,
            app_id,
            owner_bot_s,
            title,
            summary_json,
            options_json,
            evidence_json,
            verdict_json,
            created_at,
            updated_at,
        )) = row
        else {
            return Ok(None);
        };

        let owner_bot = BotId::from_str(&owner_bot_s)
            .ok_or_else(|| StorageError::InvalidEnum(owner_bot_s))?;
        let summary: DecisionSummary = serde_json::from_str(&summary_json)?;
        let options: Vec<DecisionOption> = serde_json::from_str(&options_json)?;
        let evidence: Vec<EvidenceRef> = serde_json::from_str(&evidence_json)?;
        let verdict: Option<ReviewVerdict> = verdict_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?;

        Ok(Some(DecisionGate {
            id,
            work_item_id,
            app_id,
            owner_bot,
            title,
            summary,
            options,
            evidence,
            verdict,
            created_at,
            updated_at,
        }))
    }

    pub fn list_decision_gates(
        &self,
        app_id: Option<&str>,
        pending_only: bool,
        limit: usize,
    ) -> StorageResult<Vec<DecisionGateSummary>> {
        let conn = self.lock_conn();
        let lim = limit.clamp(1, 500) as i64;
        let mut stmt = conn.prepare(
            "SELECT g.id, g.work_item_id, g.app_id, g.owner_bot, g.title,
                    w.state, g.verdict_json, g.created_at, g.updated_at
             FROM decision_gates g
             JOIN work_items w ON w.id = g.work_item_id
             WHERE (?1 IS NULL OR g.app_id = ?1)
               AND (?2 = 0 OR g.verdict_json IS NULL)
             ORDER BY g.updated_at DESC
             LIMIT ?3",
        )?;
        let mut out = Vec::new();
        let rows = stmt.query_map(
            params![app_id, if pending_only { 1i64 } else { 0i64 }, lim],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                ))
            },
        )?;
        for row in rows {
            let (
                id,
                work_item_id,
                app_id,
                owner_bot_s,
                title,
                state_s,
                verdict_json,
                created_at,
                updated_at,
            ) = row?;
            let owner_bot = BotId::from_str(&owner_bot_s)
                .ok_or_else(|| StorageError::InvalidEnum(owner_bot_s))?;
            let state = WorkItemState::from_str(&state_s)
                .ok_or_else(|| StorageError::InvalidEnum(state_s))?;
            let verdict: Option<ReviewVerdict> = verdict_json
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?;
            let has_verdict = verdict.is_some();
            let decision = verdict.map(|v| v.decision);
            out.push(DecisionGateSummary {
                id,
                work_item_id,
                app_id,
                owner_bot,
                title,
                state,
                has_verdict,
                decision,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn submit_gate_verdict(
        &self,
        gate_id: &str,
        verdict: &ReviewVerdict,
        now_ms: i64,
    ) -> StorageResult<DecisionGate> {
        self.assert_active()?;
        for pin in &verdict.pinned_comments {
            pin.validate_coords().map_err(StorageError::Forbidden)?;
        }

        let verdict_json = serde_json::to_string(verdict)?;
        {
            let mut conn = self.lock_conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let work_item_id: Option<String> = tx
                .query_row(
                    "SELECT work_item_id FROM decision_gates WHERE id = ?1",
                    params![gate_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(work_item_id) = work_item_id else {
                return Err(StorageError::NotFound(gate_id.to_string()));
            };

            tx.execute(
                "UPDATE decision_gates SET verdict_json = ?1, updated_at = ?2 WHERE id = ?3",
                params![verdict_json, now_ms, gate_id],
            )?;

            tx.execute(
                "UPDATE work_items
                 SET state = 'decided',
                     lease_owner = NULL,
                     lease_expires_at = NULL,
                     updated_at = ?1
                 WHERE id = ?2 AND state = 'review_ready'",
                params![now_ms, work_item_id],
            )?;
            tx.execute(
                "DELETE FROM app_locks WHERE work_item_id = ?1",
                params![work_item_id],
            )?;
            tx.commit()?;
        }

        self.get_decision_gate(gate_id)?
            .ok_or_else(|| StorageError::NotFound(gate_id.to_string()))
    }

    pub fn compute_bot_metrics(&self, bot_id: BotId) -> StorageResult<BotMetrics> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT g.verdict_json, g.created_at, g.updated_at, COALESCE(w.critic_wrong_count, 0)
             FROM decision_gates g
             LEFT JOIN work_items w ON w.id = g.work_item_id
             WHERE g.owner_bot = ?1 AND g.verdict_json IS NOT NULL
             ORDER BY g.updated_at DESC",
        )?;

        let mut total_decided = 0u64;
        let mut false_passes = 0u64;
        let mut false_escalations = 0u64;
        let mut critic_false_passes = 0u64;
        let mut clean_streak = 0u64;
        let mut streak_broken = false;
        let mut total_gate_ms = 0i64;

        let rows = stmt.query_map(params![bot_id.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;

        for row in rows {
            let (verdict_json, created_at, updated_at, critic_wrong_count) = row?;
            let verdict: ReviewVerdict = serde_json::from_str(&verdict_json)?;
            total_decided += 1;
            let gate_duration = (verdict.decided_at.max(updated_at) - created_at).max(0);
            total_gate_ms += gate_duration;

            match verdict.decision {
                VerdictDecision::Approve | VerdictDecision::ApproveWithNote => {
                    if !streak_broken {
                        clean_streak += 1;
                    }
                }
                VerdictDecision::RequestChanges | VerdictDecision::Reject => {
                    false_passes += 1;
                    // Critic passed the output (wrong_count == 0) yet a human rejected it.
                    if critic_wrong_count <= 0 {
                        critic_false_passes += 1;
                    }
                    streak_broken = true;
                }
                VerdictDecision::Skip => {
                    false_escalations += 1;
                    streak_broken = true;
                }
            }
        }

        // Work items the critic flagged (bounced before reaching a human gate).
        let writer_rejected: i64 = conn.query_row(
            "SELECT COUNT(*) FROM work_items
             WHERE owner_bot = ?1 AND critic_wrong_count IS NOT NULL AND critic_wrong_count > 0",
            params![bot_id.as_str()],
            |r| r.get(0),
        )?;

        let denom = total_decided.max(1) as f64;
        let false_pass_rate = if total_decided == 0 {
            0.0
        } else {
            false_passes as f64 / denom
        };
        let false_escalation_rate = if total_decided == 0 {
            0.0
        } else {
            false_escalations as f64 / denom
        };
        let root_cause_hit_rate = if total_decided == 0 {
            0.0
        } else {
            (total_decided - false_passes - false_escalations) as f64 / denom
        };
        let avg_gate_time_ms = if total_decided == 0 {
            0.0
        } else {
            total_gate_ms as f64 / denom
        };

        Ok(BotMetrics {
            bot_id,
            total_decided,
            false_pass_rate,
            false_escalation_rate,
            root_cause_hit_rate,
            avg_gate_time_ms,
            clean_streak,
            critic_false_pass_count: critic_false_passes,
            writer_rejected_count: writer_rejected.max(0) as u64,
        })
    }
}

fn map_wave_record(r: &Row<'_>) -> rusqlite::Result<WaveRecord> {
    let state_s: String = r.get(3)?;
    let app_ids_s: String = r.get(5)?;
    let soak_i: i64 = r.get(6)?;
    let state = WaveState::from_str(&state_s).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidEnum(state_s)),
        )
    })?;
    let app_ids: Vec<String> = serde_json::from_str(&app_ids_s).unwrap_or_default();
    Ok(WaveRecord {
        id: r.get(0)?,
        campaign_id: r.get(1)?,
        name: r.get(2)?,
        state,
        order_index: r.get(4)?,
        app_ids,
        soak_passed: soak_i != 0,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

impl CoreDb {
    pub fn upsert_wave(
        &self,
        id: &str,
        campaign_id: &str,
        name: &str,
        order_index: i32,
        app_ids: &[String],
        now_ms: i64,
    ) -> StorageResult<WaveRecord> {
        self.assert_active()?;
        validate_slug(id).map_err(StorageError::Forbidden)?;
        validate_slug(campaign_id).map_err(StorageError::Forbidden)?;
        let app_ids_json = serde_json::to_string(app_ids)?;

        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO waves (id, campaign_id, name, state, order_index, app_ids_json, soak_passed, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'planned', ?4, ?5, 0, ?6, ?6)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               order_index = excluded.order_index,
               app_ids_json = excluded.app_ids_json,
               updated_at = excluded.updated_at",
            params![id, campaign_id, name, order_index, app_ids_json, now_ms],
        )?;
        let wave = conn.query_row(
            "SELECT id, campaign_id, name, state, order_index, app_ids_json, soak_passed, created_at, updated_at
             FROM waves WHERE id = ?1",
            params![id],
            map_wave_record,
        )?;
        Ok(wave)
    }

    pub fn list_waves(&self, campaign_id: Option<&str>) -> StorageResult<Vec<WaveRecord>> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, campaign_id, name, state, order_index, app_ids_json, soak_passed, created_at, updated_at
             FROM waves
             WHERE (?1 IS NULL OR campaign_id = ?1)
             ORDER BY order_index ASC, id ASC",
        )?;
        let rows = stmt
            .query_map(params![campaign_id], map_wave_record)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Transitions a wave, enforcing the Wave Exit Gate before `wave_gate` or `completed`.
    pub fn transition_wave(
        &self,
        id: &str,
        next_state: WaveState,
        soak_passed: Option<bool>,
        now_ms: i64,
    ) -> StorageResult<WaveRecord> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: WaveRecord = tx
            .query_row(
                "SELECT id, campaign_id, name, state, order_index, app_ids_json, soak_passed, created_at, updated_at
                 FROM waves WHERE id = ?1",
                params![id],
                map_wave_record,
            )
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("wave not found: {id}")))?;

        if !current.state.can_transition_to(next_state) {
            return Err(StorageError::Forbidden(format!(
                "invalid wave transition: {} -> {}",
                current.state.as_str(),
                next_state.as_str()
            )));
        }

        let next_soak = soak_passed.unwrap_or(current.soak_passed);
        if matches!(next_state, WaveState::WaveGate | WaveState::Completed) {
            let unfinished: i64 = tx.query_row(
                "SELECT COUNT(*) FROM work_items
                 WHERE wave_id = ?1 AND state NOT IN ('decided', 'distilled')",
                params![id],
                |r| r.get(0),
            )?;
            if unfinished > 0 {
                return Err(StorageError::Forbidden(format!(
                    "wave '{id}' still has {unfinished} unfinished work_items"
                )));
            }
        }
        if next_state == WaveState::Completed && !next_soak {
            return Err(StorageError::Forbidden(format!(
                "wave '{id}' requires soak_passed=true before completing"
            )));
        }

        tx.execute(
            "UPDATE waves SET state = ?1, soak_passed = ?2, updated_at = ?3 WHERE id = ?4",
            params![next_state.as_str(), if next_soak { 1 } else { 0 }, now_ms, id],
        )?;
        let updated = tx.query_row(
            "SELECT id, campaign_id, name, state, order_index, app_ids_json, soak_passed, created_at, updated_at
             FROM waves WHERE id = ?1",
            params![id],
            map_wave_record,
        )?;
        tx.commit()?;
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_input(id: &str, app_id: &str, dedupe_key: &str) -> EnqueueWorkItemInput {
        EnqueueWorkItemInput {
            id: id.into(),
            app_id: app_id.into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: dedupe_key.into(),
            title: "Investigate OOM".into(),
            priority: 10,
            payload: serde_json::json!({ "pod": "api-1" }),
            now_ms: 1_000,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        }
    }

    #[test]
    fn bot_metrics_split_critic_false_pass_from_writer_rejected() {
        let db = CoreDb::open_in_memory().unwrap();
        db.enqueue_work_item(&sample_input("wi-m1", "app-a", "m:1"))
            .unwrap();
        db.enqueue_work_item(&sample_input("wi-m2", "app-b", "m:2"))
            .unwrap();
        db.record_work_item_critic_outcome("wi-m1", 0, 0, 1_100)
            .unwrap();
        db.record_work_item_critic_outcome("wi-m2", 2, 0, 1_100)
            .unwrap();

        let gate = DecisionGate {
            id: "gate-wi-m1".into(),
            work_item_id: "wi-m1".into(),
            app_id: "app-a".into(),
            owner_bot: BotId::Worker,
            title: "t".into(),
            summary: DecisionSummary {
                headline: "h".into(),
                recommendation: "r".into(),
                rationale: "why".into(),
                risks: vec![],
                likely_failure_point: None,
                strongest_counter_argument: None,
            },
            options: vec![],
            evidence: vec![],
            verdict: None,
            created_at: 1_000,
            updated_at: 1_000,
        };
        db.upsert_decision_gate(&gate).unwrap();
        db.submit_gate_verdict(
            "gate-wi-m1",
            &ReviewVerdict {
                decision: VerdictDecision::RequestChanges,
                selected_option_id: None,
                note: None,
                pinned_comments: vec![],
                line_comments: vec![],
                save_as_golden: false,
                decided_at: 1_200,
            },
            1_200,
        )
        .unwrap();

        let metrics = db.compute_bot_metrics(BotId::Worker).unwrap();
        assert_eq!(metrics.total_decided, 1);
        assert_eq!(metrics.critic_false_pass_count, 1);
        assert_eq!(metrics.writer_rejected_count, 1);
        assert_eq!(metrics.false_pass_rate, 1.0);
    }

    #[test]
    fn claim_with_limits_excludes_bots_at_max_concurrent_dispatches() {
        let db = CoreDb::open_in_memory().unwrap();
        db.enqueue_work_item(&sample_input("wi-lim-1", "app-a", "lim:1"))
            .unwrap();
        db.enqueue_work_item(&sample_input("wi-lim-2", "app-b", "lim:2"))
            .unwrap();
        let mut other = sample_input("wi-lim-3", "app-c", "lim:3");
        other.owner_bot = BotId::Lead;
        db.enqueue_work_item(&other).unwrap();

        let limits = vec![(BotId::Worker, 1u32)];
        let first = db
            .claim_next_work_item_with_limits("exec", None, 60_000, 1_100, &limits)
            .unwrap()
            .unwrap();
        assert_eq!(first.owner_bot, BotId::Worker);

        let second = db
            .claim_next_work_item_with_limits("exec", None, 60_000, 1_200, &limits)
            .unwrap()
            .unwrap();
        assert_eq!(second.owner_bot, BotId::Lead);

        assert!(db
            .claim_next_work_item_with_limits("exec", None, 60_000, 1_300, &limits)
            .unwrap()
            .is_none());
    }

    #[test]
    fn stamp_work_item_lineage_preserves_prior_hashes_on_none() {
        let db = CoreDb::open_in_memory().unwrap();
        db.enqueue_work_item(&sample_input("wi-lin-1", "billing-api", "lin:1"))
            .unwrap();
        let stamped = db
            .stamp_work_item_lineage(
                "wi-lin-1",
                Some("soul-sha"),
                Some("mem-sha"),
                Some("card-sha"),
                Some("model-x"),
                None,
                1_100,
            )
            .unwrap();
        assert_eq!(stamped.kernel_soul_sha.as_deref(), Some("soul-sha"));
        assert_eq!(stamped.kernel_memory_sha.as_deref(), Some("mem-sha"));
        assert_eq!(stamped.kernel_card_sha.as_deref(), Some("card-sha"));
        assert_eq!(stamped.model_id.as_deref(), Some("model-x"));

        // A later stamp with None values must not erase recorded lineage.
        let kept = db
            .stamp_work_item_lineage("wi-lin-1", None, None, None, None, None, 1_200)
            .unwrap();
        assert_eq!(kept.kernel_soul_sha.as_deref(), Some("soul-sha"));
        assert_eq!(kept.kernel_memory_sha.as_deref(), Some("mem-sha"));
        assert_eq!(kept.kernel_card_sha.as_deref(), Some("card-sha"));
        assert_eq!(kept.model_id.as_deref(), Some("model-x"));
        assert_eq!(kept.updated_at, 1_200);
    }

    #[test]
    fn ops_lane_preempts_campaign_lane_and_wave_gate_blocks_incomplete_wave() {
        let db = CoreDb::open_in_memory().unwrap();
        let mut camp = sample_input("wi-camp-1", "billing-api", "camp:1");
        camp.lane = WorkLane::Campaign;
        camp.priority = 999; // Higher numeric priority still loses to Ops lane!
        camp.campaign_id = Some("replatform-2026".into());
        camp.wave_id = Some("wave-1".into());
        camp.track = Some(TrackKind::Code);
        db.enqueue_work_item(&camp).unwrap();

        let mut ops = sample_input("wi-ops-1", "orders-api", "ops:1");
        ops.lane = WorkLane::Ops;
        ops.priority = 1;
        db.enqueue_work_item(&ops).unwrap();

        let claimed = db
            .claim_next_work_item("bot-sre", None, 60_000, 1_100)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, "wi-ops-1");
        assert_eq!(claimed.lane, WorkLane::Ops);

        let wave = db
            .upsert_wave(
                "wave-1",
                "replatform-2026",
                "Wave 1 ETL",
                1,
                &["billing-api".into()],
                1_000,
            )
            .unwrap();
        assert_eq!(wave.state, WaveState::Planned);
        db.transition_wave("wave-1", WaveState::Ready, None, 1_010).unwrap();
        db.transition_wave("wave-1", WaveState::Active, None, 1_020).unwrap();
        // Wave gate must fail while wi-camp-1 is still queued!
        let err = db
            .transition_wave("wave-1", WaveState::WaveGate, Some(true), 1_030)
            .unwrap_err();
        assert!(matches!(err, StorageError::Forbidden(_)));
    }

    #[test]
    fn dedupe_key_collapses_duplicate_active_items() {
        let db = CoreDb::open_in_memory().unwrap();
        let first = db
            .enqueue_work_item(&sample_input("wi-1", "app-a", "sre:app-a:oom"))
            .unwrap();
        let dup = db
            .enqueue_work_item(&sample_input("wi-2", "app-a", "sre:app-a:oom"))
            .unwrap();
        assert_eq!(first.id, dup.id);
        assert_eq!(db.list_work_items(None, None, None, 50).unwrap().len(), 1);
    }

    #[test]
    fn atomic_lease_prevents_concurrent_claim_and_enforces_expiry_and_max_attempts() {
        let db = CoreDb::open_in_memory().unwrap();
        let mut wi1 = sample_input("wi-1", "app-a", "key-1");
        wi1.priority = 20;
        db.enqueue_work_item(&wi1).unwrap();
        db.enqueue_work_item(&sample_input("wi-2", "app-a", "key-2"))
            .unwrap();

        // Bot-1 claims wi-1 and acquires app-a lock.
        let c1 = db
            .claim_next_work_item("bot-1", Some(BotId::Worker), 1000, 5_000)
            .unwrap()
            .unwrap();
        assert_eq!(c1.id, "wi-1");
        assert_eq!(c1.attempt, 1);
        assert_eq!(c1.state, WorkItemState::Leased);

        // Bot-2 cannot claim wi-1 OR wi-2 while app-a lock is active.
        assert!(db
            .claim_next_work_item("bot-2", Some(BotId::Worker), 1000, 5_500)
            .unwrap()
            .is_none());

        // After lease expires (now = 6_500 > 6_000), Bot-2 reclaims wi-1 (attempt 2).
        let c2 = db
            .claim_next_work_item("bot-2", Some(BotId::Worker), 1000, 6_500)
            .unwrap()
            .unwrap();
        assert_eq!(c2.id, "wi-1");
        assert_eq!(c2.attempt, 2);
        assert_eq!(c2.lease_owner.as_deref(), Some("bot-2"));

        // After second expiry (now = 8_000), Bot-1 claims attempt 3 (max_attempts = 3).
        let c3 = db
            .claim_next_work_item("bot-1", Some(BotId::Worker), 1000, 8_000)
            .unwrap()
            .unwrap();
        assert_eq!(c3.id, "wi-1");
        assert_eq!(c3.attempt, 3);

        // Requeue at attempt 3 must be rejected; wi-1 cannot be claimed a 4th time even after expiry.
        let requeue = db.transition_work_item(&TransitionWorkItemArgs {
            work_item_id: "wi-1".into(),
            next_state: WorkItemState::Queued,
            lease_owner: None,
            renew_lease_ttl_ms: None,
            last_error: Some("timeout".into()),
            eval_digest: None,
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms: 9_500,
        });
        assert!(matches!(requeue, Err(StorageError::Forbidden(_))));

        // After wi-1's lease expires, wi-1 is reaped to Failed (attempt == max_attempts) and wi-2 is claimed!
        let next = db
            .claim_next_work_item("bot-2", Some(BotId::Worker), 1000, 9_500)
            .unwrap()
            .unwrap();
        assert_eq!(next.id, "wi-2");
        let wi1_after = db.get_work_item("wi-1").unwrap().unwrap();
        assert_eq!(wi1_after.state, WorkItemState::Failed);
    }

    #[test]
    fn reap_expired_work_items_returns_newly_failed_items() {
        let db = CoreDb::open_in_memory().unwrap();
        let wi = sample_input("wi-reap-1", "app-a", "key-reap-1");
        db.enqueue_work_item(&wi).unwrap();
        // Default max_attempts = 3: exhaust all 3 attempts with expired leases.
        db.claim_next_work_item("bot-1", Some(BotId::Worker), 500, 1_000)
            .unwrap()
            .unwrap();
        db.claim_next_work_item("bot-1", Some(BotId::Worker), 500, 2_000)
            .unwrap()
            .unwrap();
        db.claim_next_work_item("bot-1", Some(BotId::Worker), 500, 3_000)
            .unwrap()
            .unwrap();
        assert!(db.reap_expired_work_items(3_200).unwrap().is_empty());
        let reaped = db.reap_expired_work_items(4_000).unwrap();
        assert_eq!(reaped.len(), 1);
        assert_eq!(reaped[0].id, "wi-reap-1");
        assert_eq!(reaped[0].state, WorkItemState::Failed);
    }

    #[test]
    fn phase2_migration_rebuilds_work_items_safely_with_nonempty_decision_gates() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE work_items (
               id TEXT PRIMARY KEY,
               app_id TEXT NOT NULL,
               app_kind TEXT NOT NULL,
               owner_bot TEXT NOT NULL,
               dedupe_key TEXT NOT NULL,
               title TEXT NOT NULL,
               state TEXT NOT NULL CHECK (state IN (
                 'queued','leased','executing','eval_running',
                 'critic_review','review_ready','decided','distilled','failed'
               )),
               priority INTEGER NOT NULL DEFAULT 0,
               attempt INTEGER NOT NULL DEFAULT 0,
               max_attempts INTEGER NOT NULL DEFAULT 3,
               lease_owner TEXT,
               lease_expires_at INTEGER,
               last_error TEXT,
               payload_json TEXT NOT NULL,
               eval_digest TEXT,
               critic_digest TEXT,
               gate_digest TEXT,
               pack_digest TEXT,
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL,
               lane TEXT NOT NULL DEFAULT 'ops',
               campaign_id TEXT,
               wave_id TEXT,
               track TEXT,
               critic_wrong_count INTEGER,
               critic_doubtful_count INTEGER,
               kernel_soul_sha TEXT,
               kernel_memory_sha TEXT,
               kernel_card_sha TEXT,
               model_id TEXT,
               contract_version INTEGER
             );
             CREATE TABLE decision_gates (
               id TEXT PRIMARY KEY,
               work_item_id TEXT NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
               app_id TEXT NOT NULL,
               owner_bot TEXT NOT NULL,
               title TEXT NOT NULL,
               summary_json TEXT NOT NULL,
               options_json TEXT NOT NULL,
               evidence_json TEXT NOT NULL,
               verdict_json TEXT,
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL
             );
             INSERT INTO work_items
               (id, app_id, app_kind, owner_bot, dedupe_key, title, state, priority,
                attempt, max_attempts, payload_json, created_at, updated_at)
             VALUES ('wi-legacy', 'app-a', 'service', 'sre', 'k1', 'Legacy', 'executing',
                     0, 1, 3, '{}', 1000, 1000);
             INSERT INTO decision_gates
               (id, work_item_id, app_id, owner_bot, title, summary_json, options_json,
                evidence_json, created_at, updated_at)
             VALUES ('gate-legacy', 'wi-legacy', 'app-a', 'sre', 'Gate', '{}', '[]', '[]', 1000, 1000);",
        )
        .unwrap();

        migrate_work_items_phase2_waiting_and_dag(&conn).unwrap();

        let fk_on: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk_on, 1, "PRAGMA foreign_keys must be restored to ON");

        let gate_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM decision_gates WHERE id = 'gate-legacy'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(gate_cnt, 1, "existing decision_gates row must survive rebuild");

        conn.execute(
            "UPDATE work_items SET state = 'waiting_for_answer' WHERE id = 'wi-legacy'",
            [],
        )
        .unwrap();

        migrate_bot_ids_to_3_roles(&conn).unwrap();
        let (migrated_bot, migrated_payload): (String, String) = conn
            .query_row(
                "SELECT owner_bot, payload_json FROM work_items WHERE id = 'wi-legacy'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(migrated_bot, "worker");
        let parsed_payload: serde_json::Value = serde_json::from_str(&migrated_payload).unwrap();
        assert_eq!(
            parsed_payload["role_profile"], "readonly-diag",
            "legacy sre work item MUST backfill readonly-diag role_profile to prevent privilege escalation"
        );
        let gate_bot: String = conn
            .query_row("SELECT owner_bot FROM decision_gates WHERE id = 'gate-legacy'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(gate_bot, "worker");
    }

    #[test]
    fn pending_question_suspends_releases_lock_and_answer_resumes_with_attempt_credit() {
        let db = CoreDb::open_in_memory().unwrap();
        db.enqueue_work_item(&sample_input("wi-q1", "app-a", "q:1"))
            .unwrap();
        let claimed = db
            .claim_next_work_item("exec", Some(BotId::Worker), 60_000, 1_100)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.attempt, 1);
        db.acquire_app_lock("app-a", "exec", "wi-q1", 60_000, 1_100)
            .unwrap()
            .unwrap();
        db.transition_work_item(&TransitionWorkItemArgs {
            work_item_id: "wi-q1".into(),
            next_state: WorkItemState::Executing,
            lease_owner: Some("exec".into()),
            renew_lease_ttl_ms: Some(60_000),
            last_error: None,
            eval_digest: None,
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms: 1_200,
        })
        .unwrap();

        let (q, suspended) = db
            .create_pending_question(&NewPendingQuestionInput {
                id: "pq-1".into(),
                work_item_id: "wi-q1".into(),
                owner_bot: BotId::Worker,
                chat_id: Some("bot:worker".into()),
                question: "Should we roll back staging or patch forward?".into(),
                options: vec![orca_protocol::PendingQuestionOption {
                    id: "patch".into(),
                    label: "Patch forward".into(),
                    description: None,
                    recommended: true,
                }],
                recommended_option: Some("patch".into()),
                created_at: 1_300,
            })
            .unwrap();
        assert_eq!(q.status, "open");
        assert_eq!(suspended.state, WorkItemState::WaitingForAnswer);
        assert!(suspended.lease_owner.is_none());
        assert_eq!(db.count_open_pending_questions().unwrap(), 1);
        // App lock must be released immediately so another bot is not blocked on app-a!
        assert!(db
            .acquire_app_lock("app-a", "other-worker", "wi-other", 60_000, 1_350)
            .unwrap()
            .is_some());

        let (answered, resumed) = db
            .answer_pending_question("pq-1", "Patch forward (patch)", "human", 1_400)
            .unwrap();
        assert_eq!(answered.status, "answered");
        assert_eq!(db.count_open_pending_questions().unwrap(), 0);
        assert_eq!(resumed.state, WorkItemState::Queued);
        assert_eq!(resumed.attempt, 0, "attempt credit must be restored on resume");
        let answers = resumed.payload["human_answers"].as_array().unwrap();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["answer"], "Patch forward (patch)");
    }

    #[test]
    fn work_item_deps_gates_claiming_and_rejects_cycles() {
        let db = CoreDb::open_in_memory().unwrap();
        db.enqueue_work_item(&sample_input("wi-up", "app-a", "dag:up"))
            .unwrap();
        let mut down = sample_input("wi-down", "app-b", "dag:down");
        down.priority = 100; // higher priority than wi-up, yet must wait!
        db.enqueue_work_item(&down).unwrap();
        db.add_work_item_deps("wi-down", &["wi-up".to_string()])
            .unwrap();

        // Cycle rejection: wi-up cannot depend on wi-down.
        assert!(matches!(
            db.add_work_item_deps("wi-up", &["wi-down".to_string()]),
            Err(StorageError::Forbidden(_))
        ));

        // First claim must pick wi-up, skipping higher-priority blocked wi-down.
        let c1 = db
            .claim_next_work_item("exec", None, 60_000, 1_100)
            .unwrap()
            .unwrap();
        assert_eq!(c1.id, "wi-up");
        // While wi-up is still leased/in-progress, wi-down remains blocked.
        assert!(db
            .claim_next_work_item("exec", None, 60_000, 1_200)
            .unwrap()
            .is_none());

        // Move wi-up to review_ready -> wi-down becomes claimable immediately!
        for st in [
            WorkItemState::Executing,
            WorkItemState::EvalRunning,
            WorkItemState::CriticReview,
            WorkItemState::ReviewReady,
        ] {
            db.transition_work_item(&TransitionWorkItemArgs {
                work_item_id: "wi-up".into(),
                next_state: st,
                lease_owner: Some("exec".into()),
                renew_lease_ttl_ms: Some(60_000),
                last_error: None,
                eval_digest: Some("e".into()),
                critic_digest: Some("c".into()),
                gate_digest: Some("g".into()),
                pack_digest: Some("p".into()),
                now_ms: 1_300,
            })
            .unwrap();
        }
        let c2 = db
            .claim_next_work_item("exec", None, 60_000, 1_400)
            .unwrap()
            .unwrap();
        assert_eq!(c2.id, "wi-down");
    }
}

impl CoreDb {
    /// Distinct apps where the bot has completed (decided/distilled) work.
    pub fn list_bot_decided_apps(&self, bot_id: &str) -> StorageResult<Vec<String>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT app_id FROM work_items
             WHERE owner_bot = ?1 AND state IN ('decided', 'distilled')
             ORDER BY app_id ASC",
        )?;
        let rows = stmt
            .query_map(params![bot_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

/// One content-addressed, critic-verified result: writer output + critic report.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ResultCacheEntry {
    pub cache_key: String,
    pub dedupe_key: String,
    pub app_id: String,
    pub model_id: Option<String>,
    pub writer_output: String,
    pub critic_report_json: String,
    pub hit_count: i64,
    pub created_at: i64,
    pub last_hit_at: Option<i64>,
}

impl CoreDb {
    const RESULT_CACHE_COLS: &'static str = "cache_key, dedupe_key, app_id, model_id, \
        writer_output, critic_report_json, hit_count, created_at, last_hit_at";

    fn map_result_cache_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ResultCacheEntry> {
        Ok(ResultCacheEntry {
            cache_key: r.get(0)?,
            dedupe_key: r.get(1)?,
            app_id: r.get(2)?,
            model_id: r.get(3)?,
            writer_output: r.get(4)?,
            critic_report_json: r.get(5)?,
            hit_count: r.get(6)?,
            created_at: r.get(7)?,
            last_hit_at: r.get(8)?,
        })
    }

    pub fn get_result_cache(&self, cache_key: &str) -> StorageResult<Option<ResultCacheEntry>> {
        let conn = self.lock_conn();
        Ok(conn
            .query_row(
                &format!(
                    "SELECT {} FROM result_cache WHERE cache_key = ?1",
                    Self::RESULT_CACHE_COLS
                ),
                params![cache_key],
                Self::map_result_cache_row,
            )
            .optional()?)
    }

    /// Stores (or refreshes) a cache entry. Only critic-verified results may be stored;
    /// callers must enforce that. Refreshing keeps the original `hit_count` and `created_at`.
    pub fn put_result_cache(
        &self,
        cache_key: &str,
        dedupe_key: &str,
        app_id: &str,
        model_id: Option<&str>,
        writer_output: &str,
        critic_report_json: &str,
        now_ms: i64,
    ) -> StorageResult<ResultCacheEntry> {
        self.assert_active()?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO result_cache
               (cache_key, dedupe_key, app_id, model_id, writer_output, critic_report_json,
                hit_count, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)
             ON CONFLICT(cache_key) DO UPDATE SET
               writer_output = excluded.writer_output,
               critic_report_json = excluded.critic_report_json,
               model_id = excluded.model_id",
            params![
                cache_key,
                dedupe_key,
                app_id,
                model_id,
                writer_output,
                critic_report_json,
                now_ms
            ],
        )?;
        Ok(conn.query_row(
            &format!(
                "SELECT {} FROM result_cache WHERE cache_key = ?1",
                Self::RESULT_CACHE_COLS
            ),
            params![cache_key],
            Self::map_result_cache_row,
        )?)
    }

    /// Records a cache hit: increments `hit_count` and stamps `last_hit_at`.
    pub fn touch_result_cache(&self, cache_key: &str, now_ms: i64) -> StorageResult<()> {
        self.assert_active()?;
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE result_cache
               SET hit_count = hit_count + 1, last_hit_at = ?2
             WHERE cache_key = ?1",
            params![cache_key, now_ms],
        )?;
        Ok(())
    }

    /// Adds DAG `depends_on` edges for `work_item_id`, rejecting self-loops, missing upstreams,
    /// and any cycle in `work_item_deps`.
    pub fn add_work_item_deps(
        &self,
        work_item_id: &str,
        depends_on: &[String],
    ) -> StorageResult<()> {
        if depends_on.is_empty() {
            return Ok(());
        }
        self.assert_active()?;
        validate_slug(work_item_id).map_err(StorageError::Forbidden)?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<String> = tx
            .query_row(
                "SELECT id FROM work_items WHERE id = ?1",
                params![work_item_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(StorageError::NotFound(work_item_id.to_string()));
        }

        for dep in depends_on {
            validate_slug(dep).map_err(StorageError::Forbidden)?;
            if dep == work_item_id {
                return Err(StorageError::Forbidden(format!(
                    "work_item '{work_item_id}' cannot depend on itself"
                )));
            }
            let dep_exists: Option<String> = tx
                .query_row(
                    "SELECT id FROM work_items WHERE id = ?1",
                    params![dep],
                    |r| r.get(0),
                )
                .optional()?;
            if dep_exists.is_none() {
                return Err(StorageError::NotFound(dep.clone()));
            }
            // Cycle detection: if `dep` already transitively depends on `work_item_id`, reject.
            let mut stack = vec![dep.clone()];
            let mut visited = HashSet::new();
            while let Some(cur) = stack.pop() {
                if !visited.insert(cur.clone()) {
                    continue;
                }
                let mut stmt = tx.prepare(
                    "SELECT depends_on_id FROM work_item_deps WHERE work_item_id = ?1",
                )?;
                let parents: Vec<String> = stmt
                    .query_map(params![cur], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                drop(stmt);
                for p in parents {
                    if p == work_item_id {
                        return Err(StorageError::Forbidden(format!(
                            "dependency cycle detected: {work_item_id} -> {dep}"
                        )));
                    }
                    stack.push(p);
                }
            }
            tx.execute(
                "INSERT OR IGNORE INTO work_item_deps (work_item_id, depends_on_id) VALUES (?1, ?2)",
                params![work_item_id, dep],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_work_item_deps(&self, work_item_id: &str) -> StorageResult<Vec<WorkItem>> {
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {} FROM work_items w
             JOIN work_item_deps d ON d.depends_on_id = w.id
             WHERE d.work_item_id = ?1
             ORDER BY w.created_at ASC, w.id ASC",
            WORK_ITEM_COLS
                .split(',')
                .map(|c| format!("w.{}", c.trim()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![work_item_id], map_work_item)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Creates an open clarifying question, suspends the work item (`Executing -> WaitingForAnswer`),
    /// and immediately releases `app_locks` and the worker lease.
    pub fn create_pending_question(
        &self,
        input: &NewPendingQuestionInput,
    ) -> StorageResult<(PendingQuestionRecord, WorkItem)> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let current: WorkItem = tx
            .query_row(&select_sql, params![input.work_item_id], map_work_item)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(input.work_item_id.clone()))?;

        if current.state != WorkItemState::Executing
            && current.state != WorkItemState::WaitingForAnswer
        {
            return Err(StorageError::Forbidden(format!(
                "cannot ask clarifying question while work_item {} is in state {}",
                current.id,
                current.state.as_str()
            )));
        }

        let options_json = serde_json::to_string(&input.options)?;
        tx.execute(
            "INSERT INTO pending_questions
               (id, work_item_id, owner_bot, chat_id, question, options_json, recommended_option,
                status, answer_text, answered_by, created_at, answered_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'open', NULL, NULL, ?8, NULL)",
            params![
                input.id,
                input.work_item_id,
                input.owner_bot.as_str(),
                input.chat_id,
                input.question,
                options_json,
                input.recommended_option,
                input.created_at,
            ],
        )?;

        tx.execute(
            "UPDATE work_items
             SET state = 'waiting_for_answer',
                 lease_owner = NULL,
                 lease_expires_at = NULL,
                 updated_at = ?2
             WHERE id = ?1",
            params![input.work_item_id, input.created_at],
        )?;
        tx.execute(
            "DELETE FROM app_locks WHERE work_item_id = ?1",
            params![input.work_item_id],
        )?;

        let updated_item =
            tx.query_row(&select_sql, params![input.work_item_id], map_work_item)?;
        tx.commit()?;
        let rec = PendingQuestionRecord {
            id: input.id.clone(),
            work_item_id: input.work_item_id.clone(),
            owner_bot: input.owner_bot,
            chat_id: input.chat_id.clone(),
            question: input.question.clone(),
            options: input.options.clone(),
            recommended_option: input.recommended_option.clone(),
            status: "open".into(),
            answer_text: None,
            answered_by: None,
            created_at: input.created_at,
            answered_at: None,
        };
        Ok((rec, updated_item))
    }

    pub fn list_pending_questions(
        &self,
        pending_only: bool,
        work_item_id: Option<&str>,
        owner_bot: Option<BotId>,
        limit: usize,
    ) -> StorageResult<Vec<PendingQuestionRecord>> {
        let conn = self.lock_conn();
        let cap = limit.clamp(1, 500) as i64;
        let mut stmt = conn.prepare(
            "SELECT id, work_item_id, owner_bot, chat_id, question, options_json,
                    recommended_option, status, answer_text, answered_by, created_at, answered_at
             FROM pending_questions
             WHERE (?1 = 0 OR status = 'open')
               AND (?2 IS NULL OR work_item_id = ?2)
               AND (?3 IS NULL OR owner_bot = ?3)
             ORDER BY created_at ASC, id ASC
             LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(
                params![
                    if pending_only { 1 } else { 0 },
                    work_item_id,
                    owner_bot.map(|b| b.as_str()),
                    cap,
                ],
                map_pending_question,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn count_open_pending_questions(&self) -> StorageResult<usize> {
        let conn = self.lock_conn();
        let cnt: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pending_questions WHERE status = 'open'",
            [],
            |r| r.get(0),
        )?;
        Ok(cnt.max(0) as usize)
    }

    /// Answers an open clarifying question, appends the human answer to `work_item.payload.human_answers`,
    /// restores the attempt credit, and transitions `WaitingForAnswer -> Queued` once all open questions
    /// for that work item are answered.
    pub fn answer_pending_question(
        &self,
        question_id: &str,
        answer_text: &str,
        answered_by: &str,
        now_ms: i64,
    ) -> StorageResult<(PendingQuestionRecord, WorkItem)> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let existing: PendingQuestionRecord = tx
            .query_row(
                "SELECT id, work_item_id, owner_bot, chat_id, question, options_json,
                        recommended_option, status, answer_text, answered_by, created_at, answered_at
                 FROM pending_questions WHERE id = ?1",
                params![question_id],
                map_pending_question,
            )
            .optional()?
            .ok_or_else(|| StorageError::NotFound(question_id.to_string()))?;

        if existing.status != "open" {
            return Err(StorageError::Forbidden(format!(
                "question {question_id} is already {}",
                existing.status
            )));
        }

        tx.execute(
            "UPDATE pending_questions
             SET status = 'answered', answer_text = ?2, answered_by = ?3, answered_at = ?4
             WHERE id = ?1",
            params![question_id, answer_text, answered_by, now_ms],
        )?;

        let select_sql = format!("SELECT {WORK_ITEM_COLS} FROM work_items WHERE id = ?1");
        let item: WorkItem = tx
            .query_row(&select_sql, params![existing.work_item_id], map_work_item)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(existing.work_item_id.clone()))?;

        let mut payload = item.payload.clone();
        if !payload.is_object() {
            payload = json!({});
        }
        if let Some(obj) = payload.as_object_mut() {
            let entry = obj
                .entry("human_answers")
                .or_insert_with(|| Value::Array(Vec::new()));
            if !entry.is_array() {
                *entry = Value::Array(Vec::new());
            }
            if let Some(arr) = entry.as_array_mut() {
                arr.push(json!({
                    "question_id": question_id,
                    "question": existing.question,
                    "answer": answer_text,
                    "answered_by": answered_by,
                    "answered_at": now_ms,
                }));
            }
        }
        let payload_json = serde_json::to_string(&payload)?;

        let remaining_open: i64 = tx.query_row(
            "SELECT COUNT(*) FROM pending_questions WHERE work_item_id = ?1 AND status = 'open'",
            params![existing.work_item_id],
            |r| r.get(0),
        )?;

        if remaining_open == 0 && item.state == WorkItemState::WaitingForAnswer {
            tx.execute(
                "UPDATE work_items
                 SET state = 'queued',
                     attempt = MAX(0, attempt - 1),
                     payload_json = ?2,
                     updated_at = ?3
                 WHERE id = ?1",
                params![existing.work_item_id, payload_json, now_ms],
            )?;
        } else {
            tx.execute(
                "UPDATE work_items SET payload_json = ?2, updated_at = ?3 WHERE id = ?1",
                params![existing.work_item_id, payload_json, now_ms],
            )?;
        }

        let updated_item =
            tx.query_row(&select_sql, params![existing.work_item_id], map_work_item)?;
        tx.commit()?;

        let mut answered = existing;
        answered.status = "answered".into();
        answered.answer_text = Some(answer_text.to_string());
        answered.answered_by = Some(answered_by.to_string());
        answered.answered_at = Some(now_ms);
        Ok((answered, updated_item))
    }
}

fn map_pending_question(row: &Row<'_>) -> rusqlite::Result<PendingQuestionRecord> {
    let bot_s: String = row.get(2)?;
    let owner_bot = BotId::from_str(&bot_s).unwrap_or(BotId::Lead);
    let options_json: String = row.get(5)?;
    let options: Vec<PendingQuestionOption> =
        serde_json::from_str(&options_json).unwrap_or_default();
    Ok(PendingQuestionRecord {
        id: row.get(0)?,
        work_item_id: row.get(1)?,
        owner_bot,
        chat_id: row.get(3)?,
        question: row.get(4)?,
        options,
        recommended_option: row.get(6)?,
        status: row.get(7)?,
        answer_text: row.get(8)?,
        answered_by: row.get(9)?,
        created_at: row.get(10)?,
        answered_at: row.get(11)?,
    })
}
