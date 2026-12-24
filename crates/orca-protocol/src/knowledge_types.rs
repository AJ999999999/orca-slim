use serde::{Deserialize, Serialize};

/// Minimum length of a verbatim quote for it to count as material evidence.
/// Short quotes (e.g. "ok", "true") match too easily to be trustworthy.
pub const MIN_QUOTE_CHARS: usize = 16;

/// A single checkable claim extracted from a knowledge entry.
///
/// `body` holds prose (rationale, context, obiter dicta). Only `MaterialFact`s are
/// injected into prompts: each one carries a verbatim quote from an evidence source
/// so a reader can verify it without trusting the author.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialFact {
    /// Atomic, checkable claim (one sentence).
    pub claim: String,
    /// Verbatim quote from the evidence that supports the claim.
    #[serde(default)]
    pub quote: String,
    /// Where the quote came from (artifact path, gate id, event id, ...).
    #[serde(default)]
    pub evidence_ref: String,
}

impl MaterialFact {
    pub fn new(claim: impl Into<String>, quote: impl Into<String>, evidence_ref: impl Into<String>) -> Self {
        Self {
            claim: claim.into(),
            quote: quote.into(),
            evidence_ref: evidence_ref.into(),
        }
    }

    /// True when the fact carries a quote long enough to be gated.
    pub fn has_gateable_quote(&self) -> bool {
        self.quote.trim().chars().count() >= MIN_QUOTE_CHARS
    }
}

/// A condition under which a knowledge entry must NOT be applied.
///
/// `condition` is matched deterministically (case-insensitive substring) against the
/// current work context (title, prompt, app id, bot id). When it matches, the entry is
/// narrowed out of injection instead of being silently applied out of scope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrowingClause {
    /// Context marker that disables the entry, e.g. `app_id=prod-payments` or a phrase.
    pub condition: String,
    /// Optional counter-evidence reference that justifies the narrowing.
    #[serde(default)]
    pub evidence_ref: Option<String>,
}

impl NarrowingClause {
    pub fn new(condition: impl Into<String>, evidence_ref: Option<String>) -> Self {
        Self {
            condition: condition.into(),
            evidence_ref,
        }
    }

    /// Deterministic, case-insensitive substring match against the current context.
    pub fn matches_context(&self, context: &str) -> bool {
        let cond = self.condition.trim().to_lowercase();
        if cond.is_empty() {
            return false;
        }
        context.to_lowercase().contains(&cond)
    }
}

/// Outcome of the deterministic quote gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteGateVerdict {
    Pass,
    /// Quote is empty or shorter than [`MIN_QUOTE_CHARS`].
    TooShort,
    /// Quote is not a verbatim (whitespace-normalized, case-insensitive) substring of the evidence.
    NotVerbatim,
}

fn normalize_for_gate(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Pure-Rust quote gate: a quote passes only if it is long enough and appears verbatim
/// (modulo whitespace/case) in at least one evidence document.
///
/// This is the anti-hallucination check for the dreaming court and for promoting
/// candidate facts. No model call, no I/O, fully deterministic.
pub fn check_quote_gate(quote: &str, evidence_texts: &[&str]) -> QuoteGateVerdict {
    let q = normalize_for_gate(quote);
    if q.chars().count() < MIN_QUOTE_CHARS {
        return QuoteGateVerdict::TooShort;
    }
    if evidence_texts
        .iter()
        .any(|doc| normalize_for_gate(doc).contains(&q))
    {
        QuoteGateVerdict::Pass
    } else {
        QuoteGateVerdict::NotVerbatim
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_gate_accepts_verbatim_with_whitespace_and_case_differences() {
        let evidence = "The  migration MUST run\n  before the daemon opens the  database.";
        let quote = "the migration must run before the daemon opens";
        assert_eq!(check_quote_gate(quote, &[evidence]), QuoteGateVerdict::Pass);
    }

    #[test]
    fn quote_gate_rejects_short_and_fabricated_quotes() {
        assert_eq!(
            check_quote_gate("migration runs", &["the migration runs before daemon"]),
            QuoteGateVerdict::TooShort
        );
        assert_eq!(
            check_quote_gate(
                "the migration must run after the daemon opens the database",
                &["the migration must run before the daemon opens the database"]
            ),
            QuoteGateVerdict::NotVerbatim
        );
    }

    #[test]
    fn narrowing_clause_matches_context_case_insensitively() {
        let clause = NarrowingClause::new("APP_ID=prod-payments", None);
        assert!(clause.matches_context("title: fix retry app_id=prod-payments bot=dev"));
        assert!(!clause.matches_context("title: fix retry app_id=staging"));
        assert!(!NarrowingClause::new("   ", None).matches_context("anything"));
    }
}
