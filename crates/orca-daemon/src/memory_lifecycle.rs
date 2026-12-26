//! Evidence-gated memory lifecycle.
//!
//! Two admission routes and two drop routes, all driven by recorded outcomes
//! (`knowledge_citations`, `survived_challenge`) rather than by prose quality:
//!
//! - Promote `candidate -> active` (advisory trust only, never global/trusted_kernel):
//!   * survived an adversarial dream-court trial (`survived_challenge >= 1`), or
//!   * earned by outcome evidence (`helped_count >= 2` and `harmed_count == 0`),
//!   in both cases only when `evidence_status == "verified"`.
//! - Retire `active -> retired`:
//!   * `falsified`: `harmed_count >= 1` and `harmed_count > helped_count`
//!   * `stale`: `impression_count >= 10`, never `used`, never `helped` (retrieved a lot, never mattered)
//!
//! Entries with `manual_override` are never touched automatically.

use crate::dispatch::DaemonState;
use crate::working_state::project_slug;
use chrono::Utc;
use orca_storage::{CoreDb, IndexDb, KnowledgeEntryRecord, StorageResult};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tracing::info;

/// Minimum `helped` outcomes required to promote a candidate without a dream trial.
pub const PROMOTE_MIN_HELPED: i64 = 2;
/// Impressions without any `used` event after which an active entry is considered stale.
pub const STALE_MIN_IMPRESSIONS: i64 = 10;
/// Threshold at which a repeatedly helpful prose rule should graduate into a deterministic hook/lint.
pub const GRADUATE_MIN_HELPED: i64 = 5;

