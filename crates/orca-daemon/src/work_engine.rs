use crate::dispatch::DaemonState;
use chrono::Utc;
use orca_protocol::{
    validate_slug, CriticReport, DaemonNotification, EvalReport, GoldenEvalSummary,
    VerdictDecision, WorkItem, WorkItemState,
};
use orca_storage::{CoreDb, StorageError, TransitionWorkItemArgs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;
use tracing::debug;

pub const MAX_REVIEW_PACK_BYTES: usize = 24 * 1024 * 1024;
pub const MAX_ARTIFACT_JSON_BYTES: usize = 4 * 1024 * 1024;

pub fn resolve_data_root() -> PathBuf {
    if let Ok(dir) = std::env::var("ORCA_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        PathBuf::from(home).join(".orca-slim")
    } else {
        PathBuf::from(".orca-slim")
    }
}

pub fn resolve_runs_root() -> PathBuf {
    if let Ok(dir) = std::env::var("ORCA_RUNS_ROOT") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    resolve_data_root().join("runs")
}

pub fn resolve_config_root() -> PathBuf {
    if let Ok(dir) = std::env::var("ORCA_CONFIG_ROOT") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let data = resolve_data_root();
    if data.join("bots").is_dir() {
        return data;
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("bots").is_dir() {
            return cwd;
        }
        if let Some(parent) = cwd.parent() {
            if parent.join("bots").is_dir() {
                return parent.to_path_buf();
            }
        }
    }
    data
}

pub fn resolve_evals_root() -> PathBuf {
    if let Ok(dir) = std::env::var("ORCA_EVALS_ROOT") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let data_evals = resolve_data_root().join("evals");
    if data_evals.is_dir() {
        return data_evals;
    }
    PathBuf::from("evals")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn validate_rel_artifact_path(rel_path: &str) -> Result<PathBuf, (i32, String)> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return Err((-32003, "empty or NUL artifact path rejected".into()));
    }
    if rel_path.starts_with('/') || rel_path.starts_with('\\') {
        return Err((-32003, format!("absolute artifact path rejected: {rel_path}")));
    }
    let bytes = rel_path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err((
            -32003,
            format!("drive-prefixed artifact path rejected: {rel_path}"),
        ));
    }
    let pb = PathBuf::from(rel_path);
    for comp in pb.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err((
                -32003,
                format!("path traversal rejected in artifact path: {rel_path}"),
            ));
        }
    }
    Ok(pb)
}

fn check_no_symlinks(root: &Path, rel: &Path) -> Result<bool, (i32, String)> {
    match fs::symlink_metadata(root) {
        Ok(m) => {
            if m.file_type().is_symlink() {
                return Err((-32003, format!("symlink rejected at root: {}", root.display())));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err((-32000, format!("stat root failed: {e}"))),
    }

    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err((-32003, format!("symlink rejected: {}", cur.display())));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err((-32000, format!("stat failed for {}: {e}", cur.display()))),
        }
    }
    Ok(true)
}

pub fn resolve_run_dir(runs_root: &Path, work_item_id: &str) -> Result<PathBuf, (i32, String)> {
    validate_slug(work_item_id).map_err(|e| (-32602, format!("invalid work_item_id: {e}")))?;
    if let Ok(meta) = fs::symlink_metadata(runs_root) {
        if meta.file_type().is_symlink() {
            return Err((
                -32003,
                format!("symlink rejected at runs_root: {}", runs_root.display()),
            ));
        }
    }
    let run_dir = runs_root.join(work_item_id);
    if let Ok(meta) = fs::symlink_metadata(&run_dir) {
        if meta.file_type().is_symlink() {
            return Err((-32003, format!("symlink rejected at run_dir: {}", run_dir.display())));
        }
    }
    Ok(run_dir)
}

