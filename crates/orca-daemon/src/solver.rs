//! Deterministic solver tier: zero-LLM task classes.
//!
//! A work item may explicitly declare `payload.solver` as either a kind string
//! (`"file_inventory"`) or an object (`{ "kind": "file_inventory", "params": { ... } }`).
//! When the declared kind is known, the executor runs the solver *instead of* paying for a
//! writer ACP turn and a critic ACP turn. The output is verified by construction: the solver
//! emits deterministic text plus `ClaimCheck`s whose evidence cites the output SHA-256, and
//! the executor synthesizes a zero-defect critic report around them.
//!
//! Solvers are pure functions over `(item, cwd)` — no clock, no randomness, no network — so
//! identical inputs always produce byte-identical output.

use orca_protocol::{ClaimCheck, ClaimVerdict, WorkItem};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Bump when any solver's output format changes; surfaced in eval/critic evidence.
pub const SOLVER_VERSION: &str = "1";

const MAX_OUTPUT_CHARS: usize = 32_000;
const DEFAULT_MAX_ENTRIES: usize = 500;
const MAX_LISTED_FILES: usize = 50;
const MAX_EXTENSIONS_LISTED: usize = 10;
const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    ".orca",
    ".workbuddy-ai",
    "dist",
    "build",
    ".venv",
    "venv",
];