const LIFECYCLE_INITIAL_DELAY: Duration = Duration::from_secs(60);
const LIFECYCLE_DAILY_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LifecycleReport {
    /// Candidates promoted to `active` (advisory).
    pub promoted: Vec<String>,
    /// Active entries retired because outcome evidence falsified them.
    pub retired_falsified: Vec<String>,
    /// Active entries retired because they were repeatedly retrieved but never used.
    pub retired_stale: Vec<String>,
    /// Active workaround entries retired because their 45-day TTL expired.
    #[serde(default)]
    pub retired_expired: Vec<String>,
    /// Entries that qualified for an automatic action but carry `manual_override`.
    pub skipped_manual_override: usize,
    /// Number of high-frequency active prose rules ready to graduate to a deterministic hook/lint.
    #[serde(default)]
    pub graduation_ready_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleDecision {
    PromoteBySurvival,
    PromoteByOutcome,
    RetireFalsified,
    RetireStale,
    Keep,
}

/// Pure decision function over one entry's recorded telemetry.
pub fn decide(entry: &KnowledgeEntryRecord) -> LifecycleDecision {
    match entry.status.as_str() {
        "candidate" => {
            if entry.evidence_status != "verified" {
                return LifecycleDecision::Keep;
            }
            if entry.survived_challenge >= 1 {
                LifecycleDecision::PromoteBySurvival
            } else if entry.helped_count >= PROMOTE_MIN_HELPED && entry.harmed_count == 0 {
                LifecycleDecision::PromoteByOutcome
            } else {
                LifecycleDecision::Keep
            }
        }
        "active" => {
            let falsified = entry.harmed_count >= 1 && entry.harmed_count > entry.helped_count;
            let stale = entry.impression_count >= STALE_MIN_IMPRESSIONS
                && entry.used_count == 0
                && entry.helped_count == 0;
            if falsified {
                LifecycleDecision::RetireFalsified
            } else if stale {
                LifecycleDecision::RetireStale
            } else {
                LifecycleDecision::Keep
            }
        }
        _ => LifecycleDecision::Keep,
    }
}

/// Applies lifecycle decisions to every entry in the database (including expired workarounds).
pub fn evaluate(db: &CoreDb, now_ms: i64) -> StorageResult<LifecycleReport> {
    let mut report = LifecycleReport::default();
    let entries = db.list_knowledge_entries(None, None, None, 1000)?;
    for entry in entries {
        if entry.status == "active"
            && entry.expires_at.is_some_and(|exp| exp <= now_ms)
            && !entry.manual_override
        {
            if db.retire_knowledge_entry(&entry.id, false, now_ms).is_ok() {
                report.retired_expired.push(entry.id.clone());
            }
            continue;
        }
        let decision = decide(&entry);
        if decision == LifecycleDecision::Keep {
            continue;
        }
        if entry.manual_override {
            report.skipped_manual_override += 1;
            continue;
        }
        match decision {
            LifecycleDecision::PromoteBySurvival | LifecycleDecision::PromoteByOutcome => {
                let promoted_by = if decision == LifecycleDecision::PromoteBySurvival {
                    "dream_court"
                } else {
                    "outcome_evidence"
                };
                match db.promote_knowledge_entry(
                    &entry.id,
                    &entry.scope,
                    entry.scope_id.as_deref(),
                    "advisory",
                    Some(promoted_by),
                    false,
                    now_ms,
                ) {
                    Ok(_) => {
                        let _ = db.record_governance_event(
                            "candidate_promoted",
                            entry.scope_id.as_deref(),
                            Some(&entry.id),
                            &json!({
                                "promoted_by": promoted_by,
                                "survived_challenge": entry.survived_challenge,
                                "helped_count": entry.helped_count,
                            })
                            .to_string(),
                            now_ms,
                        );
                        report.promoted.push(entry.id.clone());
                    }
                    // e.g. a global-scope candidate requires human promotion; leave it alone.
                    Err(_) => {}
                }
            }
            LifecycleDecision::RetireFalsified | LifecycleDecision::RetireStale => {
                let reason = if decision == LifecycleDecision::RetireFalsified {
                    "falsified"
                } else {
                    "stale"
                };
                match db.retire_knowledge_entry(&entry.id, false, now_ms) {
                    Ok(_) => {
                        let _ = db.record_governance_event(
                            "candidate_rejected",
                            entry.scope_id.as_deref(),
                            Some(&entry.id),
                            &json!({
                                "retired_by": "memory_lifecycle",
                                "reason": reason,
                                "harmed_count": entry.harmed_count,
                                "helped_count": entry.helped_count,
                                "impression_count": entry.impression_count,
                                "used_count": entry.used_count,
                            })
                            .to_string(),
                            now_ms,
                        );
                        if decision == LifecycleDecision::RetireFalsified {
                            report.retired_falsified.push(entry.id.clone());
                        } else {
                            report.retired_stale.push(entry.id.clone());
                        }
                    }
                    Err(_) => {}
                }
            }
            LifecycleDecision::Keep => {}
        }
    }
    report.graduation_ready_count = list_graduation_candidates(db).len();
    Ok(report)
}

/// Evaluates lifecycle GC and mirrors retired/promoted status into `IndexDb::knowledge_fts`.
pub fn evaluate_and_sync_fts(
    core_db: &CoreDb,
    index_db: &IndexDb,
    now_ms: i64,
) -> StorageResult<LifecycleReport> {
    let report = evaluate(core_db, now_ms)?;
    for id in report
        .retired_falsified
        .iter()
        .chain(report.retired_stale.iter())
        .chain(report.retired_expired.iter())
    {
        let _ = index_db.delete_knowledge_fts(id);
    }
    for id in &report.promoted {
        if let Ok(Some(e)) = core_db.get_knowledge_entry(id) {
            let _ = index_db.upsert_knowledge_fts(
                &e.id,
                &e.scope,
                e.scope_id.as_deref(),
                &e.kind,
                &e.status,
                &e.trust_tier,
                &e.title,
                &e.body,
                e.updated_at,
            );
        }
    }
    let _ = index_db.prune_expired_synaptic_tags(now_ms);
    Ok(report)
}

/// Returns active prose knowledge entries that have fired frequently (`helped >= 5` or `used >= 5`)
/// and are candidates to graduate into a deterministic hook/linter rule (`superseded_by: rule:*`).
pub fn list_graduation_candidates(db: &CoreDb) -> Vec<KnowledgeEntryRecord> {
    db.list_knowledge_entries(None, None, Some("active"), 500)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| {
            e.superseded_by.is_none()
                && (e.helped_count >= GRADUATE_MIN_HELPED || e.used_count >= GRADUATE_MIN_HELPED)
        })
        .collect()
}

