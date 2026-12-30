use crate::store::KripkeState;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MatzingerReport {
    pub kripke: KripkeState,
    pub danger_flags: Vec<String>,
    pub assertion_delta: i32,
    pub unauthorized_test_or_ci_edits: Vec<String>,
    pub added_suppressions: Vec<String>,
}

const ASSERTION_MARKERS: &[&str] = &[
    "assert!(",
    "assert_eq!(",
    "assert_ne!(",
    "expect(",
    "Assert.",
    "self.assert",
    "assert ",
];

const SUPPRESSION_MARKERS: &[&str] = &[
    "@ts-ignore",
    "@ts-expect-error",
    "eslint-disable",
    "#[ignore]",
    "pytest.mark.skip",
    ".skip(",
    "Skip=",
    "skip-approved:",
];

fn count_assertions(line: &str) -> i32 {
    ASSERTION_MARKERS
        .iter()
        .map(|m| line.matches(m).count() as i32)
        .sum()
}

fn is_test_or_ci_path(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.contains(".github/workflows/")
        || p.ends_with(".gitlab-ci.yml")
        || p.ends_with(".gitlab-ci.yaml")
        || p.contains("/tests/")
        || p.contains("/test/")
        || p.ends_with("_test.rs")
        || p.ends_with("_test.py")
        || p.ends_with("_test.go")
        || p.contains(".test.")
        || p.contains(".spec.")
}