#[derive(Debug, Clone, PartialEq)]
pub struct SolverSpec {
    pub kind: String,
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SolverOutcome {
    pub kind: String,
    pub version: String,
    pub output: String,
    pub claims: Vec<ClaimCheck>,
    pub output_sha256: String,
}

/// Extracts the solver kind if the payload explicitly declares one (known or not).
pub fn declared_solver_kind(item: &WorkItem) -> Option<String> {
    let raw = item.payload.get("solver")?;
    match raw {
        Value::String(s) => {
            let kind = s.trim();
            (!kind.is_empty()).then(|| kind.to_string())
        }
        Value::Object(obj) => obj
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        _ => None,
    }
}

/// Returns a runnable spec only when the payload declares a *known* solver kind.
/// Unknown kinds return `None` so the executor falls back to the LLM writer/critic path.
pub fn select(item: &WorkItem) -> Option<SolverSpec> {
    let kind = declared_solver_kind(item)?;
    if !is_known(&kind) {
        return None;
    }
    let params = match item.payload.get("solver") {
        Some(Value::Object(obj)) => obj.get("params").cloned().unwrap_or_else(|| Value::Null),
        _ => Value::Null,
    };
    Some(SolverSpec { kind, params })
}

pub fn is_known(kind: &str) -> bool {
    matches!(kind, "file_inventory" | "payload_digest" | "schedule_report")
}

/// Runs the selected solver deterministically. On error the caller should fall back to LLM turns.
pub fn solve(spec: &SolverSpec, item: &WorkItem, cwd: &Path) -> Result<SolverOutcome, String> {
    let (mut output, mut claims) = match spec.kind.as_str() {
        "file_inventory" => solve_file_inventory(spec, cwd)?,
        "payload_digest" => solve_payload_digest(item)?,
        "schedule_report" => solve_schedule_report(item)?,
        other => return Err(format!("unknown solver kind: {other}")),
    };
    output = truncate_chars(&output, MAX_OUTPUT_CHARS);
    let output_sha256 = sha256_hex(output.as_bytes());
    let evidence = format!("solver:{}:v{}:sha256:{}", spec.kind, SOLVER_VERSION, output_sha256);
    for claim in &mut claims {
        if claim.evidence.is_none() {
            claim.evidence = Some(evidence.clone());
        }
    }
    Ok(SolverOutcome {
        kind: spec.kind.clone(),
        version: SOLVER_VERSION.to_string(),
        output,
        claims,
        output_sha256,
    })
}

fn pass_claim(claim: impl Into<String>) -> ClaimCheck {
    ClaimCheck {
        claim: claim.into(),
        verdict: ClaimVerdict::Pass,
        evidence: None,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("\n...[truncated]");
    out
}

fn resolve_inventory_root(cwd: &Path, params: &Value) -> Result<(PathBuf, String), String> {
    let root = params
        .get("root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(".");
    let rel = Path::new(root);
    if rel.is_absolute() {
        return Err("file_inventory root must be relative to the project directory".into());
    }
    if rel.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err("file_inventory root must not escape the project directory".into());
    }
    let full = if root == "." {
        cwd.to_path_buf()
    } else {
        cwd.join(rel)
    };
    if !full.is_dir() {
        return Err(format!("file_inventory root is not a directory: {root}"));
    }
    Ok((full, root.replace('\\', "/")))
}

fn solve_file_inventory(
    spec: &SolverSpec,
    cwd: &Path,
) -> Result<(String, Vec<ClaimCheck>), String> {
    let (root_path, root_label) = resolve_inventory_root(cwd, &spec.params)?;
    let max_entries = spec
        .params
        .get("max_entries")
        .and_then(Value::as_u64)
        .map(|n| n.clamp(1, 5_000) as usize)
        .unwrap_or(DEFAULT_MAX_ENTRIES);

    let mut file_count: usize = 0;
    let mut dir_count: usize = 0;
    let mut total_bytes: u64 = 0;
    let mut skipped: usize = 0;
    let mut truncated = false;
    let mut extensions: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut listed: Vec<(String, u64)> = Vec::new();

    // Iterative lexicographic DFS: deterministic order, no recursion depth limit.
    let mut stack: Vec<(PathBuf, String)> = vec![(root_path.clone(), String::new())];
    'walk: while let Some((dir, rel_prefix)) = stack.pop() {
        let mut entries: Vec<(String, PathBuf, bool)> = Vec::new();
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        for entry in rd {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            entries.push((name, path, is_dir));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        // Push in reverse so the lexicographically smallest entry is visited first.
        for (name, path, is_dir) in entries.into_iter().rev() {
            if is_dir {
                if IGNORED_DIRS.contains(&name.as_str()) {
                    continue;
                }
                dir_count += 1;
                let rel = join_rel(&rel_prefix, &name);
                stack.push((path, rel));
            } else {
                if file_count >= max_entries {
                    truncated = true;
                    break 'walk;
                }
                let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                file_count += 1;
                total_bytes = total_bytes.saturating_add(size);
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{}", e.to_ascii_lowercase()))
                    .unwrap_or_else(|| "(none)".into());
                let slot = extensions.entry(ext).or_insert((0, 0));
                slot.0 += 1;
                slot.1 = slot.1.saturating_add(size);
                let rel = join_rel(&rel_prefix, &name);
                listed.push((rel, size));
            }
        }
    }

    listed.sort_by(|a, b| a.0.cmp(&b.0));
    let mut ext_rows: Vec<(String, usize, u64)> = extensions
        .into_iter()
        .map(|(ext, (count, bytes))| (ext, count, bytes))
        .collect();
    ext_rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut out = String::new();
    out.push_str("# Deterministic file inventory\n\n");
    out.push_str(&format!("Root: {root_label}\n"));
    out.push_str(&format!("Files: {file_count}\n"));
    out.push_str(&format!("Directories: {dir_count}\n"));
    out.push_str(&format!("Bytes: {total_bytes}\n"));
    out.push_str(&format!("Skipped entries: {skipped}\n"));
    out.push_str(&format!(
        "Scan truncated: {}\n",
        if truncated { "yes" } else { "no" }
    ));
    out.push_str("\nExtensions:\n");
    if ext_rows.is_empty() {
        out.push_str("- (none)\n");
    } else {
        for (ext, count, bytes) in ext_rows.iter().take(MAX_EXTENSIONS_LISTED) {
            out.push_str(&format!("- {ext}: {count} files, {bytes} bytes\n"));
        }
        if ext_rows.len() > MAX_EXTENSIONS_LISTED {
            out.push_str(&format!(
                "- ... ({} more extensions)\n",
                ext_rows.len() - MAX_EXTENSIONS_LISTED
            ));
        }
    }
    out.push_str(&format!("\nFiles (first {MAX_LISTED_FILES}):\n"));
    if listed.is_empty() {
        out.push_str("- (none)\n");
    } else {
        for (rel, size) in listed.iter().take(MAX_LISTED_FILES) {
            out.push_str(&format!("- {rel} ({size} bytes)\n"));
        }
        if listed.len() > MAX_LISTED_FILES {
            out.push_str(&format!(
                "- ... ({} more files not listed)\n",
                listed.len() - MAX_LISTED_FILES
            ));
        }
    }
    out.push_str(&format!("\nSolver: file_inventory v{SOLVER_VERSION}\n"));

    let claims = vec![pass_claim(format!(
        "File inventory scanned {file_count} files ({total_bytes} bytes) under {root_label}"
    ))];
    Ok((out, claims))
}

fn join_rel(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

fn canonicalize(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(v) = map.get(key) {
                    out.insert(key.clone(), canonicalize(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize).collect()),
        other => other.clone(),
    }
}

fn solve_payload_digest(item: &WorkItem) -> Result<(String, Vec<ClaimCheck>), String> {
    let canonical = canonicalize(&item.payload);
    let json_text = serde_json::to_string(&canonical).map_err(|e| e.to_string())?;
    let digest = sha256_hex(json_text.as_bytes());

    let mut out = String::new();
    out.push_str("# Deterministic payload digest\n\n");
    out.push_str(&format!("Work item: {}\n", item.id));
    out.push_str(&format!("Dedupe key: {}\n", item.dedupe_key));
    out.push_str(&format!("Payload SHA-256: {digest}\n"));
    out.push_str(&format!("Payload bytes: {}\n", json_text.len()));
    out.push_str("\nFields:\n");
    match item.payload.as_object() {
        Some(map) => {
            if map.is_empty() {
                out.push_str("- (none)\n");
            } else {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                for key in keys {
                    if let Some(value) = map.get(key) {
                        let rendered = match value {
                            Value::String(s) => format!("{s:?}"),
                            other => other.to_string(),
                        };
                        out.push_str(&format!("- {key}: {}\n", truncate_chars(&rendered, 200)));
                    }
                }
            }
        }
        None => {
            out.push_str(&format!(
                "- (non-object payload): {}\n",
                truncate_chars(&json_text, 200)
            ));
        }
    }
    out.push_str(&format!("\nSolver: payload_digest v{SOLVER_VERSION}\n"));

    let claims = vec![pass_claim(format!(
        "Canonical payload digest is {digest} ({} bytes)",
        json_text.len()
    ))];
    Ok((out, claims))
}

fn solve_schedule_report(item: &WorkItem) -> Result<(String, Vec<ClaimCheck>), String> {
    let p = &item.payload;
    let action = p
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "schedule_report requires a non-empty payload.action".to_string())?;
    let schedule_id = p
        .get("schedule_id")
        .and_then(Value::as_str)
        .unwrap_or("(unspecified)");
    let schedule_kind = p
        .get("schedule_kind")
        .and_then(Value::as_str)
        .unwrap_or("interval");
    let briefing_id = p.get("briefing_id").and_then(Value::as_str);
    let briefing_status = p.get("briefing_status").and_then(Value::as_str);

    let mut out = String::new();
    out.push_str("# Deterministic schedule report\n\n");
    out.push_str(&format!("Title: {}\n", item.title));
    out.push_str(&format!("Schedule: {schedule_id}\n"));
    out.push_str(&format!("Kind: {schedule_kind}\n"));
    out.push_str(&format!("Action: {action}\n"));
    out.push_str(&format!("Briefing: {}\n", briefing_id.unwrap_or("(none)")));
    out.push_str(&format!(
        "Briefing status: {}\n",
        briefing_status.unwrap_or("(none)")
    ));
    out.push_str(
        "\nNext step: the schedule action was recorded deterministically; no model turn was needed.\n",
    );
    out.push_str(&format!("\nSolver: schedule_report v{SOLVER_VERSION}\n"));

    let claims = vec![pass_claim(format!(
        "Schedule {schedule_id} action {action} was dispatched deterministically"
    ))];
    Ok((out, claims))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{AppKind, BotId, WorkItemState, WorkLane};
    use serde_json::json;
    use tempfile::tempdir;

    fn work_item(payload: Value) -> WorkItem {
        WorkItem {
            id: "wi-solver-test".into(),
            app_id: "billing-api".into(),
            app_kind: AppKind::Service,
            owner_bot: BotId::Worker,
            dedupe_key: "k-solver".into(),
            title: "Deterministic task".into(),
            state: WorkItemState::Leased,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
            priority: 10,
            attempt: 0,
            max_attempts: 3,
            lease_owner: None,
            lease_expires_at: None,
            last_error: None,
            payload,
            eval_digest: None,
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            kernel_soul_sha: None,
            kernel_memory_sha: None,
            kernel_card_sha: None,
            model_id: None,
            contract_version: None,
            critic_wrong_count: None,
            critic_doubtful_count: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn select_parses_string_and_object_forms_only_for_known_kinds() {
        let spec = select(&work_item(json!({ "solver": "payload_digest" }))).unwrap();
        assert_eq!(spec.kind, "payload_digest");
        assert_eq!(spec.params, Value::Null);

        let spec = select(&work_item(json!({
            "solver": { "kind": "file_inventory", "params": { "root": "src" } }
        })))
        .unwrap();
        assert_eq!(spec.kind, "file_inventory");
        assert_eq!(spec.params["root"], "src");

        assert!(select(&work_item(json!({ "prompt": "no solver" }))).is_none());
        assert!(select(&work_item(json!({ "solver": "made_up_solver" }))).is_none());
        assert_eq!(
            declared_solver_kind(&work_item(json!({ "solver": "made_up_solver" }))).as_deref(),
            Some("made_up_solver")
        );
    }

    #[test]
    fn file_inventory_is_deterministic_and_skips_ignored_dirs() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("b.txt"), "bbbb").unwrap();
        fs::write(dir.path().join("a.rs"), "fn a() {}").unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/lib.rs"), "pub fn x() {}").unwrap();
        fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
        fs::write(dir.path().join("node_modules/pkg/index.js"), "ignored").unwrap();
        fs::create_dir_all(dir.path().join("target/debug")).unwrap();
        fs::write(dir.path().join("target/debug/out"), "ignored").unwrap();

        let item = work_item(json!({ "solver": "file_inventory" }));
        let spec = select(&item).unwrap();
        let first = solve(&spec, &item, dir.path()).unwrap();
        let second = solve(&spec, &item, dir.path()).unwrap();
        assert_eq!(first.output, second.output, "solver output must be deterministic");
        assert_eq!(first.output_sha256, second.output_sha256);

        assert!(first.output.contains("Files: 3"));
        assert!(first.output.contains("Bytes: 26"));
        assert!(first.output.contains("src/lib.rs (13 bytes)"));
        assert!(first.output.contains(".rs: 2 files, 22 bytes"));
        assert!(!first.output.contains("node_modules"));
        assert!(!first.output.contains("target/debug"));
        assert!(first.output.contains("Solver: file_inventory v1"));
        assert_eq!(first.claims.len(), 1);
        assert_eq!(first.claims[0].verdict, ClaimVerdict::Pass);
        assert!(first.claims[0]
            .evidence
            .as_deref()
            .unwrap()
            .contains(&first.output_sha256));
    }

    #[test]
    fn file_inventory_respects_root_bounds_and_entry_cap() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("sub")).unwrap();
        for i in 0..5 {
            fs::write(dir.path().join("sub").join(format!("f{i}.txt")), "x").unwrap();
        }
        let item = work_item(json!({ "solver": "file_inventory" }));
        let scoped = solve(
            &SolverSpec {
                kind: "file_inventory".into(),
                params: json!({ "root": "sub", "max_entries": 2 }),
            },
            &item,
            dir.path(),
        )
        .unwrap();
        assert!(scoped.output.contains("Root: sub"));
        assert!(scoped.output.contains("Files: 2"));
        assert!(scoped.output.contains("Scan truncated: yes"));

        let escaped = solve(
            &SolverSpec {
                kind: "file_inventory".into(),
                params: json!({ "root": "../" }),
            },
            &item,
            dir.path(),
        );
        assert!(escaped.is_err());
        let absolute = solve(
            &SolverSpec {
                kind: "file_inventory".into(),
                params: json!({ "root": "/etc" }),
            },
            &item,
            dir.path(),
        );
        assert!(absolute.is_err());
    }

