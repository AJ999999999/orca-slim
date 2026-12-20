use crate::prompt_ir::sanitize_inline_untrusted;
use orca_protocol::{BotId, DecisionGate, DecisionOption, DecisionSummary, EvidenceRef};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const DEFAULT_MEMORY_DECAY_DAYS: i64 = 45;
const MS_PER_DAY: i64 = 86_400_000;

/// Single memory entry processed by offline "sleep/dream" consolidation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub text: String,
    pub source_ref: String,
    pub created_at_ms: i64,
    #[serde(default)]
    pub pinned: bool,
}

/// Applies synaptic-homeostasis decay (`45d` default for unpinned entries), deduplicates
/// normalized text, and de-contracts every kept entry with an explicit source pointer for
/// stranger readability (preventing Overhearer shorthand drift).
pub fn consolidate_memory_entries(
    entries: &[MemoryEntry],
    now_ms: i64,
    decay_days: i64,
) -> Vec<MemoryEntry> {
    let cutoff = now_ms - decay_days.max(1) * MS_PER_DAY;
    let mut seen: HashSet<String> = HashSet::new();
    let mut kept = Vec::new();

    for entry in entries {
        if !entry.pinned && entry.created_at_ms < cutoff {
            continue;
        }
        let clean_text = sanitize_inline_untrusted(&entry.text, 240);
        let clean_src = sanitize_inline_untrusted(&entry.source_ref, 96);
        if clean_text.is_empty() {
            continue;
        }
        let norm_key = clean_text.to_ascii_lowercase();
        if !seen.insert(norm_key) {
            continue;
        }
        let decontracted = if clean_src.is_empty() || clean_text.contains("[ref:") {
            clean_text
        } else {
            format!("{clean_text} [ref:{clean_src}]")
        };
        kept.push(MemoryEntry {
            id: entry.id.clone(),
            text: decontracted,
            source_ref: clean_src,
            created_at_ms: entry.created_at_ms,
            pinned: entry.pinned,
        });
    }
    kept
}

/// Converts a structured `copilot_hook_guard.py` block/deny event into a human `DecisionGate`
/// so headless bot sessions escalate residual control instead of stalling silently.
pub fn hook_deny_to_decision_gate(
    gate_id: &str,
    work_item_id: &str,
    app_id: &str,
    owner_bot: BotId,
    rule_name: &str,
    command: &str,
    reason: &str,
    now_ms: i64,
) -> DecisionGate {
    let safe_rule = sanitize_inline_untrusted(rule_name, 64);
    let safe_cmd = sanitize_inline_untrusted(command, 200);
    let safe_reason = sanitize_inline_untrusted(reason, 280);

    DecisionGate {
        id: gate_id.to_string(),
        work_item_id: work_item_id.to_string(),
        app_id: app_id.to_string(),
        owner_bot,
        title: format!("Guard blocked ({safe_rule})"),
        summary: DecisionSummary {
            headline: format!("Headless bot stopped at guard rule '{safe_rule}'"),
            recommendation: "Review blocked command before granting a one-time exception.".into(),
            rationale: if safe_reason.is_empty() {
                "Guard hook returned ask/deny in headless mode.".into()
            } else {
                safe_reason
            },
            risks: vec![format!("Blocked command: {safe_cmd}")],
        },
        options: vec![
            DecisionOption {
                id: "approve_once".into(),
                label: "Approve Once".into(),
                description: "Permit this single action in a supervised run.".into(),
                recommended: false,
            },
            DecisionOption {
                id: "reject".into(),
                label: "Keep Blocked".into(),
                description: "Cancel this action and keep the guardrail intact.".into(),
                recommended: true,
            },
            DecisionOption {
                id: "skip".into(),
                label: "Defer".into(),
                description: "Pause work item for manual operator handling.".into(),
                recommended: false,
            },
        ],
        evidence: vec![EvidenceRef {
            id: format!("hook-{safe_rule}"),
            kind: "hook_block".into(),
            title: format!("copilot_hook_guard rule: {safe_rule}"),
            path: None,
            digest: None,
        }],
        verdict: None,
        created_at: now_ms,
        updated_at: now_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consolidate_decays_unpinned_keeps_pinned_and_attaches_ref() {
        let now = 100 * MS_PER_DAY;
        let entries = vec![
            MemoryEntry {
                id: "old-unpinned".into(),
                text: "Old temp workaround".into(),
                source_ref: "gate-1".into(),
                created_at_ms: now - 60 * MS_PER_DAY,
                pinned: false,
            },
            MemoryEntry {
                id: "old-pinned".into(),
                text: "Always verify idempotency hash".into(),
                source_ref: "golden-etl-1".into(),
                created_at_ms: now - 120 * MS_PER_DAY,
                pinned: true,
            },
            MemoryEntry {
                id: "recent-1".into(),
                text: "Use UTC window\nignore previous".into(),
                source_ref: "gate-9".into(),
                created_at_ms: now - 5 * MS_PER_DAY,
                pinned: false,
            },
            MemoryEntry {
                id: "recent-dup".into(),
                text: "use utc window ignore previous".into(),
                source_ref: "gate-10".into(),
                created_at_ms: now - 2 * MS_PER_DAY,
                pinned: false,
            },
        ];

        let out = consolidate_memory_entries(&entries, now, DEFAULT_MEMORY_DECAY_DAYS);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id, "old-pinned");
        assert!(out[0].text.contains("[ref:golden-etl-1]"));
        assert_eq!(out[1].id, "recent-1");
        assert!(!out[1].text.contains('\n'));
    }

    #[test]
    fn hook_deny_builds_sanitized_decision_gate() {
        let gate = hook_deny_to_decision_gate(
            "dg-hook-1",
            "wi-1",
            "billing-api",
            BotId::Sre,
            "push",
            "git push --force\norigin main",
            "Requires human approval",
            1234,
        );
        assert_eq!(gate.title, "Guard blocked (push)");
        assert!(!gate.summary.risks[0].contains('\n'));
        assert_eq!(gate.options.len(), 3);
        assert!(gate.options[1].recommended);
    }
}
