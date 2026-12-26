//! Earned autonomy: bots widen from Ask to Auto only by policy, per app, and lose it again
//! when their outcome record degrades.
//!
//! A contract opts into earned autonomy by declaring `autonomy_policy.min_clean_streak`.
//! When enabled, `envelope.permission_ceiling: auto` is a *cap*, not a grant: the writer
//! runs with `Auto` for an app only while an unexpired active `autonomy_grants` row exists
//! for `(bot, app)`. The grant is earned when the bot's decision record satisfies the
//! policy (clean streak, zero critic false passes, enough decided work) and is revoked on
//! the first policy violation. Contracts without an autonomy policy keep their static
//! ceiling semantics for backward compatibility.

use orca_context::BotRegistry;
use orca_protocol::{BotContract, BotId, PermissionMode};
use orca_storage::{CoreDb, StorageResult};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GrantedAutonomy {
    pub bot_id: String,
    pub app_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeniedAutonomy {
    pub bot_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutonomyReport {
    /// Bots whose contract opts into earned autonomy.
    pub evaluated_bots: usize,
    /// Newly created grants this pass.
    pub granted: Vec<GrantedAutonomy>,
    /// Bots that had at least one active grant revoked this pass.
    pub revoked: Vec<String>,
    /// Bots that did not qualify, with the blocking reason.
    pub denied: Vec<DeniedAutonomy>,
}

/// Evaluates every policy-enabled contract and reconciles grants with the outcome record.
pub fn evaluate(db: &CoreDb, registry: &BotRegistry, now_ms: i64) -> StorageResult<AutonomyReport> {
    let mut report = AutonomyReport::default();
    let mut contracts: Vec<&BotContract> = registry.contracts.values().collect();
    contracts.sort_by(|a, b| a.id.cmp(&b.id));
    for contract in contracts {
        let Some(min_streak) = contract.autonomy_policy.min_clean_streak else {
            continue;
        };
        report.evaluated_bots += 1;
        let Some(bot_id) = BotId::from_str(&contract.id) else {
            continue;
        };

        if contract.envelope.permission_ceiling != PermissionMode::Auto {
            let revoked = db.revoke_autonomy_grants(&contract.id, "ceiling_below_auto", now_ms)?;
            if revoked > 0 {
                report.revoked.push(contract.id.clone());
            }
            report.denied.push(DeniedAutonomy {
                bot_id: contract.id.clone(),
                reason: "ceiling_below_auto".into(),
            });
            continue;
        }

        let metrics = db.compute_bot_metrics(bot_id)?;
        let min_streak = u64::from(min_streak);
        let qualifies = metrics.clean_streak >= min_streak
            && metrics.critic_false_pass_count == 0
            && metrics.total_decided >= min_streak;
        if !qualifies {
            let reason = if metrics.critic_false_pass_count > 0 {
                "critic_false_pass"
            } else if metrics.clean_streak < min_streak {
                "clean_streak_below_policy"
            } else {
                "insufficient_decided_work"
            };
            let revoked = db.revoke_autonomy_grants(&contract.id, reason, now_ms)?;
            if revoked > 0 {
                report.revoked.push(contract.id.clone());
            }
            report.denied.push(DeniedAutonomy {
                bot_id: contract.id.clone(),
                reason: reason.into(),
            });
            continue;
        }

        let evidence = json!({
            "clean_streak": metrics.clean_streak,
            "total_decided": metrics.total_decided,
            "critic_false_pass_count": metrics.critic_false_pass_count,
            "min_clean_streak": min_streak,
            "contract_version": contract.contract_version,
        })
        .to_string();
        for app_id in db.list_bot_decided_apps(&contract.id)? {
            if !contract.autonomy_policy.eligible_tiers.is_empty() {
                let tier = db
                    .get_project_state_card(&app_id)
                    .ok()
                    .flatten()
                    .map(|card| card.app_tier)
                    .unwrap_or_else(|| "C".into());
                let norm_card = normalize_tier_label(&tier);
                if !contract
                    .autonomy_policy
                    .eligible_tiers
                    .iter()
                    .any(|t| normalize_tier_label(t) == norm_card)
                {
                    continue;
                }
            }
            let (_, created) = db.grant_autonomy(
                &contract.id,
                &app_id,
                "auto",
                &evidence,
                "autonomy_policy",
                None,
                now_ms,
            )?;
            if created {
                report.granted.push(GrantedAutonomy {
                    bot_id: contract.id.clone(),
                    app_id,
                });
            }
        }
    }
    Ok(report)
}

/// Writer permission for a work item: the contract ceiling, except that an autonomy-policy
/// contract caps `Auto` behind an active grant for this app. Critic always stays `Ask`.
pub fn resolve_writer_permission(
    db: &CoreDb,
    contract: Option<&BotContract>,
    bot_def: Option<&orca_context::BotDefinition>,
    app_id: &str,
    now_ms: i64,
) -> PermissionMode {
    let Some(contract) = contract else {
        return legacy_permission(bot_def);
    };
    let ceiling = contract.envelope.permission_ceiling;
    if contract.autonomy_policy.min_clean_streak.is_none() || ceiling != PermissionMode::Auto {
        return ceiling;
    }
    match db.has_active_autonomy_grant(&contract.id, app_id, now_ms) {
        Ok(true) => PermissionMode::Auto,
        _ => PermissionMode::Ask,
    }
}

fn normalize_tier_label(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_uppercase();
    trimmed
        .strip_prefix("TIER_")
        .or_else(|| trimmed.strip_prefix("TIER-"))
        .unwrap_or(&trimmed)
        .to_string()
}

fn legacy_permission(bot: Option<&orca_context::BotDefinition>) -> PermissionMode {
    match bot.and_then(|b| b.read_only_default) {
        Some(false) => PermissionMode::Auto,
        _ => PermissionMode::Ask,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_context::BotRegistry;
    use orca_protocol::{
        AppKind, BotId, DecisionGate, DecisionSummary, ReviewVerdict, VerdictDecision, WorkLane,
        WorkItemState,
    };
    use orca_storage::{EnqueueWorkItemInput, TransitionWorkItemArgs};
    use std::path::Path;
    use tempfile::tempdir;

    fn write_contract(root: &Path, slug: &str, yaml: &str) {
        std::fs::create_dir_all(root.join("bots").join(slug)).unwrap();
        std::fs::write(root.join("bots").join(slug).join("contract.yaml"), yaml).unwrap();
    }

    fn seed_decision(
        db: &CoreDb,
        wi_id: &str,
        gate_id: &str,
        decision: VerdictDecision,
        now: i64,
    ) {
        db.enqueue_work_item(&EnqueueWorkItemInput {
            id: wi_id.into(),
            app_id: "billing-api".into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: format!("dedupe-{wi_id}"),
            title: "Tune retries".into(),
            priority: 10,
            payload: json!({}),
            now_ms: now,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        })
        .unwrap();
        db.claim_next_work_item("bot-worker", Some(BotId::Worker), 60_000, now + 1)
            .unwrap()
            .unwrap();
        for st in [
            WorkItemState::Executing,
            WorkItemState::EvalRunning,
            WorkItemState::CriticReview,
            WorkItemState::ReviewReady,
        ] {
            db.transition_work_item(&TransitionWorkItemArgs {
                work_item_id: wi_id.into(),
                next_state: st,
                lease_owner: Some("bot-worker".into()),
                renew_lease_ttl_ms: None,
                last_error: None,
                eval_digest: None,
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms: now + 2,
            })
            .unwrap();
        }
        db.upsert_decision_gate(&DecisionGate {
            id: gate_id.into(),
            work_item_id: wi_id.into(),
            app_id: "billing-api".into(),
            owner_bot: BotId::Worker,
            title: "Retry budget".into(),
            summary: DecisionSummary {
                headline: "h".into(),
                recommendation: "r".into(),
                rationale: "x".into(),
                risks: vec![],
                likely_failure_point: None,
                strongest_counter_argument: None,
            },
            options: vec![],
            evidence: vec![],
            verdict: None,
            created_at: now,
            updated_at: now,
        })
        .unwrap();
        let verdict = ReviewVerdict {
            decision,
            selected_option_id: None,
            note: None,
            pinned_comments: vec![],
            line_comments: vec![],
            save_as_golden: false,
            decided_at: now + 5,
        };
        // submit_gate_verdict persists the verdict and moves the work item to decided.
        db.submit_gate_verdict(gate_id, &verdict, now + 5).unwrap();
    }

    const POLICY_CONTRACT: &str = "id: worker\ndisplay_name: Worker\nenvelope:\n  permission_ceiling: auto\nautonomy_policy:\n  min_clean_streak: 2\n";

    #[test]
    fn policy_contract_grants_auto_per_app_only_after_clean_streak() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        write_contract(root, "worker", POLICY_CONTRACT);
        let registry = BotRegistry::load(root).unwrap();
        let db = CoreDb::open_in_memory().unwrap();

        // Before any clean work: denied, and writer runs Ask despite ceiling=auto.
        let report = evaluate(&db, &registry, 10_000).unwrap();
        assert_eq!(report.evaluated_bots, 1);
        assert!(report.granted.is_empty());
        assert_eq!(report.denied[0].reason, "clean_streak_below_policy");
        let contract = registry.get_contract(BotId::Worker).unwrap();
        assert_eq!(
            resolve_writer_permission(&db, Some(contract), None, "billing-api", 10_000),
            PermissionMode::Ask
        );

        // Two clean approvals reach the policy threshold.
        seed_decision(&db, "wi-a1", "gate-a1", VerdictDecision::Approve, 1_000);
        seed_decision(&db, "wi-a2", "gate-a2", VerdictDecision::Approve, 2_000);
        let report = evaluate(&db, &registry, 20_000).unwrap();
        assert_eq!(report.granted.len(), 1);
        assert_eq!(report.granted[0].app_id, "billing-api");
        assert_eq!(
            resolve_writer_permission(&db, Some(contract), None, "billing-api", 20_000),
            PermissionMode::Auto
        );
        // Grants are per app: another app still runs Ask.
        assert_eq!(
            resolve_writer_permission(&db, Some(contract), None, "other-app", 20_000),
            PermissionMode::Ask
        );
        // Idempotent: a second pass does not duplicate the grant.
        let again = evaluate(&db, &registry, 21_000).unwrap();
        assert!(again.granted.is_empty());
        assert_eq!(
            db.list_autonomy_grants(Some("worker"), true).unwrap().len(),
            1
        );

        // A rejection breaks the streak and revokes the grant immediately.
        seed_decision(&db, "wi-a3", "gate-a3", VerdictDecision::Reject, 3_000);
        let report = evaluate(&db, &registry, 30_000).unwrap();
        assert_eq!(report.revoked, vec!["worker".to_string()]);
        assert_eq!(report.denied[0].reason, "critic_false_pass");
        assert_eq!(
            resolve_writer_permission(&db, Some(contract), None, "billing-api", 30_000),
            PermissionMode::Ask
        );
        assert!(db.list_autonomy_grants(Some("worker"), true).unwrap().is_empty());
    }

    #[test]
    fn contract_without_policy_keeps_static_ceiling_and_ceiling_below_auto_cannot_earn() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        write_contract(
            root,
            "worker",
            "id: worker\ndisplay_name: Worker\nenvelope:\n  permission_ceiling: auto\n",
        );
        write_contract(
            root,
            "ea",
            "id: ea\ndisplay_name: Executive Assistant\nenvelope:\n  permission_ceiling: ask\nautonomy_policy:\n  min_clean_streak: 1\n",
        );
        let registry = BotRegistry::load(root).unwrap();
        let db = CoreDb::open_in_memory().unwrap();

        // No policy -> static ceiling applies (Auto without a grant).
        let worker_contract = registry.get_contract(BotId::Worker).unwrap();
        assert_eq!(
            resolve_writer_permission(&db, Some(worker_contract), None, "billing-api", 1_000),
            PermissionMode::Auto
        );
        // Policy with ceiling=ask -> evaluated, denied, never granted.
        let report = evaluate(&db, &registry, 1_000).unwrap();
        assert_eq!(report.evaluated_bots, 1);
        assert!(report.granted.is_empty());
        assert_eq!(report.denied[0].bot_id, "ea");
        assert_eq!(report.denied[0].reason, "ceiling_below_auto");
    }
}
