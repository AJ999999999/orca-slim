//! Adversarial offline "dreaming" court (HYPO-derived 3-ply protocol).
//!
//! A trial puts one contested knowledge entry on the stand and runs three plies:
//!   0. hypothesis  - the claim plus the quote/evidence that supports it
//!   1. attack      - a counterexample (quote + evidence + context) trying to falsify it
//!   2. defense     - a narrowing clause or a rebuttal (quote + evidence)
//!   3. ruling      - deterministic outcome derived only from gate-verified quotes
//!
//! The court is pure: no model calls, no I/O. Every quote is checked by the pure-Rust
//! quote gate against the evidence text submitted with it. Persistence is a thin adapter
//! (`save_trial`) over the `dreaming_trials` cold table; the state machine itself never
//! touches SQLite so it can be replayed and unit-tested deterministically.

use orca_context::sanitize_inline_untrusted;
use orca_protocol::{check_quote_gate, NarrowingClause, QuoteGateVerdict};
use orca_storage::{CoreDb, DreamingTrialRecord, StorageResult};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The claim under test, plus the verbatim evidence that currently supports it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hypothesis {
    pub claim: String,
    pub support_quote: String,
    pub support_evidence: String,
}

/// Ply 1: an attempt to falsify the hypothesis in a concrete context.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttackPly {
    pub counterexample_claim: String,
    pub quote: String,
    pub evidence: String,
    /// Context in which the counterexample holds (e.g. `app_id=prod-payments`).
    pub context: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefenseKind {
    /// The hypothesis still holds, but only outside `narrowing_condition`.
    Narrow,
    /// The counterexample is out of scope; the hypothesis stands as written.
    Rebut,
}

/// Ply 2: the hypothesis author's response to a landed attack.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DefensePly {
    pub kind: DefenseKind,
    pub quote: String,
    pub evidence: String,
    /// Required when `kind == Narrow`.
    #[serde(default)]
    pub narrowing_condition: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CourtOutcome {
    /// Hypothesis survives unchanged.
    Promote,
    /// Hypothesis survives only with an added narrowing clause.
    PromoteNarrowed,
    /// Hypothesis falsified by a gate-verified counterexample.
    Reject,
    /// Both sides hold gate-verified evidence (or the hypothesis itself is unverifiable);
    /// deterministic court cannot decide, escalate to replay/human.
    Escalate,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CourtVerdict {
    pub outcome: CourtOutcome,
    /// True only when every quote the ruling relied on passed the quote gate.
    pub quote_gate_ok: bool,
    /// Set when a hypothesis with valid support is rejected: the rejection must be
    /// codified as a regression lock so the minority position is not silently lost.
    pub minority_exception: bool,
    /// Narrowing clause produced by a successful `Narrow` defense.
    pub narrowing: Option<NarrowingClause>,
    /// Identifier of the regression lock to create (present iff `minority_exception`).
    pub regression_ref: Option<String>,
    pub rationale: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrialStatus {
    Open,
    Promoted,
    Rejected,
    Inconclusive,
    Escalated,
}

impl TrialStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TrialStatus::Open => "open",
            TrialStatus::Promoted => "promoted",
            TrialStatus::Rejected => "rejected",
            TrialStatus::Inconclusive => "inconclusive",
            TrialStatus::Escalated => "escalated",
        }
    }

    fn from_str(raw: &str) -> Self {
        match raw {
            "promoted" => TrialStatus::Promoted,
            "rejected" => TrialStatus::Rejected,
            "inconclusive" => TrialStatus::Inconclusive,
            "escalated" => TrialStatus::Escalated,
            _ => TrialStatus::Open,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CourtError {
    PlyOutOfOrder { expected: u8, actual: u8 },
    AlreadyRuled,
}

impl std::fmt::Display for CourtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CourtError::PlyOutOfOrder { expected, actual } => {
                write!(f, "ply out of order: expected {expected}, current {actual}")
            }
            CourtError::AlreadyRuled => write!(f, "trial has already been ruled"),
        }
    }
}

impl std::error::Error for CourtError {}

/// Deterministic 3-ply trial state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DreamingTrial {
    pub id: String,
    pub knowledge_id: String,
    pub app_id: Option<String>,
    pub status: TrialStatus,
    /// 0 = opened, 1 = attack submitted, 2 = defense submitted, 3 = ruled.
    pub ply: u8,
    pub hypothesis: Hypothesis,
    pub attack: Option<AttackPly>,
    pub defense: Option<DefensePly>,
    pub verdict: Option<CourtVerdict>,
}

