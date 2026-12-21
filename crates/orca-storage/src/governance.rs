use crate::{CoreDb, StorageError, StorageResult};
use rusqlite::{params, OptionalExtension};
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
  promoted_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_knowledge_scope_status ON knowledge_entries(scope, scope_id, status);
CREATE INDEX IF NOT EXISTS idx_knowledge_status_updated ON knowledge_entries(status, updated_at DESC);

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
    'escape_hatch_triggered', 'chaos_drill_run'
  )),
  project_id TEXT,
  entity_id TEXT,
  meta_json TEXT NOT NULL DEFAULT '{}',
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_gov_events_type_created ON governance_events(event_type, created_at DESC);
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
    trigger_traits_json, authority_level, superseded_by, invalidates_when, last_verified_at";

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
                invalidates_when, last_verified_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17,
                     ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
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
                       last_verified_at = ?23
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
                ],
            )?;
        } else {
            conn.execute(
                "INSERT INTO knowledge_entries
                   (id, scope, scope_id, kind, status, trust_tier, title, body,
                    applies_when, failure_boundary, provenance_json, evidence_status, evidence_ref,
                    conflict_with, manual_override, expires_at, created_at, updated_at,
                    source_file, source_hash, trigger_traits_json, authority_level, superseded_by,
                    invalidates_when, last_verified_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17,
                         ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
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
                   distinct_projects_json = ?2,
                   updated_at = ?3
             WHERE id = ?1",
            params![id, projects_json, now_ms],
        )?;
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
}
