use crate::dispatch::DaemonState;
use chrono::Utc;
use orca_protocol::{DaemonNotification, MailboxEventNotification, SchedulerStateNotification};
use orca_workspace::hooks_runner::{run_trusted_hook, HookRunOptions};
use orca_workspace::WorkspaceError;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const PRE_REVIEW_TIMEOUT_MS: u64 = 120_000;
const MAX_GATE_EXCERPT_BYTES: usize = 2048;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreReviewGateOutcome {
    pub gate: String,
    pub task_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
}

fn truncate_excerpt(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() <= MAX_GATE_EXCERPT_BYTES {
        trimmed.to_string()
    } else {
        let mut end = MAX_GATE_EXCERPT_BYTES;
        while !trimmed.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &trimmed[..end])
    }
}

/// Runs the trusted `orca.yaml` `pre_review` hook (if configured) before admitting a deliverable
/// into the human review queue.
/// - No `orca.yaml` / no `pre_review` script -> `"skipped"`, proceeds to `submit_task_for_review`.
/// - Untrusted `orca.yaml` -> `"untrusted_hook"`, never executes; escalates to human review.
/// - Hook passes (`exit_code == 0 && !timed_out`) -> `"passed"`, proceeds to `submit_task_for_review`.
/// - Hook fails / times out -> auto-bounces to `queued` until `max_retries` is exhausted, then escalates.
#[allow(clippy::too_many_arguments)]
pub async fn run_pre_review_gate(
    state: &Arc<DaemonState>,
    task_id: &str,
    run_id: &str,
    project_id: Option<&str>,
    worktree_id: Option<&str>,
    diff_lines: Option<i64>,
    drift_commits: i64,
    now_ms: i64,
) -> PreReviewGateOutcome {
    let max_diff = state.scheduler.lock().await.config.max_diff_lines_per_10m;

    let (Some(pid), Some(wtid)) = (project_id, worktree_id) else {
        let status = state
            .core_db
            .submit_task_for_review(task_id, run_id, diff_lines, drift_commits, max_diff, now_ms)
            .unwrap_or_else(|_| "ready_for_review".into());
        return PreReviewGateOutcome {
            gate: "skipped".into(),
            task_status: status,
            exit_code: None,
            timed_out: None,
            excerpt: None,
        };
    };

    let project = state.core_db.get_project(pid).ok().flatten();
    let worktree = state.core_db.get_worktree(wtid).ok().flatten();
    let trusted_sha256 = state.core_db.get_trusted_hook_hash(pid).ok().flatten();

    let (Some(project), Some(worktree)) = (project, worktree) else {
        let status = state
            .core_db
            .submit_task_for_review(task_id, run_id, diff_lines, drift_commits, max_diff, now_ms)
            .unwrap_or_else(|_| "ready_for_review".into());
        return PreReviewGateOutcome {
            gate: "skipped".into(),
            task_status: status,
            exit_code: None,
            timed_out: None,
            excerpt: None,
        };
    };

    let opts = HookRunOptions {
        repo_root: PathBuf::from(&project.root_path),
        worktree_path: PathBuf::from(&worktree.path),
        worktree_id: worktree.id.clone(),
        hook_name: "pre_review".into(),
        trusted_sha256,
        extra_env: BTreeMap::new(),
        timeout_ms: Some(PRE_REVIEW_TIMEOUT_MS),
    };

    let hook_res = tokio::task::spawn_blocking(move || run_trusted_hook(&opts)).await;

    match hook_res {
        Ok(Ok(res)) if res.exit_code == 0 && !res.timed_out => {
            let status = state
                .core_db
                .submit_task_for_review(
                    task_id,
                    run_id,
                    diff_lines,
                    drift_commits,
                    max_diff,
                    now_ms,
                )
                .unwrap_or_else(|_| "ready_for_review".into());
            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id: run_id.to_string(),
                    seq: 0,
                    from_session_id: None,
                    to_session_id: None,
                    kind: "gate.passed".into(),
                    body: json!({
                        "task_id": task_id,
                        "status": status,
                        "duration_ms": res.duration_ms,
                    }),
                    created_at: now_ms,
                }));
            PreReviewGateOutcome {
                gate: "passed".into(),
                task_status: status,
                exit_code: Some(0),
                timed_out: Some(false),
                excerpt: None,
            }
        }
        Ok(Ok(res)) => {
            let combined = if !res.stderr.trim().is_empty() {
                res.stderr
            } else {
                res.stdout
            };
            let excerpt = truncate_excerpt(&combined);
            let next_status = state
                .core_db
                .bounce_task_from_gate(task_id, run_id, drift_commits, now_ms)
                .unwrap_or_else(|_| "ready_for_review".into());
            let event_kind = if next_status == "queued" {
                "gate.bounced"
            } else {
                "gate.escalated"
            };
            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id: run_id.to_string(),
                    seq: 0,
                    from_session_id: None,
                    to_session_id: None,
                    kind: event_kind.into(),
                    body: json!({
                        "task_id": task_id,
                        "status": next_status,
                        "exit_code": res.exit_code,
                        "timed_out": res.timed_out,
                        "excerpt": excerpt,
                    }),
                    created_at: now_ms,
                }));
            PreReviewGateOutcome {
                gate: if next_status == "queued" {
                    "bounced".into()
                } else {
                    "escalated".into()
                },
                task_status: next_status,
                exit_code: Some(res.exit_code),
                timed_out: Some(res.timed_out),
                excerpt: Some(excerpt),
            }
        }
        Ok(Err(WorkspaceError::HookNotFound(_))) => {
            let status = state
                .core_db
                .submit_task_for_review(
                    task_id,
                    run_id,
                    diff_lines,
                    drift_commits,
                    max_diff,
                    now_ms,
                )
                .unwrap_or_else(|_| "ready_for_review".into());
            PreReviewGateOutcome {
                gate: "skipped".into(),
                task_status: status,
                exit_code: None,
                timed_out: None,
                excerpt: None,
            }
        }
        Ok(Err(WorkspaceError::UntrustedHook(msg))) => {
            let status = state
                .core_db
                .submit_task_for_review(
                    task_id,
                    run_id,
                    diff_lines,
                    drift_commits,
                    max_diff,
                    now_ms,
                )
                .unwrap_or_else(|_| "ready_for_review".into());
            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id: run_id.to_string(),
                    seq: 0,
                    from_session_id: None,
                    to_session_id: None,
                    kind: "gate.untrusted_hook".into(),
                    body: json!({ "task_id": task_id, "reason": msg }),
                    created_at: now_ms,
                }));
            PreReviewGateOutcome {
                gate: "untrusted_hook".into(),
                task_status: status,
                exit_code: None,
                timed_out: None,
                excerpt: Some(truncate_excerpt(&msg)),
            }
        }
        Ok(Err(err)) => {
            let status = state
                .core_db
                .submit_task_for_review(
                    task_id,
                    run_id,
                    diff_lines,
                    drift_commits,
                    max_diff,
                    now_ms,
                )
                .unwrap_or_else(|_| "ready_for_review".into());
            PreReviewGateOutcome {
                gate: "error".into(),
                task_status: status,
                exit_code: None,
                timed_out: None,
                excerpt: Some(truncate_excerpt(&err.to_string())),
            }
        }
        Err(join_err) => {
            let status = state
                .core_db
                .submit_task_for_review(
                    task_id,
                    run_id,
                    diff_lines,
                    drift_commits,
                    max_diff,
                    now_ms,
                )
                .unwrap_or_else(|_| "ready_for_review".into());
            PreReviewGateOutcome {
                gate: "error".into(),
                task_status: status,
                exit_code: None,
                timed_out: None,
                excerpt: Some(truncate_excerpt(&join_err.to_string())),
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SchedulerConfig {
    /// Max unreviewed deliverables + live blocking prompts before halting new dispatches.
    pub max_review_wip: usize,
    /// Max concurrently active agent tasks across the daemon.
    pub max_active_agents: usize,
    /// Minimum spacing between task releases to compress arrival burstiness (c_a).
    pub min_dispatch_gap_ms: i64,
    /// Target human utilization ceiling; above this, surface pressure telemetry.
    pub target_rho: f64,
    /// Reserved background jobs drained per tick regardless of foreground load.
    pub bg_jobs_per_tick: usize,
    /// Loop tick interval.
    pub tick_interval_ms: u64,
    /// Optional diff-line budget per 10 review minutes for oversized-deliverable gating.
    pub max_diff_lines_per_10m: Option<i64>,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            max_review_wip: 3,
            max_active_agents: 3,
            min_dispatch_gap_ms: 30_000,
            target_rho: 0.70,
            bg_jobs_per_tick: 2,
            tick_interval_ms: 2_000,
            max_diff_lines_per_10m: Some(400),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SchedulerRuntime {
    pub config: SchedulerConfig,
    pub last_dispatch_at_ms: Option<i64>,
    pub last_paused_reason: Option<String>,
}

impl SchedulerRuntime {
    pub fn new(config: SchedulerConfig) -> Self {
        Self {
            config,
            last_dispatch_at_ms: None,
            last_paused_reason: None,
        }
    }
}

/// Spawns the pull-based WIP-limited scheduler and reserved background job ticker.
pub fn spawn_scheduler_loop(state: Arc<DaemonState>) {
    let tick_ms = {
        let rt = state.scheduler.try_lock();
        rt.map(|r| r.config.tick_interval_ms).unwrap_or(2_000)
    };
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(tick_ms.max(250)));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                _ = interval.tick() => {
                    run_scheduler_tick(&state, Utc::now().timestamp_millis()).await;
                }
            }
        }
    });
}