impl DreamingTrial {
    pub fn open(
        id: impl Into<String>,
        knowledge_id: impl Into<String>,
        app_id: Option<String>,
        hypothesis: Hypothesis,
    ) -> Self {
        Self {
            id: id.into(),
            knowledge_id: knowledge_id.into(),
            app_id,
            status: TrialStatus::Open,
            ply: 0,
            hypothesis,
            attack: None,
            defense: None,
            verdict: None,
        }
    }

    /// Ply 1: submit the attack. `Ok(Some(attack))` means the attack quote passed the
    /// gate and the hypothesis is now challenged; `Ok(None)` means the attack quote
    /// failed the gate and the attack is dismissed (trial still advances to ply 1).
    pub fn submit_attack(&mut self, attack: AttackPly) -> Result<Option<AttackPly>, CourtError> {
        if self.status != TrialStatus::Open {
            return Err(CourtError::AlreadyRuled);
        }
        if self.ply != 0 {
            return Err(CourtError::PlyOutOfOrder {
                expected: 0,
                actual: self.ply,
            });
        }
        let landed = check_quote_gate(&attack.quote, &[attack.evidence.as_str()])
            == QuoteGateVerdict::Pass;
        self.attack = Some(attack);
        self.ply = 1;
        Ok(if landed { self.attack.clone() } else { None })
    }

    /// Ply 2: submit the defense. Gate is evaluated at ruling time; this only records it.
    pub fn submit_defense(&mut self, defense: DefensePly) -> Result<(), CourtError> {
        if self.status != TrialStatus::Open {
            return Err(CourtError::AlreadyRuled);
        }
        if self.ply != 1 {
            return Err(CourtError::PlyOutOfOrder {
                expected: 1,
                actual: self.ply,
            });
        }
        self.defense = Some(defense);
        self.ply = 2;
        Ok(())
    }

    /// Ply 3: deterministic ruling. Advances to ply 3 and closes the trial.
    pub fn rule(&mut self) -> Result<CourtVerdict, CourtError> {
        if self.status != TrialStatus::Open {
            return Err(CourtError::AlreadyRuled);
        }
        if self.ply != 2 {
            return Err(CourtError::PlyOutOfOrder {
                expected: 2,
                actual: self.ply,
            });
        }
        let hypothesis_ok = check_quote_gate(
            &self.hypothesis.support_quote,
            &[self.hypothesis.support_evidence.as_str()],
        ) == QuoteGateVerdict::Pass;
        let attack_landed = self
            .attack
            .as_ref()
            .map(|a| check_quote_gate(&a.quote, &[a.evidence.as_str()]) == QuoteGateVerdict::Pass)
            .unwrap_or(false);
        let defense_gate = self.defense.as_ref().map(|d| {
            check_quote_gate(&d.quote, &[d.evidence.as_str()]) == QuoteGateVerdict::Pass
        });

        let (verdict, status) = if !attack_landed {
            if hypothesis_ok {
                (
                    CourtVerdict {
                        outcome: CourtOutcome::Promote,
                        quote_gate_ok: true,
                        minority_exception: false,
                        narrowing: None,
                        regression_ref: None,
                        rationale: "attack quote failed the quote gate; hypothesis survives".into(),
                    },
                    TrialStatus::Promoted,
                )
            } else {
                (
                    CourtVerdict {
                        outcome: CourtOutcome::Escalate,
                        quote_gate_ok: false,
                        minority_exception: false,
                        narrowing: None,
                        regression_ref: None,
                        rationale: "no landed attack, but hypothesis support failed the quote gate".into(),
                    },
                    TrialStatus::Inconclusive,
                )
            }
        } else {
            match (&self.defense, defense_gate) {
                (Some(d), Some(true)) if d.kind == DefenseKind::Narrow => {
                    let condition = d.narrowing_condition.clone().unwrap_or_default();
                    if condition.trim().is_empty() {
                        (
                            CourtVerdict {
                                outcome: CourtOutcome::Escalate,
                                quote_gate_ok: true,
                                minority_exception: false,
                                narrowing: None,
                                regression_ref: None,
                                rationale: "narrowing defense carried no condition".into(),
                            },
                            TrialStatus::Escalated,
                        )
                    } else {
                        (
                            CourtVerdict {
                                outcome: CourtOutcome::PromoteNarrowed,
                                quote_gate_ok: true,
                                minority_exception: false,
                                narrowing: Some(NarrowingClause::new(
                                    condition,
                                    Some(format!("dreaming_trial:{}", self.id)),
                                )),
                                regression_ref: None,
                                rationale:
                                    "attack landed; defense narrowed the hypothesis with gated evidence"
                                        .into(),
                            },
                            TrialStatus::Promoted,
                        )
                    }
                }
                (Some(_), Some(true)) => (
                    CourtVerdict {
                        outcome: CourtOutcome::Escalate,
                        quote_gate_ok: true,
                        minority_exception: false,
                        narrowing: None,
                        regression_ref: None,
                        rationale:
                            "both attack and rebuttal carry gated evidence; needs replay or human ruling"
                                .into(),
                    },
                    TrialStatus::Escalated,
                ),
                _ => {
                    // Attack landed and there is no gate-valid defense: hypothesis is falsified.
                    let minority_exception = hypothesis_ok;
                    let regression_ref = minority_exception
                        .then(|| format!("regression:dreaming:{}:{}", self.id, self.knowledge_id));
                    (
                        CourtVerdict {
                            outcome: CourtOutcome::Reject,
                            quote_gate_ok: attack_landed,
                            minority_exception,
                            narrowing: None,
                            regression_ref,
                            rationale: if hypothesis_ok {
                                "attack landed with gated evidence; defense missing or failed the quote gate; valid minority support kept as regression lock".into()
                            } else {
                                "attack landed with gated evidence; defense missing or failed the quote gate".into()
                            },
                        },
                        TrialStatus::Rejected,
                    )
                }
            }
        };

        self.verdict = Some(verdict.clone());
        self.ply = 3;
        self.status = status;
        Ok(verdict)
    }