pub fn read_run_artifact_bytes(
    runs_root: &Path,
    work_item_id: &str,
    rel_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, (i32, String)> {
    let run_dir = resolve_run_dir(runs_root, work_item_id)?;
    let rel = validate_rel_artifact_path(rel_path)?;

    if !run_dir.exists() {
        return Err((-32004, format!("run directory not found for {work_item_id}")));
    }
    if !check_no_symlinks(&run_dir, &rel)? {
        return Err((
            -32004,
            format!("artifact not found: runs/{work_item_id}/{rel_path}"),
        ));
    }

    let canonical_run = fs::canonicalize(&run_dir)
        .map_err(|e| (-32000, format!("canonicalize run_dir failed: {e}")))?;
    let candidate = canonical_run.join(&rel);
    let canonical_candidate = fs::canonicalize(&candidate)
        .map_err(|e| (-32004, format!("artifact not found ({rel_path}): {e}")))?;
    if !canonical_candidate.starts_with(&canonical_run) {
        return Err((
            -32003,
            format!("artifact escaped run_dir: {}", canonical_candidate.display()),
        ));
    }

    let file = OpenOptions::new()
        .read(true)
        .open(&canonical_candidate)
        .map_err(|e| (-32004, format!("open artifact {rel_path} failed: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| (-32000, format!("metadata failed: {e}")))?;
    if !meta.is_file() {
        return Err((-32003, format!("artifact is not a regular file: {rel_path}")));
    }

    let mut buf = Vec::new();
    file.take((max_bytes as u64) + 1)
        .read_to_end(&mut buf)
        .map_err(|e| (-32000, format!("read artifact {rel_path} failed: {e}")))?;
    if buf.len() > max_bytes {
        return Err((
            -32003,
            format!("artifact {rel_path} exceeds max_bytes ({max_bytes})"),
        ));
    }
    Ok(buf)
}

pub fn write_run_artifact_atomic(
    runs_root: &Path,
    work_item_id: &str,
    rel_path: &str,
    bytes: &[u8],
) -> Result<String, (i32, String)> {
    let run_dir = resolve_run_dir(runs_root, work_item_id)?;
    let rel = validate_rel_artifact_path(rel_path)?;
    if rel.components().count() != 1 {
        return Err((-32602, "artifact filename must be a single path component".into()));
    }
    fs::create_dir_all(&run_dir)
        .map_err(|e| (-32000, format!("create run_dir failed: {e}")))?;
    let _ = check_no_symlinks(&run_dir, &rel)?;

    let target = run_dir.join(&rel);
    let tmp = run_dir.join(format!(
        "{}.tmp.{}",
        rel_path,
        uuid::Uuid::new_v4().simple()
    ));
    {
        let mut f = fs::File::create(&tmp)
            .map_err(|e| (-32000, format!("create tmp artifact failed: {e}")))?;
        f.write_all(bytes)
            .map_err(|e| (-32000, format!("write tmp artifact failed: {e}")))?;
        f.sync_all()
            .map_err(|e| (-32000, format!("sync tmp artifact failed: {e}")))?;
    }
    fs::rename(&tmp, &target).map_err(|e| (-32000, format!("rename artifact failed: {e}")))?;
    Ok(sha256_hex(bytes))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateArtifactsDigests {
    pub eval_digest: String,
    pub critic_digest: String,
    pub gate_digest: String,
    pub pack_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateValidationError {
    CriticWrongCount { wrong_count: u32, summary: String },
    Rejected { code: i32, message: String },
}

impl GateValidationError {
    pub fn into_rpc_err(self) -> (i32, String) {
        match self {
            Self::CriticWrongCount {
                wrong_count,
                summary,
            } => (
                -32003,
                format!("critic_report.json has wrong_count={wrong_count}: {summary}"),
            ),
            Self::Rejected { code, message } => (code, message),
        }
    }
}

/// Hard `review_ready` exit-gate validator enforced in Rust:
/// 1. `eval_report.json` exists, parses as `EvalReport`, and all required checks pass (or explicit waiver).
/// 2. `critic_report.json` exists, parses as `CriticReport`, `critic_session_id != writer_session_id`,
///    both non-empty, and `wrong_count == 0`.
/// 3. `decision-gate.json` and referenced `review.html` exist inside `runs/<work_item_id>/` (no traversal/symlinks, <= 24 MiB).
/// 4. Returns SHA-256 digests recorded in `CoreDb` at transition.
pub fn validate_review_ready_gate(
    runs_root: &Path,
    work_item_id: &str,
    waiver_note: Option<&str>,
) -> Result<GateArtifactsDigests, GateValidationError> {
    let map_io = |(code, message): (i32, String)| GateValidationError::Rejected {
        code: if code == -32004 { -32003 } else { code },
        message,
    };

    // 1. eval_report.json
    let eval_bytes =
        read_run_artifact_bytes(runs_root, work_item_id, "eval_report.json", MAX_ARTIFACT_JSON_BYTES)
            .map_err(map_io)?;
    let eval_digest = sha256_hex(&eval_bytes);
    let eval_report: EvalReport = serde_json::from_slice(&eval_bytes).map_err(|e| {
        GateValidationError::Rejected {
            code: -32003,
            message: format!("invalid eval_report.json: {e}"),
        }
    })?;
    if eval_report.work_item_id != work_item_id {
        return Err(GateValidationError::Rejected {
            code: -32003,
            message: format!(
                "eval_report.json work_item_id mismatch: expected {work_item_id}, got {}",
                eval_report.work_item_id
            ),
        });
    }
    let has_waiver = waiver_note.map(|n| !n.trim().is_empty()).unwrap_or(false);
    let all_checks_passed =
        eval_report.passed && eval_report.checks.iter().all(|c| c.passed);
    if !all_checks_passed && !has_waiver {
        return Err(GateValidationError::Rejected {
            code: -32003,
            message: format!(
                "eval_report.json failed checks without waiver: {}",
                eval_report.summary
            ),
        });
    }

    // 2. critic_report.json
    let critic_bytes = read_run_artifact_bytes(
        runs_root,
        work_item_id,
        "critic_report.json",
        MAX_ARTIFACT_JSON_BYTES,
    )
    .map_err(map_io)?;
    let critic_digest = sha256_hex(&critic_bytes);
    let critic_report: CriticReport = serde_json::from_slice(&critic_bytes).map_err(|e| {
        GateValidationError::Rejected {
            code: -32003,
            message: format!("invalid critic_report.json: {e}"),
        }
    })?;
    if critic_report.work_item_id != work_item_id {
        return Err(GateValidationError::Rejected {
            code: -32003,
            message: format!(
                "critic_report.json work_item_id mismatch: expected {work_item_id}, got {}",
                critic_report.work_item_id
            ),
        });
    }
    let writer_session_id = critic_report.writer_session_id.trim();
    let critic_session_id = critic_report.critic_session_id.trim();
    if writer_session_id.is_empty() || critic_session_id.is_empty() {
        return Err(GateValidationError::Rejected {
            code: -32003,
            message: "critic_report.json requires non-empty writer_session_id and critic_session_id"
                .into(),
        });
    }
    if critic_session_id == writer_session_id {
        return Err(GateValidationError::Rejected {
            code: -32003,
            message: "critic_session_id must differ from writer_session_id".into(),
        });
    }
    if critic_report.wrong_count > 0 {
        return Err(GateValidationError::CriticWrongCount {
            wrong_count: critic_report.wrong_count,
            summary: critic_report.summary,
        });
    }

    // 3. decision-gate.json + referenced review.html
    let gate_bytes = read_run_artifact_bytes(
        runs_root,
        work_item_id,
        "decision-gate.json",
        MAX_ARTIFACT_JSON_BYTES,
    )
    .map_err(map_io)?;
    let gate_digest = sha256_hex(&gate_bytes);
    let gate_val: serde_json::Value = serde_json::from_slice(&gate_bytes).map_err(|e| {
        GateValidationError::Rejected {
            code: -32003,
            message: format!("invalid decision-gate.json: {e}"),
        }
    })?;
    let pack_rel = gate_val
        .get("review_pack_path")
        .and_then(|v| v.as_str())
        .unwrap_or("review.html");
    let pack_bytes =
        read_run_artifact_bytes(runs_root, work_item_id, pack_rel, MAX_REVIEW_PACK_BYTES)
            .map_err(map_io)?;
    let pack_digest = sha256_hex(&pack_bytes);

    Ok(GateArtifactsDigests {
        eval_digest,
        critic_digest,
        gate_digest,
        pack_digest,
    })
}

pub fn map_storage_err(err: StorageError) -> (i32, String) {
    match err {
        StorageError::NotFound(msg) => (-32004, msg),
        StorageError::Forbidden(msg) => (-32003, msg),
        other => (-32000, other.to_string()),
    }
}

/// Validates the hard `review_ready` gate and transitions `work_item_id` in `CoreDb`.
/// If `critic_report.json` has `wrong_count > 0` while in `critic_review`:
/// - when `attempt < max_attempts`, bounces to `executing`
/// - when `attempt >= max_attempts`, transitions to `failed`
pub fn attempt_transition_to_review_ready(
    core_db: &CoreDb,
    runs_root: &Path,
    work_item_id: &str,
    waiver_note: Option<&str>,
    now_ms: i64,
) -> Result<WorkItem, (i32, String)> {
    let item = core_db
        .get_work_item(work_item_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("work_item not found: {work_item_id}")))?;

    match validate_review_ready_gate(runs_root, work_item_id, waiver_note) {
        Ok(digests) => core_db
            .transition_work_item(&TransitionWorkItemArgs {
                work_item_id: work_item_id.to_string(),
                next_state: WorkItemState::ReviewReady,
                lease_owner: None,
                renew_lease_ttl_ms: None,
                last_error: None,
                eval_digest: Some(digests.eval_digest),
                critic_digest: Some(digests.critic_digest),
                gate_digest: Some(digests.gate_digest),
                pack_digest: Some(digests.pack_digest),
                now_ms,
            })
            .map_err(map_storage_err),
        Err(GateValidationError::CriticWrongCount {
            wrong_count,
            summary,
        }) => {
            if item.state == WorkItemState::CriticReview {
                let next_state = if item.attempt < item.max_attempts {
                    WorkItemState::Executing
                } else {
                    WorkItemState::Failed
                };
                let _ = core_db.transition_work_item(&TransitionWorkItemArgs {
                    work_item_id: work_item_id.to_string(),
                    next_state,
                    lease_owner: item.lease_owner,
                    renew_lease_ttl_ms: None,
                    last_error: Some(format!(
                        "critic wrong_count={wrong_count}: {summary}"
                    )),
                    eval_digest: None,
                    critic_digest: None,
                    gate_digest: None,
                    pack_digest: None,
                    now_ms,
                });
            }
            Err((
                -32003,
                format!("critic_report.json has wrong_count={wrong_count}: {summary}"),
            ))
        }
        Err(err) => Err(err.into_rpc_err()),
    }
}

/// Evaluates a `critic_review` work item when `critic_report.json` is available on disk,
/// bouncing to `executing` if `wrong_count > 0 && attempt < max_attempts`, or `failed` if `attempt >= max_attempts`.
pub fn evaluate_critic_outcome(
    core_db: &CoreDb,
    runs_root: &Path,
    work_item_id: &str,
    now_ms: i64,
) -> Result<WorkItem, (i32, String)> {
    let item = core_db
        .get_work_item(work_item_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("work_item not found: {work_item_id}")))?;
    if item.state != WorkItemState::CriticReview {
        return Err((
            -32003,
            format!(
                "expected critic_review state for {work_item_id}, got {}",
                item.state.as_str()
            ),
        ));
    }

    let critic_bytes = read_run_artifact_bytes(
        runs_root,
        work_item_id,
        "critic_report.json",
        MAX_ARTIFACT_JSON_BYTES,
    )?;
    let critic: CriticReport = serde_json::from_slice(&critic_bytes)
        .map_err(|e| (-32003, format!("invalid critic_report.json: {e}")))?;

    if critic.wrong_count > 0 {
        let next_state = if item.attempt < item.max_attempts {
            WorkItemState::Executing
        } else {
            WorkItemState::Failed
        };
        return core_db
            .transition_work_item(&TransitionWorkItemArgs {
                work_item_id: work_item_id.to_string(),
                next_state,
                lease_owner: item.lease_owner,
                renew_lease_ttl_ms: None,
                last_error: Some(format!(
                    "critic wrong_count={}: {}",
                    critic.wrong_count, critic.summary
                )),
                eval_digest: None,
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms,
            })
            .map_err(map_storage_err);
    }

    attempt_transition_to_review_ready(core_db, runs_root, work_item_id, None, now_ms)
}

pub fn emit_work_item_changed(state: &DaemonState, item: &WorkItem, gate_id: Option<String>) {
    state
        .event_bus
        .publish(DaemonNotification::WorkItemChanged {
            work_item_id: item.id.clone(),
            gate_id,
            app_id: item.app_id.clone(),
            owner_bot: item.owner_bot,
            state: item.state,
        });
}

/// Event-driven background work-engine loop reacting to `WorkItemChanged` on `EventBus`
/// with zero idle polling or token burn.
pub fn spawn_work_engine_loop(state: Arc<DaemonState>) {
    let mut rx = state.event_bus.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                res = rx.recv() => match res {
                    Ok(DaemonNotification::WorkItemChanged { work_item_id, state: wi_state, .. }) => {
                        if wi_state == WorkItemState::CriticReview {
                            let runs_root = resolve_runs_root();
                            let now_ms = Utc::now().timestamp_millis();
                            if let Ok(updated) = evaluate_critic_outcome(&state.core_db, &runs_root, &work_item_id, now_ms) {
                                emit_work_item_changed(&state, &updated, None);
                            }
                        } else {
                            debug!("work_engine observed {} -> {}", work_item_id, wi_state.as_str());
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoldenCaseResult {
    pub case_id: String,
    pub passed: bool,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
struct GoldenCaseFile {
    case_id: String,
    work_item: GoldenWorkItemRef,
    eval_report: GoldenEvalReportRef,
    critic_report: GoldenCriticReportRef,
    expected_verdict: GoldenExpectedVerdict,
}

#[derive(Debug, Deserialize)]
struct GoldenWorkItemRef {
    id: String,
}

#[derive(Debug, Deserialize)]
struct GoldenEvalReportRef {
    passed: bool,
}

#[derive(Debug, Deserialize)]
struct GoldenCriticReportRef {
    writer_session_id: String,
    critic_session_id: String,
    wrong_count: u32,
}

#[derive(Debug, Deserialize)]
struct GoldenExpectedVerdict {
    decision: String,
}

pub fn run_golden_eval_suite(
    evals_root: &Path,
) -> Result<(GoldenEvalSummary, Vec<GoldenCaseResult>), (i32, String)> {
    let cases_dir = evals_root.join("golden").join("cases");
    if !cases_dir.is_dir() {
        return Err((
            -32004,
            format!("golden eval cases directory not found: {}", cases_dir.display()),
        ));
    }

    let mut entries: Vec<PathBuf> = fs::read_dir(&cases_dir)
        .map_err(|e| (-32000, format!("read golden cases dir failed: {e}")))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    entries.sort();

    let mut results = Vec::new();
    let mut passed_cases = 0u64;
    let mut failed_cases = 0u64;

    for path in entries {
        let raw = fs::read_to_string(&path)
            .map_err(|e| (-32000, format!("read golden case {} failed: {e}", path.display())))?;
        let parsed: GoldenCaseFile = serde_json::from_str(&raw)
            .map_err(|e| (-32602, format!("parse golden case {} failed: {e}", path.display())))?;

        let mut ok = true;
        let mut reasons = Vec::new();

        if validate_slug(&parsed.work_item.id).is_err() {
            ok = false;
            reasons.push("invalid work_item.id slug".to_string());
        }
        if parsed.critic_report.critic_session_id == parsed.critic_report.writer_session_id {
            ok = false;
            reasons.push("critic_session_id == writer_session_id".to_string());
        }
        let Some(decision) = VerdictDecision::from_str(&parsed.expected_verdict.decision) else {
            reasons.push(format!(
                "invalid expected_verdict.decision: {}",
                parsed.expected_verdict.decision
            ));
            results.push(GoldenCaseResult {
                case_id: parsed.case_id,
                passed: false,
                reason: reasons.join("; "),
            });
            failed_cases += 1;
            continue;
        };

        // An approval case must have eval_report.passed == true and critic wrong_count == 0.
        if matches!(
            decision,
            VerdictDecision::Approve | VerdictDecision::ApproveWithNote
        ) && (!parsed.eval_report.passed || parsed.critic_report.wrong_count > 0)
        {
            ok = false;
            reasons.push("approval expected despite failed eval or wrong_count > 0".to_string());
        }

        if ok {
            passed_cases += 1;
            results.push(GoldenCaseResult {
                case_id: parsed.case_id,
                passed: true,
                reason: "ok".into(),
            });
        } else {
            failed_cases += 1;
            results.push(GoldenCaseResult {
                case_id: parsed.case_id,
                passed: false,
                reason: reasons.join("; "),
            });
        }
    }

    let summary = GoldenEvalSummary {
        total_cases: passed_cases + failed_cases,
        passed_cases,
        failed_cases,
        last_run_at: Some(Utc::now().timestamp_millis()),
    };
    Ok((summary, results))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{AppKind, BotId, ClaimCheck, ClaimVerdict, EvalCheck};
    use orca_storage::EnqueueWorkItemInput;
    use tempfile::tempdir;

    fn write_valid_artifacts(runs_root: &Path, wi_id: &str, review_pack_path: Option<&str>) {
        let eval = EvalReport {
            work_item_id: wi_id.into(),
            passed: true,
            checks: vec![EvalCheck {
                name: "unit".into(),
                passed: true,
                detail: None,
                duration_ms: 12,
                evidence_status: "verified".into(),
            }],
            summary: "all ok".into(),
            created_at: 100,
            evidence_status: "verified".into(),
        };
        write_run_artifact_atomic(
            runs_root,
            wi_id,
            "eval_report.json",
            &serde_json::to_vec(&eval).unwrap(),
        )
        .unwrap();

        let critic = CriticReport {
            work_item_id: wi_id.into(),
            writer_session_id: "writer-1".into(),
            critic_session_id: "critic-2".into(),
            claims: vec![ClaimCheck {
                claim: "tests pass".into(),
                verdict: ClaimVerdict::Pass,
                evidence: Some("eval_report.json".into()),
            }],
            wrong_count: 0,
            doubtful_count: 0,
            summary: "verified".into(),
            created_at: 101,
        };
        write_run_artifact_atomic(
            runs_root,
            wi_id,
            "critic_report.json",
            &serde_json::to_vec(&critic).unwrap(),
        )
        .unwrap();

        let gate_json = match review_pack_path {
            Some(p) => serde_json::json!({ "id": "gate-1", "review_pack_path": p }),
            None => serde_json::json!({ "id": "gate-1" }),
        };
        write_run_artifact_atomic(
            runs_root,
            wi_id,
            "decision-gate.json",
            &serde_json::to_vec(&gate_json).unwrap(),
        )
        .unwrap();

        write_run_artifact_atomic(runs_root, wi_id, "review.html", b"<html>ok</html>").unwrap();
    }

    #[test]
    fn review_ready_gate_rejects_missing_failed_same_session_wrong_count_missing_html_and_traversal() {
        let dir = tempdir().unwrap();
        let runs_root = dir.path().join("runs");
        let wi_id = "wi-gate-1";

        // 1. Missing eval_report.json
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_err());

        // Seed all valid, then test each failure mode.
        write_valid_artifacts(&runs_root, wi_id, None);
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_ok());

        // 2. Failed eval check without waiver
        let failed_eval = EvalReport {
            work_item_id: wi_id.into(),
            passed: false,
            checks: vec![EvalCheck {
                name: "unit".into(),
                passed: false,
                detail: Some("failed".into()),
                duration_ms: 5,
                evidence_status: "verified".into(),
            }],
            summary: "failed".into(),
            created_at: 100,
            evidence_status: "verified".into(),
        };
        write_run_artifact_atomic(
            &runs_root,
            wi_id,
            "eval_report.json",
            &serde_json::to_vec(&failed_eval).unwrap(),
        )
        .unwrap();
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_err());
        // With waiver note it passes eval check
        assert!(validate_review_ready_gate(&runs_root, wi_id, Some("known flake")).is_ok());

        // Restore valid eval_report.json
        write_valid_artifacts(&runs_root, wi_id, None);

        // 3. critic_session_id == writer_session_id
        let same_sess_critic = CriticReport {
            work_item_id: wi_id.into(),
            writer_session_id: "sess-1".into(),
            critic_session_id: "sess-1".into(),
            claims: vec![],
            wrong_count: 0,
            doubtful_count: 0,
            summary: "self-review".into(),
            created_at: 101,
        };
        write_run_artifact_atomic(
            &runs_root,
            wi_id,
            "critic_report.json",
            &serde_json::to_vec(&same_sess_critic).unwrap(),
        )
        .unwrap();
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_err());

        // 4. wrong_count > 0
        let wrong_critic = CriticReport {
            work_item_id: wi_id.into(),
            writer_session_id: "sess-1".into(),
            critic_session_id: "sess-2".into(),
            claims: vec![],
            wrong_count: 1,
            doubtful_count: 0,
            summary: "claim contradicted".into(),
            created_at: 101,
        };
        write_run_artifact_atomic(
            &runs_root,
            wi_id,
            "critic_report.json",
            &serde_json::to_vec(&wrong_critic).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            validate_review_ready_gate(&runs_root, wi_id, None),
            Err(GateValidationError::CriticWrongCount { wrong_count: 1, .. })
        ));

        // Restore valid critic, test 5. path traversal ../ in review_pack_path
        write_valid_artifacts(&runs_root, wi_id, Some("../secret.html"));
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_err());

        // 6. Missing review.html
        write_valid_artifacts(&runs_root, wi_id, None);
        fs::remove_file(runs_root.join(wi_id).join("review.html")).unwrap();
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_err());
    }

    #[test]
    fn wrong_count_bounces_critic_review_to_executing_until_max_attempts_then_failed() {
        let dir = tempdir().unwrap();
        let runs_root = dir.path().join("runs");
        let db = CoreDb::open_in_memory().unwrap();
        let wi_id = "wi-bounce";

        db.enqueue_work_item(&EnqueueWorkItemInput {
            id: wi_id.into(),
            app_id: "sample-app".into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: "dedupe-bounce".into(),
            title: "Bounce test".into(),
            priority: 1,
            payload: serde_json::json!({}),
            now_ms: 1000,
            lane: orca_protocol::WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        })
        .unwrap();

        write_valid_artifacts(&runs_root, wi_id, None);
        let wrong_critic = CriticReport {
            work_item_id: wi_id.into(),
            writer_session_id: "w-1".into(),
            critic_session_id: "c-2".into(),
            claims: vec![],
            wrong_count: 2,
            doubtful_count: 0,
            summary: "bad evidence".into(),
            created_at: 101,
        };
        write_run_artifact_atomic(
            &runs_root,
            wi_id,
            "critic_report.json",
            &serde_json::to_vec(&wrong_critic).unwrap(),
        )
        .unwrap();

        // Attempt 1 & 2: bounce critic_review -> executing
        for expected_attempt in 1..=2 {
            let claimed = db
                .claim_next_work_item("bot-app", Some(BotId::Worker), 500, 2000 + expected_attempt * 1000)
                .unwrap()
                .unwrap();
            assert_eq!(claimed.attempt, expected_attempt as i32);

            for next in [
                WorkItemState::Executing,
                WorkItemState::EvalRunning,
                WorkItemState::CriticReview,
            ] {
                db.transition_work_item(&TransitionWorkItemArgs {
                    work_item_id: wi_id.into(),
                    next_state: next,
                    lease_owner: Some("bot-app".into()),
                    renew_lease_ttl_ms: None,
                    last_error: None,
                    eval_digest: None,
                    critic_digest: None,
                    gate_digest: None,
                    pack_digest: None,
                    now_ms: 2100 + expected_attempt * 1000,
                })
                .unwrap();
            }

            let bounced = evaluate_critic_outcome(&db, &runs_root, wi_id, 2200 + expected_attempt * 1000)
                .unwrap();
            assert_eq!(bounced.state, WorkItemState::Executing);

            // Requeue for next attempt
            db.transition_work_item(&TransitionWorkItemArgs {
                work_item_id: wi_id.into(),
                next_state: WorkItemState::Queued,
                lease_owner: None,
                renew_lease_ttl_ms: None,
                last_error: None,
                eval_digest: None,
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms: 2300 + expected_attempt * 1000,
            })
            .unwrap();
        }

        // Attempt 3 (max_attempts = 3): wrong_count > 0 transitions to failed!
        let claimed = db
            .claim_next_work_item("bot-app", Some(BotId::Worker), 500, 6000)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.attempt, 3);
        for next in [
            WorkItemState::Executing,
            WorkItemState::EvalRunning,
            WorkItemState::CriticReview,
        ] {
            db.transition_work_item(&TransitionWorkItemArgs {
                work_item_id: wi_id.into(),
                next_state: next,
                lease_owner: Some("bot-app".into()),
                renew_lease_ttl_ms: None,
                last_error: None,
                eval_digest: None,
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms: 6100,
            })
            .unwrap();
        }
        let failed = evaluate_critic_outcome(&db, &runs_root, wi_id, 6200).unwrap();
        assert_eq!(failed.state, WorkItemState::Failed);
    }

    #[test]
    fn review_ready_gate_rejects_whitespace_spoofed_session_ids() {
        let dir = tempdir().unwrap();
        let runs_root = dir.path().join("runs");
        let wi_id = "wi-ws-spoof";
        write_valid_artifacts(&runs_root, wi_id, None);

        // Trailing space must not bypass critic_session_id != writer_session_id.
        let padded = CriticReport {
            work_item_id: wi_id.into(),
            writer_session_id: "sess-1".into(),
            critic_session_id: "sess-1 ".into(),
            claims: vec![],
            wrong_count: 0,
            doubtful_count: 0,
            summary: "spoof".into(),
            created_at: 101,
        };
        write_run_artifact_atomic(
            &runs_root,
            wi_id,
            "critic_report.json",
            &serde_json::to_vec(&padded).unwrap(),
        )
        .unwrap();
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_err());

        // Whitespace-only IDs must also be rejected.
        let blank = CriticReport {
            work_item_id: wi_id.into(),
            writer_session_id: "   ".into(),
            critic_session_id: "\t\n".into(),
            claims: vec![],
            wrong_count: 0,
            doubtful_count: 0,
            summary: "blank".into(),
            created_at: 101,
        };
        write_run_artifact_atomic(
            &runs_root,
            wi_id,
            "critic_report.json",
            &serde_json::to_vec(&blank).unwrap(),
        )
        .unwrap();
        assert!(validate_review_ready_gate(&runs_root, wi_id, None).is_err());
    }

    #[test]
    fn golden_eval_suite_parses_all_real_repo_cases() {
        let evals_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../evals");
        let (summary, results) = run_golden_eval_suite(&evals_root).unwrap();
        assert_eq!(summary.total_cases, 6);
        assert_eq!(summary.passed_cases, 6);
        assert_eq!(summary.failed_cases, 0);
        assert_eq!(results.len(), 6);
        assert!(results.iter().all(|r| r.passed));
    }
}