/// Executes one bounded tick:
/// 1. Compute live WIP and check admission gates (review backpressure, active cap, pacing).
/// 2. Admit at most 1 queued task into `dispatched`.
/// 3. Drain reserved `background_jobs` lane (`distill_episode` etc.) outside RPC locks.
pub async fn run_scheduler_tick(state: &Arc<DaemonState>, now_ms: i64) -> Option<String> {
    if state.core_db.is_paused() {
        return None;
    }

    let _ = crate::dispatch_work::run_due_bot_schedules(state, now_ms);

    let counts = state.core_db.scheduler_counts().ok()?;
    let pending_prompts = state.pending_prompts.lock().await.len();
    let pending_questions = state.core_db.count_open_pending_questions().unwrap_or(0);
    let review_wip =
        counts.ready_for_review + counts.in_review + pending_prompts + pending_questions;

    let (cfg, last_dispatch_at_ms, prev_paused_reason) = {
        let rt = state.scheduler.lock().await;
        (
            rt.config.clone(),
            rt.last_dispatch_at_ms,
            rt.last_paused_reason.clone(),
        )
    };

    let paused_reason = if counts.queued > 0 && review_wip >= cfg.max_review_wip {
        Some("review_backpressure".to_string())
    } else if counts.queued > 0 && counts.active_agents >= cfg.max_active_agents {
        Some("max_active_agents".to_string())
    } else if counts.queued > 0
        && last_dispatch_at_ms
            .map(|t| now_ms - t < cfg.min_dispatch_gap_ms)
            .unwrap_or(false)
    {
        Some("dispatch_pacing".to_string())
    } else {
        None
    };

    let mut promoted_id = None;
    if counts.queued > 0 && paused_reason.is_none() {
        if let Ok(Some(task)) = state.core_db.promote_next_queued_task(now_ms) {
            {
                let mut rt = state.scheduler.lock().await;
                rt.last_dispatch_at_ms = Some(now_ms);
            }
            promoted_id = Some(task.task_id.clone());
            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id: task.run_id,
                    seq: 0,
                    from_session_id: None,
                    to_session_id: None,
                    kind: "task.dispatched".into(),
                    body: json!({
                        "task_id": task.task_id,
                        "assigned_agent": task.assigned_agent,
                        "priority": task.priority,
                        "retry_count": task.retry_count,
                    }),
                    created_at: now_ms,
                }));
        }
    }

    // Drain reserved background consolidation lane (cannot starve behind foreground turns).
    if let Ok(jobs) = state
        .core_db
        .claim_due_background_jobs(now_ms, cfg.bg_jobs_per_tick)
    {
        for job in jobs {
            let ok = match job.kind.as_str() {
                "distill_episode" => {
                    if let Some(text) = job.payload.get("text").and_then(serde_json::Value::as_str)
                    {
                        crate::stc::record_distilled_text(
                            state,
                            &job.project_id,
                            job.worktree_id.as_deref(),
                            job.session_id.as_deref(),
                            job.run_id.as_deref(),
                            text,
                            now_ms,
                        );
                        true
                    } else {
                        true
                    }
                }
                _ => true,
            };
            let _ = state.core_db.finish_background_job(&job.id, ok, now_ms);
        }
    }

    // Publish state transition or when a task is promoted.
    if paused_reason != prev_paused_reason || promoted_id.is_some() {
        {
            let mut rt = state.scheduler.lock().await;
            rt.last_paused_reason = paused_reason.clone();
        }
        let estimated_rho = state
            .core_db
            .compute_scheduler_metrics(60, now_ms, review_wip)
            .ok()
            .and_then(|m| m.rho);
        let updated_counts = state.core_db.scheduler_counts().unwrap_or(counts);
        state
            .event_bus
            .publish(DaemonNotification::SchedulerState(SchedulerStateNotification {
                active_agents: updated_counts.active_agents,
                review_wip: updated_counts.ready_for_review
                    + updated_counts.in_review
                    + pending_prompts
                    + pending_questions,
                queued_count: updated_counts.queued,
                pending_bg_jobs: updated_counts.pending_bg_jobs,
                paused_reason,
                estimated_rho,
                timestamp: now_ms,
            }));
    }

    promoted_id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::watchers::WorktreeWatcherRegistry;
    use orca_acp::{CompactionConfig, IdleCompactionController};
    use orca_mcp::SharedMcpHost;
    use orca_protocol::{ProjectConfig, ProjectRecord, WorktreeKind, WorktreeRecord};
    use orca_pty::PtyHost;
    use orca_storage::{CoreDb, IndexDb};
    use std::collections::HashMap;
    use tempfile::tempdir;
    use tokio::sync::{Mutex, Notify};

    fn make_state(cfg: SchedulerConfig) -> (Arc<DaemonState>, String, tempfile::TempDir) {
        let dir = tempdir().unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        core_db
            .upsert_project(&ProjectRecord {
                id: "p1".into(),
                name: "demo".into(),
                root_path: dir.path().to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 1,
            })
            .unwrap();
        core_db
            .upsert_worktree(&WorktreeRecord {
                id: "wt1".into(),
                project_id: "p1".into(),
                kind: WorktreeKind::Folder,
                path: dir.path().to_string_lossy().into_owned(),
                branch: None,
                members: vec![],
                archived_at: None,
                created_at: 1,
            })
            .unwrap();
        let run = core_db.create_run("p1", "wt1", "Ship scheduler").unwrap();
        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(dir.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(CompactionConfig::default())),
            scheduler: Mutex::new(SchedulerRuntime::new(cfg)),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(orca_workspace::fs_ops::SelfWriteRegistry::new()),
            ledger_dir: crate::ledger::resolve_ledger_dir(),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [
                Arc::new(tokio::sync::Semaphore::new(2)),
                Arc::new(tokio::sync::Semaphore::new(2)),
            ],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(orca_acp::WarmAcpPool::default()),
            suspended_sessions: Arc::new(orca_acp::SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2: Arc::new(crate::v2_rpc::V2Runtime::init(dir.path(), dir.path(), &dir.path().join("ledger")).unwrap()),
            shutdown: Arc::new(Notify::new()),
        });
        (state, run.id, dir)
    }

    #[tokio::test]
    async fn wip_cap_and_pacing_gate_queued_task_promotion() {
        let (state, run_id, _dir) = make_state(SchedulerConfig {
            max_review_wip: 1,
            max_active_agents: 2,
            min_dispatch_gap_ms: 10_000,
            bg_jobs_per_tick: 1,
            ..SchedulerConfig::default()
        });

        let t1 = state
            .core_db
            .create_task(&run_id, None, "antigravity", &json!({ "id": 1 }))
            .unwrap();
        let t2 = state
            .core_db
            .create_task(&run_id, None, "copilot", &json!({ "id": 2 }))
            .unwrap();

        // First tick promotes t1.
        assert_eq!(run_scheduler_tick(&state, 1_000).await, Some(t1.id.clone()));
        // Too soon -> blocked by pacing.
        assert_eq!(run_scheduler_tick(&state, 2_000).await, None);
        assert_eq!(
            state.scheduler.lock().await.last_paused_reason.as_deref(),
            Some("dispatch_pacing")
        );

        // t1 finishes and enters review queue -> review_wip == 1 == max_review_wip.
        state
            .core_db
            .submit_task_for_review(&t1.id, &run_id, Some(40), 0, Some(400), 12_000)
            .unwrap();
        assert_eq!(run_scheduler_tick(&state, 20_000).await, None);
        assert_eq!(
            state.scheduler.lock().await.last_paused_reason.as_deref(),
            Some("review_backpressure")
        );

        // Approving t1 frees the review slot -> t2 is promoted on the next tick.
        state.core_db.resolve_task_review(&t1.id, "approved", 21_000).unwrap();
        assert_eq!(run_scheduler_tick(&state, 22_000).await, Some(t2.id));
    }

    #[tokio::test]
    async fn reserved_background_lane_drains_even_under_backpressure() {
        let (state, run_id, _dir) = make_state(SchedulerConfig {
            max_review_wip: 0,
            bg_jobs_per_tick: 2,
            ..SchedulerConfig::default()
        });
        state
            .core_db
            .create_task(&run_id, None, "antigravity", &json!({ "id": 1 }))
            .unwrap();
        state
            .core_db
            .enqueue_background_job(
                "distill_episode",
                "p1",
                None,
                None,
                Some(&run_id),
                &json!({ "text": "Always keep human WIP under 70% utilization." }),
                0,
                1_000,
            )
            .unwrap();

        assert_eq!(run_scheduler_tick(&state, 5_000).await, None);
        assert_eq!(state.core_db.scheduler_counts().unwrap().pending_bg_jobs, 0);
    }

    #[tokio::test]
    async fn pre_review_gate_trusts_sha256_bounces_failure_and_passes_zero_exit() {
        let (state, run_id, dir) = make_state(SchedulerConfig::default());
        let t1 = state
            .core_db
            .create_task(&run_id, None, "antigravity", &json!({ "gate": "test" }))
            .unwrap();

        let yaml_path = dir.path().join("orca.yaml");
        let fail_script = if cfg!(windows) {
            "Write-Error 'lint failed'; exit 1"
        } else {
            "echo 'lint failed' >&2; exit 1"
        };
        std::fs::write(&yaml_path, format!("scripts:\n  pre_review: \"{fail_script}\"\n")).unwrap();

        // 1. Untrusted orca.yaml -> never executes, escalates as untrusted_hook.
        let untrusted =
            run_pre_review_gate(&state, &t1.id, &run_id, Some("p1"), Some("wt1"), Some(20), 0, 1_000)
                .await;
        assert_eq!(untrusted.gate, "untrusted_hook");
        assert_eq!(untrusted.task_status, "ready_for_review");

        // 2. Trust hash -> failing hook auto-bounces task back to queued.
        let loaded = orca_workspace::hooks::load_orca_yaml(dir.path(), None)
            .unwrap()
            .unwrap();
        state
            .core_db
            .set_trusted_hook_hash("p1", Some(&loaded.trust_sha256))
            .unwrap();
        let bounced =
            run_pre_review_gate(&state, &t1.id, &run_id, Some("p1"), Some("wt1"), Some(20), 0, 2_000)
                .await;
        assert_eq!(bounced.gate, "bounced");
        assert_eq!(bounced.task_status, "queued");
        assert_eq!(bounced.exit_code, Some(1));

        // 3. Passing hook -> enters ready_for_review.
        let pass_script = if cfg!(windows) { "exit 0" } else { "true" };
        std::fs::write(&yaml_path, format!("scripts:\n  pre_review: \"{pass_script}\"\n")).unwrap();
        let loaded_pass = orca_workspace::hooks::load_orca_yaml(dir.path(), None)
            .unwrap()
            .unwrap();
        state
            .core_db
            .set_trusted_hook_hash("p1", Some(&loaded_pass.trust_sha256))
            .unwrap();
        let passed =
            run_pre_review_gate(&state, &t1.id, &run_id, Some("p1"), Some("wt1"), Some(20), 0, 3_000)
                .await;
        assert_eq!(passed.gate, "passed");
        assert_eq!(passed.task_status, "ready_for_review");
        assert_eq!(passed.exit_code, Some(0));
    }
}