    pub fn to_record(&self, now_ms: i64) -> DreamingTrialRecord {
        DreamingTrialRecord {
            id: self.id.clone(),
            knowledge_id: self.knowledge_id.clone(),
            app_id: self.app_id.clone(),
            status: self.status.as_str().to_string(),
            ply: i64::from(self.ply),
            hypothesis_json: serde_json::to_string(&self.hypothesis)
                .unwrap_or_else(|_| "{}".into()),
            attack_json: self
                .attack
                .as_ref()
                .and_then(|a| serde_json::to_string(a).ok()),
            defense_json: self
                .defense
                .as_ref()
                .and_then(|d| serde_json::to_string(d).ok()),
            verdict_json: self
                .verdict
                .as_ref()
                .and_then(|v| serde_json::to_string(v).ok()),
            quote_gate_ok: self.verdict.as_ref().is_some_and(|v| v.quote_gate_ok),
            minority_exception: self.verdict.as_ref().is_some_and(|v| v.minority_exception),
            regression_ref: self
                .verdict
                .as_ref()
                .and_then(|v| v.regression_ref.clone()),
            created_at: now_ms,
            updated_at: now_ms,
        }
    }

    pub fn from_record(rec: &DreamingTrialRecord) -> Option<Self> {
        let hypothesis: Hypothesis = serde_json::from_str(&rec.hypothesis_json).ok()?;
        Some(Self {
            id: rec.id.clone(),
            knowledge_id: rec.knowledge_id.clone(),
            app_id: rec.app_id.clone(),
            status: TrialStatus::from_str(&rec.status),
            ply: u8::try_from(rec.ply).ok()?,
            hypothesis,
            attack: rec
                .attack_json
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok()),
            defense: rec
                .defense_json
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok()),
            verdict: rec
                .verdict_json
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok()),
        })
    }
}

/// Maximum number of new trials opened by one weekly dreaming pass.
pub const WEEKLY_DREAMING_TRIAL_BUDGET: usize = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DreamingPassReport {
    /// Contested entries examined this pass.
    pub considered: usize,
    /// Trials opened (hypothesis support verified by the quote gate, awaiting attack).
    pub opened: usize,
    /// Entries escalated immediately because their support quote failed the quote gate.
    pub escalated: usize,
    /// Entries skipped because no evidence text could be resolved for their evidence_ref.
    pub skipped: usize,
    pub trial_ids: Vec<String>,
}

