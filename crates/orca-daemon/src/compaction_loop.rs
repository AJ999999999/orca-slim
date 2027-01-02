use crate::dispatch::DaemonState;
use chrono::Utc;
use orca_acp::{AcpEvent, CompactionAction};
use orca_protocol::{AcpEventNotification, DaemonNotification};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

const COMPACTION_TICK_INTERVAL: Duration = Duration::from_secs(5);

/// Restores persisted `compaction_deadline_at` values from `CoreDb` on daemon boot.
pub async fn restore_persisted_deadlines(state: &Arc<DaemonState>) -> usize {
    let Ok(sessions) = state.core_db.list_agent_sessions(None) else {
        return 0;
    };
    let mut restored = 0;
    let mut comp = state.compaction.lock().await;
    for sess in sessions {
        if let Some(deadline_at) = sess.compaction_deadline_at {
            comp.restore_deadline(&sess.id, deadline_at);
            restored += 1;
        }
    }
    if restored > 0 {
        info!("restored {restored} persisted idle-compaction deadline(s)");
    }
    restored
}

/// Spawns the 5-second background idle-compaction ticker.
pub fn spawn_compaction_loop(state: Arc<DaemonState>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(COMPACTION_TICK_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                _ = interval.tick() => {
                    run_compaction_tick(&state, Utc::now().timestamp_millis()).await;
                }
            }
        }
    });
}

pub async fn run_compaction_tick(state: &Arc<DaemonState>, now_ms: i64) {
    let due = {
        let mut comp = state.compaction.lock().await;
        comp.poll_fire_due(now_ms)
    };

    for (session_id, compaction_turn_id) in due {
        let Some(mut rec) = state.core_db.get_agent_session(&session_id).ok().flatten() else {
            continue;
        };

        // Mark compaction turn start in the state machine.
        {
            let mut comp = state.compaction.lock().await;
            comp.on_turn_start(&session_id, &compaction_turn_id);
        }

        emit_compaction_state(state, &session_id, rec.context_epoch, "running", None);

        let _ = state.core_db.drop_analysis_before_final(&session_id);
        let maybe_acp = state.active_sessions.lock().await.get(&session_id).cloned();
        let preserve_instr =
            crate::working_state::build_compaction_preserve_instructions(state, &session_id);
        let phase = match maybe_acp {
            None => {
                rec.compaction_deadline_at = None;
                rec.updated_at = Utc::now().timestamp_millis();
                let _ = state.core_db.upsert_agent_session(&rec);
                "skipped"
            }
            Some(acp) => match acp.compact(preserve_instr.as_deref()).await {
                Ok(_) => {
                    rec.context_epoch += 1;
                    rec.compaction_deadline_at = None;
                    rec.updated_at = Utc::now().timestamp_millis();
                    let _ = state.core_db.upsert_agent_session(&rec);
                    "completed"
                }
                Err(e) => {
                    warn!("idle compaction failed for session {session_id}: {e}");
                    rec.compaction_deadline_at = None;
                    rec.updated_at = Utc::now().timestamp_millis();
                    let _ = state.core_db.upsert_agent_session(&rec);
                    "failed"
                }
            },
        };

        emit_compaction_state(state, &session_id, rec.context_epoch, phase, None);

        let action = {
            let mut comp = state.compaction.lock().await;
            comp.on_turn_end(&session_id, &compaction_turn_id)
        };

        // Preserve race-free invariant: ONLY release the idle ACP process if on_turn_end confirms ReleaseIdleSession.
        if action == CompactionAction::ReleaseIdleSession {
            if let Some(acp) = state.active_sessions.lock().await.remove(&session_id) {
                let _ = acp.close().await;
            }
            state.brain_observers.lock().await.remove(&session_id);
            emit_compaction_state(state, &session_id, rec.context_epoch, "released", None);
        }
    }
}

pub fn emit_compaction_state(
    state: &Arc<DaemonState>,
    session_id: &str,
    context_epoch: i64,
    phase: &str,
    deadline_at_ms: Option<i64>,
) {
    let ev = AcpEvent::CompactionState {
        phase: phase.to_string(),
        deadline_at_ms,
        context_epoch,
    };
    if let Ok(payload) = serde_json::to_value(&ev) {
        if let Ok(seq) = state.core_db.append_journal_event(
            session_id,
            context_epoch,
            None,
            "acp.event",
            &payload,
            None,
        ) {
            state
                .event_bus
                .publish(DaemonNotification::AcpEvent(AcpEventNotification {
                    session_id: session_id.to_string(),
                    seq,
                    epoch: context_epoch,
                    turn_id: None,
                    event: payload,
                }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::watchers::WorktreeWatcherRegistry;
    use orca_acp::{CompactionConfig, IdleCompactionController};
    use orca_mcp::SharedMcpHost;
    use orca_protocol::{
        AgentKind, AgentSessionRecord, PermissionMode, ProjectConfig, ProjectRecord, WorktreeKind,
        WorktreeRecord,
    };
    use orca_pty::PtyHost;
    use orca_storage::{CoreDb, IndexDb};
    use std::collections::HashMap;
    use tempfile::tempdir;
    use tokio::sync::{Mutex, Notify};

    #[tokio::test]
    async fn restore_persisted_deadlines_hydrates_controller_and_never_kills_racing_user_turn() {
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
        core_db
            .upsert_agent_session(&AgentSessionRecord {
                id: "sess-1".into(),
                project_id: "p1".into(),
                worktree_id: "wt1".into(),
                agent_kind: AgentKind::Copilot,
                native_session_id: Some("nat-1".into()),
                model: None,
                permission_mode: PermissionMode::Auto,
                context_epoch: 1,
                compaction_deadline_at: Some(10_000),
                last_usage: None,
                status: "live".into(),
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();

        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(dir.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(CompactionConfig::default())),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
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

        let restored = restore_persisted_deadlines(&state).await;
        assert_eq!(restored, 1);

        // User turn starts before tick fires -> tick must NOT fire compaction.
        {
            let mut comp = state.compaction.lock().await;
            comp.on_turn_start("sess-1", "user-turn-1");
            assert!(comp.poll_fire_due(20_000).is_empty());
        }
    }
}