    #[test]
    fn payload_digest_is_canonical_across_key_order() {
        let a = work_item(json!({ "b": 2, "a": { "y": 1, "x": 2 } }));
        let b = work_item(json!({ "a": { "x": 2, "y": 1 }, "b": 2 }));
        let spec = SolverSpec {
            kind: "payload_digest".into(),
            params: Value::Null,
        };
        let out_a = solve(&spec, &a, Path::new(".")).unwrap();
        let out_b = solve(&spec, &b, Path::new(".")).unwrap();
        assert_eq!(out_a.output_sha256, out_b.output_sha256);
        assert!(out_a.output.contains("- a: {\"x\":2,\"y\":1}"));
        assert!(out_a.output.contains("- b: 2"));

        let c = work_item(json!({ "a": { "x": 3, "y": 1 }, "b": 2 }));
        let out_c = solve(&spec, &c, Path::new(".")).unwrap();
        assert_ne!(out_a.output_sha256, out_c.output_sha256);
    }

    #[test]
    fn schedule_report_requires_action_and_renders_fields() {
        let spec = SolverSpec {
            kind: "schedule_report".into(),
            params: Value::Null,
        };
        let ok = work_item(json!({
            "schedule_id": "sched-1",
            "schedule_kind": "daily_briefing",
            "action": "poll_queue",
            "briefing_id": "brief-9",
            "briefing_status": "active"
        }));
        let out = solve(&spec, &ok, Path::new(".")).unwrap();
        assert!(out.output.contains("Schedule: sched-1"));
        assert!(out.output.contains("Action: poll_queue"));
        assert!(out.output.contains("Briefing status: active"));
        assert!(out.output.contains("Solver: schedule_report v1"));

        let missing = work_item(json!({ "schedule_id": "sched-2" }));
        assert!(solve(&spec, &missing, Path::new(".")).is_err());
    }
}