/// Resolves the verbatim evidence text behind a `MaterialFact.evidence_ref`.
///
/// Only refs the daemon can resolve deterministically are supported today:
/// `decision_gate:<gate_id>` rebuilds the gate's human-authored text (title, summary,
/// verdict note — raw and sanitized). Unknown refs return `None` so the pass skips the
/// entry instead of fabricating evidence.
pub fn resolve_hypothesis_evidence(db: &CoreDb, evidence_ref: &str) -> Option<String> {
    let gate_id = evidence_ref.strip_prefix("decision_gate:")?;
    let gate = db.get_decision_gate(gate_id).ok().flatten()?;
    let mut parts = vec![
        gate.title.clone(),
        gate.summary.headline.clone(),
        gate.summary.recommendation.clone(),
        gate.summary.rationale.clone(),
    ];
    if let Some(verdict) = &gate.verdict {
        if let Some(note) = &verdict.note {
            parts.push(note.clone());
            let sanitized = sanitize_inline_untrusted(note, 240);
            if sanitized != *note {
                parts.push(sanitized);
            }
        }
    }
    Some(parts.join("\n"))
}

/// One weekly dreaming pass: opens a trial for each contested knowledge entry (active,
/// never survived a challenge, has a typed skeleton) that does not already have a trial.
///
/// The hypothesis quote is gate-checked against the resolved evidence text:
/// - pass  -> trial is persisted `open` at ply 0 (an attack can now be submitted)
/// - fail  -> trial is persisted `escalated` with an `Escalate` verdict (quote_gate_ok=false)
/// - no resolvable evidence -> entry is skipped, nothing is persisted
pub fn run_weekly_dreaming(
    db: &CoreDb,
    date_key: &str,
    now_ms: i64,
) -> orca_storage::StorageResult<DreamingPassReport> {
    let mut report = DreamingPassReport::default();
    let existing: std::collections::HashSet<String> = db
        .list_dreaming_trials(None, None, 1000)?
        .into_iter()
        .filter(|t| t.status != "inconclusive")
        .map(|t| t.knowledge_id)
        .collect();
    let entries = db.list_knowledge_entries(None, None, Some("active"), 500)?;
    for entry in entries {
        if report.opened + report.escalated >= WEEKLY_DREAMING_TRIAL_BUDGET {
            break;
        }
        if entry.survived_challenge > 0 || entry.material_facts.is_empty() {
            continue;
        }
        if existing.contains(&entry.id) {
            continue;
        }
        report.considered += 1;
        let fact = &entry.material_facts[0];
        let Some(evidence) = resolve_hypothesis_evidence(db, &fact.evidence_ref) else {
            report.skipped += 1;
            continue;
        };
        let hypothesis = Hypothesis {
            claim: fact.claim.clone(),
            support_quote: fact.quote.clone(),
            support_evidence: evidence,
        };
        let trial_id = format!("dt-{date_key}-{}", &Uuid::new_v4().simple().to_string()[..8]);
        let mut trial = DreamingTrial::open(
            trial_id.clone(),
            entry.id.clone(),
            entry.scope_id.clone(),
            hypothesis,
        );
        let gate_ok = check_quote_gate(&fact.quote, &[trial.hypothesis.support_evidence.as_str()])
            == QuoteGateVerdict::Pass;
        if gate_ok {
            save_trial(db, &trial, now_ms)?;
            report.opened += 1;
        } else {
            trial.status = TrialStatus::Inconclusive;
            trial.ply = 3;
            trial.verdict = Some(CourtVerdict {
                outcome: CourtOutcome::Escalate,
                quote_gate_ok: false,
                minority_exception: false,
                narrowing: None,
                regression_ref: None,
                rationale:
                    "hypothesis support quote failed the quote gate during weekly dreaming".into(),
            });
            save_trial(db, &trial, now_ms)?;
            report.escalated += 1;
        }
        report.trial_ids.push(trial_id);
    }
    Ok(report)
}

/// Counts trials by status for briefing surfaces (`(open, escalated, promoted, rejected)`).
pub fn trial_status_counts(db: &CoreDb) -> (usize, usize, usize, usize) {
    let count = |status: &str| {
        db.list_dreaming_trials(Some(status), None, 1000)
            .map(|rows| rows.len())
            .unwrap_or(0)
    };
    (
        count("open"),
        count("escalated"),
        count("promoted"),
        count("rejected"),
    )
}

