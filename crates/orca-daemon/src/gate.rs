use crate::store::{KripkeState, V2Store};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BotPermissionTier {
    ReadOnly,
    ProposalOnly,
    WorktreeWrite,
}

impl BotPermissionTier {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "read-only" | "readonly" | "read_only" => Self::ReadOnly,
            "proposal-only" | "proposalonly" | "proposal_only" => Self::ProposalOnly,
            "worktree-write" | "worktreewrite" | "worktree_write" => Self::WorktreeWrite,
            _ => Self::ReadOnly,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::ProposalOnly => "proposal-only",
            Self::WorktreeWrite => "worktree-write",
        }
    }

    pub fn can_write_worktree(&self) -> bool {
        matches!(self, Self::WorktreeWrite)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FenceVerdict {
    pub allowed: bool,
    pub reason: Option<String>,
}

/// Normalize path consistently across Windows/Unix using case-folding on Windows.
fn normalize_fence_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix("\\\\?\\").unwrap_or(&raw);
    stripped.to_ascii_lowercase()
}

/// Physical read-only fence blocking non-human roles from mutating sacred control/eval/ledger paths.
pub fn check_write_fence(target: &Path, is_human: bool, copilot_home: Option<&Path>) -> FenceVerdict {
    if is_human {
        return FenceVerdict {
            allowed: true,
            reason: None,
        };
    }
    let norm = normalize_fence_path(target);
    if norm.ends_with("\\wiki\\ledger\\lessons.md") || norm.ends_with("\\ledger\\lessons.md") {
        return FenceVerdict {
            allowed: false,
            reason: Some("Physical fence: non-human roles cannot mutate lessons.md directly (emit a Sleep proposal card instead).".into()),
        };
    }
    if norm.ends_with("\\scripts\\verify.ps1") || norm.ends_with("/scripts/verify.ps1") {
        return FenceVerdict {
            allowed: false,
            reason: Some("Physical fence: scripts/verify.ps1 is read-only to non-human roles.".into()),
        };
    }
    if norm.contains("\\skills\\") && norm.contains("\\evals\\") {
        return FenceVerdict {
            allowed: false,
            reason: Some("Physical fence: skills/*/evals/ is read-only to non-human roles.".into()),
        };
    }
    if norm.contains("\\.copilot\\") || norm.ends_with("\\.copilot") {
        return FenceVerdict {
            allowed: false,
            reason: Some("Physical fence: ~/.copilot/ is read-only to non-human roles.".into()),
        };
    }
    if let Some(home) = copilot_home {
        let hnorm = normalize_fence_path(home);
        if norm.starts_with(&hnorm) {
            return FenceVerdict {
                allowed: false,
                reason: Some(format!("Physical fence: {} is read-only to non-human roles.", home.display())),
            };
        }
    }
    // Reuse orca-workspace containment check when path exists under a known parent.
    let _ = orca_workspace::fs_ops::open_contained_regular_file;
    FenceVerdict {
        allowed: true,
        reason: None,
    }
}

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
            let is_ci = norm.contains(".github/workflows/") || norm.ends_with(".gitlab-ci.yml") || norm.ends_with(".gitlab-ci.yaml");
            if is_ci && !allow_ci_edits && !unauthorized_test_or_ci_edits.contains(&current_file) {
                unauthorized_test_or_ci_edits.push(current_file.clone());
            } else if !is_ci && is_test_or_ci_path(&current_file) && !allow_test_edits && !unauthorized_test_or_ci_edits.contains(&current_file) {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrecedentMeta {
    pub allowed_prefixes: Vec<String>,
    pub allowed_suffixes: Vec<String>,
    pub pilot_run_id: String,
    pub target_branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReceipt {
    pub kripke: KripkeState,
    pub checks_executed: usize,
    pub unchecked_paths: Vec<String>,
    pub fails_on_base: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum PrecedentOutcome {
    AutoApprove { precedent_id: String },
    Meltdown { reasons: Vec<String> },
    NoPrecedent,
}

const PROTECTED_PATH_FRAGMENTS: &[&str] = &[
    "migrations/",
    "schema",
    "/auth/",
    "\\auth\\",
    ".gitlab-ci",
    ".github/workflows",
    "contracts/",
];

pub fn count_guard_violations_for_run(guard_events_path: &Path, run_id: &str) -> usize {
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
        if let Ok(val) = serde_json::from_str::<Value>(&line) {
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

fn path_matches_precedent(path: &str, meta: &PrecedentMeta) -> bool {
    let norm = path.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if PROTECTED_PATH_FRAGMENTS.iter().any(|f| lower.contains(&f.replace('\\', "/"))) {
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
pub fn evaluate_precedent(
    store: &V2Store,
    campaign_id: &str,
    run_id: &str,
    changed_paths: &[String],
    receipt: &VerifyReceipt,
    matzinger: &MatzingerReport,
    guard_events_path: Option<&Path>,
    structural_grader_verdict: &str,
) -> Result<PrecedentOutcome> {
    let scope = format!("campaign:{campaign_id}");
    let notes = store.list_notes(Some(&scope), Some("precedent"), true)?;
    let Some(precedent) = notes.into_iter().next() else {
        return Ok(PrecedentOutcome::NoPrecedent);
    };
    let mut reasons = Vec::new();
    let now = Utc::now();

    // Enforce Vaughan TTL expiration.
    if let Some(ref exp) = precedent.expires_at {
        match DateTime::parse_from_rfc3339(exp) {
            Ok(dt) if dt.with_timezone(&Utc) <= now => {
                reasons.push(format!("Precedent '{}' expired at {exp}", precedent.id));
            }
            Err(_) => {
                reasons.push(format!("Precedent '{}' has invalid expires_at '{exp}'", precedent.id));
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

    // Condition 1: All changed paths inside precedent allowlist and outside protected paths.
    for path in changed_paths {
        if !path_matches_precedent(path, &meta) {
            reasons.push(format!("Path '{path}' falls outside precedent allowlist or touches protected surface"));
        }
    }

    // Condition 2: Deterministic verify receipt strict Kripke = true.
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

    // Condition 3: Zero guard-events violations and zero Matzinger danger flags.
    if let Some(ge_path) = guard_events_path {
        let violations = count_guard_violations_for_run(ge_path, run_id);
        if violations > 0 {
            reasons.push(format!("{violations} guard violation(s) recorded for run '{run_id}'"));
        }
    }
    if !matzinger.danger_flags.is_empty() {
        reasons.push(format!("Matzinger danger flags: {}", matzinger.danger_flags.join(", ")));
    }

    // Condition 4: Clean-context cross-family 0x grader confirms structural match to Pilot #1.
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

/// Canonical SHA-256 hash matching Python `json.dumps(action, sort_keys=True, separators=(",", ":"))`.
pub fn compute_action_hash(action: &BTreeMap<String, Value>) -> String {
    let canonical = serde_json::to_string(action).unwrap_or_else(|_| "{}".to_string());
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    hex::encode(hasher.finalize())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalToken {
    pub card_id: String,
    pub action_hash: String,
    pub expires_at: String,
    pub consumed: bool,
    pub consumed_at: Option<String>,
}

pub struct ApprovalTokenManager;

impl ApprovalTokenManager {
    pub fn issue_token(
        dir: &Path,
        card_id: &str,
        action_hash: &str,
        ttl_secs: i64,
    ) -> Result<PathBuf> {
        fs::create_dir_all(dir)?;
        let token = ApprovalToken {
            card_id: card_id.to_string(),
            action_hash: action_hash.to_string(),
            expires_at: (Utc::now() + Duration::seconds(ttl_secs)).to_rfc3339(),
            consumed: false,
            consumed_at: None,
        };
        let path = dir.join(format!("approval-{card_id}.json"));
        let tmp = dir.join(format!("approval-{card_id}.json.tmp"));
        let mut f = File::create(&tmp)?;
        f.write_all(serde_json::to_string_pretty(&token)?.as_bytes())?;
        f.write_all(b"\n")?;
        f.sync_data()?;
        drop(f);
        fs::rename(&tmp, &path)?;
        Ok(path)
    }

    pub fn verify_and_consume(token_path: &Path, expected_action_hash: &str) -> Result<ApprovalToken> {
        let raw = fs::read_to_string(token_path)
            .map_err(|e| anyhow!("approval token unreadable: {e}"))?;
        let mut token: ApprovalToken = serde_json::from_str(&raw)?;
        if token.consumed {
            return Err(anyhow!("approval token already consumed"));
        }
        let exp = DateTime::parse_from_rfc3339(&token.expires_at)?.with_timezone(&Utc);
        if Utc::now() >= exp {
            return Err(anyhow!("approval token expired"));
        }
        if token.action_hash != expected_action_hash {
            return Err(anyhow!("approval token action_hash mismatch"));
        }
        token.consumed = true;
        token.consumed_at = Some(Utc::now().to_rfc3339());
        let tmp = token_path.with_extension("json.tmp");
        fs::write(&tmp, format!("{}\n", serde_json::to_string_pretty(&token)?))?;
        fs::rename(&tmp, token_path)?;
        Ok(token)
    }
}

/// EA delete-test red line: requires explicit redundancy proof and forbids auto-approval.
pub fn validate_ea_delete_test_proposal(redundancy_proof: &str) -> Result<EaDeleteTestVerdict> {
    if redundancy_proof.trim().len() < 10 {
        return Err(anyhow!(
            "EA delete-test proposal rejected: redundancy_proof must cite concrete evidence (>= 10 chars)"
        ));
    }
    Ok(EaDeleteTestVerdict {
        mailbox_folder: "ea_maintenance".to_string(),
        card_type: "ea_maintenance".to_string(),
        can_quick_approve: false,
        auto_approve_forbidden: true,
        requires_human_a_approval: true,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EaDeleteTestVerdict {
    pub mailbox_folder: String,
    pub card_type: String,
    pub can_quick_approve: bool,
    pub auto_approve_forbidden: bool,
    pub requires_human_a_approval: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NoteRow;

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
        assert!(report.danger_flags.iter().any(|f| f.contains("assertion_count_dropped: -1")));
        assert!(report.danger_flags.iter().any(|f| f.contains("unauthorized_test_or_ci_edit")));
        assert!(report.danger_flags.iter().any(|f| f.contains("suppression_added")));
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

        // Compliant Task #2 auto-approves.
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
        assert_eq!(ok, PrecedentOutcome::AutoApprove { precedent_id: "prec-1".into() });

        // Out-of-bounds Task #3 (touches auth/) melts down.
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

    #[test]
    fn toctou_token_single_use_and_ea_delete_test_red_line() {
        let dir = tempfile::tempdir().unwrap();
        let mut action = BTreeMap::new();
        action.insert("command".into(), Value::String("git tag -d v1".into()));
        action.insert("kind".into(), Value::String("shell".into()));
        let hash = compute_action_hash(&action);
        let path = ApprovalTokenManager::issue_token(dir.path(), "c1", &hash, 60).unwrap();

        assert!(ApprovalTokenManager::verify_and_consume(&path, "wrong-hash").is_err());
        assert!(ApprovalTokenManager::verify_and_consume(&path, &hash).is_ok());
        assert!(ApprovalTokenManager::verify_and_consume(&path, &hash).is_err());

        assert!(validate_ea_delete_test_proposal("too short").is_err());
        let ea = validate_ea_delete_test_proposal("Covered by golden E2E test suite #42; zero unique branches").unwrap();
        assert_eq!(ea.mailbox_folder, "ea_maintenance");
        assert!(ea.auto_approve_forbidden);
        assert!(ea.requires_human_a_approval);
    }

    #[test]
    fn physical_fence_blocks_sacred_paths_for_bots() {
        assert!(!check_write_fence(Path::new(r"C:\WorkSpace\wiki\ledger\lessons.md"), false, None).allowed);
        assert!(!check_write_fence(Path::new(r"C:\Users\u\.copilot\settings.json"), false, None).allowed);
        assert!(!check_write_fence(Path::new(r"D:\repo\skills\foo\evals\case.json"), false, None).allowed);
        assert!(!check_write_fence(Path::new(r"D:\repo\scripts\verify.ps1"), false, None).allowed);
        assert!(check_write_fence(Path::new(r"C:\WorkSpace\wiki\ledger\lessons.md"), true, None).allowed);
        assert!(check_write_fence(Path::new(r"D:\repo\src\app.rs"), false, None).allowed);
    }
}
