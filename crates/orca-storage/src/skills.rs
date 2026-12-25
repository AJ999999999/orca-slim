use crate::{CoreDb, StorageError, StorageResult};
use orca_protocol::validate_slug;
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};

pub const SKILLS_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS skill_registry (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL,
  traits_json TEXT NOT NULL DEFAULT '[]',
  bot_roles_json TEXT NOT NULL DEFAULT '[]',
  path_globs_json TEXT NOT NULL DEFAULT '[]',
  applies_when TEXT,
  failure_boundary TEXT,
  dir_path TEXT NOT NULL,
  skill_file TEXT NOT NULL,
  source TEXT NOT NULL DEFAULT 'global',
  status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active', 'candidate', 'retired')),
  manual_override INTEGER NOT NULL DEFAULT 0,
  assigned_count INTEGER NOT NULL DEFAULT 0,
  invoked_count INTEGER NOT NULL DEFAULT 0,
  helped_count INTEGER NOT NULL DEFAULT 0,
  harmed_count INTEGER NOT NULL DEFAULT 0,
  last_used_at INTEGER,
  content_sha256 TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_skill_registry_status ON skill_registry(status, updated_at DESC);

CREATE TABLE IF NOT EXISTS skill_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  skill_id TEXT NOT NULL REFERENCES skill_registry(id) ON DELETE CASCADE,
  work_item_id TEXT,
  bot_id TEXT,
  app_id TEXT,
  event TEXT NOT NULL CHECK(event IN ('assigned', 'invoked', 'helped', 'harmed')),
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_skill_events_work_item ON skill_events(work_item_id, event);
CREATE INDEX IF NOT EXISTS idx_skill_events_skill ON skill_events(skill_id, created_at DESC);
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub traits: Vec<String>,
    pub bot_roles: Vec<String>,
    pub path_globs: Vec<String>,
    pub applies_when: Option<String>,
    pub failure_boundary: Option<String>,
    pub dir_path: String,
    pub skill_file: String,
    pub source: String,
    pub status: String,
    pub manual_override: bool,
    pub assigned_count: i64,
    pub invoked_count: i64,
    pub helped_count: i64,
    pub harmed_count: i64,
    pub last_used_at: Option<i64>,
    pub content_sha256: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertSkillInput {
    pub id: String,
    pub name: String,
    pub description: String,
    pub traits: Vec<String>,
    pub bot_roles: Vec<String>,
    pub path_globs: Vec<String>,
    pub applies_when: Option<String>,
    pub failure_boundary: Option<String>,
    pub dir_path: String,
    pub skill_file: String,
    pub source: String,
    pub status: String,
    pub content_sha256: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillHealthAlert {
    pub skill_id: String,
    pub name: String,
    pub reason: String,
    pub assigned_count: i64,
    pub invoked_count: i64,
    pub helped_count: i64,
    pub harmed_count: i64,
}

const SKILL_COLS: &str = "id, name, description, traits_json, bot_roles_json, path_globs_json,
    applies_when, failure_boundary, dir_path, skill_file, source, status, manual_override,
    assigned_count, invoked_count, helped_count, harmed_count, last_used_at, content_sha256, updated_at";

fn map_skill_row(r: &Row<'_>) -> rusqlite::Result<SkillRecord> {
    let traits_s: String = r.get(3)?;
    let roles_s: String = r.get(4)?;
    let globs_s: String = r.get(5)?;
    let mo: i64 = r.get(12)?;
    Ok(SkillRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        traits: serde_json::from_str(&traits_s).unwrap_or_default(),
        bot_roles: serde_json::from_str(&roles_s).unwrap_or_default(),
        path_globs: serde_json::from_str(&globs_s).unwrap_or_default(),
        applies_when: r.get(6)?,
        failure_boundary: r.get(7)?,
        dir_path: r.get(8)?,
        skill_file: r.get(9)?,
        source: r.get(10)?,
        status: r.get(11)?,
        manual_override: mo != 0,
        assigned_count: r.get(13)?,
        invoked_count: r.get(14)?,
        helped_count: r.get(15)?,
        harmed_count: r.get(16)?,
        last_used_at: r.get(17)?,
        content_sha256: r.get(18)?,
        updated_at: r.get(19)?,
    })
}

impl CoreDb {
    /// Upserts skill metadata from filesystem sync while preserving runtime telemetry counters
    /// and never overwriting `status` when `manual_override = 1`.
    pub fn upsert_skill_record(&self, input: &UpsertSkillInput) -> StorageResult<SkillRecord> {
        self.assert_active()?;
        validate_slug(&input.id).map_err(StorageError::Forbidden)?;
        let status = match input.status.as_str() {
            "active" | "candidate" | "retired" => input.status.as_str(),
            other => return Err(StorageError::InvalidEnum(other.into())),
        };
        let traits_json = serde_json::to_string(&input.traits)?;
        let roles_json = serde_json::to_string(&input.bot_roles)?;
        let globs_json = serde_json::to_string(&input.path_globs)?;

        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO skill_registry
               (id, name, description, traits_json, bot_roles_json, path_globs_json,
                applies_when, failure_boundary, dir_path, skill_file, source, status,
                manual_override, content_sha256, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               description = excluded.description,
               traits_json = excluded.traits_json,
               bot_roles_json = excluded.bot_roles_json,
               path_globs_json = excluded.path_globs_json,
               applies_when = excluded.applies_when,
               failure_boundary = excluded.failure_boundary,
               dir_path = excluded.dir_path,
               skill_file = excluded.skill_file,
               source = excluded.source,
               status = CASE WHEN skill_registry.manual_override = 1 THEN skill_registry.status ELSE excluded.status END,
               content_sha256 = excluded.content_sha256,
               updated_at = excluded.updated_at",
            params![
                input.id,
                input.name,
                input.description,
                traits_json,
                roles_json,
                globs_json,
                input.applies_when,
                input.failure_boundary,
                input.dir_path,
                input.skill_file,
                input.source,
                status,
                input.content_sha256,
                input.updated_at,
            ],
        )?;
        let sql = format!("SELECT {SKILL_COLS} FROM skill_registry WHERE id = ?1");
        let rec = conn.query_row(&sql, params![input.id], map_skill_row)?;
        Ok(rec)
    }

    pub fn get_skill(&self, id: &str) -> StorageResult<Option<SkillRecord>> {
        let conn = self.lock_conn();
        let sql = format!("SELECT {SKILL_COLS} FROM skill_registry WHERE id = ?1");
        Ok(conn
            .query_row(&sql, params![id], map_skill_row)
            .optional()?)
    }

    pub fn list_skills(&self, status: Option<&str>, limit: usize) -> StorageResult<Vec<SkillRecord>> {
        let conn = self.lock_conn();
        let cap = limit.clamp(1, 500) as i64;
        let sql = format!(
            "SELECT {SKILL_COLS} FROM skill_registry
             WHERE (?1 IS NULL OR status = ?1)
             ORDER BY helped_count DESC, invoked_count DESC, id ASC
             LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![status, cap], map_skill_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn set_skill_status(
        &self,
        id: &str,
        status: &str,
        manual_override: Option<bool>,
        now_ms: i64,
    ) -> StorageResult<SkillRecord> {
        self.assert_active()?;
        if !matches!(status, "active" | "candidate" | "retired") {
            return Err(StorageError::InvalidEnum(status.into()));
        }
        let conn = self.lock_conn();
        let sql = format!("SELECT {SKILL_COLS} FROM skill_registry WHERE id = ?1");
        let existing: SkillRecord = conn
            .query_row(&sql, params![id], map_skill_row)
            .optional()?
            .ok_or_else(|| StorageError::NotFound(format!("skill not found: {id}")))?;
        if status == "active" {
            let dir = std::path::Path::new(&existing.dir_path);
            if existing.dir_path.trim().is_empty() || !dir.join("SKILL.md").is_file() {
                return Err(StorageError::Forbidden(format!(
                    "cannot activate skill '{id}' without a SKILL.md on disk"
                )));
            }
        }
        match manual_override {
            Some(mo) => conn.execute(
                "UPDATE skill_registry SET status = ?2, manual_override = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, status, if mo { 1 } else { 0 }, now_ms],
            )?,
            None => conn.execute(
                "UPDATE skill_registry SET status = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, status, now_ms],
            )?,
        };
        Ok(conn.query_row(&sql, params![id], map_skill_row)?)
    }

    pub fn record_skill_event(
        &self,
        skill_id: &str,
        work_item_id: Option<&str>,
        bot_id: Option<&str>,
        app_id: Option<&str>,
        event: &str,
        now_ms: i64,
    ) -> StorageResult<()> {
        self.assert_active()?;
        let col = match event {
            "assigned" => "assigned_count",
            "invoked" => "invoked_count",
            "helped" => "helped_count",
            "harmed" => "harmed_count",
            other => return Err(StorageError::InvalidEnum(other.into())),
        };
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: i64 = tx.query_row(
            "SELECT COUNT(*) FROM skill_registry WHERE id = ?1",
            params![skill_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            tx.commit()?;
            return Ok(());
        }
        tx.execute(
            "INSERT INTO skill_events (skill_id, work_item_id, bot_id, app_id, event, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![skill_id, work_item_id, bot_id, app_id, event, now_ms],
        )?;
        let update_sql = if matches!(event, "assigned" | "invoked") {
            format!(
                "UPDATE skill_registry SET {col} = {col} + 1, last_used_at = ?2, updated_at = ?2 WHERE id = ?1"
            )
        } else {
            format!("UPDATE skill_registry SET {col} = {col} + 1, updated_at = ?2 WHERE id = ?1")
        };
        tx.execute(&update_sql, params![skill_id, now_ms])?;
        tx.commit()?;
        Ok(())
    }

    /// Distinct skill IDs assigned or invoked on `work_item_id` (used for verdict attribution).
    pub fn list_skills_for_work_item(&self, work_item_id: &str) -> StorageResult<Vec<String>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT skill_id FROM skill_events
             WHERE work_item_id = ?1 AND event IN ('assigned', 'invoked')
             ORDER BY skill_id ASC",
        )?;
        let rows = stmt
            .query_map(params![work_item_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Detects dead or net-negative active skills for Watchdog / CEO review.
    /// Never flags skills with `manual_override = 1`.
    pub fn list_unhealthy_skills(
        &self,
        now_ms: i64,
        stale_days: i64,
    ) -> StorageResult<Vec<SkillHealthAlert>> {
        let stale_cutoff = now_ms - stale_days.max(1) * 86_400_000;
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {SKILL_COLS} FROM skill_registry
             WHERE status = 'active' AND manual_override = 0
             ORDER BY harmed_count DESC, id ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let records: Vec<SkillRecord> = stmt
            .query_map([], map_skill_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut alerts = Vec::new();
        for s in records {
            if s.harmed_count > s.helped_count && s.harmed_count >= 2 {
                alerts.push(SkillHealthAlert {
                    skill_id: s.id,
                    name: s.name,
                    reason: format!(
                        "net-negative outcomes (harmed={} > helped={})",
                        s.harmed_count, s.helped_count
                    ),
                    assigned_count: s.assigned_count,
                    invoked_count: s.invoked_count,
                    helped_count: s.helped_count,
                    harmed_count: s.harmed_count,
                });
            } else if s.assigned_count >= 10 && s.invoked_count == 0 {
                alerts.push(SkillHealthAlert {
                    skill_id: s.id,
                    name: s.name,
                    reason: format!("assigned {} times with 0 invocations", s.assigned_count),
                    assigned_count: s.assigned_count,
                    invoked_count: s.invoked_count,
                    helped_count: s.helped_count,
                    harmed_count: s.harmed_count,
                });
            } else if let Some(last) = s.last_used_at {
                if last < stale_cutoff {
                    alerts.push(SkillHealthAlert {
                        skill_id: s.id,
                        name: s.name,
                        reason: format!("unused for > {stale_days} days"),
                        assigned_count: s.assigned_count,
                        invoked_count: s.invoked_count,
                        helped_count: s.helped_count,
                        harmed_count: s.harmed_count,
                    });
                }
            }
        }
        Ok(alerts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_skill(id: &str) -> UpsertSkillInput {
        UpsertSkillInput {
            id: id.into(),
            name: format!("Skill {id}"),
            description: "Desc".into(),
            traits: vec!["vue".into()],
            bot_roles: vec!["app".into()],
            path_globs: vec!["**/*.vue".into()],
            applies_when: Some("Vue PRs".into()),
            failure_boundary: None,
            dir_path: format!("/skills/{id}"),
            skill_file: format!("/skills/{id}/SKILL.md"),
            source: "stack".into(),
            status: "active".into(),
            content_sha256: "abc".into(),
            updated_at: 1_000,
        }
    }

    #[test]
    fn skill_registry_tracks_telemetry_respects_manual_override_and_detects_unhealthy() {
        let db = CoreDb::open_in_memory().unwrap();
        db.upsert_skill_record(&sample_skill("vue-guard")).unwrap();
        db.record_skill_event("vue-guard", Some("wi-1"), Some("app"), Some("app-a"), "assigned", 2_000)
            .unwrap();
        db.record_skill_event("vue-guard", Some("wi-1"), Some("app"), Some("app-a"), "invoked", 2_100)
            .unwrap();
        db.record_skill_event("vue-guard", Some("wi-1"), Some("app"), Some("app-a"), "harmed", 2_200)
            .unwrap();
        db.record_skill_event("vue-guard", Some("wi-2"), Some("app"), Some("app-a"), "harmed", 2_300)
            .unwrap();

        let used = db.list_skills_for_work_item("wi-1").unwrap();
        assert_eq!(used, vec!["vue-guard"]);

        let alerts = db.list_unhealthy_skills(3_000, 60).unwrap();
        assert_eq!(alerts.len(), 1);
        assert!(alerts[0].reason.contains("net-negative"));

        // Human locks manual_override=true -> sync never overwrites status & watchdog ignores it.
        db.set_skill_status("vue-guard", "retired", Some(true), 3_100)
            .unwrap();
        let synced = db.upsert_skill_record(&sample_skill("vue-guard")).unwrap();
        assert_eq!(synced.status, "retired");
        assert!(synced.manual_override);
        assert_eq!(synced.harmed_count, 2);
        assert!(db.list_unhealthy_skills(3_200, 60).unwrap().is_empty());
    }
}