/// Records implicit interactive outcome telemetry (`used` + `helped` on clean sessions, or `harmed`
/// when a session hits an error/correction) for every knowledge entry impressed during `session_id`.
/// Idempotent per `(session_id, knowledge_id)`.
pub fn attribute_session_outcomes(
    core_db: &CoreDb,
    session_id: &str,
    project_id: &str,
    had_error_or_correction: bool,
    now_ms: i64,
) -> usize {
    let Ok(citations) = core_db.list_knowledge_citations_for_session(session_id) else {
        return 0;
    };
    let mut impressed: HashSet<String> = HashSet::new();
    let mut already_attributed: HashSet<String> = HashSet::new();
    let mut already_used: HashSet<String> = HashSet::new();
    for (kid, ev) in citations {
        match ev.as_str() {
            "impressed" => {
                impressed.insert(kid);
            }
            "used" => {
                already_used.insert(kid);
            }
            "helped" | "harmed" => {
                already_attributed.insert(kid);
            }
            _ => {}
        }
    }
    let mut count = 0usize;
    for kid in impressed {
        if already_attributed.contains(&kid) {
            continue;
        }
        if had_error_or_correction {
            if core_db
                .record_knowledge_event(
                    &kid,
                    None,
                    Some(session_id),
                    "harmed",
                    Some(&format!("session_error:{session_id}")),
                    Some(project_id),
                    now_ms,
                )
                .is_ok()
            {
                count += 1;
            }
        } else {
            if !already_used.contains(&kid) {
                let _ = core_db.record_knowledge_event(
                    &kid,
                    None,
                    Some(session_id),
                    "used",
                    Some(&format!("session_clean:{session_id}")),
                    Some(project_id),
                    now_ms,
                );
            }
            if core_db
                .record_knowledge_event(
                    &kid,
                    None,
                    Some(session_id),
                    "helped",
                    Some(&format!("session_clean:{session_id}")),
                    Some(project_id),
                    now_ms,
                )
                .is_ok()
            {
                count += 1;
            }
        }
    }
    count
}

/// Graduates a high-frequency prose rule into a deterministic rule stub under
/// `<ledger_dir>/rules/<slug>.md`, sets `superseded_by = rule:<slug>`, and retires it from FTS.
pub fn graduate_entry_to_rule(
    core_db: &CoreDb,
    index_db: &IndexDb,
    ledger_dir: &Path,
    knowledge_id: &str,
    custom_rule_ref: Option<&str>,
    now_ms: i64,
) -> Result<(KnowledgeEntryRecord, String), String> {
    let entry = core_db
        .get_knowledge_entry(knowledge_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("knowledge entry not found: {knowledge_id}"))?;
    let slug = project_slug(&entry.id);
    let rule_ref = custom_rule_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("rule:{slug}"));

    let rules_dir = ledger_dir.join("rules");
    let _ = std::fs::create_dir_all(&rules_dir);
    let rule_path = rules_dir.join(format!("{slug}.md"));
    let stub = format!(
        "# Deterministic Guard Rule: {rule_ref}\n\n\
- **Graduated from:** `{}` (`helped={} used={}`)\n\
- **Scope:** `{}` ({})\n\
- **Rule:** {}\n\n\
## Evidence\n\
{}\n",
        entry.id,
        entry.helped_count,
        entry.used_count,
        entry.scope,
        entry.scope_id.as_deref().unwrap_or("global"),
        entry.title,
        entry.body
    );
    let _ = std::fs::write(&rule_path, stub);

    let retired = core_db
        .graduate_knowledge_to_rule(&entry.id, &rule_ref, now_ms)
        .map_err(|e| e.to_string())?;
    let _ = index_db.delete_knowledge_fts(&entry.id);
    Ok((retired, rule_path.display().to_string()))
}

