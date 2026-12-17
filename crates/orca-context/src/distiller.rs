use orca_protocol::InsightKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DistilledInsight {
    pub kind: InsightKind,
    pub summary: String,
    pub entities: Vec<String>,
    pub token_cost: i64,
}

/// Deterministic, zero-latency episode distiller triggered on warm-cache compaction,
/// task settlement (`worker_done` / `decision_gate`), and session handoff snapshots.
pub fn distill_episode(text: &str) -> Vec<DistilledInsight> {
    let mut out = Vec::new();
    let entities = extract_entities(text);

    for raw_line in text.lines() {
        let line = raw_line.trim().trim_start_matches(['-', '*', ' ']).trim();
        if line.len() < 12 {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let kind = if lower.starts_with("decision:")
            || lower.contains("decided to ")
            || lower.contains("locked decision")
        {
            Some(InsightKind::Decision)
        } else if lower.starts_with("error:")
            || lower.contains("eperm")
            || lower.contains("enoent")
            || lower.contains("failed:")
        {
            Some(InsightKind::FailureSignature)
        } else if lower.starts_with("rule:")
            || lower.starts_with("convention:")
            || lower.contains("always use ")
        {
            Some(InsightKind::Convention)
        } else {
            None
        };

        if let Some(k) = kind {
            let summary: String = line.chars().take(280).collect();
            let token_cost = ((summary.len() / 4) as i64).max(4);
            out.push(DistilledInsight {
                kind: k,
                summary,
                entities: entities.clone(),
                token_cost,
            });
            if out.len() >= 12 {
                break;
            }
        }
    }
    out
}

fn extract_entities(text: &str) -> Vec<String> {
    let mut set = BTreeSet::new();
    for token in text.split_whitespace() {
        let clean = token.trim_matches(|c: char| matches!(c, '`' | ',' | '.' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\''));
        if clean.len() < 3 || clean.len() > 120 {
            continue;
        }
        // Capture file paths (`foo/bar.rs`, `a.ts`) or `owner/repo#N` PR refs.
        let is_file = (clean.contains('/') || clean.contains('\\'))
            && (clean.ends_with(".rs")
                || clean.ends_with(".ts")
                || clean.ends_with(".tsx")
                || clean.ends_with(".sql")
                || clean.ends_with(".yaml")
                || clean.ends_with(".toml"));
        let is_pr_ref = clean.contains('/') && clean.contains('#');
        if is_file || is_pr_ref {
            set.insert(clean.to_string());
        }
    }
    set.into_iter().take(24).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distiller_extracts_decisions_failures_and_file_pr_entities() {
        let transcript = "\
Decision: Use single ACP JSON-RPC transport in crates/orca-acp/src/transport.rs\n\
Error: EPERM when removing junction in worktree-symlinks.ts (stablyai/orca#70472)\n\
Rule: Always use open_contained_regular_file for orca.yaml\n";

        let items = distill_episode(transcript);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].kind, InsightKind::Decision);
        assert_eq!(items[1].kind, InsightKind::FailureSignature);
        assert_eq!(items[2].kind, InsightKind::Convention);
        assert!(items[0].entities.contains(&"crates/orca-acp/src/transport.rs".to_string()));
        assert!(items[0].entities.contains(&"stablyai/orca#70472".to_string()));
    }
}
