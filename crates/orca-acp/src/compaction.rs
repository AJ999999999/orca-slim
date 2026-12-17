use orca_protocol::ContextUsage;
use std::collections::HashMap;

pub const FIVE_MIN_MS: u64 = 5 * 60 * 1000;
pub const ONE_HOUR_MS: u64 = 60 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct CompactionConfig {
    /// Fraction of prompt-cache TTL at which to trigger warm compaction (default 0.90).
    pub trigger_ttl_fraction: f64,
    /// Minimum margin before cache expiry to avoid compacting on a cold cache.
    pub min_margin_before_expiry_ms: u64,
    /// Fallback occupancy ratio when `auto_compact_at_tokens` is absent.
    pub fallback_window_ratio: f64,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            trigger_ttl_fraction: 0.90,
            min_margin_before_expiry_ms: 20_000,
            fallback_window_ratio: 0.75,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionAction {
    /// Session is eligible for warm-cache compaction; persist `deadline_at_ms`.
    Schedule { deadline_at_ms: i64 },
    /// Trigger `compact` now using `compaction_turn_id`.
    FireCompaction { compaction_turn_id: String },
    /// The compaction's own turn completed — safe to release idle provider process.
    ReleaseIdleSession,
    /// No action needed.
    None,
}

#[derive(Debug, Clone)]
struct SessionCompactionState {
    deadline_at_ms: Option<i64>,
    /// Keyed strictly to the compaction's OWN turn_id (fixes P0-2 active-session kill race!).
    pending_compaction_turn_id: Option<String>,
    compaction_turn_running: bool,
    active_user_turn_id: Option<String>,
    auto_compact_disabled: bool,
}

/// Turn-ID-keyed warm-cache idle compaction state machine:
/// - Supports both 5-minute and 1-hour prompt caches and 200k/1M windows.
/// - Persists `deadline_at_ms` across daemon restarts.
/// - Respects `auto_compact_disabled` regardless of usage report kind.
/// - NEVER kills a user's active session when a user turn races with `fire()`.
pub struct IdleCompactionController {
    cfg: CompactionConfig,
    sessions: HashMap<String, SessionCompactionState>,
}

impl IdleCompactionController {
    pub fn new(cfg: CompactionConfig) -> Self {
        Self {
            cfg,
            sessions: HashMap::new(),
        }
    }

    pub fn set_auto_compact_disabled(&mut self, session_id: &str, disabled: bool) {
        let entry = self.entry(session_id);
        entry.auto_compact_disabled = disabled;
        if disabled {
            entry.deadline_at_ms = None;
        }
    }

    /// Restores a persisted deadline from `orca-core.db` after daemon restart.
    pub fn restore_deadline(&mut self, session_id: &str, deadline_at_ms: i64) {
        self.entry(session_id).deadline_at_ms = Some(deadline_at_ms);
    }

    pub fn is_auto_compact_disabled(&self, session_id: &str) -> bool {
        self.sessions
            .get(session_id)
            .map(|s| s.auto_compact_disabled)
            .unwrap_or(false)
    }

    pub fn deadline_for(&self, session_id: &str) -> Option<i64> {
        self.sessions.get(session_id).and_then(|s| s.deadline_at_ms)
    }

    /// Scans all tracked sessions and fires any whose compaction deadline is due.
    /// Returns `(session_id, compaction_turn_id)` pairs ready to run.
    pub fn poll_fire_due(&mut self, now_ms: i64) -> Vec<(String, String)> {
        let candidate_ids: Vec<String> = self
            .sessions
            .iter()
            .filter_map(|(sid, st)| {
                if !st.auto_compact_disabled
                    && st.active_user_turn_id.is_none()
                    && st.pending_compaction_turn_id.is_none()
                    && st.deadline_at_ms.is_some_and(|d| now_ms >= d)
                {
                    Some(sid.clone())
                } else {
                    None
                }
            })
            .collect();

        let mut fired = Vec::new();
        for sid in candidate_ids {
            let turn_id = format!("compact-{}", uuid::Uuid::new_v4());
            if let CompactionAction::FireCompaction { compaction_turn_id } =
                self.poll_fire(&sid, now_ms, turn_id)
            {
                fired.push((sid, compaction_turn_id));
            }
        }
        fired
    }

    /// Evaluates whether a session should schedule warm-cache compaction after a turn ends.
    pub fn on_usage_observed(
        &mut self,
        session_id: &str,
        usage: &ContextUsage,
        now_ms: i64,
    ) -> CompactionAction {
        let cfg = self.cfg.clone();
        let entry = self.entry(session_id);
        if entry.auto_compact_disabled || entry.active_user_turn_id.is_some() {
            return CompactionAction::None;
        }

        let ttl_ms = match usage.cache_ttl_ms {
            Some(t) if t >= FIVE_MIN_MS => t,
            _ => return CompactionAction::None,
        };

        let threshold = usage.auto_compact_at_tokens.or_else(|| {
            usage
                .context_window
                .map(|w| ((w as f64) * cfg.fallback_window_ratio) as u64)
        });
        let Some(min_tokens) = threshold else {
            return CompactionAction::None;
        };
        if usage.used_tokens < min_tokens {
            return CompactionAction::None;
        }

        let margin = if ttl_ms >= ONE_HOUR_MS {
            120_000 // 2 minutes before 1h expiry
        } else {
            cfg.min_margin_before_expiry_ms
        };
        let target_offset = ((ttl_ms as f64) * cfg.trigger_ttl_fraction) as u64;
        let capped_offset = target_offset.min(ttl_ms.saturating_sub(margin));
        let deadline_at_ms = now_ms + capped_offset as i64;
        entry.deadline_at_ms = Some(deadline_at_ms);

        CompactionAction::Schedule { deadline_at_ms }
    }

    /// Fires compaction when `now_ms >= deadline_at_ms` and no user turn is active.
    pub fn poll_fire(
        &mut self,
        session_id: &str,
        now_ms: i64,
        compaction_turn_id: impl Into<String>,
    ) -> CompactionAction {
        let entry = self.entry(session_id);
        if entry.auto_compact_disabled
            || entry.active_user_turn_id.is_some()
            || entry.pending_compaction_turn_id.is_some()
        {
            return CompactionAction::None;
        }
        let Some(deadline) = entry.deadline_at_ms else {
            return CompactionAction::None;
        };
        if now_ms < deadline {
            return CompactionAction::None;
        }

        let tid = compaction_turn_id.into();
        entry.deadline_at_ms = None;
        entry.pending_compaction_turn_id = Some(tid.clone());
        entry.compaction_turn_running = false;
        CompactionAction::FireCompaction {
            compaction_turn_id: tid,
        }
    }

    /// Observed turn start: distinguishes the compaction turn from a racing user turn.
    pub fn on_turn_start(&mut self, session_id: &str, turn_id: &str) {
        let entry = self.entry(session_id);
        if entry.pending_compaction_turn_id.as_deref() == Some(turn_id) {
            entry.compaction_turn_running = true;
        } else {
            // A user turn started! Cancel any pending idle release so we NEVER kill a live user turn.
            entry.active_user_turn_id = Some(turn_id.to_string());
            entry.pending_compaction_turn_id = None;
            entry.compaction_turn_running = false;
            entry.deadline_at_ms = None;
        }
    }

    /// Observed turn end: ONLY releases the idle provider if the ended turn IS the compaction turn.
    pub fn on_turn_end(&mut self, session_id: &str, turn_id: &str) -> CompactionAction {
        let entry = self.entry(session_id);
        if entry.active_user_turn_id.as_deref() == Some(turn_id) {
            entry.active_user_turn_id = None;
            return CompactionAction::None;
        }
        if entry.pending_compaction_turn_id.as_deref() == Some(turn_id)
            && entry.compaction_turn_running
        {
            entry.pending_compaction_turn_id = None;
            entry.compaction_turn_running = false;
            return CompactionAction::ReleaseIdleSession;
        }
        CompactionAction::None
    }

    fn entry(&mut self, session_id: &str) -> &mut SessionCompactionState {
        self.sessions
            .entry(session_id.to_string())
            .or_insert(SessionCompactionState {
                deadline_at_ms: None,
                pending_compaction_turn_id: None,
                compaction_turn_running: false,
                active_user_turn_id: None,
                auto_compact_disabled: false,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_turn_racing_with_compaction_never_kills_active_session() {
        let mut ctrl = IdleCompactionController::new(CompactionConfig::default());
        let usage = ContextUsage {
            used_tokens: 160_000,
            context_window: Some(200_000),
            cache_read_tokens: 140_000,
            cache_write_tokens: 20_000,
            auto_compact_at_tokens: Some(150_000),
            cache_ttl_ms: Some(FIVE_MIN_MS), // 5-minute cache supported!
        };

        let sched = ctrl.on_usage_observed("s1", &usage, 1_000);
        let deadline = match sched {
            CompactionAction::Schedule { deadline_at_ms } => deadline_at_ms,
            other => panic!("expected Schedule, got {other:?}"),
        };
        assert_eq!(deadline, 1_000 + 270_000); // 90% of 5m = 270s

        // Compaction fires with turn id "compact-1"
        assert_eq!(
            ctrl.poll_fire("s1", deadline, "compact-1"),
            CompactionAction::FireCompaction {
                compaction_turn_id: "compact-1".into()
            }
        );

        // User submits a turn BEFORE compact-1 starts -> must cancel idle release!
        ctrl.on_turn_start("s1", "user-turn-99");
        assert_eq!(ctrl.on_turn_end("s1", "user-turn-99"), CompactionAction::None);
    }

    #[test]
    fn compaction_own_turn_releases_idle_session_cleanly() {
        let mut ctrl = IdleCompactionController::new(CompactionConfig::default());
        ctrl.restore_deadline("s2", 50_000);
        assert_eq!(
            ctrl.poll_fire("s2", 50_000, "compact-2"),
            CompactionAction::FireCompaction {
                compaction_turn_id: "compact-2".into()
            }
        );
        ctrl.on_turn_start("s2", "compact-2");
        assert_eq!(
            ctrl.on_turn_end("s2", "compact-2"),
            CompactionAction::ReleaseIdleSession
        );
    }
}
