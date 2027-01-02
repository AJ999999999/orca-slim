use crate::{CoreDb, StorageError, StorageResult};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use orca_protocol::{MaterialFact, NarrowingClause};
use serde::{Deserialize, Serialize};

pub(crate) const GOVERNANCE_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS knowledge_entries (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL CHECK(scope IN ('bot', 'app', 'global')),
  scope_id TEXT,
  kind TEXT NOT NULL CHECK(kind IN ('pattern', 'anti_pattern', 'ruling', 'judgment')),
  status TEXT NOT NULL CHECK(status IN ('candidate', 'active', 'retired')),
  trust_tier TEXT NOT NULL CHECK(trust_tier IN ('trusted_kernel', 'advisory')),
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  applies_when TEXT,
  failure_boundary TEXT,
  provenance_json TEXT NOT NULL,
  evidence_status TEXT NOT NULL CHECK(evidence_status IN ('verified', 'partial_verified', 'not_verified')),
  evidence_ref TEXT,
  conflict_with TEXT,
  manual_override INTEGER NOT NULL DEFAULT 0,
  citation_count INTEGER NOT NULL DEFAULT 0,
  distinct_projects_json TEXT NOT NULL DEFAULT '[]',
  expires_at INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  promoted_by TEXT,
  promoted_at INTEGER,
  material_facts_json TEXT NOT NULL DEFAULT '[]',
  narrowing_clauses_json TEXT NOT NULL DEFAULT '[]',
  survived_challenge INTEGER NOT NULL DEFAULT 0,
  impression_count INTEGER NOT NULL DEFAULT 0,
  used_count INTEGER NOT NULL DEFAULT 0,
  helped_count INTEGER NOT NULL DEFAULT 0,
  harmed_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_knowledge_scope_status ON knowledge_entries(scope, scope_id, status);
CREATE INDEX IF NOT EXISTS idx_knowledge_status_updated ON knowledge_entries(status, updated_at DESC);

CREATE TABLE IF NOT EXISTS knowledge_citations (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  knowledge_id TEXT NOT NULL,
  work_item_id TEXT,
  session_id TEXT,
  event TEXT NOT NULL CHECK(event IN ('impressed', 'used', 'helped', 'harmed')),
  evidence_ref TEXT,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_knowledge_citations_knowledge
  ON knowledge_citations(knowledge_id, event);
CREATE INDEX IF NOT EXISTS idx_knowledge_citations_work_item
  ON knowledge_citations(work_item_id, event);

CREATE TABLE IF NOT EXISTS dreaming_trials (
  id TEXT PRIMARY KEY,
  knowledge_id TEXT NOT NULL,
  app_id TEXT,
  status TEXT NOT NULL CHECK(status IN ('open', 'promoted', 'rejected', 'inconclusive', 'escalated')),
  ply INTEGER NOT NULL DEFAULT 0 CHECK(ply BETWEEN 0 AND 3),
  hypothesis_json TEXT NOT NULL,
  attack_json TEXT,
  defense_json TEXT,
  verdict_json TEXT,
  quote_gate_ok INTEGER NOT NULL DEFAULT 0,
  minority_exception INTEGER NOT NULL DEFAULT 0,
  regression_ref TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_dreaming_trials_knowledge ON dreaming_trials(knowledge_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_dreaming_trials_status ON dreaming_trials(status, updated_at DESC);

CREATE TABLE IF NOT EXISTS autonomy_grants (
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL,
  app_id TEXT NOT NULL,
  max_permission TEXT NOT NULL CHECK(max_permission IN ('ask', 'accept-edits', 'auto')),
  status TEXT NOT NULL CHECK(status IN ('active', 'revoked', 'expired')),
  evidence_json TEXT NOT NULL DEFAULT '{}',
  granted_by TEXT NOT NULL,
  granted_at INTEGER NOT NULL,
  expires_at INTEGER,
  revoked_at INTEGER,
  revoked_reason TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_autonomy_grants_active
  ON autonomy_grants(bot_id, app_id) WHERE status = 'active';
CREATE INDEX IF NOT EXISTS idx_autonomy_grants_bot ON autonomy_grants(bot_id, granted_at DESC);

CREATE TABLE IF NOT EXISTS waivers (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  work_item_id TEXT,
  rule_bypassed TEXT NOT NULL,
  reason_premise TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('open', 'resolved', 'renewed', 'expired')),
  expires_at INTEGER NOT NULL,
  created_by TEXT NOT NULL,
  resolved_at INTEGER,
  resolution_note TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_waivers_status_expires ON waivers(status, expires_at);

CREATE TABLE IF NOT EXISTS bot_schedules (
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL,
  label TEXT NOT NULL,
  schedule_kind TEXT NOT NULL CHECK(schedule_kind IN ('interval', 'workday_boot', 'workday_wrapup', 'weekly_dreaming')),
  interval_mins INTEGER,
  local_time_hhmm TEXT,
  weekday_mask INTEGER,
  catchup_on_wake INTEGER NOT NULL DEFAULT 1,
  action TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  last_run_at INTEGER,
  last_date_key TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS workday_briefings (
  id TEXT PRIMARY KEY,
  date_key TEXT NOT NULL,
  anchor_kind TEXT NOT NULL CHECK(anchor_kind IN ('boot', 'wrapup', 'dreaming')),
  status TEXT NOT NULL CHECK(status IN ('quiet', 'published', 'notified')),
  summary_md TEXT NOT NULL,
  precheck_json TEXT NOT NULL,
  unchecked_paths_json TEXT NOT NULL DEFAULT '[]',
  artifact_path TEXT,
  acknowledged_at INTEGER,
  created_at INTEGER NOT NULL,
  UNIQUE(date_key, anchor_kind)
);

CREATE TABLE IF NOT EXISTS project_state_cards (
  project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  status TEXT NOT NULL,
  zone TEXT NOT NULL CHECK(zone IN ('ergodic_sandbox', 'absorbing_prod')),
  blocker_waiting_on TEXT,
  next_action TEXT,
  evidence_status TEXT NOT NULL CHECK(evidence_status IN ('verified', 'partial_verified', 'not_verified')),
  follow_up_date TEXT,
  owner_note TEXT,
  owner_note_locked INTEGER NOT NULL DEFAULT 1,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS governance_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  event_type TEXT NOT NULL CHECK(event_type IN (
    'briefing_published', 'briefing_opened', 'briefing_ignored',
    'candidate_created', 'candidate_promoted', 'candidate_edited', 'candidate_rejected',
    'handoff_edited', 'knowledge_cited',
    'waiver_created', 'waiver_expired', 'waiver_resolved',
    'escape_hatch_triggered', 'chaos_drill_run',
    'watchdog_alert', 'circuit_breaker_tripped',
    'outbox_approved', 'outbox_edited', 'outbox_rejected',
    'batch_approve_executed', 'lead_overrule_cancel', 'lead_overrule_rescope',
    'skill_candidate_detected'
  )),
  project_id TEXT,
  entity_id TEXT,
  meta_json TEXT NOT NULL DEFAULT '{}',
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_gov_events_type_created ON governance_events(event_type, created_at DESC);

CREATE TABLE IF NOT EXISTS action_outbox (
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL,
  project_id TEXT,
  work_item_id TEXT,
  app_name TEXT NOT NULL,
  target_type TEXT NOT NULL CHECK(target_type IN (
    'jira_reply', 'mr_note', 'mr_create', 'deploy_promote', 'agent_dispatch', 'ledger_write'
  )),
  target_ref TEXT,
  title TEXT NOT NULL,
  preview_md TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  evidence_status TEXT NOT NULL CHECK(evidence_status IN ('verified', 'partial_verified', 'not_verified')),
  likely_failure_point TEXT,
  status TEXT NOT NULL CHECK(status IN ('pending', 'approved', 'executed', 'rejected', 'failed')),
  edited_by_human INTEGER NOT NULL DEFAULT 0,
  decided_by TEXT,
  decided_at INTEGER,
  execution_receipt TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  executed_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_outbox_status_created ON action_outbox(status, created_at DESC);

CREATE TABLE IF NOT EXISTS watchdog_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  overall_status TEXT NOT NULL CHECK(overall_status IN ('quiet', 'warn', 'alert')),
  report_json TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
"#;

const PHASE2_STATE_CARD_COLUMNS: &[(&str, &str)] = &[
    (
        "app_tier",
        "ALTER TABLE project_state_cards ADD COLUMN app_tier TEXT NOT NULL DEFAULT 'C' CHECK(app_tier IN ('A', 'B', 'C'))",
    ),
    (
        "active_epoch_sha",
        "ALTER TABLE project_state_cards ADD COLUMN active_epoch_sha TEXT",
    ),
];

const PHASE2_KNOWLEDGE_COLUMNS: &[(&str, &str)] = &[
    (
        "source_file",
        "ALTER TABLE knowledge_entries ADD COLUMN source_file TEXT",
    ),
    (
        "source_hash",
        "ALTER TABLE knowledge_entries ADD COLUMN source_hash TEXT",
    ),
    (
        "trigger_traits_json",
        "ALTER TABLE knowledge_entries ADD COLUMN trigger_traits_json TEXT NOT NULL DEFAULT '[]'",
    ),
    (
        "authority_level",
        "ALTER TABLE knowledge_entries ADD COLUMN authority_level TEXT NOT NULL DEFAULT 'project_adr' CHECK(authority_level IN ('workaround', 'project_adr', 'stack_rule', 'global_standard'))",
    ),
    (
        "superseded_by",
        "ALTER TABLE knowledge_entries ADD COLUMN superseded_by TEXT",
    ),
    (
        "invalidates_when",
        "ALTER TABLE knowledge_entries ADD COLUMN invalidates_when TEXT",
    ),
    (
        "last_verified_at",
        "ALTER TABLE knowledge_entries ADD COLUMN last_verified_at INTEGER",
    ),
];

/// Stage 0 instrumentation: additive memory-lifecycle columns on `knowledge_entries`.
const STAGE0_KNOWLEDGE_COLUMNS: &[(&str, &str)] = &[
    (
        "material_facts_json",
        "ALTER TABLE knowledge_entries ADD COLUMN material_facts_json TEXT NOT NULL DEFAULT '[]'",
    ),
    (
        "narrowing_clauses_json",
        "ALTER TABLE knowledge_entries ADD COLUMN narrowing_clauses_json TEXT NOT NULL DEFAULT '[]'",
    ),
    (
        "survived_challenge",
        "ALTER TABLE knowledge_entries ADD COLUMN survived_challenge INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "impression_count",
        "ALTER TABLE knowledge_entries ADD COLUMN impression_count INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "used_count",
        "ALTER TABLE knowledge_entries ADD COLUMN used_count INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "helped_count",
        "ALTER TABLE knowledge_entries ADD COLUMN helped_count INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "harmed_count",
        "ALTER TABLE knowledge_entries ADD COLUMN harmed_count INTEGER NOT NULL DEFAULT 0",
    ),
];

/// Idempotently adds Stage 0 memory-instrumentation columns (`PRAGMA table_info` guarded).
pub fn migrate_memory_instrumentation(conn: &rusqlite::Connection) -> StorageResult<()> {
    let knowledge_cols = table_columns(conn, "knowledge_entries")?;
    for (col, sql) in STAGE0_KNOWLEDGE_COLUMNS {
        if !knowledge_cols.contains(*col) {
            conn.execute_batch(sql)?;
        }
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS knowledge_citations (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           knowledge_id TEXT NOT NULL,
           work_item_id TEXT,
           session_id TEXT,
           event TEXT NOT NULL CHECK(event IN ('impressed', 'used', 'helped', 'harmed')),
           evidence_ref TEXT,
           created_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_knowledge_citations_knowledge
           ON knowledge_citations(knowledge_id, event);
         CREATE INDEX IF NOT EXISTS idx_knowledge_citations_work_item
           ON knowledge_citations(work_item_id, event);",
    )?;
    Ok(())
}

fn table_columns(conn: &rusqlite::Connection, table: &str) -> StorageResult<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    let mut cols = std::collections::HashSet::new();
    for row in rows {
        cols.insert(row?);
    }
    Ok(cols)
}

/// Idempotently adds the Phase 2 additive columns (`PRAGMA table_info` guarded).
pub fn migrate_governance_phase2(conn: &rusqlite::Connection) -> StorageResult<()> {
    let state_cols = table_columns(conn, "project_state_cards")?;
    for (col, sql) in PHASE2_STATE_CARD_COLUMNS {
        if !state_cols.contains(*col) {
            conn.execute_batch(sql)?;
        }
    }
    let knowledge_cols = table_columns(conn, "knowledge_entries")?;
    for (col, sql) in PHASE2_KNOWLEDGE_COLUMNS {
        if !knowledge_cols.contains(*col) {
            conn.execute_batch(sql)?;
        }
    }
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_knowledge_source_hash
         ON knowledge_entries(source_file, source_hash) WHERE source_hash IS NOT NULL;",
    )?;
    Ok(())
}

/// Idempotently rebuilds `governance_events` with the Phase 3 CHECK constraint when an
/// existing database still carries the Phase 1 event list (SQLite cannot ALTER a CHECK).
pub fn migrate_governance_phase3(conn: &rusqlite::Connection) -> StorageResult<()> {
    let existing_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'governance_events'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(existing_sql) = existing_sql else {
        return Ok(());
    };
    if existing_sql.contains("'watchdog_alert'") {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE governance_events_phase3 (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           event_type TEXT NOT NULL CHECK(event_type IN (
             'briefing_published', 'briefing_opened', 'briefing_ignored',
             'candidate_created', 'candidate_promoted', 'candidate_edited', 'candidate_rejected',
             'handoff_edited', 'knowledge_cited',
             'waiver_created', 'waiver_expired', 'waiver_resolved',
             'escape_hatch_triggered', 'chaos_drill_run',
             'watchdog_alert', 'circuit_breaker_tripped',
             'outbox_approved', 'outbox_edited', 'outbox_rejected'
           )),
           project_id TEXT,
           entity_id TEXT,
           meta_json TEXT NOT NULL DEFAULT '{}',
           created_at INTEGER NOT NULL
         );
         INSERT INTO governance_events_phase3 (id, event_type, project_id, entity_id, meta_json, created_at)
           SELECT id, event_type, project_id, entity_id, meta_json, created_at FROM governance_events;
         DROP TABLE governance_events;
         ALTER TABLE governance_events_phase3 RENAME TO governance_events;
         CREATE INDEX IF NOT EXISTS idx_gov_events_type_created
           ON governance_events(event_type, created_at DESC);",
    )?;
    tx.commit()?;
    Ok(())
}

/// Phase 4 idempotent table-rebuild migration for `governance_events`:
/// extends `event_type CHECK(...)` with batch approve, Team Lead overrule, and STC skill candidate events.
pub fn migrate_governance_phase4(conn: &rusqlite::Connection) -> StorageResult<()> {
    let existing_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'governance_events'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(existing_sql) = existing_sql else {
        return Ok(());
    };
    if existing_sql.contains("'batch_approve_executed'")
        && existing_sql.contains("'lead_overrule_cancel'")
        && existing_sql.contains("'skill_candidate_detected'")
    {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE governance_events_phase4 (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           event_type TEXT NOT NULL CHECK(event_type IN (
             'briefing_published', 'briefing_opened', 'briefing_ignored',
             'candidate_created', 'candidate_promoted', 'candidate_edited', 'candidate_rejected',
             'handoff_edited', 'knowledge_cited',
             'waiver_created', 'waiver_expired', 'waiver_resolved',
             'escape_hatch_triggered', 'chaos_drill_run',
             'watchdog_alert', 'circuit_breaker_tripped',
             'outbox_approved', 'outbox_edited', 'outbox_rejected',
             'batch_approve_executed', 'lead_overrule_cancel', 'lead_overrule_rescope',
             'skill_candidate_detected'
           )),
           project_id TEXT,
           entity_id TEXT,
           meta_json TEXT NOT NULL DEFAULT '{}',
           created_at INTEGER NOT NULL
         );
         INSERT INTO governance_events_phase4 (id, event_type, project_id, entity_id, meta_json, created_at)
           SELECT id, event_type, project_id, entity_id, meta_json, created_at FROM governance_events;
         DROP TABLE governance_events;
         ALTER TABLE governance_events_phase4 RENAME TO governance_events;
         CREATE INDEX IF NOT EXISTS idx_gov_events_type_created
           ON governance_events(event_type, created_at DESC);",
    )?;
    tx.commit()?;
    Ok(())
}

pub const DEFAULT_WAIVER_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeEntryRecord {
    pub id: String,
    pub scope: String,
    pub scope_id: Option<String>,
    pub kind: String,
    pub status: String,
    pub trust_tier: String,
    pub title: String,
    pub body: String,
    pub applies_when: Option<String>,
    pub failure_boundary: Option<String>,
    pub provenance_json: String,
    pub evidence_status: String,
    pub evidence_ref: Option<String>,
    pub conflict_with: Option<String>,
    pub manual_override: bool,
    pub citation_count: i64,
    pub distinct_projects: Vec<String>,
    pub expires_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub promoted_by: Option<String>,
    pub promoted_at: Option<i64>,
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default)]
    pub source_hash: Option<String>,
    #[serde(default)]
    pub trigger_traits: Vec<String>,
    #[serde(default)]
    pub authority_level: String,
    #[serde(default)]
    pub superseded_by: Option<String>,
    #[serde(default)]
    pub invalidates_when: Option<String>,
    #[serde(default)]
    pub last_verified_at: Option<i64>,
    #[serde(default)]
    pub material_facts: Vec<MaterialFact>,
    #[serde(default)]
    pub narrowing_clauses: Vec<NarrowingClause>,
    #[serde(default)]
    pub survived_challenge: i64,
    #[serde(default)]
    pub impression_count: i64,
    #[serde(default)]
    pub used_count: i64,
    #[serde(default)]
    pub helped_count: i64,
    #[serde(default)]
    pub harmed_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutonomyGrantRecord {
    pub id: String,
    pub bot_id: String,
    pub app_id: String,
    pub max_permission: String,
    pub status: String,
    pub evidence_json: String,
    pub granted_by: String,
    pub granted_at: i64,
    pub expires_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub revoked_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamingTrialRecord {
    pub id: String,
    pub knowledge_id: String,
    pub app_id: Option<String>,
    pub status: String,
    pub ply: i64,
    pub hypothesis_json: String,
    pub attack_json: Option<String>,
    pub defense_json: Option<String>,
    pub verdict_json: Option<String>,
    pub quote_gate_ok: bool,
    pub minority_exception: bool,
    pub regression_ref: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewKnowledgeEntryInput {
    pub id: String,
    pub scope: String,
    pub scope_id: Option<String>,
    pub kind: String,
    pub status: String,
    pub trust_tier: String,
    pub title: String,
    pub body: String,
    pub applies_when: Option<String>,
    pub failure_boundary: Option<String>,
    pub provenance_json: String,
    pub evidence_status: String,
    pub evidence_ref: Option<String>,
    pub conflict_with: Option<String>,
    pub manual_override: bool,
    pub expires_at: Option<i64>,
    pub now_ms: i64,
    pub source_file: Option<String>,
    pub source_hash: Option<String>,
    pub trigger_traits: Vec<String>,
    pub authority_level: String,
    pub superseded_by: Option<String>,
    pub invalidates_when: Option<String>,
    pub last_verified_at: Option<i64>,
    pub material_facts: Vec<MaterialFact>,
    pub narrowing_clauses: Vec<NarrowingClause>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaiverRecord {
    pub id: String,
    pub project_id: String,
    pub work_item_id: Option<String>,
    pub rule_bypassed: String,
    pub reason_premise: String,
    pub status: String,
    pub expires_at: i64,
    pub created_by: String,
    pub resolved_at: Option<i64>,
    pub resolution_note: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotScheduleRecord {
    pub id: String,
    pub bot_id: String,
    pub label: String,
    pub schedule_kind: String,
    pub interval_mins: Option<i64>,
    pub local_time_hhmm: Option<String>,
    pub weekday_mask: Option<i64>,
    pub catchup_on_wake: bool,
    pub action: String,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub last_date_key: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkdayBriefingRecord {
    pub id: String,
    pub date_key: String,
    pub anchor_kind: String,
    pub status: String,
    pub summary_md: String,
    pub precheck_json: String,
    pub unchecked_paths: Vec<String>,
    pub artifact_path: Option<String>,
    pub acknowledged_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectStateCardRecord {
    pub project_id: String,
    pub status: String,
    pub zone: String,
    pub blocker_waiting_on: Option<String>,
    pub next_action: Option<String>,
    pub evidence_status: String,
    pub follow_up_date: Option<String>,
    pub owner_note: Option<String>,
    pub owner_note_locked: bool,
    pub updated_at: i64,
    #[serde(default = "default_app_tier")]
    pub app_tier: String,
    #[serde(default)]
    pub active_epoch_sha: Option<String>,
}

fn default_app_tier() -> String {
    "C".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GovernanceMetrics {
    pub briefings_published: i64,
    pub briefings_opened: i64,
    pub briefings_ignored: i64,
    pub ignore_rate: f64,
    pub candidates_created: i64,
    pub candidates_promoted: i64,
    pub candidates_edited: i64,
    pub candidates_rejected: i64,
    pub handoffs_edited: i64,
    pub undo_rate: f64,
    pub active_global_entries: i64,
    pub reused_global_entries: i64,
    pub open_waivers: i64,
    pub expired_waivers: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionOutboxRecord {
    pub id: String,
    pub bot_id: String,
    pub project_id: Option<String>,
    pub work_item_id: Option<String>,
    pub app_name: String,
    pub target_type: String,
    pub target_ref: Option<String>,
    pub title: String,
    pub preview_md: String,
    pub payload_json: String,
    pub evidence_status: String,
    pub likely_failure_point: Option<String>,
    pub status: String,
    pub edited_by_human: bool,
    pub decided_by: Option<String>,
    pub decided_at: Option<i64>,
    pub execution_receipt: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub executed_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NewActionOutboxInput {
    pub id: String,
    pub bot_id: String,
    pub project_id: Option<String>,
    pub work_item_id: Option<String>,
    pub app_name: String,
    pub target_type: String,
    pub target_ref: Option<String>,
    pub title: String,
    pub preview_md: String,
    pub payload_json: String,
    pub evidence_status: String,
    pub likely_failure_point: Option<String>,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchdogRunRecord {
    pub id: i64,
    pub overall_status: String,
    pub report_json: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GovernanceEventRecord {
    pub id: i64,
    pub event_type: String,
    pub project_id: Option<String>,
    pub entity_id: Option<String>,
    pub meta_json: String,
    pub created_at: i64,
}

const OUTBOX_COLS: &str = "id, bot_id, project_id, work_item_id, app_name, target_type, \
    target_ref, title, preview_md, payload_json, evidence_status, likely_failure_point, \
    status, edited_by_human, decided_by, decided_at, execution_receipt, created_at, \
    updated_at, executed_at";

const BRIEFING_COLS: &str = "id, date_key, anchor_kind, status, summary_md, precheck_json, \
    unchecked_paths_json, artifact_path, acknowledged_at, created_at";

fn map_briefing_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkdayBriefingRecord> {
    let unchecked_raw: String = r.get(6)?;
    let unchecked_paths = serde_json::from_str::<Vec<String>>(&unchecked_raw).unwrap_or_default();
    Ok(WorkdayBriefingRecord {
        id: r.get(0)?,
        date_key: r.get(1)?,
        anchor_kind: r.get(2)?,
        status: r.get(3)?,
        summary_md: r.get(4)?,
        precheck_json: r.get(5)?,
        unchecked_paths,
        artifact_path: r.get(7)?,
        acknowledged_at: r.get(8)?,
        created_at: r.get(9)?,
    })
}

fn map_outbox_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ActionOutboxRecord> {
    Ok(ActionOutboxRecord {
        id: r.get(0)?,
        bot_id: r.get(1)?,
        project_id: r.get(2)?,
        work_item_id: r.get(3)?,
        app_name: r.get(4)?,
        target_type: r.get(5)?,
        target_ref: r.get(6)?,
        title: r.get(7)?,
        preview_md: r.get(8)?,
        payload_json: r.get(9)?,
        evidence_status: r.get(10)?,
        likely_failure_point: r.get(11)?,
        status: r.get(12)?,
        edited_by_human: r.get::<_, i64>(13)? != 0,
        decided_by: r.get(14)?,
        decided_at: r.get(15)?,
        execution_receipt: r.get(16)?,
        created_at: r.get(17)?,
        updated_at: r.get(18)?,
        executed_at: r.get(19)?,
    })
}

fn map_knowledge_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<KnowledgeEntryRecord> {
    let projects_raw: String = r.get(16)?;
    let distinct_projects = serde_json::from_str::<Vec<String>>(&projects_raw).unwrap_or_default();
    let traits_raw: String = r.get(24)?;
    let trigger_traits = serde_json::from_str::<Vec<String>>(&traits_raw).unwrap_or_default();
    Ok(KnowledgeEntryRecord {
        id: r.get(0)?,
        scope: r.get(1)?,
        scope_id: r.get(2)?,
        kind: r.get(3)?,
        status: r.get(4)?,
        trust_tier: r.get(5)?,
        title: r.get(6)?,
        body: r.get(7)?,
        applies_when: r.get(8)?,
        failure_boundary: r.get(9)?,
        provenance_json: r.get(10)?,
        evidence_status: r.get(11)?,
        evidence_ref: r.get(12)?,
        conflict_with: r.get(13)?,
        manual_override: r.get::<_, i64>(14)? != 0,
        citation_count: r.get(15)?,
        distinct_projects,
        expires_at: r.get(17)?,
        created_at: r.get(18)?,
        updated_at: r.get(19)?,
        promoted_by: r.get(20)?,
        promoted_at: r.get(21)?,
        source_file: r.get(22)?,
        source_hash: r.get(23)?,
        trigger_traits,
        authority_level: r.get(25)?,
        superseded_by: r.get(26)?,
        invalidates_when: r.get(27)?,
        last_verified_at: r.get(28)?,
        material_facts: serde_json::from_str::<Vec<MaterialFact>>(&r.get::<_, String>(29)?)
            .unwrap_or_default(),
        narrowing_clauses: serde_json::from_str::<Vec<NarrowingClause>>(&r.get::<_, String>(30)?)
            .unwrap_or_default(),
        survived_challenge: r.get(31)?,
        impression_count: r.get(32)?,
        used_count: r.get(33)?,
        helped_count: r.get(34)?,
        harmed_count: r.get(35)?,
    })
}

fn map_autonomy_grant_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AutonomyGrantRecord> {
    Ok(AutonomyGrantRecord {
        id: r.get(0)?,
        bot_id: r.get(1)?,
        app_id: r.get(2)?,
        max_permission: r.get(3)?,
        status: r.get(4)?,
        evidence_json: r.get(5)?,
        granted_by: r.get(6)?,
        granted_at: r.get(7)?,
        expires_at: r.get(8)?,
        revoked_at: r.get(9)?,
        revoked_reason: r.get(10)?,
    })
}

fn map_dreaming_trial_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DreamingTrialRecord> {
    Ok(DreamingTrialRecord {
        id: r.get(0)?,
        knowledge_id: r.get(1)?,
        app_id: r.get(2)?,
        status: r.get(3)?,
        ply: r.get(4)?,
        hypothesis_json: r.get(5)?,
        attack_json: r.get(6)?,
        defense_json: r.get(7)?,
        verdict_json: r.get(8)?,
        quote_gate_ok: r.get::<_, i64>(9)? != 0,
        minority_exception: r.get::<_, i64>(10)? != 0,
        regression_ref: r.get(11)?,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
    })
}

fn map_waiver_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WaiverRecord> {
    Ok(WaiverRecord {
        id: r.get(0)?,
        project_id: r.get(1)?,
        work_item_id: r.get(2)?,
        rule_bypassed: r.get(3)?,
        reason_premise: r.get(4)?,
        status: r.get(5)?,
        expires_at: r.get(6)?,
        created_by: r.get(7)?,
        resolved_at: r.get(8)?,
        resolution_note: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
    })
}

fn map_schedule_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BotScheduleRecord> {
    Ok(BotScheduleRecord {
        id: r.get(0)?,
        bot_id: r.get(1)?,
        label: r.get(2)?,
        schedule_kind: r.get(3)?,
        interval_mins: r.get(4)?,
        local_time_hhmm: r.get(5)?,
        weekday_mask: r.get(6)?,
        catchup_on_wake: r.get::<_, i64>(7)? != 0,
        action: r.get(8)?,
        enabled: r.get::<_, i64>(9)? != 0,
        last_run_at: r.get(10)?,
        last_date_key: r.get(11)?,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
    })
}

fn map_state_card_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectStateCardRecord> {
    Ok(ProjectStateCardRecord {
        project_id: r.get(0)?,
        status: r.get(1)?,
        zone: r.get(2)?,
        blocker_waiting_on: r.get(3)?,
        next_action: r.get(4)?,
        evidence_status: r.get(5)?,
        follow_up_date: r.get(6)?,
        owner_note: r.get(7)?,
        owner_note_locked: r.get::<_, i64>(8)? != 0,
        updated_at: r.get(9)?,
        app_tier: r.get(10)?,
        active_epoch_sha: r.get(11)?,
    })
}

const KNOWLEDGE_COLS: &str = "id, scope, scope_id, kind, status, trust_tier, title, body, \
    applies_when, failure_boundary, provenance_json, evidence_status, evidence_ref, \
    conflict_with, manual_override, citation_count, distinct_projects_json, expires_at, \
    created_at, updated_at, promoted_by, promoted_at, source_file, source_hash, \
    trigger_traits_json, authority_level, superseded_by, invalidates_when, last_verified_at, \
    material_facts_json, narrowing_clauses_json, survived_challenge, impression_count, \
    used_count, helped_count, harmed_count";

const STATE_CARD_COLS: &str = "project_id, status, zone, blocker_waiting_on, next_action, \
    evidence_status, follow_up_date, owner_note, owner_note_locked, updated_at, \
    app_tier, active_epoch_sha";

impl CoreDb {
    pub fn insert_knowledge_entry(
        &self,
        input: &NewKnowledgeEntryInput,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        // Hard trust invariant: candidates can never start as trusted_kernel.
        let effective_trust = if input.status == "candidate" {
            "advisory"
        } else {
            input.trust_tier.as_str()
        };
        let traits_json = serde_json::to_string(&input.trigger_traits)?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO knowledge_entries
               (id, scope, scope_id, kind, status, trust_tier, title, body,
                applies_when, failure_boundary, provenance_json, evidence_status, evidence_ref,
                conflict_with, manual_override, expires_at, created_at, updated_at,
                source_file, source_hash, trigger_traits_json, authority_level, superseded_by,
                invalidates_when, last_verified_at, material_facts_json, narrowing_clauses_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17,
                     ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
            params![
                input.id,
                input.scope,
                input.scope_id,
                input.kind,
                input.status,
                effective_trust,
                input.title,
                input.body,
                input.applies_when,
                input.failure_boundary,
                input.provenance_json,
                input.evidence_status,
                input.evidence_ref,
                input.conflict_with,
                if input.manual_override { 1 } else { 0 },
                input.expires_at,
                input.now_ms,
                input.source_file,
                input.source_hash,
                traits_json,
                input.authority_level,
                input.superseded_by,
                input.invalidates_when,
                input.last_verified_at,
                serde_json::to_string(&input.material_facts)?,
                serde_json::to_string(&input.narrowing_clauses)?,
            ],
        )?;
        let sql = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        Ok(conn.query_row(&sql, params![input.id], map_knowledge_row)?)
    }

    /// Upserts a synced ledger entry while preserving runtime telemetry and manual overrides.
    pub fn upsert_ledger_knowledge_entry(
        &self,
        input: &NewKnowledgeEntryInput,
        is_human: bool,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        let sql_get = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        let conn = self.lock_conn();
        let existing: Option<KnowledgeEntryRecord> = conn
            .query_row(&sql_get, params![input.id], map_knowledge_row)
            .optional()?;
        let effective_trust = if input.status == "candidate" {
            "advisory"
        } else {
            input.trust_tier.as_str()
        };
        let traits_json = serde_json::to_string(&input.trigger_traits)?;
        if let Some(existing) = existing {
            if existing.manual_override && !is_human {
                return Ok(existing);
            }
            conn.execute(
                "UPDATE knowledge_entries
                   SET scope = ?2,
                       scope_id = ?3,
                       kind = ?4,
                       status = ?5,
                       trust_tier = ?6,
                       title = ?7,
                       body = ?8,
                       applies_when = ?9,
                       failure_boundary = ?10,
                       provenance_json = ?11,
                       evidence_status = ?12,
                       evidence_ref = ?13,
                       conflict_with = ?14,
                       expires_at = ?15,
                       updated_at = ?16,
                       source_file = ?17,
                       source_hash = ?18,
                       trigger_traits_json = ?19,
                       authority_level = ?20,
                       superseded_by = ?21,
                       invalidates_when = ?22,
                       last_verified_at = ?23,
                       material_facts_json = ?24,
                       narrowing_clauses_json = ?25
                 WHERE id = ?1",
                params![
                    input.id,
                    input.scope,
                    input.scope_id,
                    input.kind,
                    input.status,
                    effective_trust,
                    input.title,
                    input.body,
                    input.applies_when,
                    input.failure_boundary,
                    input.provenance_json,
                    input.evidence_status,
                    input.evidence_ref,
                    input.conflict_with,
                    input.expires_at,
                    input.now_ms,
                    input.source_file,
                    input.source_hash,
                    traits_json,
                    input.authority_level,
                    input.superseded_by,
                    input.invalidates_when,
                    input.last_verified_at,
                    serde_json::to_string(&input.material_facts)?,
                    serde_json::to_string(&input.narrowing_clauses)?,
                ],
            )?;
        } else {
            conn.execute(
                "INSERT INTO knowledge_entries
                   (id, scope, scope_id, kind, status, trust_tier, title, body,
                    applies_when, failure_boundary, provenance_json, evidence_status, evidence_ref,
                    conflict_with, manual_override, expires_at, created_at, updated_at,
                    source_file, source_hash, trigger_traits_json, authority_level, superseded_by,
                    invalidates_when, last_verified_at, material_facts_json, narrowing_clauses_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17,
                         ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
                params![
                    input.id,
                    input.scope,
                    input.scope_id,
                    input.kind,
                    input.status,
                    effective_trust,
                    input.title,
                    input.body,
                    input.applies_when,
                    input.failure_boundary,
                    input.provenance_json,
                    input.evidence_status,
                    input.evidence_ref,
                    input.conflict_with,
                    if input.manual_override { 1 } else { 0 },
                    input.expires_at,
                    input.now_ms,
                    input.source_file,
                    input.source_hash,
                    traits_json,
                    input.authority_level,
                    input.superseded_by,
                    input.invalidates_when,
                    input.last_verified_at,
                    serde_json::to_string(&input.material_facts)?,
                    serde_json::to_string(&input.narrowing_clauses)?,
                ],
            )?;
        }
        Ok(conn.query_row(&sql_get, params![input.id], map_knowledge_row)?)
    }

    pub fn delete_knowledge_entry(&self, id: &str, is_human: bool) -> StorageResult<bool> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let sql_get = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        let existing = conn
            .query_row(&sql_get, params![id], map_knowledge_row)
            .optional()?;
        let Some(existing) = existing else {
            return Ok(false);
        };
        if existing.manual_override && !is_human {
            return Err(StorageError::Forbidden(format!(
                "knowledge_entry {id} has manual_override enabled and cannot be deleted automatically"
            )));
        }
        conn.execute("DELETE FROM knowledge_entries WHERE id = ?1", params![id])?;
        Ok(true)
    }

    pub fn list_knowledge_entries_by_source(
        &self,
        source_file: &str,
    ) -> StorageResult<Vec<KnowledgeEntryRecord>> {
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE source_file = ?1 ORDER BY id ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![source_file], map_knowledge_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Persists the typed skeleton (material facts + narrowing clauses) on an existing entry.
    /// The prose `body` is left untouched; injection reads the skeleton, not the body.
    pub fn set_knowledge_skeleton(
        &self,
        id: &str,
        material_facts: &[MaterialFact],
        narrowing_clauses: &[NarrowingClause],
        now_ms: i64,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "UPDATE knowledge_entries
               SET material_facts_json = ?2, narrowing_clauses_json = ?3, updated_at = ?4
             WHERE id = ?1",
            params![
                id,
                serde_json::to_string(material_facts)?,
                serde_json::to_string(narrowing_clauses)?,
                now_ms
            ],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("knowledge_entry {id}")));
        }
        let sql = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        Ok(conn.query_row(&sql, params![id], map_knowledge_row)?)
    }

    /// Increments `survived_challenge` after a knowledge entry survives a dream-court trial.
    pub fn mark_knowledge_survived_challenge(
        &self,
        id: &str,
        now_ms: i64,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "UPDATE knowledge_entries
               SET survived_challenge = survived_challenge + 1, updated_at = ?2
             WHERE id = ?1",
            params![id, now_ms],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("knowledge_entry {id}")));
        }
        let sql = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        Ok(conn.query_row(&sql, params![id], map_knowledge_row)?)
    }

    const AUTONOMY_GRANT_COLS: &'static str = "id, bot_id, app_id, max_permission, status, \
        evidence_json, granted_by, granted_at, expires_at, revoked_at, revoked_reason";

    /// Grants autonomy for (bot, app). Idempotent: an existing active grant is returned as-is.
    /// Returns `(record, newly_created)`.
    pub fn grant_autonomy(
        &self,
        bot_id: &str,
        app_id: &str,
        max_permission: &str,
        evidence_json: &str,
        granted_by: &str,
        expires_at: Option<i64>,
        now_ms: i64,
    ) -> StorageResult<(AutonomyGrantRecord, bool)> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {} FROM autonomy_grants WHERE bot_id = ?1 AND app_id = ?2 AND status = 'active'",
            Self::AUTONOMY_GRANT_COLS
        );
        if let Some(existing) = conn
            .query_row(&sql, params![bot_id, app_id], map_autonomy_grant_row)
            .optional()?
        {
            return Ok((existing, false));
        }
        let id = format!("ag-{}", uuid::Uuid::new_v4().simple());
        conn.execute(
            "INSERT INTO autonomy_grants
               (id, bot_id, app_id, max_permission, status, evidence_json, granted_by,
                granted_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?6, ?7, ?8)",
            params![
                id,
                bot_id,
                app_id,
                max_permission,
                evidence_json,
                granted_by,
                now_ms,
                expires_at
            ],
        )?;
        let rec = conn.query_row(
            &format!(
                "SELECT {} FROM autonomy_grants WHERE id = ?1",
                Self::AUTONOMY_GRANT_COLS
            ),
            params![id],
            map_autonomy_grant_row,
        )?;
        Ok((rec, true))
    }

    /// Revokes every active grant for a bot; returns how many were revoked.
    pub fn revoke_autonomy_grants(
        &self,
        bot_id: &str,
        reason: &str,
        now_ms: i64,
    ) -> StorageResult<usize> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "UPDATE autonomy_grants
               SET status = 'revoked', revoked_at = ?2, revoked_reason = ?3
             WHERE bot_id = ?1 AND status = 'active'",
            params![bot_id, now_ms, reason],
        )?;
        Ok(changed)
    }

    pub fn list_autonomy_grants(
        &self,
        bot_id: Option<&str>,
        active_only: bool,
    ) -> StorageResult<Vec<AutonomyGrantRecord>> {
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {} FROM autonomy_grants
             WHERE (?1 IS NULL OR bot_id = ?1) AND (?2 = 0 OR status = 'active')
             ORDER BY granted_at DESC, id DESC",
            Self::AUTONOMY_GRANT_COLS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![bot_id, if active_only { 1 } else { 0 }], map_autonomy_grant_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// True iff an unexpired active grant exists for (bot, app).
    pub fn has_active_autonomy_grant(
        &self,
        bot_id: &str,
        app_id: &str,
        now_ms: i64,
    ) -> StorageResult<bool> {
        let conn = self.lock_conn();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM autonomy_grants
             WHERE bot_id = ?1 AND app_id = ?2 AND status = 'active'
               AND (expires_at IS NULL OR expires_at > ?3)",
            params![bot_id, app_id, now_ms],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    }

    const DREAMING_TRIAL_COLS: &'static str = "id, knowledge_id, app_id, status, ply, \
        hypothesis_json, attack_json, defense_json, verdict_json, quote_gate_ok, \
        minority_exception, regression_ref, created_at, updated_at";

    pub fn insert_dreaming_trial(
        &self,
        rec: &DreamingTrialRecord,
    ) -> StorageResult<DreamingTrialRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO dreaming_trials
               (id, knowledge_id, app_id, status, ply, hypothesis_json, attack_json,
                defense_json, verdict_json, quote_gate_ok, minority_exception,
                regression_ref, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                rec.id,
                rec.knowledge_id,
                rec.app_id,
                rec.status,
                rec.ply,
                rec.hypothesis_json,
                rec.attack_json,
                rec.defense_json,
                rec.verdict_json,
                if rec.quote_gate_ok { 1 } else { 0 },
                if rec.minority_exception { 1 } else { 0 },
                rec.regression_ref,
                rec.created_at,
                rec.updated_at,
            ],
        )?;
        Ok(conn.query_row(
            &format!(
                "SELECT {} FROM dreaming_trials WHERE id = ?1",
                Self::DREAMING_TRIAL_COLS
            ),
            params![rec.id],
            map_dreaming_trial_row,
        )?)
    }

    /// Writes the full ply state of a trial in one statement (the court is the only writer).
    #[allow(clippy::too_many_arguments)]
    pub fn update_dreaming_trial(
        &self,
        id: &str,
        status: &str,
        ply: i64,
        attack_json: Option<&str>,
        defense_json: Option<&str>,
        verdict_json: Option<&str>,
        quote_gate_ok: bool,
        minority_exception: bool,
        regression_ref: Option<&str>,
        now_ms: i64,
    ) -> StorageResult<DreamingTrialRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "UPDATE dreaming_trials
               SET status = ?2, ply = ?3, attack_json = ?4, defense_json = ?5,
                   verdict_json = ?6, quote_gate_ok = ?7, minority_exception = ?8,
                   regression_ref = ?9, updated_at = ?10
             WHERE id = ?1",
            params![
                id,
                status,
                ply,
                attack_json,
                defense_json,
                verdict_json,
                if quote_gate_ok { 1 } else { 0 },
                if minority_exception { 1 } else { 0 },
                regression_ref,
                now_ms,
            ],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("dreaming_trial {id}")));
        }
        Ok(conn.query_row(
            &format!(
                "SELECT {} FROM dreaming_trials WHERE id = ?1",
                Self::DREAMING_TRIAL_COLS
            ),
            params![id],
            map_dreaming_trial_row,
        )?)
    }

    pub fn get_dreaming_trial(&self, id: &str) -> StorageResult<Option<DreamingTrialRecord>> {
        let conn = self.lock_conn();
        Ok(conn
            .query_row(
                &format!(
                    "SELECT {} FROM dreaming_trials WHERE id = ?1",
                    Self::DREAMING_TRIAL_COLS
                ),
                params![id],
                map_dreaming_trial_row,
            )
            .optional()?)
    }

    pub fn list_dreaming_trials(
        &self,
        status: Option<&str>,
        knowledge_id: Option<&str>,
        limit: u32,
    ) -> StorageResult<Vec<DreamingTrialRecord>> {
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {} FROM dreaming_trials
             WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR knowledge_id = ?2)
             ORDER BY created_at DESC, id DESC LIMIT ?3",
            Self::DREAMING_TRIAL_COLS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![status, knowledge_id, limit], map_dreaming_trial_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_knowledge_entry(&self, id: &str) -> StorageResult<Option<KnowledgeEntryRecord>> {
        let conn = self.lock_conn();
        let sql = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        Ok(conn
            .query_row(&sql, params![id], map_knowledge_row)
            .optional()?)
    }

    pub fn list_knowledge_entries(
        &self,
        scope: Option<&str>,
        scope_id: Option<&str>,
        status: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<KnowledgeEntryRecord>> {
        let conn = self.lock_conn();
        let mut clauses = Vec::new();
        let mut bind_vals: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(s) = scope {
            clauses.push(format!("scope = ?{}", bind_vals.len() + 1));
            bind_vals.push(Box::new(s.to_string()));
        }
        if let Some(sid) = scope_id {
            clauses.push(format!("scope_id = ?{}", bind_vals.len() + 1));
            bind_vals.push(Box::new(sid.to_string()));
        }
        if let Some(st) = status {
            clauses.push(format!("status = ?{}", bind_vals.len() + 1));
            bind_vals.push(Box::new(st.to_string()));
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let lim_idx = bind_vals.len() + 1;
        bind_vals.push(Box::new(limit.clamp(1, 500) as i64));
        let sql = format!(
            "SELECT {KNOWLEDGE_COLS} FROM knowledge_entries {where_sql} ORDER BY updated_at DESC LIMIT ?{lim_idx}"
        );
        let mut stmt = conn.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = bind_vals.iter().map(|b| b.as_ref()).collect();
        let rows = stmt
            .query_map(refs.as_slice(), map_knowledge_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Returns only Personal Taste global entries (`scope = 'global'` with empty/NULL `scope_id`),
    /// strictly excluding Work Environment (`env:<domain>`) entries.
    pub fn list_global_personal_entries(
        &self,
        status: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<KnowledgeEntryRecord>> {
        let conn = self.lock_conn();
        let lim = limit.clamp(1, 500) as i64;
        let rows = if let Some(st) = status {
            let sql = format!(
                "SELECT {KNOWLEDGE_COLS} FROM knowledge_entries
                 WHERE scope = 'global' AND (scope_id IS NULL OR TRIM(scope_id) = '') AND status = ?1
                 ORDER BY updated_at DESC LIMIT ?2"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt
                .query_map(params![st, lim], map_knowledge_row)?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        } else {
            let sql = format!(
                "SELECT {KNOWLEDGE_COLS} FROM knowledge_entries
                 WHERE scope = 'global' AND (scope_id IS NULL OR TRIM(scope_id) = '')
                 ORDER BY updated_at DESC LIMIT ?1"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt
                .query_map(params![lim], map_knowledge_row)?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        };
        Ok(rows)
    }

    /// Promotes a knowledge entry. Hard invariants:
    /// - `global` or `trusted_kernel` promotion requires a non-empty human `promoted_by`.
    /// - Entries with `manual_override == true` cannot be modified by automated callers.
    pub fn promote_knowledge_entry(
        &self,
        id: &str,
        target_scope: &str,
        target_scope_id: Option<&str>,
        target_trust_tier: &str,
        promoted_by: Option<&str>,
        is_human: bool,
        now_ms: i64,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        let actor = promoted_by.map(str::trim).filter(|s| !s.is_empty());
        if (target_scope == "global" || target_trust_tier == "trusted_kernel")
            && (!is_human || actor.is_none())
        {
            return Err(StorageError::Forbidden(
                "promoting to global or trusted_kernel requires explicit human approval".into(),
            ));
        }

        let conn = self.lock_conn();
        let sql_get = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        let existing = conn
            .query_row(&sql_get, params![id], map_knowledge_row)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("knowledge_entry {id}")))?;

        if existing.manual_override && !is_human {
            return Err(StorageError::Forbidden(format!(
                "knowledge_entry {id} has manual_override enabled and cannot be modified automatically"
            )));
        }

        conn.execute(
            "UPDATE knowledge_entries
               SET scope = ?2,
                   scope_id = ?3,
                   status = 'active',
                   trust_tier = ?4,
                   promoted_by = COALESCE(?5, promoted_by),
                   promoted_at = COALESCE(?6, promoted_at),
                   updated_at = ?7
             WHERE id = ?1",
            params![
                id,
                target_scope,
                target_scope_id,
                target_trust_tier,
                actor,
                actor.map(|_| now_ms),
                now_ms,
            ],
        )?;
        Ok(conn.query_row(&sql_get, params![id], map_knowledge_row)?)
    }

    pub fn retire_knowledge_entry(
        &self,
        id: &str,
        is_human: bool,
        now_ms: i64,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let sql_get = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        let existing = conn
            .query_row(&sql_get, params![id], map_knowledge_row)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("knowledge_entry {id}")))?;
        if existing.manual_override && !is_human {
            return Err(StorageError::Forbidden(format!(
                "knowledge_entry {id} has manual_override enabled"
            )));
        }
        conn.execute(
            "UPDATE knowledge_entries SET status = 'retired', updated_at = ?2 WHERE id = ?1",
            params![id, now_ms],
        )?;
        Ok(conn.query_row(&sql_get, params![id], map_knowledge_row)?)
    }

    pub fn record_knowledge_citation(
        &self,
        id: &str,
        project_id: &str,
        now_ms: i64,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let sql_get = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        let existing = conn
            .query_row(&sql_get, params![id], map_knowledge_row)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("knowledge_entry {id}")))?;
        let mut projects = existing.distinct_projects;
        if !projects.iter().any(|p| p == project_id) {
            projects.push(project_id.to_string());
        }
        let projects_json = serde_json::to_string(&projects)?;
        conn.execute(
            "UPDATE knowledge_entries
               SET citation_count = citation_count + 1,
                   impression_count = impression_count + 1,
                   distinct_projects_json = ?2,
                   updated_at = ?3
             WHERE id = ?1",
            params![id, projects_json, now_ms],
        )?;
        conn.execute(
            "INSERT INTO knowledge_citations
               (knowledge_id, work_item_id, session_id, event, evidence_ref, created_at)
             VALUES (?1, NULL, NULL, 'impressed', NULL, ?2)",
            params![id, now_ms],
        )?;
        Ok(conn.query_row(&sql_get, params![id], map_knowledge_row)?)
    }

    /// Records a typed memory event (`impressed` / `used` / `helped` / `harmed`) linked to a
    /// work item, and increments the matching counter on the knowledge entry.
    pub fn record_knowledge_event(
        &self,
        knowledge_id: &str,
        work_item_id: Option<&str>,
        session_id: Option<&str>,
        event: &str,
        evidence_ref: Option<&str>,
        project_id: Option<&str>,
        now_ms: i64,
    ) -> StorageResult<()> {
        self.assert_active()?;
        let counter_col = match event {
            "impressed" => "impression_count",
            "used" => "used_count",
            "helped" => "helped_count",
            "harmed" => "harmed_count",
            _ => {
                return Err(StorageError::Forbidden(format!(
                    "invalid knowledge citation event: {event}"
                )))
            }
        };
        let conn = self.lock_conn();
        if let Some(pid) = project_id {
            let projects_raw: Option<String> = conn
                .query_row(
                    "SELECT distinct_projects_json FROM knowledge_entries WHERE id = ?1",
                    params![knowledge_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(raw) = projects_raw {
                let mut projects: Vec<String> =
                    serde_json::from_str(&raw).unwrap_or_default();
                if !projects.iter().any(|p| p == pid) {
                    projects.push(pid.to_string());
                    let projects_json = serde_json::to_string(&projects)?;
                    conn.execute(
                        "UPDATE knowledge_entries SET distinct_projects_json = ?2 WHERE id = ?1",
                        params![knowledge_id, projects_json],
                    )?;
                }
            }
        }
        conn.execute(
            "INSERT INTO knowledge_citations
               (knowledge_id, work_item_id, session_id, event, evidence_ref, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                knowledge_id,
                work_item_id,
                session_id,
                event,
                evidence_ref,
                now_ms
            ],
        )?;
        conn.execute(
            &format!(
                "UPDATE knowledge_entries
                   SET {counter_col} = {counter_col} + 1,
                       citation_count = CASE WHEN ?2 = 'impressed' THEN citation_count + 1 ELSE citation_count END,
                       updated_at = ?3
                 WHERE id = ?1"
            ),
            params![knowledge_id, event, now_ms],
        )?;
        Ok(())
    }

    /// Returns the distinct knowledge entries impressed on a given work item, with the event
    /// counts recorded so far. Used by verdict attribution.
    pub fn list_knowledge_citations_for_work_item(
        &self,
        work_item_id: &str,
    ) -> StorageResult<Vec<(String, String)>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT knowledge_id, event FROM knowledge_citations
             WHERE work_item_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![work_item_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Returns `(knowledge_id, event)` citations recorded for an interactive session.
    pub fn list_knowledge_citations_for_session(
        &self,
        session_id: &str,
    ) -> StorageResult<Vec<(String, String)>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT knowledge_id, event FROM knowledge_citations
             WHERE session_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![session_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Graduates a high-frequency prose knowledge entry into a deterministic hook/lint rule
    /// (`superseded_by = rule_ref`) and retires it from prompt token injection.
    pub fn graduate_knowledge_to_rule(
        &self,
        id: &str,
        rule_ref: &str,
        now_ms: i64,
    ) -> StorageResult<KnowledgeEntryRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let sql_get = format!("SELECT {KNOWLEDGE_COLS} FROM knowledge_entries WHERE id = ?1");
        let changed = conn.execute(
            "UPDATE knowledge_entries
               SET status = 'retired',
                   superseded_by = ?2,
                   manual_override = 1,
                   updated_at = ?3
             WHERE id = ?1",
            params![id, rule_ref, now_ms],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("knowledge_entry {id}")));
        }
        Ok(conn.query_row(&sql_get, params![id], map_knowledge_row)?)
    }

    pub fn insert_waiver(
        &self,
        id: &str,
        project_id: &str,
        work_item_id: Option<&str>,
        rule_bypassed: &str,
        reason_premise: &str,
        expires_at: i64,
        created_by: &str,
        now_ms: i64,
    ) -> StorageResult<WaiverRecord> {
        self.assert_active()?;
        if expires_at <= now_ms {
            return Err(StorageError::Forbidden(
                "waiver expires_at must be in the future".into(),
            ));
        }
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO waivers
               (id, project_id, work_item_id, rule_bypassed, reason_premise, status,
                expires_at, created_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6, ?7, ?8, ?8)",
            params![
                id,
                project_id,
                work_item_id,
                rule_bypassed,
                reason_premise,
                expires_at,
                created_by,
                now_ms,
            ],
        )?;
        Ok(conn.query_row(
            "SELECT id, project_id, work_item_id, rule_bypassed, reason_premise, status,
                    expires_at, created_by, resolved_at, resolution_note, created_at, updated_at
             FROM waivers WHERE id = ?1",
            params![id],
            map_waiver_row,
        )?)
    }

    pub fn list_waivers(
        &self,
        project_id: Option<&str>,
        status: Option<&str>,
    ) -> StorageResult<Vec<WaiverRecord>> {
        let conn = self.lock_conn();
        let mut clauses = Vec::new();
        let mut bind_vals: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(pid) = project_id {
            clauses.push(format!("project_id = ?{}", bind_vals.len() + 1));
            bind_vals.push(Box::new(pid.to_string()));
        }
        if let Some(st) = status {
            clauses.push(format!("status = ?{}", bind_vals.len() + 1));
            bind_vals.push(Box::new(st.to_string()));
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT id, project_id, work_item_id, rule_bypassed, reason_premise, status,
                    expires_at, created_by, resolved_at, resolution_note, created_at, updated_at
             FROM waivers {where_sql} ORDER BY expires_at ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = bind_vals.iter().map(|b| b.as_ref()).collect();
        let rows = stmt
            .query_map(refs.as_slice(), map_waiver_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn resolve_waiver(
        &self,
        id: &str,
        resolution_note: Option<&str>,
        now_ms: i64,
    ) -> StorageResult<WaiverRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "UPDATE waivers
               SET status = 'resolved', resolved_at = ?2, resolution_note = ?3, updated_at = ?2
             WHERE id = ?1",
            params![id, now_ms, resolution_note],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("waiver {id}")));
        }
        Ok(conn.query_row(
            "SELECT id, project_id, work_item_id, rule_bypassed, reason_premise, status,
                    expires_at, created_by, resolved_at, resolution_note, created_at, updated_at
             FROM waivers WHERE id = ?1",
            params![id],
            map_waiver_row,
        )?)
    }

    pub fn expire_overdue_waivers(&self, now_ms: i64) -> StorageResult<usize> {
        self.assert_active()?;
        let conn = self.lock_conn();
        Ok(conn.execute(
            "UPDATE waivers SET status = 'expired', updated_at = ?1
             WHERE status = 'open' AND expires_at <= ?1",
            params![now_ms],
        )?)
    }

    pub fn upsert_bot_schedule(&self, rec: &BotScheduleRecord) -> StorageResult<BotScheduleRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO bot_schedules
               (id, bot_id, label, schedule_kind, interval_mins, local_time_hhmm,
                weekday_mask, catchup_on_wake, action, enabled, last_run_at, last_date_key,
                created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
               bot_id = excluded.bot_id,
               label = excluded.label,
               schedule_kind = excluded.schedule_kind,
               interval_mins = excluded.interval_mins,
               local_time_hhmm = excluded.local_time_hhmm,
               weekday_mask = excluded.weekday_mask,
               catchup_on_wake = excluded.catchup_on_wake,
               action = excluded.action,
               enabled = excluded.enabled,
               updated_at = excluded.updated_at",
            params![
                rec.id,
                rec.bot_id,
                rec.label,
                rec.schedule_kind,
                rec.interval_mins,
                rec.local_time_hhmm,
                rec.weekday_mask,
                if rec.catchup_on_wake { 1 } else { 0 },
                rec.action,
                if rec.enabled { 1 } else { 0 },
                rec.last_run_at,
                rec.last_date_key,
                rec.created_at,
                rec.updated_at,
            ],
        )?;
        Ok(conn.query_row(
            "SELECT id, bot_id, label, schedule_kind, interval_mins, local_time_hhmm,
                    weekday_mask, catchup_on_wake, action, enabled, last_run_at, last_date_key,
                    created_at, updated_at
             FROM bot_schedules WHERE id = ?1",
            params![rec.id],
            map_schedule_row,
        )?)
    }

    pub fn list_bot_schedules(&self) -> StorageResult<Vec<BotScheduleRecord>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, bot_id, label, schedule_kind, interval_mins, local_time_hhmm,
                    weekday_mask, catchup_on_wake, action, enabled, last_run_at, last_date_key,
                    created_at, updated_at
             FROM bot_schedules ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map([], map_schedule_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn mark_bot_schedule_run(
        &self,
        id: &str,
        now_ms: i64,
        date_key: Option<&str>,
    ) -> StorageResult<BotScheduleRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let changed = conn.execute(
            "UPDATE bot_schedules
               SET last_run_at = ?2, last_date_key = COALESCE(?3, last_date_key), updated_at = ?2
             WHERE id = ?1",
            params![id, now_ms, date_key],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("schedule {id}")));
        }
        Ok(conn.query_row(
            "SELECT id, bot_id, label, schedule_kind, interval_mins, local_time_hhmm,
                    weekday_mask, catchup_on_wake, action, enabled, last_run_at, last_date_key,
                    created_at, updated_at
             FROM bot_schedules WHERE id = ?1",
            params![id],
            map_schedule_row,
        )?)
    }

    pub fn upsert_project_state_card(
        &self,
        card: &ProjectStateCardRecord,
        is_human: bool,
    ) -> StorageResult<ProjectStateCardRecord> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let select_sql = format!("SELECT {STATE_CARD_COLS} FROM project_state_cards WHERE project_id = ?1");
        let existing = conn
            .query_row(&select_sql, params![card.project_id], map_state_card_row)
            .optional()?;

        // Hard invariant: automation can never overwrite a locked owner_note.
        let (final_owner_note, final_locked) = match existing {
            Some(prev) if prev.owner_note_locked && !is_human => {
                (prev.owner_note, prev.owner_note_locked)
            }
            _ => (card.owner_note.clone(), card.owner_note_locked),
        };

        conn.execute(
            "INSERT INTO project_state_cards
               (project_id, status, zone, blocker_waiting_on, next_action, evidence_status,
                follow_up_date, owner_note, owner_note_locked, updated_at, app_tier, active_epoch_sha)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(project_id) DO UPDATE SET
               status = excluded.status,
               zone = excluded.zone,
               blocker_waiting_on = excluded.blocker_waiting_on,
               next_action = excluded.next_action,
               evidence_status = excluded.evidence_status,
               follow_up_date = excluded.follow_up_date,
               owner_note = excluded.owner_note,
               owner_note_locked = excluded.owner_note_locked,
               updated_at = excluded.updated_at,
               app_tier = excluded.app_tier,
               active_epoch_sha = excluded.active_epoch_sha",
            params![
                card.project_id,
                card.status,
                card.zone,
                card.blocker_waiting_on,
                card.next_action,
                card.evidence_status,
                card.follow_up_date,
                final_owner_note,
                if final_locked { 1 } else { 0 },
                card.updated_at,
                card.app_tier,
                card.active_epoch_sha,
            ],
        )?;
        Ok(conn.query_row(&select_sql, params![card.project_id], map_state_card_row)?)
    }

    pub fn get_project_state_card(
        &self,
        project_id: &str,
    ) -> StorageResult<Option<ProjectStateCardRecord>> {
        let conn = self.lock_conn();
        let sql = format!("SELECT {STATE_CARD_COLS} FROM project_state_cards WHERE project_id = ?1");
        Ok(conn
            .query_row(&sql, params![project_id], map_state_card_row)
            .optional()?)
    }

    pub fn record_governance_event(
        &self,
        event_type: &str,
        project_id: Option<&str>,
        entity_id: Option<&str>,
        meta_json: &str,
        now_ms: i64,
    ) -> StorageResult<()> {
        self.assert_active()?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO governance_events (event_type, project_id, entity_id, meta_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![event_type, project_id, entity_id, meta_json, now_ms],
        )?;
        Ok(())
    }

    pub fn compute_governance_metrics(&self, since_ms: i64) -> StorageResult<GovernanceMetrics> {
        let conn = self.lock_conn();
        let count_ev = |et: &str| -> StorageResult<i64> {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM governance_events WHERE event_type = ?1 AND created_at >= ?2",
                params![et, since_ms],
                |r| r.get(0),
            )?)
        };
        let briefings_published = count_ev("briefing_published")?;
        let briefings_opened = count_ev("briefing_opened")?;
        let briefings_ignored = count_ev("briefing_ignored")?;
        let candidates_created = count_ev("candidate_created")?;
        let candidates_promoted = count_ev("candidate_promoted")?;
        let candidates_edited = count_ev("candidate_edited")?;
        let candidates_rejected = count_ev("candidate_rejected")?;
        let handoffs_edited = count_ev("handoff_edited")?;

        let ignore_rate = if briefings_published > 0 {
            briefings_ignored as f64 / briefings_published as f64
        } else {
            0.0
        };
        let undo_denom = candidates_created + handoffs_edited;
        let undo_rate = if undo_denom > 0 {
            (candidates_rejected + candidates_edited + handoffs_edited) as f64 / undo_denom as f64
        } else {
            0.0
        };

        let active_global_entries: i64 = conn.query_row(
            "SELECT COUNT(*) FROM knowledge_entries WHERE scope = 'global' AND status = 'active'",
            [],
            |r| r.get(0),
        )?;
        let reused_global_entries: i64 = conn.query_row(
            "SELECT COUNT(*) FROM knowledge_entries
             WHERE scope = 'global' AND status = 'active'
               AND json_array_length(distinct_projects_json) >= 2",
            [],
            |r| r.get(0),
        )?;
        let open_waivers: i64 = conn.query_row(
            "SELECT COUNT(*) FROM waivers WHERE status = 'open'",
            [],
            |r| r.get(0),
        )?;
        let expired_waivers: i64 = conn.query_row(
            "SELECT COUNT(*) FROM waivers WHERE status = 'expired'",
            [],
            |r| r.get(0),
        )?;

        Ok(GovernanceMetrics {
            briefings_published,
            briefings_opened,
            briefings_ignored,
            ignore_rate,
            candidates_created,
            candidates_promoted,
            candidates_edited,
            candidates_rejected,
            handoffs_edited,
            undo_rate,
            active_global_entries,
            reused_global_entries,
            open_waivers,
            expired_waivers,
        })
    }

    pub fn insert_action_outbox(
        &self,
        input: &NewActionOutboxInput,
    ) -> StorageResult<ActionOutboxRecord> {
        self.assert_active()?;
        if !matches!(
            input.target_type.as_str(),
            "jira_reply" | "mr_note" | "mr_create" | "deploy_promote" | "agent_dispatch" | "ledger_write"
        ) {
            return Err(StorageError::Forbidden(format!(
                "invalid outbox target_type: {}",
                input.target_type
            )));
        }
        if !matches!(
            input.evidence_status.as_str(),
            "verified" | "partial_verified" | "not_verified"
        ) {
            return Err(StorageError::Forbidden(format!(
                "invalid outbox evidence_status: {}",
                input.evidence_status
            )));
        }
        let payload: serde_json::Value = serde_json::from_str(&input.payload_json)?;
        if !payload.is_object() {
            return Err(StorageError::Forbidden(
                "outbox payload_json must be a JSON object".into(),
            ));
        }
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO action_outbox
               (id, bot_id, project_id, work_item_id, app_name, target_type, target_ref, title,
                preview_md, payload_json, evidence_status, likely_failure_point, status,
                created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'pending', ?13, ?13)",
            params![
                input.id,
                input.bot_id,
                input.project_id,
                input.work_item_id,
                input.app_name,
                input.target_type,
                input.target_ref,
                input.title,
                input.preview_md,
                input.payload_json,
                input.evidence_status,
                input.likely_failure_point,
                input.now_ms,
            ],
        )?;
        let sql = format!("SELECT {OUTBOX_COLS} FROM action_outbox WHERE id = ?1");
        Ok(conn.query_row(&sql, params![input.id], map_outbox_row)?)
    }

    pub fn get_action_outbox(&self, id: &str) -> StorageResult<Option<ActionOutboxRecord>> {
        let conn = self.lock_conn();
        let sql = format!("SELECT {OUTBOX_COLS} FROM action_outbox WHERE id = ?1");
        Ok(conn
            .query_row(&sql, params![id], map_outbox_row)
            .optional()?)
    }

    pub fn list_action_outbox(
        &self,
        status: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<ActionOutboxRecord>> {
        let conn = self.lock_conn();
        let lim = limit.clamp(1, 500) as i64;
        let mut stmt;
        let rows: Vec<ActionOutboxRecord> = if let Some(status) = status {
            let sql = format!(
                "SELECT {OUTBOX_COLS} FROM action_outbox WHERE status = ?1
                 ORDER BY created_at DESC, id ASC LIMIT ?2"
            );
            stmt = conn.prepare(&sql)?;
            stmt.query_map(params![status, lim], map_outbox_row)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            let sql = format!(
                "SELECT {OUTBOX_COLS} FROM action_outbox ORDER BY created_at DESC, id ASC LIMIT ?1"
            );
            stmt = conn.prepare(&sql)?;
            stmt.query_map(params![lim], map_outbox_row)?
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn decide_action_outbox(
        &self,
        id: &str,
        decision: &str,
        decided_by: Option<&str>,
        edited_preview_md: Option<&str>,
        now_ms: i64,
    ) -> StorageResult<ActionOutboxRecord> {
        self.assert_active()?;
        if !matches!(decision, "approved" | "rejected") {
            return Err(StorageError::Forbidden(format!(
                "invalid outbox decision: {decision}"
            )));
        }
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = format!("SELECT {OUTBOX_COLS} FROM action_outbox WHERE id = ?1");
        let existing = tx
            .query_row(&sql, params![id], map_outbox_row)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("action_outbox {id}")))?;
        if existing.status != "pending" {
            return Err(StorageError::Forbidden(format!(
                "action_outbox {id} is already {}",
                existing.status
            )));
        }
        let (preview_md, edited_by_human) = match edited_preview_md {
            Some(edited) => (edited.to_string(), 1),
            None => (existing.preview_md, if existing.edited_by_human { 1 } else { 0 }),
        };
        tx.execute(
            "UPDATE action_outbox
               SET status = ?2,
                   preview_md = ?3,
                   edited_by_human = ?4,
                   decided_by = ?5,
                   decided_at = ?6,
                   updated_at = ?6
             WHERE id = ?1",
            params![id, decision, preview_md, edited_by_human, decided_by, now_ms],
        )?;
        let updated = tx.query_row(&sql, params![id], map_outbox_row)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn mark_action_outbox_executed(
        &self,
        id: &str,
        outcome: &str,
        receipt: &str,
        now_ms: i64,
    ) -> StorageResult<ActionOutboxRecord> {
        self.assert_active()?;
        if !matches!(outcome, "executed" | "failed") {
            return Err(StorageError::Forbidden(format!(
                "invalid outbox outcome: {outcome}"
            )));
        }
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = format!("SELECT {OUTBOX_COLS} FROM action_outbox WHERE id = ?1");
        let existing = tx
            .query_row(&sql, params![id], map_outbox_row)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("action_outbox {id}")))?;
        if existing.status != "approved" {
            return Err(StorageError::Forbidden(format!(
                "action_outbox {id} must be approved before execution, got {}",
                existing.status
            )));
        }
        tx.execute(
            "UPDATE action_outbox
               SET status = ?2,
                   execution_receipt = ?3,
                   executed_at = ?4,
                   updated_at = ?4
             WHERE id = ?1",
            params![id, outcome, receipt, now_ms],
        )?;
        let updated = tx.query_row(&sql, params![id], map_outbox_row)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn list_governance_events(
        &self,
        event_type: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<GovernanceEventRecord>> {
        let conn = self.lock_conn();
        let lim = limit.clamp(1, 500) as i64;
        let mut stmt;
        let rows: Vec<GovernanceEventRecord> = if let Some(event_type) = event_type {
            let sql = "SELECT id, event_type, project_id, entity_id, meta_json, created_at
                       FROM governance_events WHERE event_type = ?1
                       ORDER BY id DESC LIMIT ?2";
            stmt = conn.prepare(sql)?;
            stmt.query_map(params![event_type, lim], |r| {
                Ok(GovernanceEventRecord {
                    id: r.get(0)?,
                    event_type: r.get(1)?,
                    project_id: r.get(2)?,
                    entity_id: r.get(3)?,
                    meta_json: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
        } else {
            let sql = "SELECT id, event_type, project_id, entity_id, meta_json, created_at
                       FROM governance_events ORDER BY id DESC LIMIT ?1";
            stmt = conn.prepare(sql)?;
            stmt.query_map(params![lim], |r| {
                Ok(GovernanceEventRecord {
                    id: r.get(0)?,
                    event_type: r.get(1)?,
                    project_id: r.get(2)?,
                    entity_id: r.get(3)?,
                    meta_json: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn insert_watchdog_run(
        &self,
        overall_status: &str,
        report_json: &str,
        now_ms: i64,
    ) -> StorageResult<WatchdogRunRecord> {
        self.assert_active()?;
        if !matches!(overall_status, "quiet" | "warn" | "alert") {
            return Err(StorageError::Forbidden(format!(
                "invalid watchdog overall_status: {overall_status}"
            )));
        }
        let _: serde_json::Value = serde_json::from_str(report_json)?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO watchdog_runs (overall_status, report_json, created_at)
             VALUES (?1, ?2, ?3)",
            params![overall_status, report_json, now_ms],
        )?;
        let id = conn.last_insert_rowid();
        Ok(WatchdogRunRecord {
            id,
            overall_status: overall_status.to_string(),
            report_json: report_json.to_string(),
            created_at: now_ms,
        })
    }

    pub fn list_watchdog_runs(&self, limit: usize) -> StorageResult<Vec<WatchdogRunRecord>> {
        let conn = self.lock_conn();
        let lim = limit.clamp(1, 500) as i64;
        let mut stmt = conn.prepare(
            "SELECT id, overall_status, report_json, created_at
             FROM watchdog_runs ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![lim], |r| {
                Ok(WatchdogRunRecord {
                    id: r.get(0)?,
                    overall_status: r.get(1)?,
                    report_json: r.get(2)?,
                    created_at: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn upsert_workday_briefing(
        &self,
        rec: &WorkdayBriefingRecord,
    ) -> StorageResult<WorkdayBriefingRecord> {
        self.assert_active()?;
        if !matches!(rec.anchor_kind.as_str(), "boot" | "wrapup" | "dreaming") {
            return Err(StorageError::Forbidden(format!(
                "invalid briefing anchor_kind: {}",
                rec.anchor_kind
            )));
        }
        if !matches!(rec.status.as_str(), "quiet" | "published" | "notified") {
            return Err(StorageError::Forbidden(format!(
                "invalid briefing status: {}",
                rec.status
            )));
        }
        let _: serde_json::Value = serde_json::from_str(&rec.precheck_json)?;
        let unchecked_json = serde_json::to_string(&rec.unchecked_paths)?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO workday_briefings
               (id, date_key, anchor_kind, status, summary_md, precheck_json,
                unchecked_paths_json, artifact_path, acknowledged_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(date_key, anchor_kind) DO UPDATE SET
               status = excluded.status,
               summary_md = excluded.summary_md,
               precheck_json = excluded.precheck_json,
               unchecked_paths_json = excluded.unchecked_paths_json,
               artifact_path = excluded.artifact_path,
               acknowledged_at = excluded.acknowledged_at,
               created_at = excluded.created_at",
            params![
                rec.id,
                rec.date_key,
                rec.anchor_kind,
                rec.status,
                rec.summary_md,
                rec.precheck_json,
                unchecked_json,
                rec.artifact_path,
                rec.acknowledged_at,
                rec.created_at,
            ],
        )?;
        let sql = format!(
            "SELECT {BRIEFING_COLS} FROM workday_briefings
             WHERE date_key = ?1 AND anchor_kind = ?2"
        );
        Ok(conn.query_row(
            &sql,
            params![rec.date_key, rec.anchor_kind],
            map_briefing_row,
        )?)
    }

    pub fn get_workday_briefing(
        &self,
        date_key: &str,
        anchor_kind: &str,
    ) -> StorageResult<Option<WorkdayBriefingRecord>> {
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {BRIEFING_COLS} FROM workday_briefings
             WHERE date_key = ?1 AND anchor_kind = ?2"
        );
        Ok(conn
            .query_row(&sql, params![date_key, anchor_kind], map_briefing_row)
            .optional()?)
    }

    pub fn list_workday_briefings(
        &self,
        limit: usize,
    ) -> StorageResult<Vec<WorkdayBriefingRecord>> {
        let conn = self.lock_conn();
        let lim = limit.clamp(1, 500) as i64;
        let sql = format!(
            "SELECT {BRIEFING_COLS} FROM workday_briefings
             ORDER BY date_key DESC, created_at DESC LIMIT ?1"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![lim], map_briefing_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowledge_promotion_enforces_human_gate_for_global_and_trusted_kernel() {
        let db = CoreDb::open_in_memory().unwrap();
        let now = 1_700_000_000_000;
        let entry = db
            .insert_knowledge_entry(&NewKnowledgeEntryInput {
                id: "kn-1".into(),
                scope: "bot".into(),
                scope_id: Some("cos".into()),
                kind: "judgment".into(),
                status: "candidate".into(),
                // Even if caller passes trusted_kernel, candidate must be downgraded to advisory.
                trust_tier: "trusted_kernel".into(),
                title: "Test judgment".into(),
                body: "Verify diff before approving".into(),
                applies_when: Some("PR review".into()),
                failure_boundary: Some("Hotfix bypass".into()),
                provenance_json: r#"{"source":"verdict"}"#.into(),
                evidence_status: "verified".into(),
                evidence_ref: Some("gate-1".into()),
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms: now,
                source_file: Some("lessons.md".into()),
                source_hash: Some("hash-1".into()),
                trigger_traits: vec!["openshift".into()],
                authority_level: "stack_rule".into(),
                superseded_by: None,
                invalidates_when: Some("helm migration completes".into()),
                last_verified_at: Some(now),
                material_facts: Vec::new(),
                narrowing_clauses: Vec::new(),
            })
            .unwrap();
        assert_eq!(entry.trust_tier, "advisory");
        assert_eq!(entry.source_file.as_deref(), Some("lessons.md"));
        assert_eq!(entry.trigger_traits, vec!["openshift".to_string()]);
        assert_eq!(entry.authority_level, "stack_rule");

        // Automated promotion to global or trusted_kernel must fail.
        assert!(db
            .promote_knowledge_entry("kn-1", "global", None, "trusted_kernel", None, false, now + 1)
            .is_err());
        assert!(db
            .promote_knowledge_entry(
                "kn-1",
                "bot",
                Some("cos"),
                "trusted_kernel",
                Some("daemon"),
                false,
                now + 1
            )
            .is_err());

        // Human promotion succeeds and sets promoted_by.
        let promoted = db
            .promote_knowledge_entry(
                "kn-1",
                "global",
                None,
                "trusted_kernel",
                Some("owner"),
                true,
                now + 2,
            )
            .unwrap();
        assert_eq!(promoted.status, "active");
        assert_eq!(promoted.scope, "global");
        assert_eq!(promoted.trust_tier, "trusted_kernel");
        assert_eq!(promoted.promoted_by.as_deref(), Some("owner"));
    }

    #[test]
    fn state_card_owner_note_locked_blocks_automated_overwrite() {
        let db = CoreDb::open_in_memory().unwrap();
        db.upsert_project(&orca_protocol::ProjectRecord {
            id: "proj-1".into(),
            name: "Demo".into(),
            root_path: "/tmp/demo".into(),
            config: orca_protocol::ProjectConfig::default(),
            updated_at: 1000,
        })
        .unwrap();

        let saved = db
            .upsert_project_state_card(
                &ProjectStateCardRecord {
                    project_id: "proj-1".into(),
                    status: "active".into(),
                    zone: "ergodic_sandbox".into(),
                    blocker_waiting_on: None,
                    next_action: Some("Fix tests".into()),
                    evidence_status: "partial_verified".into(),
                    follow_up_date: None,
                    owner_note: Some("Human priority".into()),
                    owner_note_locked: true,
                    updated_at: 1000,
                    app_tier: "B".into(),
                    active_epoch_sha: Some("abc123".into()),
                },
                true,
            )
            .unwrap();
        assert_eq!(saved.owner_note.as_deref(), Some("Human priority"));

        let after_bot = db
            .upsert_project_state_card(
                &ProjectStateCardRecord {
                    project_id: "proj-1".into(),
                    status: "active".into(),
                    zone: "ergodic_sandbox".into(),
                    blocker_waiting_on: Some("CI".into()),
                    next_action: Some("Wait CI".into()),
                    evidence_status: "not_verified".into(),
                    follow_up_date: Some("2026-12-22".into()),
                    owner_note: Some("BOT OVERWRITE".into()),
                    owner_note_locked: false,
                    updated_at: 2000,
                    app_tier: "B".into(),
                    active_epoch_sha: Some("abc123".into()),
                },
                false,
            )
            .unwrap();
        assert_eq!(after_bot.owner_note.as_deref(), Some("Human priority"));
        assert!(after_bot.owner_note_locked);
        assert_eq!(after_bot.next_action.as_deref(), Some("Wait CI"));
        assert_eq!(after_bot.app_tier, "B");
        assert_eq!(after_bot.active_epoch_sha.as_deref(), Some("abc123"));
    }

    #[test]
    fn knowledge_events_record_typed_citations_and_counters() {
        let db = CoreDb::open_in_memory().unwrap();
        let now = 1_700_000_000_000;
        db.insert_knowledge_entry(&NewKnowledgeEntryInput {
            id: "kn-ev".into(),
            scope: "global".into(),
            scope_id: None,
            kind: "pattern".into(),
            status: "active".into(),
            trust_tier: "advisory".into(),
            title: "Test".into(),
            body: "body".into(),
            applies_when: None,
            failure_boundary: None,
            provenance_json: "{}".into(),
            evidence_status: "verified".into(),
            evidence_ref: None,
            conflict_with: None,
            manual_override: false,
            expires_at: None,
            now_ms: now,
            source_file: None,
            source_hash: None,
            trigger_traits: vec![],
            authority_level: "project_adr".into(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: None,
            material_facts: Vec::new(),
            narrowing_clauses: Vec::new(),
        })
        .unwrap();

        db.record_knowledge_event(
            "kn-ev",
            Some("wi-1"),
            Some("sess-1"),
            "impressed",
            None,
            Some("billing-api"),
            now + 1,
        )
        .unwrap();
        db.record_knowledge_event(
            "kn-ev",
            Some("wi-1"),
            Some("sess-1"),
            "used",
            Some("artifact:wi-1:out.txt#L1-L2"),
            None,
            now + 2,
        )
        .unwrap();
        db.record_knowledge_event(
            "kn-ev",
            Some("wi-1"),
            Some("sess-1"),
            "helped",
            None,
            None,
            now + 3,
        )
        .unwrap();

        let entry = db.get_knowledge_entry("kn-ev").unwrap().unwrap();
        assert_eq!(entry.impression_count, 1);
        assert_eq!(entry.citation_count, 1);
        assert_eq!(entry.used_count, 1);
        assert_eq!(entry.helped_count, 1);
        assert_eq!(entry.harmed_count, 0);
        assert!(entry.distinct_projects.contains(&"billing-api".to_string()));

        let citations = db.list_knowledge_citations_for_work_item("wi-1").unwrap();
        assert_eq!(
            citations,
            vec![
                ("kn-ev".to_string(), "impressed".to_string()),
                ("kn-ev".to_string(), "used".to_string()),
                ("kn-ev".to_string(), "helped".to_string()),
            ]
        );

        // Unknown event types are rejected before touching the table.
        assert!(db
            .record_knowledge_event("kn-ev", None, None, "bogus", None, None, now + 4)
            .is_err());
    }

    #[test]
    fn phase2_migration_upgrades_phase1_db_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("orca-core.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(GOVERNANCE_SCHEMA).unwrap();
        }
        let db = CoreDb::open(&path).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        let columns = |table: &str| -> std::collections::HashSet<String> {
            let mut stmt = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        let k_cols = columns("knowledge_entries");
        for col in [
            "source_file",
            "source_hash",
            "trigger_traits_json",
            "authority_level",
            "superseded_by",
            "invalidates_when",
            "last_verified_at",
        ] {
            assert!(k_cols.contains(col), "missing knowledge_entries.{col}");
        }
        let s_cols = columns("project_state_cards");
        for col in ["app_tier", "active_epoch_sha"] {
            assert!(s_cols.contains(col), "missing project_state_cards.{col}");
        }
        drop(conn);

        let now = 1_700_000_000_000;
        let entry = db
            .insert_knowledge_entry(&NewKnowledgeEntryInput {
                id: "kn-phase2".into(),
                scope: "global".into(),
                scope_id: None,
                kind: "pattern".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: "Phase 2 migrated row".into(),
                body: "Body".into(),
                applies_when: None,
                failure_boundary: None,
                provenance_json: "{}".into(),
                evidence_status: "verified".into(),
                evidence_ref: None,
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms: now,
                source_file: Some("lessons.md".into()),
                source_hash: Some("hash-phase2".into()),
                trigger_traits: vec!["dotnet-core".into()],
                authority_level: "global_standard".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: Some(now),
                material_facts: Vec::new(),
                narrowing_clauses: Vec::new(),
            })
            .unwrap();
        assert_eq!(entry.source_hash.as_deref(), Some("hash-phase2"));
        drop(db);

        let reopened = CoreDb::open(&path).unwrap();
        let again = reopened.get_knowledge_entry("kn-phase2").unwrap().unwrap();
        assert_eq!(again.authority_level, "global_standard");
        assert_eq!(again.trigger_traits, vec!["dotnet-core".to_string()]);
        assert_eq!(again.last_verified_at, Some(now));
    }

    #[test]
    fn ledger_upsert_preserves_telemetry_and_respects_manual_override() {
        let db = CoreDb::open_in_memory().unwrap();
        let now = 1_700_000_000_000;
        let base = NewKnowledgeEntryInput {
            id: "kn-ldg-test".into(),
            scope: "global".into(),
            scope_id: None,
            kind: "pattern".into(),
            status: "active".into(),
            trust_tier: "advisory".into(),
            title: "Lesson v1".into(),
            body: "Body v1".into(),
            applies_when: None,
            failure_boundary: None,
            provenance_json: "{}".into(),
            evidence_status: "verified".into(),
            evidence_ref: Some("t1".into()),
            conflict_with: None,
            manual_override: false,
            expires_at: None,
            now_ms: now,
            source_file: Some("lessons.md".into()),
            source_hash: Some("hash-v1".into()),
            trigger_traits: vec![],
            authority_level: "global_standard".into(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: Some(now),
            material_facts: Vec::new(),
            narrowing_clauses: Vec::new(),
        };
        db.upsert_ledger_knowledge_entry(&base, false).unwrap();
        db.record_knowledge_citation("kn-ldg-test", "billing-api", now + 1)
            .unwrap();

        let mut changed = base.clone();
        changed.title = "Lesson v2".into();
        changed.body = "Body v2".into();
        changed.source_hash = Some("hash-v2".into());
        changed.now_ms = now + 2;
        let updated = db.upsert_ledger_knowledge_entry(&changed, false).unwrap();
        assert_eq!(updated.title, "Lesson v2");
        assert_eq!(updated.source_hash.as_deref(), Some("hash-v2"));
        assert_eq!(updated.citation_count, 1);
        assert_eq!(updated.distinct_projects, vec!["billing-api".to_string()]);

        let mut locked = changed.clone();
        locked.id = "kn-ldg-locked".into();
        locked.title = "Human locked".into();
        locked.manual_override = true;
        locked.source_hash = Some("hash-locked".into());
        db.upsert_ledger_knowledge_entry(&locked, true).unwrap();

        let mut automated = locked.clone();
        automated.title = "BOT OVERWRITE".into();
        automated.source_hash = Some("hash-overwrite".into());
        let kept = db.upsert_ledger_knowledge_entry(&automated, false).unwrap();
        assert_eq!(kept.title, "Human locked");
        assert!(kept.manual_override);

        assert!(db.delete_knowledge_entry("kn-ldg-locked", false).is_err());
        assert!(db.delete_knowledge_entry("kn-ldg-locked", true).unwrap());
        assert!(db.get_knowledge_entry("kn-ldg-locked").unwrap().is_none());

        let by_source = db.list_knowledge_entries_by_source("lessons.md").unwrap();
        assert_eq!(by_source.len(), 1);
        assert_eq!(by_source[0].id, "kn-ldg-test");
    }

    #[test]
    fn waivers_require_future_expiry_and_expire_cleanly() {
        let db = CoreDb::open_in_memory().unwrap();
        let now = 1_700_000_000_000;
        assert!(db
            .insert_waiver("w-bad", "proj-1", None, "fast_lint", "rush", now, "owner", now)
            .is_err());

        db.insert_waiver(
            "w-1",
            "proj-1",
            Some("wi-1"),
            "fast_lint",
            "UAT cert maintenance",
            now + 10_000,
            "owner",
            now,
        )
        .unwrap();
        assert_eq!(db.expire_overdue_waivers(now + 5_000).unwrap(), 0);
        assert_eq!(db.expire_overdue_waivers(now + 10_001).unwrap(), 1);
        let expired = db.list_waivers(Some("proj-1"), Some("expired")).unwrap();
        assert_eq!(expired.len(), 1);
    }

    #[test]
    fn phase3_migration_rebuilds_governance_events_and_creates_outbox_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("orca-core.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE governance_events (
                   id INTEGER PRIMARY KEY AUTOINCREMENT,
                   event_type TEXT NOT NULL CHECK(event_type IN (
                     'briefing_published', 'briefing_opened', 'briefing_ignored',
                     'candidate_created', 'candidate_promoted', 'candidate_edited', 'candidate_rejected',
                     'handoff_edited', 'knowledge_cited',
                     'waiver_created', 'waiver_expired', 'waiver_resolved',
                     'escape_hatch_triggered', 'chaos_drill_run'
                   )),
                   project_id TEXT,
                   entity_id TEXT,
                   meta_json TEXT NOT NULL DEFAULT '{}',
                   created_at INTEGER NOT NULL
                 );
                 INSERT INTO governance_events (event_type, meta_json, created_at)
                   VALUES ('briefing_published', '{}', 1000);",
            )
            .unwrap();
        }
        let db = CoreDb::open(&path).unwrap();
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM governance_events", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 1);
            for table in ["action_outbox", "watchdog_runs"] {
                let exists: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                        [table],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(exists, 1, "missing table {table}");
            }
        }
        db.record_governance_event("watchdog_alert", None, None, "{}", 2000)
            .unwrap();
        db.record_governance_event("circuit_breaker_tripped", None, None, "{}", 2001)
            .unwrap();
        db.record_governance_event("outbox_approved", None, None, "{}", 2002)
            .unwrap();
        assert!(db
            .record_governance_event("not_a_real_event", None, None, "{}", 2003)
            .is_err());
        drop(db);
        CoreDb::open(&path).unwrap();
    }

    #[test]
    fn outbox_lifecycle_validates_and_audits_decisions() {
        let db = CoreDb::open_in_memory().unwrap();
        let base = NewActionOutboxInput {
            id: "out-1".into(),
            bot_id: "cos".into(),
            project_id: Some("proj-1".into()),
            work_item_id: Some("wi-1".into()),
            app_name: "billing-api".into(),
            target_type: "mr_note".into(),
            target_ref: Some("!42".into()),
            title: "Post MR note".into(),
            preview_md: "Preview".into(),
            payload_json: r#"{"body":"hello"}"#.into(),
            evidence_status: "not_verified".into(),
            likely_failure_point: Some("MR closed".into()),
            now_ms: 1000,
        };
        let created = db.insert_action_outbox(&base).unwrap();
        assert_eq!(created.status, "pending");
        assert!(!created.edited_by_human);

        let mut bad_type = base.clone();
        bad_type.id = "out-bad-type".into();
        bad_type.target_type = "shell_exec".into();
        assert!(db.insert_action_outbox(&bad_type).is_err());

        let mut bad_payload = base.clone();
        bad_payload.id = "out-bad-payload".into();
        bad_payload.payload_json = "[1,2]".into();
        assert!(db.insert_action_outbox(&bad_payload).is_err());

        let pending = db.list_action_outbox(Some("pending"), 10).unwrap();
        assert_eq!(pending.len(), 1);

        let approved = db
            .decide_action_outbox("out-1", "approved", Some("owner"), Some("Edited preview"), 2000)
            .unwrap();
        assert_eq!(approved.status, "approved");
        assert!(approved.edited_by_human);
        assert_eq!(approved.preview_md, "Edited preview");
        assert_eq!(approved.decided_by.as_deref(), Some("owner"));
        assert!(db
            .decide_action_outbox("out-1", "rejected", Some("owner"), None, 2001)
            .is_err());

        db.mark_action_outbox_executed("out-1", "executed", "receipt-1", 3000)
            .unwrap();
        let executed = db.get_action_outbox("out-1").unwrap().unwrap();
        assert_eq!(executed.status, "executed");
        assert_eq!(executed.execution_receipt.as_deref(), Some("receipt-1"));
        assert_eq!(executed.executed_at, Some(3000));
        assert!(db
            .mark_action_outbox_executed("out-1", "failed", "again", 3001)
            .is_err());
    }

    #[test]
    fn workday_briefing_upserts_by_date_and_anchor() {
        let db = CoreDb::open_in_memory().unwrap();
        let base = WorkdayBriefingRecord {
            id: "brief-1".into(),
            date_key: "2026-12-21".into(),
            anchor_kind: "boot".into(),
            status: "published".into(),
            summary_md: "2 items".into(),
            precheck_json: r#"{"open_gates":2}"#.into(),
            unchecked_paths: vec!["ledger_dir_missing".into()],
            artifact_path: None,
            acknowledged_at: None,
            created_at: 1000,
        };
        let saved = db.upsert_workday_briefing(&base).unwrap();
        assert_eq!(saved.id, "brief-1");
        assert_eq!(saved.unchecked_paths, vec!["ledger_dir_missing".to_string()]);

        let mut updated = base.clone();
        updated.id = "brief-2".into();
        updated.status = "quiet".into();
        updated.summary_md = "[quiet]".into();
        updated.created_at = 2000;
        let saved2 = db.upsert_workday_briefing(&updated).unwrap();
        assert_eq!(saved2.id, "brief-1");
        assert_eq!(saved2.status, "quiet");
        assert_eq!(saved2.created_at, 2000);

        let fetched = db.get_workday_briefing("2026-12-21", "boot").unwrap().unwrap();
        assert_eq!(fetched.summary_md, "[quiet]");
        assert_eq!(db.list_workday_briefings(10).unwrap().len(), 1);

        let mut bad = base;
        bad.anchor_kind = "noon".into();
        assert!(db.upsert_workday_briefing(&bad).is_err());
    }

    #[test]
    fn watchdog_runs_persist_and_list_newest_first() {
        let db = CoreDb::open_in_memory().unwrap();
        db.insert_watchdog_run("quiet", r#"{"status":"ok"}"#, 1000)
            .unwrap();
        db.insert_watchdog_run("warn", r#"{"status":"warn"}"#, 2000)
            .unwrap();
        db.insert_watchdog_run("alert", r#"{"status":"alert"}"#, 3000)
            .unwrap();
        assert!(db.insert_watchdog_run("loud", "{}", 4000).is_err());
        assert!(db.insert_watchdog_run("quiet", "not json", 4000).is_err());
        let runs = db.list_watchdog_runs(2).unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].overall_status, "alert");
        assert_eq!(runs[1].overall_status, "warn");
    }

    #[test]
    fn phase4_migration_upgrades_phase3_governance_events_and_accepts_phase4_types() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE governance_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_type TEXT NOT NULL CHECK(event_type IN ('candidate_created','waiver_created')),
                project_id TEXT,
                entity_id TEXT,
                meta_json TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            INSERT INTO governance_events (event_type, project_id, entity_id, meta_json, created_at)
            VALUES ('candidate_created','a','e','{}',100);",
        )
        .unwrap();

        migrate_governance_phase4(&conn).unwrap();
        // Idempotent second run
        migrate_governance_phase4(&conn).unwrap();

        for (idx, ev_type) in [
            "batch_approve_executed",
            "lead_overrule_cancel",
            "lead_overrule_rescope",
            "skill_candidate_detected",
        ]
        .iter()
        .enumerate()
        {
            conn.execute(
                "INSERT INTO governance_events (event_type, project_id, entity_id, meta_json, created_at)
                 VALUES (?1, 'demo', 'wi-1', '{}', ?2)",
                params![ev_type, 200 + idx as i64],
            )
            .unwrap();
        }
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM governance_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 5);
    }

    #[test]
    fn list_global_personal_entries_excludes_env_scoped_rows() {
        let db = CoreDb::open_in_memory().unwrap();
        let base = |id: &str, scope_id: Option<&str>, title: &str| NewKnowledgeEntryInput {
            id: id.into(),
            scope: "global".into(),
            scope_id: scope_id.map(str::to_string),
            kind: "judgment".into(),
            status: "active".into(),
            trust_tier: "advisory".into(),
            title: title.into(),
            body: title.into(),
            applies_when: None,
            failure_boundary: None,
            provenance_json: "{}".into(),
            evidence_status: "verified".into(),
            evidence_ref: None,
            conflict_with: None,
            manual_override: false,
            expires_at: None,
            now_ms: 1_000,
            source_file: None,
            source_hash: None,
            trigger_traits: vec![],
            authority_level: "global_standard".into(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: Some(1_000),
            material_facts: vec![],
            narrowing_clauses: vec![],
        };
        db.upsert_ledger_knowledge_entry(&base("kn-personal-1", None, "Liquid glass taste"), false)
            .unwrap();
        db.upsert_ledger_knowledge_entry(
            &base("kn-personal-blank", Some("  "), "Minimalist spacing"),
            false,
        )
        .unwrap();
        db.upsert_ledger_knowledge_entry(
            &base("kn-env-corp", Some("env:corp"), "Corp proxy TLS rule"),
            false,
        )
        .unwrap();

        let personal = db.list_global_personal_entries(Some("active"), 50).unwrap();
        let ids: Vec<&str> = personal.iter().map(|e| e.id.as_str()).collect();
        assert!(ids.contains(&"kn-personal-1"));
        assert!(ids.contains(&"kn-personal-blank"));
        assert!(!ids.contains(&"kn-env-corp"));
    }
}
