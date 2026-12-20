use crate::{CoreDb, StorageError, StorageResult};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const SCHEDULER_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS task_review_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  attempt INTEGER NOT NULL,
  submitted_at INTEGER NOT NULL,
  review_started_at INTEGER,
  resolved_at INTEGER,
  outcome TEXT,
  diff_lines INTEGER,
  drift_commits INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_review_events_window
  ON task_review_events(submitted_at DESC);

CREATE TABLE IF NOT EXISTS background_jobs (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK(kind IN ('distill_episode', 'compact_insights', 'dedup_insights')),
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  worktree_id TEXT,
  session_id TEXT,
  run_id TEXT,
  payload_json TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending', 'running', 'done', 'failed')) DEFAULT 'pending',
  attempts INTEGER NOT NULL DEFAULT 0,
  not_before INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_background_jobs_pending
  ON background_jobs(status, not_before ASC);
"#;

const TASK_MIGRATION_COLUMNS: &[(&str, &str)] = &[
    ("priority", "INTEGER NOT NULL DEFAULT 0"),
    ("max_review_minutes", "INTEGER NOT NULL DEFAULT 10"),
    ("retry_count", "INTEGER NOT NULL DEFAULT 0"),
    ("max_retries", "INTEGER NOT NULL DEFAULT 2"),
    ("last_dispatched_at", "INTEGER"),
    ("submitted_at", "INTEGER"),
    ("review_started_at", "INTEGER"),
    ("resolved_at", "INTEGER"),
    ("resolution_outcome", "TEXT"),
    ("drift_commits", "INTEGER NOT NULL DEFAULT 0"),
];

/// Idempotently adds queueing-theory scheduler columns and index to `tasks`.
pub fn migrate_scheduler_schema(conn: &Connection) -> StorageResult<()> {
    conn.execute_batch(SCHEDULER_SCHEMA)?;

    let mut existing = std::collections::HashSet::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(tasks)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for row in rows {
            existing.insert(row?);
        }
    }

    for (col, def) in TASK_MIGRATION_COLUMNS {
        if !existing.contains(*col) {
            let sql = format!("ALTER TABLE tasks ADD COLUMN {col} {def}");
            conn.execute(&sql, [])?;
        }
    }

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tasks_status_priority
         ON tasks(status, priority DESC, updated_at ASC);",
    )?;
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SchedulerCounts {
    pub queued: usize,
    pub active_agents: usize,
    pub ready_for_review: usize,
    pub in_review: usize,
    pub pending_bg_jobs: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromotedTask {
    pub task_id: String,
    pub run_id: String,
    pub assigned_agent: String,
    pub spec: serde_json::Value,
    pub priority: i64,
    pub max_review_minutes: i64,
    pub retry_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewQueueTask {
    pub task_id: String,
    pub run_id: String,
    pub assigned_agent: String,
    pub status: String,
    pub priority: i64,
    pub max_review_minutes: i64,
    pub retry_count: i64,
    pub drift_commits: i64,
    pub submitted_at: Option<i64>,
    pub review_started_at: Option<i64>,
    pub age_minutes: f64,
    pub score: f64,
    pub spec: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundJobRecord {
    pub id: String,
    pub kind: String,
    pub project_id: String,
    pub worktree_id: Option<String>,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub payload: serde_json::Value,
    pub status: String,
    pub attempts: i64,
    pub not_before: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LittlesLawCheck {
    pub avg_wip_l: f64,
    pub arrival_rate_lambda_per_hr: f64,
    pub avg_cycle_w_hr: f64,
    pub expected_l: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerMetrics {
    pub window_minutes: i64,
    pub sample_count: usize,
    pub resolved_count: usize,
    pub avg_wait_ms: Option<f64>,
    pub avg_service_ms: Option<f64>,
    pub c_s: Option<f64>,
    pub rework_rate_p: Option<f64>,
    pub rho: Option<f64>,
    pub littles_law_check: LittlesLawCheck,
}

impl CoreDb {
    pub fn scheduler_counts(&self) -> StorageResult<SchedulerCounts> {
        let conn = self.lock_conn();
        let queued: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE status = 'queued'",
            [],
            |r| r.get(0),
        )?;
        let active_agents: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE status IN ('dispatched', 'running', 'gated')",
            [],
            |r| r.get(0),
        )?;
        let ready_for_review: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE status = 'ready_for_review'",
            [],
            |r| r.get(0),
        )?;
        let in_review: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE status = 'in_review'",
            [],
            |r| r.get(0),
        )?;
        let pending_bg_jobs: i64 = conn.query_row(
            "SELECT COUNT(*) FROM background_jobs WHERE status = 'pending'",
            [],
            |r| r.get(0),
        )?;
        Ok(SchedulerCounts {
            queued: queued.max(0) as usize,
            active_agents: active_agents.max(0) as usize,
            ready_for_review: ready_for_review.max(0) as usize,
            in_review: in_review.max(0) as usize,
            pending_bg_jobs: pending_bg_jobs.max(0) as usize,
        })
    }

    /// Atomically promotes the highest-priority oldest `queued` task into `dispatched`.
    pub fn promote_next_queued_task(&self, now_ms: i64) -> StorageResult<Option<PromotedTask>> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(String, String, String, String, i64, i64, i64)> = tx
            .query_row(
                "SELECT id, run_id, assigned_agent, spec_json, priority, max_review_minutes, retry_count
                 FROM tasks
                 WHERE status = 'queued'
                 ORDER BY priority DESC, updated_at ASC, rowid ASC
                 LIMIT 1",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;

        let Some((task_id, run_id, assigned_agent, spec_json, priority, max_review_minutes, retry_count)) = row else {
            return Ok(None);
        };

        tx.execute(
            "UPDATE tasks SET status = 'dispatched', last_dispatched_at = ?1, updated_at = ?1
             WHERE id = ?2 AND status = 'queued'",
            params![now_ms, task_id],
        )?;
        tx.commit()?;

        Ok(Some(PromotedTask {
            task_id,
            run_id,
            assigned_agent,
            spec: serde_json::from_str(&spec_json)?,
            priority,
            max_review_minutes,
            retry_count,
        }))
    }

    pub fn mark_task_running(&self, task_id: &str, now_ms: i64) -> StorageResult<bool> {
        self.assert_active()?;
        let conn = self.lock_conn();
        let updated = conn.execute(
            "UPDATE tasks SET status = 'running', updated_at = ?1
             WHERE id = ?2 AND status = 'dispatched'",
            params![now_ms, task_id],
        )?;
        Ok(updated > 0)
    }

    /// Transitions a task into `ready_for_review` (or `needs_split` if `diff_lines` exceeds budget)
    /// and appends a `task_review_events` record capturing `submitted_at`.
    pub fn submit_task_for_review(
        &self,
        task_id: &str,
        run_id: &str,
        diff_lines: Option<i64>,
        drift_commits: i64,
        max_diff_lines_per_10m: Option<i64>,
        now_ms: i64,
    ) -> StorageResult<String> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let row: Option<(i64, i64)> = tx
            .query_row(
                "SELECT retry_count, max_review_minutes FROM tasks WHERE id = ?1",
                params![task_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((retry_count, max_review_minutes)) = row else {
            return Err(StorageError::NotFound(format!("task not found: {task_id}")));
        };

        let over_budget = match (diff_lines, max_diff_lines_per_10m) {
            (Some(lines), Some(per_10m)) if per_10m > 0 => {
                let budget = (per_10m * max_review_minutes.max(1)) / 10;
                lines > budget
            }
            _ => false,
        };
        let next_status = if over_budget {
            "needs_split"
        } else {
            "ready_for_review"
        };

        tx.execute(
            "UPDATE tasks
             SET status = ?1,
                 submitted_at = ?2,
                 review_started_at = NULL,
                 resolved_at = NULL,
                 resolution_outcome = ?3,
                 drift_commits = ?4,
                 updated_at = ?2
             WHERE id = ?5",
            params![
                next_status,
                now_ms,
                if over_budget { Some("needs_split") } else { None },
                drift_commits,
                task_id
            ],
        )?;

        tx.execute(
            "INSERT INTO task_review_events
               (task_id, run_id, attempt, submitted_at, diff_lines, drift_commits, outcome)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                task_id,
                run_id,
                retry_count + 1,
                now_ms,
                diff_lines,
                drift_commits,
                if over_budget { Some("needs_split") } else { None }
            ],
        )?;
        tx.commit()?;
        Ok(next_status.to_string())
    }

    /// Handles a failed automated pre-review gate:
    /// - If `retry_count < max_retries`, increments `retry_count` and auto-bounces back to `queued`
    ///   without waking the human reviewer.
    /// - Otherwise escalates to `ready_for_review` and appends a `task_review_events` row.
    pub fn bounce_task_from_gate(
        &self,
        task_id: &str,
        run_id: &str,
        drift_commits: i64,
        now_ms: i64,
    ) -> StorageResult<String> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(i64, i64)> = tx
            .query_row(
                "SELECT retry_count, max_retries FROM tasks WHERE id = ?1",
                params![task_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((retry_count, max_retries)) = row else {
            return Err(StorageError::NotFound(format!("task not found: {task_id}")));
        };

        if retry_count < max_retries {
            tx.execute(
                "UPDATE tasks
                 SET status = 'queued',
                     retry_count = retry_count + 1,
                     drift_commits = ?1,
                     resolution_outcome = 'gate_failed',
                     updated_at = ?2
                 WHERE id = ?3",
                params![drift_commits, now_ms, task_id],
            )?;
            tx.commit()?;
            Ok("queued".to_string())
        } else {
            tx.execute(
                "UPDATE tasks
                 SET status = 'ready_for_review',
                     submitted_at = ?1,
                     review_started_at = NULL,
                     resolved_at = NULL,
                     resolution_outcome = 'gate_escalated',
                     drift_commits = ?2,
                     updated_at = ?1
                 WHERE id = ?3",
                params![now_ms, drift_commits, task_id],
            )?;
            tx.execute(
                "INSERT INTO task_review_events
                   (task_id, run_id, attempt, submitted_at, drift_commits, outcome)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                params![task_id, run_id, retry_count + 1, now_ms, drift_commits],
            )?;
            tx.commit()?;
            Ok("ready_for_review".to_string())
        }
    }

    pub fn update_task_drift(&self, task_id: &str, drift_commits: i64) -> StorageResult<()> {
        self.assert_active()?;
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE tasks SET drift_commits = ?1 WHERE id = ?2",
            params![drift_commits, task_id],
        )?;
        Ok(())
    }

    /// Lists `ready_for_review` / `in_review` tasks ordered by aging + drift risk + priority.
    pub fn list_review_queue_tasks(&self, now_ms: i64) -> StorageResult<Vec<ReviewQueueTask>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, run_id, assigned_agent, status, priority, max_review_minutes,
                    retry_count, drift_commits, submitted_at, review_started_at, spec_json
             FROM tasks
             WHERE status IN ('ready_for_review', 'in_review')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Option<i64>>(8)?,
                r.get::<_, Option<i64>>(9)?,
                r.get::<_, String>(10)?,
            ))
        })?;

        let mut out = Vec::new();
        for row in rows {
            let (
                task_id,
                run_id,
                assigned_agent,
                status,
                priority,
                max_review_minutes,
                retry_count,
                drift_commits,
                submitted_at,
                review_started_at,
                spec_json,
            ) = row?;
            let age_minutes = submitted_at
                .map(|t| ((now_ms - t).max(0) as f64) / 60_000.0)
                .unwrap_or(0.0);
            let score = age_minutes + (drift_commits as f64) * 5.0 + (priority as f64) * 10.0;
            out.push(ReviewQueueTask {
                task_id,
                run_id,
                assigned_agent,
                status,
                priority,
                max_review_minutes,
                retry_count,
                drift_commits,
                submitted_at,
                review_started_at,
                age_minutes,
                score,
                spec: serde_json::from_str(&spec_json)?,
            });
        }
        out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        Ok(out)
    }

    pub fn start_task_review(&self, task_id: &str, now_ms: i64) -> StorageResult<()> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "UPDATE tasks
             SET status = 'in_review',
                 review_started_at = COALESCE(review_started_at, ?1),
                 updated_at = ?1
             WHERE id = ?2 AND status IN ('ready_for_review', 'in_review')",
            params![now_ms, task_id],
        )?;
        if updated == 0 {
            return Err(StorageError::NotFound(format!(
                "task not ready for review: {task_id}"
            )));
        }
        tx.execute(
            "UPDATE task_review_events
             SET review_started_at = COALESCE(review_started_at, ?1)
             WHERE id = (
               SELECT id FROM task_review_events
               WHERE task_id = ?2 AND resolved_at IS NULL
               ORDER BY id DESC LIMIT 1
             )",
            params![now_ms, task_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Resolves a task review (`approved` | `rework` | `cancelled`).
    /// `rework` increments `retry_count` and re-queues the task behind the WIP cap.
    pub fn resolve_task_review(
        &self,
        task_id: &str,
        outcome: &str,
        now_ms: i64,
    ) -> StorageResult<String> {
        self.assert_active()?;
        let next_status = match outcome {
            "approved" => "approved",
            "rework" => "queued",
            "cancelled" => "cancelled",
            other => {
                return Err(StorageError::InvalidEnum(format!(
                    "invalid review outcome (expected approved|rework|cancelled): {other}"
                )))
            }
        };

        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let retry_inc = if outcome == "rework" { 1 } else { 0 };
        let updated = tx.execute(
            "UPDATE tasks
             SET status = ?1,
                 retry_count = retry_count + ?2,
                 review_started_at = COALESCE(review_started_at, ?3),
                 resolved_at = ?3,
                 resolution_outcome = ?4,
                 updated_at = ?3
             WHERE id = ?5",
            params![next_status, retry_inc, now_ms, outcome, task_id],
        )?;
        if updated == 0 {
            return Err(StorageError::NotFound(format!("task not found: {task_id}")));
        }

        tx.execute(
            "UPDATE task_review_events
             SET review_started_at = COALESCE(review_started_at, ?1),
                 resolved_at = ?1,
                 outcome = ?2
             WHERE id = (
               SELECT id FROM task_review_events
               WHERE task_id = ?3 AND resolved_at IS NULL
               ORDER BY id DESC LIMIT 1
             )",
            params![now_ms, outcome, task_id],
        )?;
        tx.commit()?;
        Ok(next_status.to_string())
    }

    pub fn enqueue_background_job(
        &self,
        kind: &str,
        project_id: &str,
        worktree_id: Option<&str>,
        session_id: Option<&str>,
        run_id: Option<&str>,
        payload: &serde_json::Value,
        not_before_ms: i64,
        now_ms: i64,
    ) -> StorageResult<String> {
        self.assert_active()?;
        let id = Uuid::new_v4().to_string();
        let payload_json = serde_json::to_string(payload)?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO background_jobs
               (id, kind, project_id, worktree_id, session_id, run_id, payload_json, status, attempts, not_before, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', 0, ?8, ?9, ?9)",
            params![
                id,
                kind,
                project_id,
                worktree_id,
                session_id,
                run_id,
                payload_json,
                not_before_ms,
                now_ms
            ],
        )?;
        Ok(id)
    }

    pub fn claim_due_background_jobs(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> StorageResult<Vec<BackgroundJobRecord>> {
        self.assert_active()?;
        if limit == 0 {
            return Ok(vec![]);
        }
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        // Recover stale running jobs left behind by a crash/restart (10 min lease).
        let stale_before_ms = now_ms - 10 * 60_000;
        tx.execute(
            "UPDATE background_jobs
             SET status = CASE WHEN attempts < 3 THEN 'pending' ELSE 'failed' END,
                 not_before = CASE WHEN attempts < 3 THEN ?1 ELSE not_before END,
                 updated_at = ?1
             WHERE status = 'running' AND updated_at < ?2",
            params![now_ms, stale_before_ms],
        )?;

        let rows: Vec<(
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
            String,
            i64,
            i64,
            i64,
            i64,
        )> = {
            let mut stmt = tx.prepare(
                "SELECT id, kind, project_id, worktree_id, session_id, run_id,
                        payload_json, status, attempts, not_before, created_at, updated_at
                 FROM background_jobs
                 WHERE status = 'pending' AND not_before <= ?1
                 ORDER BY not_before ASC, created_at ASC
                 LIMIT ?2",
            )?;
            let mapped = stmt.query_map(params![now_ms, limit as i64], |r| {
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
                ))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let mut claimed = Vec::with_capacity(rows.len());
        for (
            id,
            kind,
            project_id,
            worktree_id,
            session_id,
            run_id,
            payload_json,
            _status,
            attempts,
            not_before,
            created_at,
            _updated_at,
        ) in rows
        {
            tx.execute(
                "UPDATE background_jobs
                 SET status = 'running', attempts = attempts + 1, updated_at = ?1
                 WHERE id = ?2",
                params![now_ms, id],
            )?;
            claimed.push(BackgroundJobRecord {
                id,
                kind,
                project_id,
                worktree_id,
                session_id,
                run_id,
                payload: serde_json::from_str(&payload_json)?,
                status: "running".into(),
                attempts: attempts + 1,
                not_before,
                created_at,
                updated_at: now_ms,
            });
        }
        tx.commit()?;
        Ok(claimed)
    }

    pub fn finish_background_job(&self, job_id: &str, ok: bool, now_ms: i64) -> StorageResult<()> {
        self.assert_active()?;
        let conn = self.lock_conn();
        if ok {
            conn.execute(
                "UPDATE background_jobs SET status = 'done', updated_at = ?1 WHERE id = ?2",
                params![now_ms, job_id],
            )?;
        } else {
            let attempts: i64 = conn
                .query_row(
                    "SELECT attempts FROM background_jobs WHERE id = ?1",
                    params![job_id],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(3);
            if attempts < 3 {
                let backoff_ms = 30_000i64 << attempts.saturating_sub(1).min(4);
                conn.execute(
                    "UPDATE background_jobs
                     SET status = 'pending', not_before = ?1, updated_at = ?2
                     WHERE id = ?3",
                    params![now_ms + backoff_ms, now_ms, job_id],
                )?;
            } else {
                conn.execute(
                    "UPDATE background_jobs SET status = 'failed', updated_at = ?1 WHERE id = ?2",
                    params![now_ms, job_id],
                )?;
            }
        }
        Ok(())
    }

    /// Computes queueing-theory metrics (wait, service, c_s, rework rate p, rho, Little's Law check)
    /// over the rolling `window_minutes`.
    pub fn compute_scheduler_metrics(
        &self,
        window_minutes: i64,
        now_ms: i64,
        current_review_wip: usize,
    ) -> StorageResult<SchedulerMetrics> {
        let clamped_win_min = window_minutes.max(1);
        let window_ms = clamped_win_min * 60_000;
        let since_ms = now_ms - window_ms;

        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT submitted_at, review_started_at, resolved_at, outcome
             FROM task_review_events
             WHERE submitted_at >= ?1",
        )?;
        let rows = stmt.query_map(params![since_ms], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;

        let mut waits = Vec::new();
        let mut services = Vec::new();
        let mut cycles = Vec::new();
        let mut sample_count = 0usize;
        let mut approved_or_rework = 0usize;
        let mut rework_count = 0usize;

        for row in rows {
            let (submitted_at, review_started_at, resolved_at, outcome) = row?;
            sample_count += 1;
            if let Some(started) = review_started_at {
                waits.push((started - submitted_at).max(0) as f64);
                if let Some(resolved) = resolved_at {
                    services.push((resolved - started).max(0) as f64);
                }
            }
            if let Some(resolved) = resolved_at {
                cycles.push((resolved - submitted_at).max(0) as f64);
            }
            match outcome.as_deref() {
                Some("approved") => approved_or_rework += 1,
                Some("rework") => {
                    approved_or_rework += 1;
                    rework_count += 1;
                }
                _ => {}
            }
        }

        let avg_wait_ms = mean(&waits);
        let avg_service_ms = mean(&services);
        let c_s = match (avg_service_ms, stddev(&services)) {
            (Some(mu), Some(sigma)) if mu > 0.0 => Some(sigma / mu),
            _ => None,
        };
        let rework_rate_p = if approved_or_rework > 0 {
            Some((rework_count as f64) / (approved_or_rework as f64))
        } else {
            None
        };
        let rho = if !services.is_empty() {
            let busy_ms: f64 = services.iter().sum();
            Some(busy_ms / (window_ms as f64))
        } else {
            None
        };

        let window_hr = (clamped_win_min as f64) / 60.0;
        let lambda_per_hr = (sample_count as f64) / window_hr;
        let avg_cycle_w_hr = mean(&cycles).map(|ms| ms / 3_600_000.0).unwrap_or(0.0);

        Ok(SchedulerMetrics {
            window_minutes: clamped_win_min,
            sample_count,
            resolved_count: cycles.len(),
            avg_wait_ms,
            avg_service_ms,
            c_s,
            rework_rate_p,
            rho,
            littles_law_check: LittlesLawCheck {
                avg_wip_l: current_review_wip as f64,
                arrival_rate_lambda_per_hr: lambda_per_hr,
                avg_cycle_w_hr,
                expected_l: lambda_per_hr * avg_cycle_w_hr,
            },
        })
    }
}

fn mean(vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        None
    } else {
        Some(vals.iter().sum::<f64>() / (vals.len() as f64))
    }
}

fn stddev(vals: &[f64]) -> Option<f64> {
    let mu = mean(vals)?;
    let var = vals.iter().map(|v| (v - mu).powi(2)).sum::<f64>() / (vals.len() as f64);
    Some(var.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{ProjectConfig, ProjectRecord, WorktreeKind, WorktreeRecord};

    fn setup_db() -> (CoreDb, String, String) {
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
        let run = db.create_run("p1", "wt1", "Queueing test").unwrap();
        (db, "p1".into(), run.id)
    }

    #[test]
    fn promote_review_rework_and_metrics_flow() {
        let (db, _pid, run_id) = setup_db();
        let base = chrono::Utc::now().timestamp_millis();
        let t1 = db
            .create_task(&run_id, None, "antigravity", &serde_json::json!({ "n": 1 }))
            .unwrap();
        let t2 = db
            .create_task(&run_id, None, "copilot", &serde_json::json!({ "n": 2 }))
            .unwrap();

        let p1 = db.promote_next_queued_task(base + 1_000).unwrap().unwrap();
        assert_eq!(p1.task_id, t1.id);
        assert!(db.mark_task_running(&t1.id, base + 1_100).unwrap());

        let status = db
            .submit_task_for_review(&t1.id, &run_id, Some(120), 2, Some(400), base + 10_000)
            .unwrap();
        assert_eq!(status, "ready_for_review");

        db.start_task_review(&t1.id, base + 70_000).unwrap();
        let after_rework = db
            .resolve_task_review(&t1.id, "rework", base + 190_000)
            .unwrap();
        assert_eq!(after_rework, "queued");

        // Second task (older than the reworked t1) is promoted next and approved.
        let p2 = db.promote_next_queued_task(base + 200_000).unwrap().unwrap();
        assert_eq!(p2.task_id, t2.id);
        db.submit_task_for_review(&t2.id, &run_id, Some(50), 0, Some(400), base + 210_000)
            .unwrap();
        db.start_task_review(&t2.id, base + 240_000).unwrap();
        assert_eq!(
            db.resolve_task_review(&t2.id, "approved", base + 300_000)
                .unwrap(),
            "approved"
        );

        let metrics = db
            .compute_scheduler_metrics(60, base + 310_000, 1)
            .unwrap();
        assert_eq!(metrics.sample_count, 2);
        assert_eq!(metrics.resolved_count, 2);
        assert!((metrics.rework_rate_p.unwrap() - 0.5).abs() < 1e-6);
        assert!(metrics.c_s.unwrap() > 0.0);
        assert!(metrics.rho.unwrap() > 0.0);
    }

    #[test]
    fn oversized_diff_is_routed_to_needs_split() {
        let (db, _pid, run_id) = setup_db();
        let t1 = db
            .create_task(&run_id, None, "antigravity", &serde_json::json!({ "big": true }))
            .unwrap();
        let status = db
            .submit_task_for_review(&t1.id, &run_id, Some(900), 0, Some(400), 10_000)
            .unwrap();
        assert_eq!(status, "needs_split");
    }

    #[test]
    fn gate_bounce_requeues_until_max_retries_then_escalates() {
        let (db, _pid, run_id) = setup_db();
        let t1 = db
            .create_task(&run_id, None, "antigravity", &serde_json::json!({ "gate": 1 }))
            .unwrap();
        // Default max_retries = 2: first two failures bounce to queued.
        assert_eq!(db.bounce_task_from_gate(&t1.id, &run_id, 0, 1_000).unwrap(), "queued");
        assert_eq!(db.bounce_task_from_gate(&t1.id, &run_id, 0, 2_000).unwrap(), "queued");
        // Third failure exhausts retries -> escalates to ready_for_review.
        assert_eq!(
            db.bounce_task_from_gate(&t1.id, &run_id, 1, 3_000).unwrap(),
            "ready_for_review"
        );
        let q = db.list_review_queue_tasks(4_000).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].task_id, t1.id);
        assert_eq!(q[0].retry_count, 2);
    }

    #[test]
    fn background_jobs_enqueue_claim_and_finish() {
        let (db, pid, run_id) = setup_db();
        let job_id = db
            .enqueue_background_job(
                "distill_episode",
                &pid,
                None,
                None,
                Some(&run_id),
                &serde_json::json!({ "text": "Decided to use WIP cap." }),
                1_000,
                1_000,
            )
            .unwrap();
        let claimed = db.claim_due_background_jobs(2_000, 2).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].id, job_id);
        db.finish_background_job(&job_id, true, 2_100).unwrap();
        assert_eq!(db.scheduler_counts().unwrap().pending_bg_jobs, 0);
    }

    #[test]
    fn background_jobs_retry_on_failure_and_recover_stale_running() {
        let (db, pid, run_id) = setup_db();
        let job_id = db
            .enqueue_background_job(
                "distill_episode",
                &pid,
                None,
                None,
                Some(&run_id),
                &serde_json::json!({ "text": "retry me" }),
                1_000,
                1_000,
            )
            .unwrap();

        // Attempt 1 fails -> retried with backoff (30s)
        let claimed1 = db.claim_due_background_jobs(2_000, 2).unwrap();
        assert_eq!(claimed1.len(), 1);
        assert_eq!(claimed1[0].attempts, 1);
        db.finish_background_job(&job_id, false, 2_100).unwrap();
        assert!(db.claim_due_background_jobs(10_000, 2).unwrap().is_empty());

        // After backoff expires, attempt 2 runs and goes stale (>10m)
        let claimed2 = db.claim_due_background_jobs(35_000, 2).unwrap();
        assert_eq!(claimed2.len(), 1);
        assert_eq!(claimed2[0].attempts, 2);

        // Stale recovery requeues attempt 3
        let claimed3 = db.claim_due_background_jobs(35_000 + 11 * 60_000, 2).unwrap();
        assert_eq!(claimed3.len(), 1);
        assert_eq!(claimed3[0].attempts, 3);

        // Attempt 3 fails -> terminal failed
        db.finish_background_job(&job_id, false, 35_000 + 11 * 60_000 + 100)
            .unwrap();
        assert_eq!(db.scheduler_counts().unwrap().pending_bg_jobs, 0);
    }
}