/// Runs automatic background lifecycle GC (startup +60s, then daily) without requiring manual schedules.
pub fn spawn_lifecycle_gc_loop(state: Arc<DaemonState>) {
    tokio::spawn(async move {
        tokio::select! {
            _ = state.shutdown.notified() => return,
            _ = tokio::time::sleep(LIFECYCLE_INITIAL_DELAY) => {}
        }
        let run_once = |st: Arc<DaemonState>| async move {
            let now = Utc::now().timestamp_millis();
            if let Ok(Ok(rep)) = tokio::task::spawn_blocking(move || {
                evaluate_and_sync_fts(&st.core_db, &st.index_db, now)
            })
            .await
            {
                if !rep.promoted.is_empty()
                    || !rep.retired_falsified.is_empty()
                    || !rep.retired_stale.is_empty()
                    || !rep.retired_expired.is_empty()
                {
                    info!(
                        "memory_lifecycle GC: promoted={} falsified={} stale={} expired={} grad_ready={}",
                        rep.promoted.len(),
                        rep.retired_falsified.len(),
                        rep.retired_stale.len(),
                        rep.retired_expired.len(),
                        rep.graduation_ready_count
                    );
                }
            }
        };
        run_once(Arc::clone(&state)).await;
        let mut interval = tokio::time::interval(LIFECYCLE_DAILY_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                _ = interval.tick() => run_once(Arc::clone(&state)).await,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{MaterialFact, NarrowingClause};
    use orca_storage::NewKnowledgeEntryInput;

    fn seed(
        db: &CoreDb,
        id: &str,
        status: &str,
        evidence_status: &str,
        manual_override: bool,
    ) {
        db.insert_knowledge_entry(&NewKnowledgeEntryInput {
            id: id.into(),
            scope: "app".into(),
            scope_id: Some("billing-api".into()),
            kind: "judgment".into(),
            status: status.into(),
            trust_tier: "advisory".into(),
            title: format!("entry {id}"),
            body: "prose".into(),
            applies_when: None,
            failure_boundary: None,
            provenance_json: "{}".into(),
            evidence_status: evidence_status.into(),
            evidence_ref: None,
            conflict_with: None,
            manual_override,
            expires_at: None,
            now_ms: 1_000,
            source_file: None,
            source_hash: None,
            trigger_traits: vec![],
            authority_level: "project_adr".into(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: None,
            material_facts: vec![MaterialFact::new("claim", "quote long enough to gate", "ref")],
            narrowing_clauses: vec![NarrowingClause::new("app_id=prod", None)],
        })
        .unwrap();
    }

    #[test]
    fn promotes_only_verified_candidates_with_survival_or_earned_outcomes() {
        let db = CoreDb::open_in_memory().unwrap();
        seed(&db, "kn-survived", "candidate", "verified", false);
        seed(&db, "kn-earned", "candidate", "verified", false);
        seed(&db, "kn-unverified", "candidate", "partial_verified", false);
        seed(&db, "kn-harmed", "candidate", "verified", false);

        // survived_challenge is set through the dream court; emulate with the counter.
        db.mark_knowledge_survived_challenge("kn-survived", 2_000).unwrap();
        // mark_knowledge_survived_challenge increments on active too; use it for unverified
        // to prove evidence_status still blocks promotion.
        db.mark_knowledge_survived_challenge("kn-unverified", 2_000).unwrap();
        for _ in 0..PROMOTE_MIN_HELPED {
            db.record_knowledge_event("kn-earned", None, None, "helped", None, None, 2_000)
                .unwrap();
        }
        for _ in 0..PROMOTE_MIN_HELPED {
            db.record_knowledge_event("kn-harmed", None, None, "helped", None, None, 2_000)
                .unwrap();
        }
        db.record_knowledge_event("kn-harmed", None, None, "harmed", None, None, 2_000)
            .unwrap();

        let report = evaluate(&db, 3_000).unwrap();
        assert_eq!(report.promoted.len(), 2);
        assert!(report.promoted.contains(&"kn-survived".to_string()));
        assert!(report.promoted.contains(&"kn-earned".to_string()));
        assert_eq!(
            db.get_knowledge_entry("kn-unverified").unwrap().unwrap().status,
            "candidate"
        );
        assert_eq!(
            db.get_knowledge_entry("kn-harmed").unwrap().unwrap().status,
            "candidate"
        );
        let earned = db.get_knowledge_entry("kn-earned").unwrap().unwrap();
        assert_eq!(earned.status, "active");
        assert_eq!(earned.trust_tier, "advisory");
        assert_eq!(earned.promoted_by.as_deref(), Some("outcome_evidence"));
        let survived = db.get_knowledge_entry("kn-survived").unwrap().unwrap();
        assert_eq!(survived.promoted_by.as_deref(), Some("dream_court"));
    }

    #[test]
    fn retires_falsified_and_stale_active_entries_but_never_manual_override() {
        let db = CoreDb::open_in_memory().unwrap();
        seed(&db, "kn-falsified", "active", "verified", false);
        seed(&db, "kn-stale", "active", "verified", false);
        seed(&db, "kn-used-often", "active", "verified", false);
        seed(&db, "kn-pinned", "active", "verified", true);

        db.record_knowledge_event("kn-falsified", None, None, "harmed", None, None, 2_000)
            .unwrap();
        for _ in 0..STALE_MIN_IMPRESSIONS {
            db.record_knowledge_event("kn-stale", None, None, "impressed", None, None, 2_000)
                .unwrap();
            db.record_knowledge_event("kn-used-often", None, None, "impressed", None, None, 2_000)
                .unwrap();
        }
        db.record_knowledge_event("kn-used-often", None, None, "used", None, None, 2_000)
            .unwrap();
        for _ in 0..5 {
            db.record_knowledge_event("kn-pinned", None, None, "harmed", None, None, 2_000)
                .unwrap();
        }

        let report = evaluate(&db, 3_000).unwrap();
        assert_eq!(report.retired_falsified, vec!["kn-falsified".to_string()]);
        assert_eq!(report.retired_stale, vec!["kn-stale".to_string()]);
        assert_eq!(report.skipped_manual_override, 1);
        assert_eq!(
            db.get_knowledge_entry("kn-falsified").unwrap().unwrap().status,
            "retired"
        );
        assert_eq!(
            db.get_knowledge_entry("kn-stale").unwrap().unwrap().status,
            "retired"
        );
        assert_eq!(
            db.get_knowledge_entry("kn-used-often").unwrap().unwrap().status,
            "active"
        );
        assert_eq!(
            db.get_knowledge_entry("kn-pinned").unwrap().unwrap().status,
            "active"
        );
    }

    #[test]
    fn helped_outcomes_protect_against_falsification() {
        let db = CoreDb::open_in_memory().unwrap();
        seed(&db, "kn-mixed", "active", "verified", false);
        db.record_knowledge_event("kn-mixed", None, None, "harmed", None, None, 2_000)
            .unwrap();
        db.record_knowledge_event("kn-mixed", None, None, "helped", None, None, 2_000)
            .unwrap();
        let report = evaluate(&db, 3_000).unwrap();
        assert!(report.retired_falsified.is_empty());
        assert_eq!(
            db.get_knowledge_entry("kn-mixed").unwrap().unwrap().status,
            "active"
        );
    }

    #[test]
    fn attributes_session_outcomes_and_graduates_frequent_rules() {
        let dir = tempfile::tempdir().unwrap();
        let db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        seed(&db, "k-freq", "active", "verified", false);
        index_db
            .upsert_knowledge_fts(
                "k-freq",
                "app",
                Some("billing-api"),
                "judgment",
                "active",
                "advisory",
                "entry k-freq",
                "prose",
                1_000,
            )
            .unwrap();

        for i in 0..5 {
            let sid = format!("sess-{i}");
            db.record_knowledge_event(
                "k-freq",
                None,
                Some(&sid),
                "impressed",
                None,
                Some("billing-api"),
                2_000 + i,
            )
            .unwrap();
            assert_eq!(
                attribute_session_outcomes(&db, &sid, "billing-api", false, 2_100 + i),
                1
            );
            assert_eq!(
                attribute_session_outcomes(&db, &sid, "billing-api", false, 2_200 + i),
                0
            );
        }

        let grads = list_graduation_candidates(&db);
        assert_eq!(grads.len(), 1);
        assert_eq!(grads[0].id, "k-freq");

        let (retired, rule_path) =
            graduate_entry_to_rule(&db, &index_db, dir.path(), "k-freq", None, 5_000).unwrap();
        assert_eq!(retired.status, "retired");
        assert!(retired
            .superseded_by
            .as_deref()
            .unwrap()
            .starts_with("rule:"));
        assert!(std::path::Path::new(&rule_path).is_file());
        assert!(index_db
            .search_knowledge_fts_terms("k-freq", true, 5)
            .unwrap()
            .is_empty());
    }
}
