use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const V2_DB_FILENAME: &str = "orca-core.db";
pub const LEGACY_V2_DB_FILENAME: &str = "orca.db";

const V2_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS v2_runs (
    id TEXT PRIMARY KEY,
    campaign_id TEXT,
    project_id TEXT NOT NULL,
    bot_id TEXT,
    parent_id TEXT,
    group_id TEXT NOT NULL,
    workstream_id TEXT NOT NULL,
    depends_json TEXT NOT NULL DEFAULT '[]',
    is_critical_path INTEGER NOT NULL DEFAULT 0,
    mode TEXT NOT NULL CHECK (mode IN ('linear','review','parallel','tournament')),
    role TEXT NOT NULL CHECK (role IN ('team_lead','worker','critic','ea','support','zpd_digest','custom_bot','primary','eval')),
    entry_point TEXT NOT NULL CHECK (entry_point IN ('chat','terminal','bot')),
    difficulty TEXT NOT NULL DEFAULT 'medium' CHECK (difficulty IN ('easy','medium','difficult')),
    model TEXT,
    model_family TEXT CHECK (model_family IN ('anthropic','openai','google','deepseek','minimax','kimi','hunyuan','local')),
    copilot_session_id TEXT,
    skill TEXT,
    worktree_path TEXT,
    precedent_id TEXT,
    lifecycle TEXT NOT NULL CHECK (lifecycle IN ('staged','sealed','discarded')),
    kripke TEXT NOT NULL CHECK (kripke IN ('true','false','ungrounded')),
    friction_score REAL NOT NULL DEFAULT 0.0,
    handoff_json TEXT NOT NULL,
    milestones_json TEXT NOT NULL DEFAULT '[]',
    unchecked_paths_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    sealed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_v2_runs_campaign_proj ON v2_runs(campaign_id, project_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_v2_runs_group ON v2_runs(group_id, lifecycle);
CREATE INDEX IF NOT EXISTS idx_v2_runs_workstream ON v2_runs(workstream_id, created_at DESC);

CREATE TABLE IF NOT EXISTS v2_notes (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL,
    run_id TEXT REFERENCES v2_runs(id),
    kind TEXT NOT NULL CHECK (kind IN ('fact','decision','dead_end','premise_overturned','friction','grader_miss','waiver','ruling','precedent')),
    subject TEXT NOT NULL,
    body TEXT NOT NULL,
    meta_json TEXT NOT NULL DEFAULT '{}',
    disposition TEXT NOT NULL CHECK (disposition IN ('staged','active','rejected')),
    kripke TEXT NOT NULL CHECK (kripke IN ('true','false','ungrounded')),
    valid_to TEXT,
    superseded_by TEXT,
    expires_at TEXT,
    decay REAL NOT NULL DEFAULT 1.0,
    pinned INTEGER NOT NULL DEFAULT 0,
    cluster_key TEXT,
    source_event_id TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_v2_notes_scope_active ON v2_notes(scope, disposition, valid_to, decay DESC);
CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(id UNINDEXED, scope UNINDEXED, subject, body);

CREATE TABLE IF NOT EXISTS v2_cards (
    id TEXT PRIMARY KEY,
    campaign_id TEXT,
    project_id TEXT NOT NULL,
    run_id TEXT REFERENCES v2_runs(id),
    mailbox_folder TEXT NOT NULL DEFAULT 'inbox' CHECK (mailbox_folder IN ('inbox','ea_maintenance','support_queue','zpd_digest','auto_approved','archive')),
    card_type TEXT NOT NULL CHECK (card_type IN ('pilot_review','guard_ask','pushback','review_verdict','tournament','waiver_reminder','sleep_proposal','auto_approved_audit','ea_maintenance','support_triage','zpd_digest')),
    severity TEXT NOT NULL CHECK (severity IN ('red','yellow','blue','purple','green','gray')),
    title TEXT NOT NULL,
    summary_json TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    kripke TEXT NOT NULL CHECK (kripke IN ('true','false','ungrounded')),
    danger_flags_json TEXT NOT NULL DEFAULT '[]',
    action_hash TEXT,
    is_read INTEGER NOT NULL DEFAULT 0,
    is_flagged INTEGER NOT NULL DEFAULT 0,
    remind_at TEXT,
    status TEXT NOT NULL CHECK (status IN ('inbox','approved','rejected','archived')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_v2_cards_mailbox ON v2_cards(mailbox_folder, status, is_flagged DESC, severity, updated_at DESC);

CREATE TABLE IF NOT EXISTS v2_mind_trees (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    campaign_id TEXT,
    title TEXT NOT NULL,
    root_node_id TEXT NOT NULL,
    main_plan_md TEXT NOT NULL DEFAULT '',
    main_plan_summary TEXT NOT NULL DEFAULT '',
    main_session_id TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','archived')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_v2_mind_trees_proj ON v2_mind_trees(project_id, status, updated_at DESC);

CREATE TABLE IF NOT EXISTS v2_mind_nodes (
    id TEXT PRIMARY KEY,
    tree_id TEXT NOT NULL REFERENCES v2_mind_trees(id) ON DELETE CASCADE,
    parent_id TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    role TEXT NOT NULL CHECK (role IN ('root','explore','decision','implement')),
    status TEXT NOT NULL DEFAULT 'todo' CHECK (status IN ('todo','queued','running','waiting','decided','rejected')),
    title TEXT NOT NULL,
    prompt TEXT NOT NULL DEFAULT '',
    bot_id TEXT,
    difficulty TEXT NOT NULL DEFAULT 'medium' CHECK (difficulty IN ('easy','medium','difficult')),
    conclusion TEXT NOT NULL DEFAULT '',
    conclusion_edited_by_user INTEGER NOT NULL DEFAULT 0,
    pending_auto_conclusion TEXT,
    reject_reason TEXT NOT NULL DEFAULT '',
    ref_node_ids_json TEXT NOT NULL DEFAULT '[]',
    run_id TEXT,
    card_id TEXT,
    session_id TEXT,
    worktree_id TEXT,
    dispatch_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_v2_mind_nodes_tree ON v2_mind_nodes(tree_id, parent_id, sort_order);
CREATE INDEX IF NOT EXISTS idx_v2_mind_nodes_run ON v2_mind_nodes(run_id);
CREATE INDEX IF NOT EXISTS idx_v2_mind_nodes_card ON v2_mind_nodes(card_id);
"#;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KripkeState {
    True,
    False,
    Ungrounded,
}

impl KripkeState {
    #[cfg(test)]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::True => "true",
            Self::False => "false",
            Self::Ungrounded => "ungrounded",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CardHeader {
    pub title: String,
    pub breadcrumb: String,
    pub executor_model: String,
    pub reviewer_model: Option<String>,
    pub difficulty: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TenSecondBox {
    pub done: String,
    pub proof: String,
    pub unproven: Vec<String>,
    pub silent_decisions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CardGates {
    pub kripke: String,
    pub danger_flags: Vec<String>,
    pub unchecked_paths: Vec<String>,
    pub can_quick_approve: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompressedMilestone {
    pub phase: String,
    pub label: String,
    pub raw_tool_count: usize,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CardAttachments {
    pub review_html_path: Option<String>,
    pub diff_ref: Option<String>,
    pub tournament_gems: Vec<String>,
    pub second_opinion: Option<Value>,
}

/// Strict Chapter 10 10-second decision card JSON contract.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CardSummary {
    pub mailbox_folder: String,
    pub card_type: String,
    pub severity: String,
    pub header: CardHeader,
    pub ten_second_box: TenSecondBox,
    pub gates: CardGates,
    pub compressed_milestones: Vec<CompressedMilestone>,
    pub attachments: CardAttachments,
    pub actions: Vec<String>,
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

impl CardSummary {
    /// Enforce hard character limits, explicit `"none"` for empty unproven, and anti-rubber-stamp lock.
    pub fn normalize(mut self) -> Self {
        self.header.title = truncate_chars(&self.header.title, 72);
        self.ten_second_box.done = truncate_chars(&self.ten_second_box.done, 240);
        self.ten_second_box.proof = truncate_chars(&self.ten_second_box.proof, 200);
        self.ten_second_box.unproven = self
            .ten_second_box
            .unproven
            .into_iter()
            .map(|s| truncate_chars(&s, 180))
            .filter(|s| !s.is_empty())
            .take(3)
            .collect();
        if self.ten_second_box.unproven.is_empty() {
            self.ten_second_box.unproven.push("none".to_string());
        }
        self.ten_second_box.silent_decisions = self
            .ten_second_box
            .silent_decisions
            .into_iter()
            .map(|s| truncate_chars(&s, 180))
            .filter(|s| !s.is_empty())
            .take(3)
            .collect();
        if self.gates.kripke != "true" || !self.gates.danger_flags.is_empty() {
            self.gates.can_quick_approve = false;
        }
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RunRow {
    pub id: String,
    pub campaign_id: Option<String>,
    pub project_id: String,
    pub bot_id: Option<String>,
    pub parent_id: Option<String>,
    pub group_id: String,
    pub workstream_id: String,
    pub depends_json: String,
    pub is_critical_path: i64,
    pub mode: String,
    pub role: String,
    pub entry_point: String,
    pub difficulty: String,
    pub model: Option<String>,
    pub model_family: Option<String>,
    pub copilot_session_id: Option<String>,
    pub skill: Option<String>,
    pub worktree_path: Option<String>,
    pub precedent_id: Option<String>,
    pub lifecycle: String,
    pub kripke: String,
    pub friction_score: f64,
    pub handoff_json: String,
    pub milestones_json: String,
    pub unchecked_paths_json: String,
    pub created_at: String,
    pub sealed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NoteRow {
    pub id: String,
    pub scope: String,
    pub run_id: Option<String>,
    pub kind: String,
    pub subject: String,
    pub body: String,
    pub meta_json: String,
    pub disposition: String,
    pub kripke: String,
    pub valid_to: Option<String>,
    pub superseded_by: Option<String>,
    pub expires_at: Option<String>,
    pub decay: f64,
    pub pinned: i64,
    pub cluster_key: Option<String>,
    pub source_event_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CardRow {
    pub id: String,
    pub campaign_id: Option<String>,
    pub project_id: String,
    pub run_id: Option<String>,
    pub mailbox_folder: String,
    pub card_type: String,
    pub severity: String,
    pub title: String,
    pub summary_json: String,
    pub payload_json: String,
    pub kripke: String,
    pub danger_flags_json: String,
    pub action_hash: Option<String>,
    pub is_read: i64,
    pub is_flagged: i64,
    pub remind_at: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MindTreeRow {
    pub id: String,
    pub project_id: String,
    pub campaign_id: Option<String>,
    pub title: String,
    pub root_node_id: String,
    pub main_plan_md: String,
    pub main_plan_summary: String,
    pub main_session_id: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<MindTreeRow> for orca_protocol::MindTreeRecord {
    fn from(r: MindTreeRow) -> Self {
        Self {
            id: r.id,
            project_id: r.project_id,
            campaign_id: r.campaign_id,
            title: r.title,
            root_node_id: r.root_node_id,
            main_plan_md: r.main_plan_md,
            main_plan_summary: r.main_plan_summary,
            main_session_id: r.main_session_id,
            status: r.status,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MindNodeRow {
    pub id: String,
    pub tree_id: String,
    pub parent_id: Option<String>,
    pub sort_order: i64,
    pub role: String,
    pub status: String,
    pub title: String,
    pub prompt: String,
    pub bot_id: Option<String>,
    pub difficulty: String,
    pub conclusion: String,
    pub conclusion_edited_by_user: i64,
    pub pending_auto_conclusion: Option<String>,
    pub reject_reason: String,
    pub ref_node_ids_json: String,
    pub run_id: Option<String>,
    pub card_id: Option<String>,
    pub session_id: Option<String>,
    pub worktree_id: Option<String>,
    pub dispatch_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl MindNodeRow {
    pub fn ref_node_ids(&self) -> Vec<String> {
        serde_json::from_str::<Vec<String>>(&self.ref_node_ids_json).unwrap_or_default()
    }
}

impl From<MindNodeRow> for orca_protocol::MindNodeRecord {
    fn from(r: MindNodeRow) -> Self {
        let ref_node_ids = r.ref_node_ids();
        Self {
            id: r.id,
            tree_id: r.tree_id,
            parent_id: r.parent_id,
            sort_order: r.sort_order,
            role: r.role,
            status: r.status,
            title: r.title,
            prompt: r.prompt,
            bot_id: r.bot_id,
            difficulty: r.difficulty,
            conclusion: r.conclusion,
            conclusion_edited_by_user: r.conclusion_edited_by_user != 0,
            pending_auto_conclusion: r.pending_auto_conclusion,
            reject_reason: r.reject_reason,
            ref_node_ids,
            run_id: r.run_id,
            card_id: r.card_id,
            session_id: r.session_id,
            worktree_id: r.worktree_id,
            dispatch_count: r.dispatch_count,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum V2Event {
    RunUpserted { run: RunRow },
    RunSealed {
        id: String,
        lifecycle: String,
        kripke: String,
        sealed_at: String,
    },
    NoteUpserted { note: NoteRow },
    NoteSuperseded {
        id: String,
        valid_to: String,
        superseded_by: String,
    },
    NoteDecayed { id: String, decay: f64 },
    CardUpserted { card: CardRow },
    CardUpdated {
        id: String,
        mailbox_folder: Option<String>,
        status: Option<String>,
        is_read: Option<i64>,
        is_flagged: Option<i64>,
        remind_at: Option<String>,
        summary_json: Option<String>,
        payload_json: Option<String>,
        updated_at: String,
    },
    PrecedentCreated { note: NoteRow },
    PrecedentRevoked { id: String, valid_to: String },
    MindTreeUpserted { tree: MindTreeRow },
    MindTreeArchived {
        id: String,
        status: String,
        updated_at: String,
    },
    MindNodeUpserted { node: MindNodeRow },
    MindNodeDeleted {
        tree_id: String,
        node_ids: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V2EventEnvelope {
    pub seq: u64,
    pub event_id: String,
    pub project_id: String,
    pub timestamp: String,
    pub event: V2Event,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RebuildReport {
    pub events_replayed: usize,
    pub runs_count: usize,
    pub notes_count: usize,
    pub cards_count: usize,
    #[serde(default)]
    pub mind_trees_count: usize,
    #[serde(default)]
    pub mind_nodes_count: usize,
    pub db_path: String,
}

pub struct V2Store {
    data_dir: PathBuf,
    conn: Mutex<Connection>,
}

impl V2Store {
    pub fn open(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)?;
        let db_path = data_dir.join(V2_DB_FILENAME);
        let conn = open_configured_db(&db_path)?;
        migrate_legacy_orca_db_if_needed(&conn, data_dir)?;
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            conn: Mutex::new(conn),
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn events_path_for_project(&self, project_id: &str) -> PathBuf {
        let safe = sanitize_path_segment(project_id);
        self.data_dir.join("projects").join(safe).join("events.jsonl")
    }

    fn append_event(&self, project_id: &str, event: V2Event) -> Result<V2EventEnvelope> {
        let events_path = self.events_path_for_project(project_id);
        if let Some(parent) = events_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let seq = next_seq(&events_path)?;
        let env = V2EventEnvelope {
            seq,
            event_id: uuid::Uuid::new_v4().to_string(),
            project_id: project_id.to_string(),
            timestamp: Utc::now().to_rfc3339(),
            event,
        };
        let mut line = serde_json::to_string(&env)?;
        line.push('\n');
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&events_path)?;
        file.write_all(line.as_bytes())?;
        file.sync_data()?;
        Ok(env)
    }

    pub fn upsert_run(&self, run: &RunRow) -> Result<()> {
        let env = self.append_event(&run.project_id, V2Event::RunUpserted { run: run.clone() })?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn seal_run(&self, project_id: &str, id: &str, lifecycle: &str, kripke: &str) -> Result<()> {
        let sealed_at = Utc::now().to_rfc3339();
        let env = self.append_event(
            project_id,
            V2Event::RunSealed {
                id: id.to_string(),
                lifecycle: lifecycle.to_string(),
                kripke: kripke.to_string(),
                sealed_at,
            },
        )?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn upsert_note(&self, project_id: &str, note: &NoteRow) -> Result<()> {
        let env = self.append_event(project_id, V2Event::NoteUpserted { note: note.clone() })?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn create_precedent(&self, project_id: &str, note: &NoteRow) -> Result<()> {
        let env = self.append_event(project_id, V2Event::PrecedentCreated { note: note.clone() })?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn decay_note(&self, project_id: &str, id: &str, decay: f64) -> Result<()> {
        let env = self.append_event(
            project_id,
            V2Event::NoteDecayed {
                id: id.to_string(),
                decay,
            },
        )?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn upsert_card(&self, card: &CardRow) -> Result<()> {
        let env = self.append_event(&card.project_id, V2Event::CardUpserted { card: card.clone() })?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)] // https://doc.rust-lang.org/clippy/
    pub fn update_card(
        &self,
        project_id: &str,
        id: &str,
        mailbox_folder: Option<String>,
        status: Option<String>,
        is_read: Option<i64>,
        is_flagged: Option<i64>,
        remind_at: Option<String>,
        summary_json: Option<String>,
        payload_json: Option<String>,
    ) -> Result<()> {
        let updated_at = Utc::now().to_rfc3339();
        let env = self.append_event(
            project_id,
            V2Event::CardUpdated {
                id: id.to_string(),
                mailbox_folder,
                status,
                is_read,
                is_flagged,
                remind_at,
                summary_json,
                payload_json,
                updated_at,
            },
        )?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn list_runs(&self, campaign_id: Option<&str>, project_id: Option<&str>) -> Result<Vec<RunRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        let mut sql = String::from(
            "SELECT id, campaign_id, project_id, bot_id, parent_id, group_id, workstream_id,
                    depends_json, is_critical_path, mode, role, entry_point, difficulty,
                    model, model_family, copilot_session_id, skill, worktree_path, precedent_id,
                    lifecycle, kripke, friction_score, handoff_json, milestones_json,
                    unchecked_paths_json, created_at, sealed_at
             FROM v2_runs WHERE 1=1",
        );
        let mut params_vec: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(cid) = campaign_id {
            sql.push_str(" AND campaign_id = ?");
            params_vec.push(cid.to_string().into());
        }
        if let Some(pid) = project_id {
            sql.push_str(" AND project_id = ?");
            params_vec.push(pid.to_string().into());
        }
        sql.push_str(" ORDER BY created_at DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params_vec), map_run_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_run(&self, id: &str) -> Result<Option<RunRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, campaign_id, project_id, bot_id, parent_id, group_id, workstream_id,
                    depends_json, is_critical_path, mode, role, entry_point, difficulty,
                    model, model_family, copilot_session_id, skill, worktree_path, precedent_id,
                    lifecycle, kripke, friction_score, handoff_json, milestones_json,
                    unchecked_paths_json, created_at, sealed_at
             FROM v2_runs WHERE id = ?",
        )?;
        let mut rows = stmt.query_map([id], map_run_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    pub fn list_notes(&self, scope: Option<&str>, kind: Option<&str>, active_only: bool) -> Result<Vec<NoteRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        let mut sql = String::from(
            "SELECT id, scope, run_id, kind, subject, body, meta_json, disposition, kripke,
                    valid_to, superseded_by, expires_at, decay, pinned, cluster_key, source_event_id, created_at
             FROM v2_notes WHERE 1=1",
        );
        let mut params_vec: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(s) = scope {
            sql.push_str(" AND scope = ?");
            params_vec.push(s.to_string().into());
        }
        if let Some(k) = kind {
            sql.push_str(" AND kind = ?");
            params_vec.push(k.to_string().into());
        }
        if active_only {
            sql.push_str(" AND disposition = 'active' AND valid_to IS NULL");
        }
        sql.push_str(" ORDER BY pinned DESC, decay DESC, created_at DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params_vec), map_note_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    #[cfg(test)]
    pub fn search_notes_fts(&self, query: &str, limit: usize) -> Result<Vec<NoteRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT n.id, n.scope, n.run_id, n.kind, n.subject, n.body, n.meta_json, n.disposition, n.kripke,
                    n.valid_to, n.superseded_by, n.expires_at, n.decay, n.pinned, n.cluster_key, n.source_event_id, n.created_at
             FROM notes_fts f
             JOIN v2_notes n ON n.id = f.id
             WHERE notes_fts MATCH ?
             ORDER BY n.pinned DESC, n.decay DESC
             LIMIT ?",
        )?;
        let rows = stmt.query_map(params![query, limit as i64], map_note_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn list_cards(&self, folder: Option<&str>, flagged_only: bool) -> Result<Vec<CardRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        let mut sql = String::from(
            "SELECT id, campaign_id, project_id, run_id, mailbox_folder, card_type, severity,
                    title, summary_json, payload_json, kripke, danger_flags_json, action_hash,
                    is_read, is_flagged, remind_at, status, created_at, updated_at
             FROM v2_cards WHERE 1=1",
        );
        let mut params_vec: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(f) = folder {
            sql.push_str(" AND mailbox_folder = ?");
            params_vec.push(f.to_string().into());
        }
        if flagged_only {
            sql.push_str(" AND is_flagged = 1");
        }
        sql.push_str(" ORDER BY is_flagged DESC, updated_at DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params_vec), map_card_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_card(&self, id: &str) -> Result<Option<CardRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca.db lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, campaign_id, project_id, run_id, mailbox_folder, card_type, severity,
                    title, summary_json, payload_json, kripke, danger_flags_json, action_hash,
                    is_read, is_flagged, remind_at, status, created_at, updated_at
             FROM v2_cards WHERE id = ?",
        )?;
        let mut rows = stmt.query_map([id], map_card_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    pub fn rebuild_from_jsonl(&self) -> Result<RebuildReport> {
        rebuild_db(&self.data_dir)
    }

    pub fn table_counts(&self) -> Result<(usize, usize, usize)> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        let runs: i64 = conn.query_row("SELECT COUNT(*) FROM v2_runs", [], |r| r.get(0))?;
        let notes: i64 = conn.query_row("SELECT COUNT(*) FROM v2_notes", [], |r| r.get(0))?;
        let cards: i64 = conn.query_row("SELECT COUNT(*) FROM v2_cards", [], |r| r.get(0))?;
        Ok((runs as usize, notes as usize, cards as usize))
    }

    pub fn upsert_mind_tree(&self, tree: &MindTreeRow) -> Result<()> {
        let env = self.append_event(
            &tree.project_id,
            V2Event::MindTreeUpserted { tree: tree.clone() },
        )?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn archive_mind_tree(&self, project_id: &str, tree_id: &str, archived: bool) -> Result<()> {
        let status = if archived { "archived" } else { "active" }.to_string();
        let updated_at = Utc::now().to_rfc3339();
        let env = self.append_event(
            project_id,
            V2Event::MindTreeArchived {
                id: tree_id.to_string(),
                status,
                updated_at,
            },
        )?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn upsert_mind_node(&self, project_id: &str, node: &MindNodeRow) -> Result<()> {
        let env = self.append_event(
            project_id,
            V2Event::MindNodeUpserted { node: node.clone() },
        )?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn delete_mind_nodes(&self, project_id: &str, tree_id: &str, node_ids: &[String]) -> Result<()> {
        let env = self.append_event(
            project_id,
            V2Event::MindNodeDeleted {
                tree_id: tree_id.to_string(),
                node_ids: node_ids.to_vec(),
            },
        )?;
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        apply_event(&conn, &env.event)?;
        Ok(())
    }

    pub fn list_mind_trees(&self, project_id: Option<&str>, include_archived: bool) -> Result<Vec<MindTreeRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        let mut sql = String::from(
            "SELECT id, project_id, campaign_id, title, root_node_id, main_plan_md,
                    main_plan_summary, main_session_id, status, created_at, updated_at
             FROM v2_mind_trees WHERE 1=1",
        );
        let mut params_vec: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(pid) = project_id {
            sql.push_str(" AND project_id = ?");
            params_vec.push(pid.to_string().into());
        }
        if !include_archived {
            sql.push_str(" AND status = 'active'");
        }
        sql.push_str(" ORDER BY updated_at DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params_vec), map_mind_tree_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn get_mind_tree(&self, tree_id: &str) -> Result<Option<MindTreeRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, campaign_id, title, root_node_id, main_plan_md,
                    main_plan_summary, main_session_id, status, created_at, updated_at
             FROM v2_mind_trees WHERE id = ?",
        )?;
        let mut rows = stmt.query_map([tree_id], map_mind_tree_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    pub fn list_mind_nodes(&self, tree_id: &str) -> Result<Vec<MindNodeRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, tree_id, parent_id, sort_order, role, status, title, prompt,
                    bot_id, difficulty, conclusion, conclusion_edited_by_user,
                    pending_auto_conclusion, reject_reason, ref_node_ids_json,
                    run_id, card_id, session_id, worktree_id, dispatch_count,
                    created_at, updated_at
             FROM v2_mind_nodes
             WHERE tree_id = ?
             ORDER BY sort_order ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([tree_id], map_mind_node_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn find_mind_node_by_run_or_card(&self, run_id: Option<&str>, card_id: Option<&str>) -> Result<Option<MindNodeRow>> {
        let conn = self.conn.lock().map_err(|_| anyhow!("orca-core.db lock poisoned"))?;
        if let Some(cid) = card_id.filter(|s| !s.is_empty()) {
            let mut stmt = conn.prepare(
                "SELECT id, tree_id, parent_id, sort_order, role, status, title, prompt,
                        bot_id, difficulty, conclusion, conclusion_edited_by_user,
                        pending_auto_conclusion, reject_reason, ref_node_ids_json,
                        run_id, card_id, session_id, worktree_id, dispatch_count,
                        created_at, updated_at
                 FROM v2_mind_nodes WHERE card_id = ? ORDER BY updated_at DESC LIMIT 1",
            )?;
            let mut rows = stmt.query_map([cid], map_mind_node_row)?;
            if let Some(r) = rows.next() {
                return Ok(Some(r?));
            }
        }
        if let Some(rid) = run_id.filter(|s| !s.is_empty()) {
            let mut stmt = conn.prepare(
                "SELECT id, tree_id, parent_id, sort_order, role, status, title, prompt,
                        bot_id, difficulty, conclusion, conclusion_edited_by_user,
                        pending_auto_conclusion, reject_reason, ref_node_ids_json,
                        run_id, card_id, session_id, worktree_id, dispatch_count,
                        created_at, updated_at
                 FROM v2_mind_nodes WHERE run_id = ? ORDER BY updated_at DESC LIMIT 1",
            )?;
            let mut rows = stmt.query_map([rid], map_mind_node_row)?;
            if let Some(r) = rows.next() {
                return Ok(Some(r?));
            }
        }
        Ok(None)
    }
}

/// One-time idempotent migration copying legacy `orca.db` (`runs`/`notes`/`cards`) into
/// `orca-core.db` (`v2_runs`/`v2_notes`/`v2_cards`), then renaming `orca.db` to `.migrated.bak`.
fn migrate_legacy_orca_db_if_needed(conn: &Connection, data_dir: &Path) -> Result<()> {
    let legacy_path = data_dir.join(LEGACY_V2_DB_FILENAME);
    if !legacy_path.is_file() {
        return Ok(());
    }
    let existing_runs: i64 = conn.query_row("SELECT COUNT(*) FROM v2_runs", [], |r| r.get(0))?;
    let existing_notes: i64 = conn.query_row("SELECT COUNT(*) FROM v2_notes", [], |r| r.get(0))?;
    let existing_cards: i64 = conn.query_row("SELECT COUNT(*) FROM v2_cards", [], |r| r.get(0))?;
    if existing_runs > 0 || existing_notes > 0 || existing_cards > 0 {
        return Ok(());
    }

    conn.execute(
        "ATTACH DATABASE ?1 AS legacy_v2",
        [legacy_path.to_string_lossy().as_ref()],
    )?;
    let migrate_res = (|| -> Result<()> {
        let has_table = |name: &str| -> bool {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM legacy_v2.sqlite_master WHERE type='table' AND name=?1)",
                [name],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
                != 0
        };
        let tx = conn.unchecked_transaction()?;
        if has_table("runs") {
            tx.execute_batch("INSERT OR IGNORE INTO v2_runs SELECT * FROM legacy_v2.runs;")?;
        }
        if has_table("notes") {
            tx.execute_batch("INSERT OR IGNORE INTO v2_notes SELECT * FROM legacy_v2.notes;")?;
            tx.execute_batch(
                "DELETE FROM notes_fts;
                 INSERT INTO notes_fts (id, scope, subject, body)
                 SELECT id, scope, subject, body FROM v2_notes;",
            )?;
        }
        if has_table("cards") {
            tx.execute_batch("INSERT OR IGNORE INTO v2_cards SELECT * FROM legacy_v2.cards;")?;
        }
        tx.commit()?;
        Ok(())
    })();
    let _ = conn.execute("DETACH DATABASE legacy_v2", []);
    migrate_res?;

    let _ = fs::remove_file(data_dir.join(format!("{LEGACY_V2_DB_FILENAME}-wal")));
    let _ = fs::remove_file(data_dir.join(format!("{LEGACY_V2_DB_FILENAME}-shm")));
    let bak_path = data_dir.join(format!("{LEGACY_V2_DB_FILENAME}.migrated.bak"));
    if bak_path.exists() {
        let _ = fs::remove_file(&bak_path);
    }
    fs::rename(&legacy_path, &bak_path)?;
    Ok(())
}

/// Deterministic crash-recovery rebuild: replays `projects/*/events.jsonl` in place into
/// `v2_runs`, `v2_notes`, and `v2_cards` inside `orca-core.db` without deleting `orca-core.db`.
pub fn rebuild_db(data_dir: &Path) -> Result<RebuildReport> {
    fs::create_dir_all(data_dir)?;
    let projects_dir = data_dir.join("projects");
    let mut envelopes: Vec<V2EventEnvelope> = Vec::new();
    if projects_dir.is_dir() {
        for entry in fs::read_dir(&projects_dir)? {
            let entry = entry?;
            let path = entry.path().join("events.jsonl");
            if !path.is_file() {
                continue;
            }
            let file = fs::File::open(&path)?;
            for line in BufReader::new(file).lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                let env: V2EventEnvelope = serde_json::from_str(&line)
                    .with_context(|| format!("failed to parse event in {}", path.display()))?;
                envelopes.push(env);
            }
        }
    }
    envelopes.sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then(a.seq.cmp(&b.seq)));

    let db_path = data_dir.join(V2_DB_FILENAME);
    let conn = open_configured_db(&db_path)?;
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "DELETE FROM v2_mind_nodes;
         DELETE FROM v2_mind_trees;
         DELETE FROM v2_cards;
         DELETE FROM notes_fts;
         DELETE FROM v2_notes;
         DELETE FROM v2_runs;",
    )?;
    let events_replayed = envelopes.len();
    for env in &envelopes {
        apply_event(&tx, &env.event)?;
    }
    tx.commit()?;

    let runs_count: i64 = conn.query_row("SELECT COUNT(*) FROM v2_runs", [], |r| r.get(0))?;
    let notes_count: i64 = conn.query_row("SELECT COUNT(*) FROM v2_notes", [], |r| r.get(0))?;
    let cards_count: i64 = conn.query_row("SELECT COUNT(*) FROM v2_cards", [], |r| r.get(0))?;
    let mind_trees_count: i64 = conn.query_row("SELECT COUNT(*) FROM v2_mind_trees", [], |r| r.get(0))?;
    let mind_nodes_count: i64 = conn.query_row("SELECT COUNT(*) FROM v2_mind_nodes", [], |r| r.get(0))?;

    Ok(RebuildReport {
        events_replayed,
        runs_count: runs_count as usize,
        notes_count: notes_count as usize,
        cards_count: cards_count as usize,
        mind_trees_count: mind_trees_count as usize,
        mind_nodes_count: mind_nodes_count as usize,
        db_path: db_path.to_string_lossy().to_string(),
    })
}

fn open_configured_db(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;",
    )?;
    conn.execute_batch(V2_SCHEMA_SQL)?;
    Ok(conn)
}

fn next_seq(path: &Path) -> Result<u64> {
    if !path.exists() {
        return Ok(1);
    }
    let file = fs::File::open(path)?;
    let mut last_seq = 0u64;
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(&line) {
            if let Some(s) = val.get("seq").and_then(|v| v.as_u64()) {
                last_seq = last_seq.max(s);
            }
        }
    }
    Ok(last_seq + 1)
}

fn sanitize_path_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

fn apply_event(conn: &Connection, event: &V2Event) -> Result<()> {
    match event {
        V2Event::RunUpserted { run } => {
            conn.execute(
                "INSERT INTO v2_runs (
                    id, campaign_id, project_id, bot_id, parent_id, group_id, workstream_id,
                    depends_json, is_critical_path, mode, role, entry_point, difficulty,
                    model, model_family, copilot_session_id, skill, worktree_path, precedent_id,
                    lifecycle, kripke, friction_score, handoff_json, milestones_json,
                    unchecked_paths_json, created_at, sealed_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17, ?18, ?19,
                    ?20, ?21, ?22, ?23, ?24,
                    ?25, ?26, ?27
                )
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    campaign_id = excluded.campaign_id,
                    bot_id = excluded.bot_id,
                    parent_id = excluded.parent_id,
                    group_id = excluded.group_id,
                    workstream_id = excluded.workstream_id,
                    depends_json = excluded.depends_json,
                    is_critical_path = excluded.is_critical_path,
                    mode = excluded.mode,
                    role = excluded.role,
                    difficulty = excluded.difficulty,
                    model = excluded.model,
                    model_family = excluded.model_family,
                    copilot_session_id = excluded.copilot_session_id,
                    skill = excluded.skill,
                    worktree_path = excluded.worktree_path,
                    precedent_id = excluded.precedent_id,
                    lifecycle = excluded.lifecycle,
                    kripke = excluded.kripke,
                    friction_score = excluded.friction_score,
                    handoff_json = excluded.handoff_json,
                    milestones_json = excluded.milestones_json,
                    unchecked_paths_json = excluded.unchecked_paths_json,
                    sealed_at = excluded.sealed_at",
                params![
                    run.id, run.campaign_id, run.project_id, run.bot_id, run.parent_id,
                    run.group_id, run.workstream_id, run.depends_json, run.is_critical_path,
                    run.mode, run.role, run.entry_point, run.difficulty, run.model,
                    run.model_family, run.copilot_session_id, run.skill, run.worktree_path,
                    run.precedent_id, run.lifecycle, run.kripke, run.friction_score,
                    run.handoff_json, run.milestones_json, run.unchecked_paths_json,
                    run.created_at, run.sealed_at
                ],
            )?;
        }
        V2Event::RunSealed {
            id,
            lifecycle,
            kripke,
            sealed_at,
        } => {
            conn.execute(
                "UPDATE v2_runs SET lifecycle = ?1, kripke = ?2, sealed_at = ?3 WHERE id = ?4",
                params![lifecycle, kripke, sealed_at, id],
            )?;
        }
        V2Event::NoteUpserted { note } | V2Event::PrecedentCreated { note } => {
            conn.execute(
                "INSERT INTO v2_notes (
                    id, scope, run_id, kind, subject, body, meta_json, disposition, kripke,
                    valid_to, superseded_by, expires_at, decay, pinned, cluster_key, source_event_id, created_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                    ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17
                )
                ON CONFLICT(id) DO UPDATE SET
                    scope = excluded.scope,
                    run_id = excluded.run_id,
                    kind = excluded.kind,
                    subject = excluded.subject,
                    body = excluded.body,
                    meta_json = excluded.meta_json,
                    disposition = excluded.disposition,
                    kripke = excluded.kripke,
                    valid_to = excluded.valid_to,
                    superseded_by = excluded.superseded_by,
                    expires_at = excluded.expires_at,
                    decay = excluded.decay,
                    pinned = excluded.pinned,
                    cluster_key = excluded.cluster_key",
                params![
                    note.id, note.scope, note.run_id, note.kind, note.subject, note.body,
                    note.meta_json, note.disposition, note.kripke, note.valid_to,
                    note.superseded_by, note.expires_at, note.decay, note.pinned,
                    note.cluster_key, note.source_event_id, note.created_at
                ],
            )?;
            conn.execute("DELETE FROM notes_fts WHERE id = ?1", params![note.id])?;
            conn.execute(
                "INSERT INTO notes_fts (id, scope, subject, body) VALUES (?1, ?2, ?3, ?4)",
                params![note.id, note.scope, note.subject, note.body],
            )?;
        }
        V2Event::NoteSuperseded {
            id,
            valid_to,
            superseded_by,
        } => {
            conn.execute(
                "UPDATE v2_notes SET valid_to = ?1, superseded_by = ?2 WHERE id = ?3",
                params![valid_to, superseded_by, id],
            )?;
        }
        V2Event::NoteDecayed { id, decay } => {
            conn.execute(
                "UPDATE v2_notes SET decay = ?1 WHERE id = ?2 AND pinned = 0",
                params![decay, id],
            )?;
        }
        V2Event::PrecedentRevoked { id, valid_to } => {
            conn.execute(
                "UPDATE v2_notes SET valid_to = ?1, disposition = 'rejected' WHERE id = ?2",
                params![valid_to, id],
            )?;
        }
        V2Event::CardUpserted { card } => {
            conn.execute(
                "INSERT INTO v2_cards (
                    id, campaign_id, project_id, run_id, mailbox_folder, card_type, severity,
                    title, summary_json, payload_json, kripke, danger_flags_json, action_hash,
                    is_read, is_flagged, remind_at, status, created_at, updated_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17, ?18, ?19
                )
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    mailbox_folder = excluded.mailbox_folder,
                    card_type = excluded.card_type,
                    severity = excluded.severity,
                    title = excluded.title,
                    summary_json = excluded.summary_json,
                    payload_json = excluded.payload_json,
                    kripke = excluded.kripke,
                    danger_flags_json = excluded.danger_flags_json,
                    action_hash = excluded.action_hash,
                    is_read = excluded.is_read,
                    is_flagged = excluded.is_flagged,
                    remind_at = excluded.remind_at,
                    status = excluded.status,
                    updated_at = excluded.updated_at",
                params![
                    card.id, card.campaign_id, card.project_id, card.run_id,
                    card.mailbox_folder, card.card_type, card.severity, card.title,
                    card.summary_json, card.payload_json, card.kripke,
                    card.danger_flags_json, card.action_hash, card.is_read,
                    card.is_flagged, card.remind_at, card.status, card.created_at,
                    card.updated_at
                ],
            )?;
        }
        V2Event::CardUpdated {
            id,
            mailbox_folder,
            status,
            is_read,
            is_flagged,
            remind_at,
            summary_json,
            payload_json,
            updated_at,
        } => {
            if let Some(v) = mailbox_folder {
                conn.execute("UPDATE v2_cards SET mailbox_folder = ?1, updated_at = ?2 WHERE id = ?3", params![v, updated_at, id])?;
            }
            if let Some(v) = status {
                conn.execute("UPDATE v2_cards SET status = ?1, updated_at = ?2 WHERE id = ?3", params![v, updated_at, id])?;
            }
            if let Some(v) = is_read {
                conn.execute("UPDATE v2_cards SET is_read = ?1, updated_at = ?2 WHERE id = ?3", params![v, updated_at, id])?;
            }
            if let Some(v) = is_flagged {
                conn.execute("UPDATE v2_cards SET is_flagged = ?1, updated_at = ?2 WHERE id = ?3", params![v, updated_at, id])?;
            }
            if let Some(v) = remind_at {
                conn.execute("UPDATE v2_cards SET remind_at = ?1, updated_at = ?2 WHERE id = ?3", params![v, updated_at, id])?;
            }
            if let Some(v) = summary_json {
                conn.execute("UPDATE v2_cards SET summary_json = ?1, updated_at = ?2 WHERE id = ?3", params![v, updated_at, id])?;
            }
            if let Some(v) = payload_json {
                conn.execute("UPDATE v2_cards SET payload_json = ?1, updated_at = ?2 WHERE id = ?3", params![v, updated_at, id])?;
            }
        }
        V2Event::MindTreeUpserted { tree } => {
            conn.execute(
                "INSERT INTO v2_mind_trees (
                    id, project_id, campaign_id, title, root_node_id, main_plan_md,
                    main_plan_summary, main_session_id, status, created_at, updated_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11
                )
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    campaign_id = excluded.campaign_id,
                    title = excluded.title,
                    root_node_id = excluded.root_node_id,
                    main_plan_md = excluded.main_plan_md,
                    main_plan_summary = excluded.main_plan_summary,
                    main_session_id = excluded.main_session_id,
                    status = excluded.status,
                    updated_at = excluded.updated_at",
                params![
                    tree.id, tree.project_id, tree.campaign_id, tree.title,
                    tree.root_node_id, tree.main_plan_md, tree.main_plan_summary,
                    tree.main_session_id, tree.status, tree.created_at, tree.updated_at
                ],
            )?;
        }
        V2Event::MindTreeArchived {
            id,
            status,
            updated_at,
        } => {
            conn.execute(
                "UPDATE v2_mind_trees SET status = ?1, updated_at = ?2 WHERE id = ?3",
                params![status, updated_at, id],
            )?;
        }
        V2Event::MindNodeUpserted { node } => {
            conn.execute(
                "INSERT INTO v2_mind_nodes (
                    id, tree_id, parent_id, sort_order, role, status, title, prompt,
                    bot_id, difficulty, conclusion, conclusion_edited_by_user,
                    pending_auto_conclusion, reject_reason, ref_node_ids_json,
                    run_id, card_id, session_id, worktree_id, dispatch_count,
                    created_at, updated_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                    ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15,
                    ?16, ?17, ?18, ?19, ?20,
                    ?21, ?22
                )
                ON CONFLICT(id) DO UPDATE SET
                    tree_id = excluded.tree_id,
                    parent_id = excluded.parent_id,
                    sort_order = excluded.sort_order,
                    role = excluded.role,
                    status = excluded.status,
                    title = excluded.title,
                    prompt = excluded.prompt,
                    bot_id = excluded.bot_id,
                    difficulty = excluded.difficulty,
                    conclusion = excluded.conclusion,
                    conclusion_edited_by_user = excluded.conclusion_edited_by_user,
                    pending_auto_conclusion = excluded.pending_auto_conclusion,
                    reject_reason = excluded.reject_reason,
                    ref_node_ids_json = excluded.ref_node_ids_json,
                    run_id = excluded.run_id,
                    card_id = excluded.card_id,
                    session_id = excluded.session_id,
                    worktree_id = excluded.worktree_id,
                    dispatch_count = excluded.dispatch_count,
                    updated_at = excluded.updated_at",
                params![
                    node.id, node.tree_id, node.parent_id, node.sort_order,
                    node.role, node.status, node.title, node.prompt,
                    node.bot_id, node.difficulty, node.conclusion, node.conclusion_edited_by_user,
                    node.pending_auto_conclusion, node.reject_reason, node.ref_node_ids_json,
                    node.run_id, node.card_id, node.session_id, node.worktree_id, node.dispatch_count,
                    node.created_at, node.updated_at
                ],
            )?;
        }
        V2Event::MindNodeDeleted { tree_id, node_ids } => {
            for nid in node_ids {
                conn.execute(
                    "DELETE FROM v2_mind_nodes WHERE tree_id = ?1 AND id = ?2",
                    params![tree_id, nid],
                )?;
            }
        }
    }
    Ok(())
}

fn map_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: row.get(0)?,
        campaign_id: row.get(1)?,
        project_id: row.get(2)?,
        bot_id: row.get(3)?,
        parent_id: row.get(4)?,
        group_id: row.get(5)?,
        workstream_id: row.get(6)?,
        depends_json: row.get(7)?,
        is_critical_path: row.get(8)?,
        mode: row.get(9)?,
        role: row.get(10)?,
        entry_point: row.get(11)?,
        difficulty: row.get(12)?,
        model: row.get(13)?,
        model_family: row.get(14)?,
        copilot_session_id: row.get(15)?,
        skill: row.get(16)?,
        worktree_path: row.get(17)?,
        precedent_id: row.get(18)?,
        lifecycle: row.get(19)?,
        kripke: row.get(20)?,
        friction_score: row.get(21)?,
        handoff_json: row.get(22)?,
        milestones_json: row.get(23)?,
        unchecked_paths_json: row.get(24)?,
        created_at: row.get(25)?,
        sealed_at: row.get(26)?,
    })
}

fn map_note_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteRow> {
    Ok(NoteRow {
        id: row.get(0)?,
        scope: row.get(1)?,
        run_id: row.get(2)?,
        kind: row.get(3)?,
        subject: row.get(4)?,
        body: row.get(5)?,
        meta_json: row.get(6)?,
        disposition: row.get(7)?,
        kripke: row.get(8)?,
        valid_to: row.get(9)?,
        superseded_by: row.get(10)?,
        expires_at: row.get(11)?,
        decay: row.get(12)?,
        pinned: row.get(13)?,
        cluster_key: row.get(14)?,
        source_event_id: row.get(15)?,
        created_at: row.get(16)?,
    })
}

fn map_card_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CardRow> {
    Ok(CardRow {
        id: row.get(0)?,
        campaign_id: row.get(1)?,
        project_id: row.get(2)?,
        run_id: row.get(3)?,
        mailbox_folder: row.get(4)?,
        card_type: row.get(5)?,
        severity: row.get(6)?,
        title: row.get(7)?,
        summary_json: row.get(8)?,
        payload_json: row.get(9)?,
        kripke: row.get(10)?,
        danger_flags_json: row.get(11)?,
        action_hash: row.get(12)?,
        is_read: row.get(13)?,
        is_flagged: row.get(14)?,
        remind_at: row.get(15)?,
        status: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
    })
}

fn map_mind_tree_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MindTreeRow> {
    Ok(MindTreeRow {
        id: row.get(0)?,
        project_id: row.get(1)?,
        campaign_id: row.get(2)?,
        title: row.get(3)?,
        root_node_id: row.get(4)?,
        main_plan_md: row.get(5)?,
        main_plan_summary: row.get(6)?,
        main_session_id: row.get(7)?,
        status: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn map_mind_node_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MindNodeRow> {
    Ok(MindNodeRow {
        id: row.get(0)?,
        tree_id: row.get(1)?,
        parent_id: row.get(2)?,
        sort_order: row.get(3)?,
        role: row.get(4)?,
        status: row.get(5)?,
        title: row.get(6)?,
        prompt: row.get(7)?,
        bot_id: row.get(8)?,
        difficulty: row.get(9)?,
        conclusion: row.get(10)?,
        conclusion_edited_by_user: row.get(11)?,
        pending_auto_conclusion: row.get(12)?,
        reject_reason: row.get(13)?,
        ref_node_ids_json: row.get(14)?,
        run_id: row.get(15)?,
        card_id: row.get(16)?,
        session_id: row.get(17)?,
        worktree_id: row.get(18)?,
        dispatch_count: row.get(19)?,
        created_at: row.get(20)?,
        updated_at: row.get(21)?,
    })
}

pub fn infer_family_str(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("claude") || m.contains("anthropic") || m.contains("haiku") || m.contains("sonnet") || m.contains("opus") {
        "anthropic"
    } else if m.contains("gpt") || m.contains("codex") || m.contains("openai") || m.contains("/o1") || m.contains("/o3") || m.contains("/o4") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") {
        "openai"
    } else if m.contains("gemini") || m.contains("google") {
        "google"
    } else if m.contains("deepseek") {
        "deepseek"
    } else if m.contains("minimax") {
        "minimax"
    } else if m.contains("kimi") {
        "kimi"
    } else if m.contains("hunyuan") || m.contains("/hy") || m.starts_with("hy") && m.chars().nth(2).is_some_and(|c| c.is_ascii_digit()) {
        "hunyuan"
    } else {
        "local"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_run(id: &str, project_id: &str) -> RunRow {
        RunRow {
            id: id.into(),
            campaign_id: Some("camp-1".into()),
            project_id: project_id.into(),
            bot_id: Some("lead".into()),
            parent_id: None,
            group_id: "grp-1".into(),
            workstream_id: "ws:chat:1".into(),
            depends_json: "[]".into(),
            is_critical_path: 1,
            mode: "linear".into(),
            role: "worker".into(),
            entry_point: "chat".into(),
            difficulty: "medium".into(),
            model: Some("claude-sonnet-4.5".into()),
            model_family: Some("anthropic".into()),
            copilot_session_id: None,
            skill: None,
            worktree_path: None,
            precedent_id: None,
            lifecycle: "staged".into(),
            kripke: "true".into(),
            friction_score: 0.0,
            handoff_json: r#"{"version":1,"goal":"test"}"#.into(),
            milestones_json: "[]".into(),
            unchecked_paths_json: "[]".into(),
            created_at: "2026-12-27T00:00:00Z".into(),
            sealed_at: None,
        }
    }

    #[test]
    fn crash_recovery_rebuilds_all_three_tables_from_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let store = V2Store::open(dir.path()).unwrap();
        let run = sample_run("run-1", "proj-a");
        store.upsert_run(&run).unwrap();
        store
            .upsert_note(
                "proj-a",
                &NoteRow {
                    id: "note-1".into(),
                    scope: "project:proj-a".into(),
                    run_id: Some("run-1".into()),
                    kind: "fact".into(),
                    subject: "auth boundary".into(),
                    body: "uses JWT validation".into(),
                    meta_json: "{}".into(),
                    disposition: "active".into(),
                    kripke: "true".into(),
                    valid_to: None,
                    superseded_by: None,
                    expires_at: None,
                    decay: 1.0,
                    pinned: 1,
                    cluster_key: None,
                    source_event_id: "ev-1".into(),
                    created_at: "2026-12-27T00:00:01Z".into(),
                },
            )
            .unwrap();
        store
            .upsert_card(&CardRow {
                id: "card-1".into(),
                campaign_id: Some("camp-1".into()),
                project_id: "proj-a".into(),
                run_id: Some("run-1".into()),
                mailbox_folder: "inbox".into(),
                card_type: "pilot_review".into(),
                severity: "blue".into(),
                title: "Pilot #1 ready".into(),
                summary_json: "{}".into(),
                payload_json: "{}".into(),
                kripke: "true".into(),
                danger_flags_json: "[]".into(),
                action_hash: None,
                is_read: 0,
                is_flagged: 0,
                remind_at: None,
                status: "inbox".into(),
                created_at: "2026-12-27T00:00:02Z".into(),
                updated_at: "2026-12-27T00:00:02Z".into(),
            })
            .unwrap();

        // Simulate crash deleting SQLite DB + sidecars.
        let db_path = dir.path().join(V2_DB_FILENAME);
        drop(store);
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(dir.path().join(format!("{V2_DB_FILENAME}-wal")));
        let _ = fs::remove_file(dir.path().join(format!("{V2_DB_FILENAME}-shm")));

        let report = rebuild_db(dir.path()).unwrap();
        assert_eq!(report.runs_count, 1);
        assert_eq!(report.notes_count, 1);
        assert_eq!(report.cards_count, 1);

        let reopened = V2Store::open(dir.path()).unwrap();
        let fts = reopened.search_notes_fts("JWT", 5).unwrap();
        assert_eq!(fts.len(), 1);
        assert_eq!(fts[0].id, "note-1");
    }

    #[test]
    fn card_summary_enforces_limits_and_ungrounded_lock() {
        let s = CardSummary {
            mailbox_folder: "inbox".into(),
            card_type: "review_verdict".into(),
            severity: "yellow".into(),
            header: CardHeader {
                title: "x".repeat(120),
                breadcrumb: "C > P > R".into(),
                executor_model: "claude-sonnet-4.5".into(),
                reviewer_model: Some("gpt-5-codex".into()),
                difficulty: "medium".into(),
            },
            ten_second_box: TenSecondBox {
                done: "d".repeat(280),
                proof: "p".repeat(260),
                unproven: vec![],
                silent_decisions: vec!["a".into(), "b".into(), "c".into(), "d".into()],
            },
            gates: CardGates {
                kripke: "ungrounded".into(),
                danger_flags: vec!["assertion_count_dropped: -1".into()],
                unchecked_paths: vec![],
                can_quick_approve: true,
            },
            compressed_milestones: vec![],
            attachments: CardAttachments::default(),
            actions: vec!["reject".into()],
        }
        .normalize();

        assert!(s.header.title.chars().count() <= 72);
        assert!(s.ten_second_box.done.chars().count() <= 240);
        assert!(s.ten_second_box.proof.chars().count() <= 200);
        assert_eq!(s.ten_second_box.unproven, vec!["none"]);
        assert_eq!(s.ten_second_box.silent_decisions.len(), 3);
        assert!(!s.gates.can_quick_approve);

        // Failed runs (kripke = "false") must also lock out quick approve.
        let mut failed = s;
        failed.gates.kripke = "false".into();
        failed.gates.danger_flags = vec![];
        failed.gates.can_quick_approve = true;
        let failed = failed.normalize();
        assert!(!failed.gates.can_quick_approve);
    }

    #[test]
    fn rebuild_db_preserves_core_db_tables_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let core_db_path = dir.path().join(V2_DB_FILENAME);
        let core_db = orca_storage::CoreDb::open(&core_db_path).unwrap();
        core_db
            .upsert_project(&orca_protocol::ProjectRecord {
                id: "proj-keep".into(),
                name: "keep-me".into(),
                root_path: dir.path().to_string_lossy().to_string(),
                config: orca_protocol::ProjectConfig::default(),
                updated_at: 1,
            })
            .unwrap();
        drop(core_db);

        let store = V2Store::open(dir.path()).unwrap();
        let now = Utc::now().to_rfc3339();
        store
            .upsert_card(&CardRow {
                id: "card-v2".into(),
                campaign_id: None,
                project_id: "proj-keep".into(),
                run_id: None,
                mailbox_folder: "inbox".into(),
                card_type: "review_verdict".into(),
                severity: "green".into(),
                title: "Rebuild me".into(),
                summary_json: "{}".into(),
                payload_json: "{}".into(),
                kripke: "true".into(),
                danger_flags_json: "[]".into(),
                action_hash: None,
                is_read: 0,
                is_flagged: 0,
                remind_at: None,
                status: "inbox".into(),
                created_at: now.clone(),
                updated_at: now,
            })
            .unwrap();
        drop(store);

        let report = rebuild_db(dir.path()).unwrap();
        assert_eq!(report.cards_count, 1);
        assert!(report.db_path.ends_with(V2_DB_FILENAME));

        let core_after = orca_storage::CoreDb::open(&core_db_path).unwrap();
        assert!(core_after.get_project("proj-keep").unwrap().is_some());
    }

    #[test]
    fn migrates_legacy_orca_db_into_orca_core_db_and_backs_up() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_path = dir.path().join(LEGACY_V2_DB_FILENAME);
        let legacy_conn = Connection::open(&legacy_path).unwrap();
        legacy_conn
            .execute_batch(
                "CREATE TABLE runs (id TEXT PRIMARY KEY, campaign_id TEXT, project_id TEXT NOT NULL, bot_id TEXT, parent_id TEXT, group_id TEXT NOT NULL, workstream_id TEXT NOT NULL, depends_json TEXT NOT NULL, is_critical_path INTEGER NOT NULL, mode TEXT NOT NULL, role TEXT NOT NULL, entry_point TEXT NOT NULL, difficulty TEXT NOT NULL, model TEXT, model_family TEXT, copilot_session_id TEXT, skill TEXT, worktree_path TEXT, precedent_id TEXT, lifecycle TEXT NOT NULL, kripke TEXT NOT NULL, friction_score REAL NOT NULL, handoff_json TEXT NOT NULL, milestones_json TEXT NOT NULL, unchecked_paths_json TEXT NOT NULL, created_at TEXT NOT NULL, sealed_at TEXT);
                 CREATE TABLE notes (id TEXT PRIMARY KEY, scope TEXT NOT NULL, run_id TEXT, kind TEXT NOT NULL, subject TEXT NOT NULL, body TEXT NOT NULL, meta_json TEXT NOT NULL, disposition TEXT NOT NULL, kripke TEXT NOT NULL, valid_to TEXT, superseded_by TEXT, expires_at TEXT, decay REAL NOT NULL, pinned INTEGER NOT NULL, cluster_key TEXT, source_event_id TEXT NOT NULL, created_at TEXT NOT NULL);
                 CREATE TABLE cards (id TEXT PRIMARY KEY, campaign_id TEXT, project_id TEXT NOT NULL, run_id TEXT, mailbox_folder TEXT NOT NULL, card_type TEXT NOT NULL, severity TEXT NOT NULL, title TEXT NOT NULL, summary_json TEXT NOT NULL, payload_json TEXT NOT NULL, kripke TEXT NOT NULL, danger_flags_json TEXT NOT NULL, action_hash TEXT, is_read INTEGER NOT NULL, is_flagged INTEGER NOT NULL, remind_at TEXT, status TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
                 INSERT INTO runs VALUES ('r-leg', NULL, 'p1', 'lead', NULL, 'g1', 'w1', '[]', 0, 'linear', 'team_lead', 'chat', 'medium', NULL, NULL, NULL, NULL, NULL, NULL, 'sealed', 'true', 0.0, '{}', '[]', '[]', '2026-12-27T00:00:00Z', NULL);
                 INSERT INTO notes VALUES ('n-leg', 'p1', 'r-leg', 'fact', 'Legacy', 'Migrated note body', '{}', 'active', 'true', NULL, NULL, NULL, 1.0, 0, NULL, 'e1', '2026-12-27T00:00:00Z');
                 INSERT INTO cards VALUES ('c-leg', NULL, 'p1', 'r-leg', 'inbox', 'review_verdict', 'green', 'Migrated card', '{}', '{}', 'true', '[]', NULL, 0, 0, NULL, 'inbox', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z');",
            )
            .unwrap();
        drop(legacy_conn);

        let store = V2Store::open(dir.path()).unwrap();
        assert_eq!(store.table_counts().unwrap(), (1, 1, 1));
        assert!(store.get_run("r-leg").unwrap().is_some());
        assert!(store.get_card("c-leg").unwrap().is_some());
        assert_eq!(store.search_notes_fts("Migrated", 5).unwrap().len(), 1);
        assert!(!legacy_path.exists());
        assert!(dir.path().join(format!("{LEGACY_V2_DB_FILENAME}.migrated.bak")).is_file());
    }
}