/// Persists the full trial state. Inserts on first save, updates afterwards.
pub fn save_trial(db: &CoreDb, trial: &DreamingTrial, now_ms: i64) -> StorageResult<DreamingTrialRecord> {
    let rec = trial.to_record(now_ms);
    if db.get_dreaming_trial(&trial.id)?.is_none() {
        db.insert_dreaming_trial(&rec)
    } else {
        db.update_dreaming_trial(
            &trial.id,
            &rec.status,
            rec.ply,
            rec.attack_json.as_deref(),
            rec.defense_json.as_deref(),
            rec.verdict_json.as_deref(),
            rec.quote_gate_ok,
            rec.minority_exception,
            rec.regression_ref.as_deref(),
            now_ms,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HYP_QUOTE: &str = "retry budget must be capped at three attempts per job";
    const HYP_EVIDENCE: &str = "Incident review 2026-11-02: retry budget must be capped at three attempts per job to avoid queue amplification.";
    const ATK_QUOTE: &str = "payment webhooks require five retry attempts before dead-lettering";
    const ATK_EVIDENCE: &str = "Runbook payments: payment webhooks require five retry attempts before dead-lettering.";

    fn hypothesis() -> Hypothesis {
        Hypothesis {
            claim: "Retry budget is capped at three attempts".into(),
            support_quote: HYP_QUOTE.into(),
            support_evidence: HYP_EVIDENCE.into(),
        }
    }

    fn attack(quote: &str, evidence: &str) -> AttackPly {
        AttackPly {
            counterexample_claim: "payment webhooks need five retries".into(),
            quote: quote.into(),
            evidence: evidence.into(),
            context: "app_id=prod-payments".into(),
        }
    }

    fn opened() -> DreamingTrial {
        DreamingTrial::open("trial-1", "kn-retry", Some("billing".into()), hypothesis())
    }

    #[test]
    fn attack_with_fabricated_quote_is_dismissed_and_hypothesis_promoted() {
        let mut t = opened();
        let landed = t
            .submit_attack(attack(
                "payment webhooks require five retry attempts before dead-lettering, always",
                ATK_EVIDENCE,
            ))
            .unwrap();
        assert!(landed.is_none(), "fabricated quote must not land");
        t.submit_defense(DefensePly {
            kind: DefenseKind::Rebut,
            quote: HYP_QUOTE.into(),
            evidence: HYP_EVIDENCE.into(),
            narrowing_condition: None,
        })
        .unwrap();
        let v = t.rule().unwrap();
        assert_eq!(v.outcome, CourtOutcome::Promote);
        assert!(v.quote_gate_ok);
        assert!(!v.minority_exception);
        assert_eq!(t.status, TrialStatus::Promoted);
        assert_eq!(t.ply, 3);
    }

    #[test]
    fn landed_attack_without_valid_defense_rejects_and_locks_minority() {
        let mut t = opened();
        assert!(t.submit_attack(attack(ATK_QUOTE, ATK_EVIDENCE)).unwrap().is_some());
        // Defense quotes a phrase that does not appear in its evidence -> gate fails.
        t.submit_defense(DefensePly {
            kind: DefenseKind::Rebut,
            quote: "retry budget is always unlimited for all queues".into(),
            evidence: ATK_EVIDENCE.into(),
            narrowing_condition: None,
        })
        .unwrap();
        let v = t.rule().unwrap();
        assert_eq!(v.outcome, CourtOutcome::Reject);
        assert!(v.minority_exception);
        assert_eq!(
            v.regression_ref.as_deref(),
            Some("regression:dreaming:trial-1:kn-retry")
        );
        assert_eq!(t.status, TrialStatus::Rejected);
    }

    #[test]
    fn landed_attack_plus_valid_narrowing_promotes_with_clause() {
        let mut t = opened();
        t.submit_attack(attack(ATK_QUOTE, ATK_EVIDENCE)).unwrap();
        t.submit_defense(DefensePly {
            kind: DefenseKind::Narrow,
            quote: ATK_QUOTE.into(),
            evidence: ATK_EVIDENCE.into(),
            narrowing_condition: Some("app_id=prod-payments".into()),
        })
        .unwrap();
        let v = t.rule().unwrap();
        assert_eq!(v.outcome, CourtOutcome::PromoteNarrowed);
        let clause = v.narrowing.expect("narrowing clause");
        assert_eq!(clause.condition, "app_id=prod-payments");
        assert_eq!(clause.evidence_ref.as_deref(), Some("dreaming_trial:trial-1"));
        assert!(clause.matches_context("title: retry tuning app_id=prod-payments"));
        assert_eq!(t.status, TrialStatus::Promoted);
    }

    #[test]
    fn valid_rebuttal_escalates_instead_of_guessing() {
        let mut t = opened();
        t.submit_attack(attack(ATK_QUOTE, ATK_EVIDENCE)).unwrap();
        t.submit_defense(DefensePly {
            kind: DefenseKind::Rebut,
            quote: HYP_QUOTE.into(),
            evidence: HYP_EVIDENCE.into(),
            narrowing_condition: None,
        })
        .unwrap();
        let v = t.rule().unwrap();
        assert_eq!(v.outcome, CourtOutcome::Escalate);
        assert!(!v.minority_exception);
        assert_eq!(t.status, TrialStatus::Escalated);
    }

    #[test]
    fn plies_out_of_order_and_double_ruling_are_rejected() {
        let mut t = opened();
        assert_eq!(
            t.submit_defense(DefensePly {
                kind: DefenseKind::Rebut,
                quote: HYP_QUOTE.into(),
                evidence: HYP_EVIDENCE.into(),
                narrowing_condition: None,
            }),
            Err(CourtError::PlyOutOfOrder { expected: 1, actual: 0 })
        );
        t.submit_attack(attack(ATK_QUOTE, ATK_EVIDENCE)).unwrap();
        assert_eq!(
            t.rule(),
            Err(CourtError::PlyOutOfOrder { expected: 2, actual: 1 })
        );
        t.submit_defense(DefensePly {
            kind: DefenseKind::Narrow,
            quote: ATK_QUOTE.into(),
            evidence: ATK_EVIDENCE.into(),
            narrowing_condition: Some("app_id=prod-payments".into()),
        })
        .unwrap();
        assert!(t.rule().is_ok());
        assert_eq!(t.rule(), Err(CourtError::AlreadyRuled));
    }

    #[test]
    fn fabricated_hypothesis_support_never_promotes() {
        let mut t = DreamingTrial::open(
            "trial-2",
            "kn-retry",
            None,
            Hypothesis {
                claim: "Retry budget is capped at three attempts".into(),
                support_quote: "retry budget must be capped at seven attempts per job".into(),
                support_evidence: HYP_EVIDENCE.into(),
            },
        );
        // Attack fails the gate, so no landed counterexample, but the hypothesis itself is
        // unverifiable -> inconclusive, never promoted.
        t.submit_attack(attack(
            "payment webhooks require five retry attempts before dead-lettering, always",
            ATK_EVIDENCE,
        ))
        .unwrap();
        t.submit_defense(DefensePly {
            kind: DefenseKind::Rebut,
            quote: HYP_QUOTE.into(),
            evidence: HYP_EVIDENCE.into(),
            narrowing_condition: None,
        })
        .unwrap();
        let v = t.rule().unwrap();
        assert_eq!(v.outcome, CourtOutcome::Escalate);
        assert!(!v.quote_gate_ok);
        assert_eq!(t.status, TrialStatus::Inconclusive);
    }

    #[test]
    fn trial_round_trips_through_dreaming_trials_table() {
        let db = CoreDb::open_in_memory().unwrap();
        let mut t = opened();
        let rec = save_trial(&db, &t, 1_000).unwrap();
        assert_eq!(rec.ply, 0);
        assert_eq!(rec.status, "open");

        t.submit_attack(attack(ATK_QUOTE, ATK_EVIDENCE)).unwrap();
        save_trial(&db, &t, 2_000).unwrap();
        t.submit_defense(DefensePly {
            kind: DefenseKind::Narrow,
            quote: ATK_QUOTE.into(),
            evidence: ATK_EVIDENCE.into(),
            narrowing_condition: Some("app_id=prod-payments".into()),
        })
        .unwrap();
        save_trial(&db, &t, 3_000).unwrap();
        t.rule().unwrap();
        let saved = save_trial(&db, &t, 4_000).unwrap();

        assert_eq!(saved.status, "promoted");
        assert_eq!(saved.ply, 3);
        assert!(saved.quote_gate_ok);
        assert!(saved.regression_ref.is_none());
        assert_eq!(saved.created_at, 1_000);

        let reloaded = DreamingTrial::from_record(&saved).expect("reload");
        assert_eq!(reloaded, t);
        let open = db.list_dreaming_trials(Some("open"), None, 10).unwrap();
        assert!(open.is_empty());
        let promoted = db.list_dreaming_trials(Some("promoted"), None, 10).unwrap();
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].id, "trial-1");
    }

    #[test]
    fn weekly_pass_escalates_unverifiable_hypothesis_and_skips_unresolvable_ref() {
        use orca_protocol::{
            AppKind, BotId, DecisionGate, DecisionSummary, ReviewVerdict, VerdictDecision, WorkLane,
        };
        use orca_storage::{EnqueueWorkItemInput, NewKnowledgeEntryInput};

        let db = CoreDb::open_in_memory().unwrap();
        let now = 5_000i64;
        db.enqueue_work_item(&EnqueueWorkItemInput {
            id: "wi-d-1".into(),
            app_id: "billing".into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: "k-d-1".into(),
            title: "Tune retries".into(),
            priority: 10,
            payload: serde_json::json!({ "prompt": "tune retries" }),
            now_ms: now,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        })
        .unwrap();
        db.upsert_decision_gate(&DecisionGate {
            id: "gate-d-1".into(),
            work_item_id: "wi-d-1".into(),
            app_id: "billing".into(),
            owner_bot: BotId::Worker,
            title: "Retry budget".into(),
            summary: DecisionSummary {
                headline: "Cap retries".into(),
                recommendation: "three".into(),
                rationale: "queue".into(),
                risks: vec![],
                likely_failure_point: None,
                strongest_counter_argument: None,
            },
            options: vec![],
            evidence: vec![],
            verdict: Some(ReviewVerdict {
                decision: VerdictDecision::Approve,
                selected_option_id: None,
                note: Some("Retry budget must stay capped at three attempts per job.".into()),
                pinned_comments: vec![],
                line_comments: vec![],
                save_as_golden: false,
                decided_at: now,
            }),
            created_at: now,
            updated_at: now,
        })
        .unwrap();
        let make = |id: &str, quote: &str, eref: &str| {
            db.insert_knowledge_entry(&NewKnowledgeEntryInput {
                id: id.into(),
                scope: "app".into(),
                scope_id: Some("billing".into()),
                kind: "judgment".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: "Retry budget".into(),
                body: "prose".into(),
                applies_when: None,
                failure_boundary: None,
                provenance_json: "{}".into(),
                evidence_status: "verified".into(),
                evidence_ref: None,
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms: now,
                source_file: None,
                source_hash: None,
                trigger_traits: vec![],
                authority_level: "project_adr".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: None,
                material_facts: vec![orca_protocol::MaterialFact::new(
                    "Retry budget is capped",
                    quote,
                    eref,
                )],
                narrowing_clauses: vec![],
            })
            .unwrap();
        };
        // Fabricated support quote against a real gate -> escalated.
        make("kn-bad", "Retry budget is capped at nine attempts per job", "decision_gate:gate-d-1");
        // Unknown evidence ref -> skipped, nothing persisted.
        make("kn-unresolvable", "Retry budget must stay capped at three attempts per job", "artifact:missing");
        // Valid support -> opened.
        make("kn-good", "Retry budget must stay capped at three attempts per job", "decision_gate:gate-d-1");

        let report = run_weekly_dreaming(&db, "2026-12-24", now).unwrap();
        assert_eq!(report.opened, 1);
        assert_eq!(report.escalated, 1);
        assert_eq!(report.skipped, 1);
        assert_eq!(report.considered, 3);

        let escalated = db
            .list_dreaming_trials(Some("inconclusive"), None, 10)
            .unwrap();
        assert_eq!(escalated.len(), 1);
        assert_eq!(escalated[0].knowledge_id, "kn-bad");
        assert!(!escalated[0].quote_gate_ok);
        let open = db.list_dreaming_trials(Some("open"), None, 10).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].knowledge_id, "kn-good");
        assert!(db
            .list_dreaming_trials(None, Some("kn-unresolvable"), 10)
            .unwrap()
            .is_empty());
    }
}
