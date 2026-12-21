use crate::dispatch::DaemonState;
use orca_context::distill_episode;
use orca_protocol::{DaemonNotification, MailboxEventNotification};
use orca_storage::{InsightRecord, SynapticTagRecord};
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

/// Returns the STC salience gate that allows a synaptic tag to leave the index and
/// stage a human-reviewable proposal, or `None` when it stays a 30-day tag.
pub fn salience_gate_for(summary: &str, seen_count: i64) -> Option<&'static str> {
    if seen_count >= 2 {
        return Some("seen>=2");
    }
    let lower = summary.to_ascii_lowercase();
    if lower.contains("[collab]") {
        return Some("human_collab");
    }
    if lower.contains("rollback") || lower.contains("2-strike") || lower.contains("premises overturned")
    {
        return Some("rollback_or_2strike");
    }
    if lower.contains("security")
        || lower.contains("data-loss")
        || lower.contains("data loss")
        || lower.contains("prod incident")
        || lower.contains("production incident")
    {
        return Some("incident");
    }
    None
}

pub fn record_distilled_text(
    state: &Arc<DaemonState>,
    project_id: &str,
    worktree_id: Option<&str>,
    session_id: Option<&str>,
    run_id: Option<&str>,
    text: &str,
    now_ms: i64,
) -> Vec<SynapticTagRecord> {
    let mut tags = Vec::new();
    for item in distill_episode(text) {
        let rec = InsightRecord {
            id: format!("ins-{}", Uuid::new_v4().simple()),
            project_id: project_id.to_string(),
            worktree_id: worktree_id.map(ToOwned::to_owned),
            session_id: session_id.map(ToOwned::to_owned),
            run_id: run_id.map(ToOwned::to_owned),
            kind: item.kind,
            summary: item.summary,
            entities: item.entities,
            token_cost: item.token_cost,
            created_at: now_ms,
        };
        let Ok(tag) = state.index_db.record_synaptic_tag(&rec) else {
            continue;
        };
        maybe_promote_tag(state, &tag, now_ms);
        tags.push(tag);
    }
    let _ = state.index_db.prune_expired_synaptic_tags(now_ms);
    tags
}

fn maybe_promote_tag(state: &Arc<DaemonState>, tag: &SynapticTagRecord, now_ms: i64) {
    if tag.promoted_at.is_some() {
        return;
    }
    let Some(gate) = salience_gate_for(&tag.insight.summary, tag.seen_count) else {
        return;
    };
    if !state.ledger_dir.is_dir() {
        return;
    }
    let line = format!(
        "[stc:{}] {} (gate: {}, seen: {}, app: {})",
        tag.insight.id,
        tag.insight.summary.replace(['\r', '\n'], " "),
        gate,
        tag.seen_count,
        tag.insight.project_id
    );
    if crate::ledger::append_proposal_locked(
        &state.ledger_dir,
        &state.self_writes,
        &line,
        "orca: stage STC proposal",
    )
    .is_err()
    {
        return;
    }
    if state
        .index_db
        .mark_synaptic_promoted(&tag.insight.id, gate, now_ms)
        .unwrap_or(false)
    {
        let _ = state.core_db.record_governance_event(
            "candidate_created",
            Some(&tag.insight.project_id),
            Some(&tag.insight.id),
            &json!({ "gate": gate, "seen_count": tag.seen_count }).to_string(),
            now_ms,
        );
        state
            .event_bus
            .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                run_id: format!("stc:{}", tag.insight.id),
                seq: 0,
                from_session_id: None,
                to_session_id: None,
                kind: "proposal.staged".into(),
                body: json!({
                    "insight_id": tag.insight.id,
                    "summary": tag.insight.summary,
                    "gate": gate,
                    "seen_count": tag.seen_count,
                    "project_id": tag.insight.project_id,
                }),
                created_at: now_ms,
            }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn salience_gates_match_plan_thresholds() {
        assert_eq!(salience_gate_for("always use decimal", 1), None);
        assert_eq!(salience_gate_for("always use decimal", 2), Some("seen>=2"));
        assert_eq!(
            salience_gate_for("[collab] prefer explicit timeouts", 1),
            Some("human_collab")
        );
        assert_eq!(
            salience_gate_for("rollback after 2-strike", 1),
            Some("rollback_or_2strike")
        );
        assert_eq!(
            salience_gate_for("premises overturned by census", 1),
            Some("rollback_or_2strike")
        );
        assert_eq!(
            salience_gate_for("prod incident disabled TLS verification", 1),
            Some("incident")
        );
        assert_eq!(
            salience_gate_for("security regression in auth", 1),
            Some("incident")
        );
    }
}