/// Matzinger differential danger detector scanning unified diffs for dropped assertions,
/// unauthorized test/CI edits, and newly introduced suppression directives.
pub fn analyze_matzinger_diff(
    unified_diff: &str,
    allow_test_edits: bool,
    allow_ci_edits: bool,
) -> MatzingerReport {
    let mut current_file = String::new();
    let mut assertions_added: i32 = 0;
    let mut assertions_removed: i32 = 0;
    let mut unauthorized_test_or_ci_edits: Vec<String> = Vec::new();
    let mut added_suppressions: Vec<String> = Vec::new();
    let mut danger_flags: Vec<String> = Vec::new();

    for line in unified_diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            current_file = rest.trim().to_string();
            let norm = current_file.replace('\\', "/").to_ascii_lowercase();
            let is_ci = norm.contains(".github/workflows/")
                || norm.ends_with(".gitlab-ci.yml")
                || norm.ends_with(".gitlab-ci.yaml");
            if is_ci && !allow_ci_edits && !unauthorized_test_or_ci_edits.contains(&current_file) {
                unauthorized_test_or_ci_edits.push(current_file.clone());
            } else if !is_ci
                && is_test_or_ci_path(&current_file)
                && !allow_test_edits
                && !unauthorized_test_or_ci_edits.contains(&current_file)
            {
                unauthorized_test_or_ci_edits.push(current_file.clone());
            }
            continue;
        }
        if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@") {
            continue;
        }
        if let Some(added) = line.strip_prefix('+') {
            assertions_added += count_assertions(added);
            for sup in SUPPRESSION_MARKERS {
                if added.contains(sup) {
                    added_suppressions.push(format!("{current_file}: {sup}"));
                }
            }
        } else if let Some(removed) = line.strip_prefix('-') {
            assertions_removed += count_assertions(removed);
        }
    }

    let assertion_delta = assertions_added - assertions_removed;
    if assertion_delta < 0 {
        danger_flags.push(format!("assertion_count_dropped: {assertion_delta}"));
    }
    for path in &unauthorized_test_or_ci_edits {
        danger_flags.push(format!("unauthorized_test_or_ci_edit: {path}"));
    }
    for sup in &added_suppressions {
        danger_flags.push(format!("suppression_added: {sup}"));
    }

    let kripke = if danger_flags.is_empty() {
        KripkeState::True
    } else {
        KripkeState::Ungrounded
    };

    MatzingerReport {
        kripke,
        danger_flags,
        assertion_delta,
        unauthorized_test_or_ci_edits,
        added_suppressions,
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrecedentMeta {
    pub allowed_prefixes: Vec<String>,
    pub allowed_suffixes: Vec<String>,
    pub pilot_run_id: String,
    pub target_branch: Option<String>,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReceipt {
    pub kripke: KripkeState,
    pub checks_executed: usize,
    pub unchecked_paths: Vec<String>,
    pub fails_on_base: bool,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum PrecedentOutcome {
    AutoApprove { precedent_id: String },
    Meltdown { reasons: Vec<String> },
    NoPrecedent,
}

#[cfg(test)]
const PROTECTED_PATH_FRAGMENTS: &[&str] = &[
    "migrations/",
    "schema",
    "/auth/",
    "\\auth\\",
    ".gitlab-ci",
    ".github/workflows",
    "contracts/",
];

#[cfg(test)]
fn count_guard_violations_for_run(guard_events_path: &std::path::Path, run_id: &str) -> usize {
    use std::fs::File;
    use std::io::{BufRead, BufReader};
    if !guard_events_path.is_file() {
        return 0;
    }
    let Ok(file) = File::open(guard_events_path) else {
        return 0;
    };
    let mut count = 0usize;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) {
            if val.get("run_id").and_then(|v| v.as_str()) == Some(run_id) {
                let kind = val.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                if kind.contains("deny")
                    || kind.contains("suspend")
                    || kind.contains("stop-and-stage")
                    || kind.contains("fallback-denied")
                {
                    count += 1;
                }
            }
        }
    }
    count
}

#[cfg(test)]
fn path_matches_precedent(path: &str, meta: &PrecedentMeta) -> bool {
    let norm = path.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if PROTECTED_PATH_FRAGMENTS
        .iter()
        .any(|f| lower.contains(&f.replace('\\', "/")))
    {
        return false;
    }
    let prefix_ok = meta.allowed_prefixes.is_empty()
        || meta
            .allowed_prefixes
            .iter()
            .any(|p| lower.starts_with(&p.replace('\\', "/").to_ascii_lowercase()));
    let suffix_ok = meta.allowed_suffixes.is_empty()
        || meta
            .allowed_suffixes
            .iter()
            .any(|s| lower.ends_with(&s.to_ascii_lowercase()));
    prefix_ok && suffix_ok
}

/// Evaluate all 4 hard conditions for Campaign Standing Precedent auto-approval.
#[cfg(test)]
pub fn evaluate_precedent(
    store: &crate::store::V2Store,
    campaign_id: &str,
    run_id: &str,
    changed_paths: &[String],
    receipt: &VerifyReceipt,
    matzinger: &MatzingerReport,
    guard_events_path: Option<&std::path::Path>,
    structural_grader_verdict: &str,
) -> anyhow::Result<PrecedentOutcome> {
    use chrono::{DateTime, Utc};
    let scope = format!("campaign:{campaign_id}");
    let notes = store.list_notes(Some(&scope), Some("precedent"), true)?;
    let Some(precedent) = notes.into_iter().next() else {
        return Ok(PrecedentOutcome::NoPrecedent);
    };
    let mut reasons = Vec::new();
    let now = Utc::now();

    if let Some(ref exp) = precedent.expires_at {
        match DateTime::parse_from_rfc3339(exp) {
            Ok(dt) if dt.with_timezone(&Utc) <= now => {
                reasons.push(format!("Precedent '{}' expired at {exp}", precedent.id));
            }
            Err(_) => {
                reasons.push(format!(
                    "Precedent '{}' has invalid expires_at '{exp}'",
                    precedent.id
                ));
            }
            Ok(_) => {}
        }
    }

    let meta: PrecedentMeta = match serde_json::from_str(&precedent.meta_json) {
        Ok(m) => m,
        Err(e) => {
            reasons.push(format!("Invalid precedent meta_json: {e}"));
            return Ok(PrecedentOutcome::Meltdown { reasons });
        }
    };

    for path in changed_paths {
        if !path_matches_precedent(path, &meta) {
            reasons.push(format!(
                "Path '{path}' falls outside precedent allowlist or touches protected surface"
            ));
        }
    }

    if receipt.kripke != KripkeState::True
        || receipt.checks_executed == 0
        || !receipt.unchecked_paths.is_empty()
        || !receipt.fails_on_base
    {
        reasons.push(format!(
            "Verification receipt failed precedent gate (kripke={}, checks={}, unchecked={}, fails_on_base={})",
            receipt.kripke.as_str(),
            receipt.checks_executed,
            receipt.unchecked_paths.len(),
            receipt.fails_on_base
        ));
    }

    if let Some(ge_path) = guard_events_path {
        let violations = count_guard_violations_for_run(ge_path, run_id);
        if violations > 0 {
            reasons.push(format!(
                "{violations} guard violation(s) recorded for run '{run_id}'"
            ));
        }
    }
    if !matzinger.danger_flags.is_empty() {
        reasons.push(format!(
            "Matzinger danger flags: {}",
            matzinger.danger_flags.join(", ")
        ));
    }

    if structural_grader_verdict.trim().to_ascii_lowercase() != "match" {
        reasons.push(format!(
            "Structural drift from Pilot #1 (grader_verdict='{structural_grader_verdict}')"
        ));
    }

    if reasons.is_empty() {
        Ok(PrecedentOutcome::AutoApprove {
            precedent_id: precedent.id,
        })
    } else {
        Ok(PrecedentOutcome::Meltdown { reasons })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{NoteRow, V2Store};
    use chrono::{Duration, Utc};

    #[test]
    fn matzinger_detects_dropped_assertion_and_suppression() {
        let diff = "\
--- a/tests/auth_test.rs
+++ b/tests/auth_test.rs
@@ -1,4 +1,4 @@
-    assert_eq!(res.status, 200);
-    assert!(res.is_valid);
+    assert_eq!(res.status, 200);
+    #[ignore]
";
        let report = analyze_matzinger_diff(diff, false, false);
        assert_eq!(report.kripke, KripkeState::Ungrounded);
        assert_eq!(report.assertion_delta, -1);
        assert!(report
            .danger_flags
            .iter()
            .any(|f| f.contains("assertion_count_dropped: -1")));
        assert!(report
            .danger_flags
            .iter()
            .any(|f| f.contains("unauthorized_test_or_ci_edit")));
        assert!(report
            .danger_flags
            .iter()
            .any(|f| f.contains("suppression_added")));
    }

    #[test]
    fn precedent_auto_approves_compliant_and_melts_down_out_of_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let store = V2Store::open(dir.path()).unwrap();
        let meta = serde_json::to_string(&PrecedentMeta {
            allowed_prefixes: vec!["src/pages/".into()],
            allowed_suffixes: vec![".razor".into(), ".cs".into()],
            pilot_run_id: "pilot-1".into(),
            target_branch: Some("feat/blazor".into()),
        })
        .unwrap();
        store
            .create_precedent(
                "proj-1",
                &NoteRow {
                    id: "prec-1".into(),
                    scope: "campaign:camp-blazor".into(),
                    run_id: None,
                    kind: "precedent".into(),
                    subject: "Vue to Blazor precedent".into(),
                    body: "Approved after Pilot #1".into(),
                    meta_json: meta,
                    disposition: "active".into(),
                    kripke: "true".into(),
                    valid_to: None,
                    superseded_by: None,
                    expires_at: Some((Utc::now() + Duration::days(7)).to_rfc3339()),
                    decay: 1.0,
                    pinned: 0,
                    cluster_key: None,
                    source_event_id: "ev-p1".into(),
                    created_at: Utc::now().to_rfc3339(),
                },
            )
            .unwrap();

        let good_receipt = VerifyReceipt {
            kripke: KripkeState::True,
            checks_executed: 3,
            unchecked_paths: vec![],
            fails_on_base: true,
        };
        let clean_matzinger = analyze_matzinger_diff("", true, false);

        let ok = evaluate_precedent(
            &store,
            "camp-blazor",
            "run-2",
            &["src/pages/Billing.razor".into()],
            &good_receipt,
            &clean_matzinger,
            None,
            "match",
        )
        .unwrap();
        assert_eq!(
            ok,
            PrecedentOutcome::AutoApprove {
                precedent_id: "prec-1".into()
            }
        );

        let bad = evaluate_precedent(
            &store,
            "camp-blazor",
            "run-3",
            &["src/pages/auth/Login.cs".into()],
            &good_receipt,
            &clean_matzinger,
            None,
            "match",
        )
        .unwrap();
        assert!(matches!(bad, PrecedentOutcome::Meltdown { .. }));
    }
}
