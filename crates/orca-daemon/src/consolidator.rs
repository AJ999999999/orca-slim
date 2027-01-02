use crate::dispatch::DaemonState;
use crate::ledger::LEDGER_WRITE_SCOPE;
use crate::working_state::project_slug;
use chrono::Utc;
use orca_protocol::{check_quote_gate, MaterialFact, QuoteGateVerdict};
use orca_storage::{
    CoreDb, HarvestedSignalRecord, IndexDb, NewKnowledgeEntryInput, UpsertSkillInput,
};
use orca_workspace::fs_ops::SelfWriteRegistry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

const WORKAROUND_TTL_MS: i64 = 45 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConsolidationReport {
    pub signals_processed: usize,
    pub knowledge_upserted: usize,
    pub knowledge_activated: usize,
    pub soul_candidates_staged: usize,
    pub skill_proposals_drafted: usize,
    pub conflicts_flagged: usize,
    pub dropped_quote_gate: usize,
}

fn sha256_short(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())[..16].to_string()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

fn one_line(s: &str, max_bytes: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.len() <= max_bytes {
        return collapsed;
    }
    let mut end = max_bytes;
    while end > 0 && !collapsed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &collapsed[..end])
}

fn token_set(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| t.len() >= 3)
        .collect()
}

fn jaccard_overlap(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    inter / union
}

fn has_negation(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["never ", "don't ", "do not ", "avoid ", "stop ", "forbidden"]
        .iter()
        .any(|k| lower.contains(k))
}

fn has_affirmation(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["always ", "must ", "prefer ", "use ", "require "]
        .iter()
        .any(|k| lower.contains(k))
}

/// Computes a stable cluster signature so repeated failures/corrections across sessions
/// coalesce into one strong knowledge entry instead of duplicating.
fn signal_cluster_key(sig: &HarvestedSignalRecord) -> String {
    let meta: Value = serde_json::from_str(&sig.metadata_json).unwrap_or(Value::Null);
    match sig.kind.as_str() {
        "fail_fix" => {
            let tool = meta
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_ascii_lowercase();
            // Extract first meaningful error token (e.g. UnicodeDecodeError, EPERM, 429, exit code)
            let err_sig = sig
                .quote
                .split(|c: char| c == ':' || c == '\n' || c == '(')
                .next()
                .unwrap_or(&sig.quote)
                .split_whitespace()
                .take(6)
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            format!("fail_fix::{}::{}::{}", sig.project_id, tool, err_sig)
        }
        "correction" => {
            // Normalize steering phrase so cross-project repeated corrections surface as Soul candidates
            let norm: String = sig
                .quote
                .split_whitespace()
                .take(10)
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            format!("correction::{norm}")
        }
        "stall" => format!("stall::{}", sig.project_id),
        "workflow" => {
            let wf = meta
                .get("signature")
                .and_then(Value::as_str)
                .unwrap_or("workflow");
            format!("workflow::{}::{}", sig.project_id, wf)
        }
        other => format!("{other}::{}::{}", sig.project_id, sha256_short(&sig.quote)),
    }
}

fn write_atomic_file(target: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension(format!("md.tmp.{}", Uuid::new_v4().simple()));
    std::fs::write(&tmp, content).map_err(|e| e.to_string())?;
    if std::fs::rename(&tmp, target).is_err() {
        let res = std::fs::write(target, content);
        let _ = std::fs::remove_file(&tmp);
        res.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Runs quote-gated deterministic consolidation over unconsolidated `harvested_signals`,
/// producing skeleton-first `knowledge_entries` (+ `knowledge_fts`), Soul rule candidates,
/// and runnable draft `SKILL.md` proposals in `<ledger_dir>/proposals/skills/`.
pub fn consolidate_all_signals(
    state: &DaemonState,
    project_filter: Option<&str>,
) -> ConsolidationReport {
    let now_ms = Utc::now().timestamp_millis();
    let _ = crate::ledger::ensure_ledger_bootstrapped(&state.ledger_dir);
    consolidate_harvested_signals(
        &state.core_db,
        &state.index_db,
        &state.ledger_dir,
        &state.self_writes,
        project_filter,
        now_ms,
    )
}

fn looks_repo_confined(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const PATH_MARKERS: &[&str] = &[
        "src/",
        "crates/",
        "desktop/",
        "bots/",
        "skills/",
        "./",
        "\\",
        ".cs",
        ".razor",
        ".vue",
        ".tsx",
        ".ts",
        ".rs",
        ".py",
        ".toml",
        ".yaml",
        ".json",
    ];
    PATH_MARKERS.iter().any(|m| lower.contains(m))
}

pub fn consolidate_harvested_signals(
    core_db: &CoreDb,
    index_db: &IndexDb,
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    project_filter: Option<&str>,
    now_ms: i64,
) -> ConsolidationReport {
    let mut report = ConsolidationReport::default();
    let Ok(signals) = index_db.list_harvested_signals(project_filter, true, 500) else {
        return report;
    };
    if signals.is_empty() {
        return report;
    }

    let proj_names: HashMap<String, String> = core_db
        .list_projects()
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();

    let mut processed_ids: Vec<String> = Vec::with_capacity(signals.len());
    let mut clusters: HashMap<String, Vec<HarvestedSignalRecord>> = HashMap::new();
    for sig in signals {
        processed_ids.push(sig.id.clone());
        let key = signal_cluster_key(&sig);
        clusters.entry(key).or_default().push(sig);
    }

    for (cluster_key, items) in clusters {
        let first = &items[0];
        let distinct_sessions: HashSet<&str> = items
            .iter()
            .map(|s| s.source_session_id.as_str())
            .collect();
        let distinct_projects: HashSet<&str> = items
            .iter()
            .map(|s| s.project_id.trim())
            .filter(|p| !p.is_empty())
            .collect();
        let seen_sessions = distinct_sessions.len();
        let latest_ts = items.iter().map(|s| s.created_at).max().unwrap_or(now_ms);
        let proj_display = proj_names
            .get(&first.project_id)
            .cloned()
            .unwrap_or_else(|| first.project_id.clone());

        // Handle Workflow clusters -> Richer Skill Proposal drafts (enriched with project scar-tissue pitfalls)
        if first.kind == "workflow" {
            let meta: Value = serde_json::from_str(&first.metadata_json).unwrap_or(Value::Null);
            let wf_sig = meta
                .get("signature")
                .and_then(Value::as_str)
                .unwrap_or("workflow");
            if seen_sessions >= 2 {
                let skill_id = project_slug(&format!("{proj_display}-{wf_sig}"));
                let proposal_dir = ledger_dir.join("proposals").join("skills").join(&skill_id);
                let proposal_file = proposal_dir.join("SKILL.md");

                // Pull verified project scar-tissue pitfalls into the drafted skill
                let proj_slug = project_slug(&proj_display);
                let pitfalls: Vec<String> = core_db
                    .list_knowledge_entries(Some("app"), Some(&proj_slug), Some("active"), 8)
                    .unwrap_or_default()
                    .into_iter()
                    .take(4)
                    .map(|e| {
                        let q = e
                            .material_facts
                            .first()
                            .map(|f| format!(" (evidence: \"{}\")", one_line(&f.quote, 90)))
                            .unwrap_or_default();
                        format!("- {}{q}", one_line(&e.title, 140))
                    })
                    .collect();
                let pitfalls_block = if pitfalls.is_empty() {
                    "- Stop and re-check tool arguments immediately if the same command fails twice.\n".to_string()
                } else {
                    format!("{}\n", pitfalls.join("\n"))
                };

                let skill_md = format!(
                    "---\n\
name: {skill_id}\n\
description: Repeatable {wf_sig} workflow observed across {seen_sessions} sessions in {proj_display}\n\
applies_when: Running {wf_sig} tasks in {proj_display}\n\
failure_boundary: Verify every artifact path on disk before claiming completion; stop on repeated tool errors\n\
---\n\n\
# Skill Draft: {proj_display} ({wf_sig})\n\n\
> Auto-drafted from {seen_sessions} real sessions (`{}`). Review and click **Activate to Copilot** to install into `~/.copilot/skills/{skill_id}/SKILL.md`.\n\n\
## Observed Pattern\n\
- {}\n\n\
## Known Pitfalls & Verified Fixes ({proj_display})\n\
{pitfalls_block}\n\
## Execution & Verification Checklist\n\
1. Declare target output file path(s) upfront before spawning subagents or long loops.\n\
2. Checkpoint intermediate outputs to disk so rate limits or stalls never lose progress.\n\
3. Verify modified artifacts exist on disk with non-zero byte size after final edit.\n\
4. Summarize exact file paths and verification output on completion.\n",
                    first.evidence_ref,
                    one_line(&first.quote, 220)
                );
                if write_atomic_file(&proposal_file, &skill_md).is_ok() {
                    let rel = format!("proposals/skills/{skill_id}/SKILL.md");
                    self_writes.record_write(LEDGER_WRITE_SCOPE, &rel);
                    let hash = sha256_hex(skill_md.as_bytes());
                    let existing_skill = core_db.get_skill(&skill_id).ok().flatten();
                    let keep_active = existing_skill
                        .as_ref()
                        .is_some_and(|s| s.status == "active" || s.manual_override);
                    if !keep_active {
                        let _ = core_db.upsert_skill_record(&UpsertSkillInput {
                            id: skill_id.clone(),
                            name: format!("Draft: {proj_display} · {wf_sig}"),
                            description: format!(
                                "Observed {seen_sessions}x in {proj_display}: {}",
                                one_line(&first.quote, 140)
                            ),
                            traits: vec![project_slug(&proj_display), wf_sig.to_string()],
                            bot_roles: vec!["worker".into(), "copilot".into()],
                            path_globs: vec![],
                            applies_when: Some(format!(
                                "Detected across {seen_sessions} real sessions in {proj_display}"
                            )),
                            failure_boundary: Some(
                                "Draft proposal — activate to sync into ~/.copilot/skills/"
                                    .into(),
                            ),
                            dir_path: proposal_dir.to_string_lossy().into_owned(),
                            skill_file: proposal_file.to_string_lossy().into_owned(),
                            source: "experience_draft".into(),
                            status: "candidate".into(),
                            content_sha256: hash,
                            updated_at: now_ms,
                        });
                        report.skill_proposals_drafted += 1;
                    }
                }
                let heuristic_root = ledger_dir.parent().unwrap_or(ledger_dir);
                crate::heuristics::record_workflow_fixture_candidate(
                    heuristic_root,
                    &format!("{proj_display}-{wf_sig}"),
                    &proj_display,
                    serde_json::json!({
                        "prompt": one_line(&first.quote, 220),
                        "project": proj_display,
                        "signature": wf_sig,
                    }),
                    Some(&first.evidence_ref),
                    now_ms,
                );
            }
            continue;
        }

        // Strict Rust Quote Gate: require >= 16 chars verbatim from raw signal evidence
        let mut verified_facts: Vec<MaterialFact> = Vec::new();
        for item in items.iter().take(3) {
            let quote = item.quote.trim();
            let verdict = check_quote_gate(quote, &[item.quote.as_str(), item.summary.as_str()]);
            if verdict != QuoteGateVerdict::Pass {
                report.dropped_quote_gate += 1;
                continue;
            }
            let claim = match item.kind.as_str() {
                "fail_fix" => {
                    let meta: Value =
                        serde_json::from_str(&item.metadata_json).unwrap_or(Value::Null);
                    let tool = meta.get("tool").and_then(Value::as_str).unwrap_or("tool");
                    let recovered = meta
                        .get("recovered")
                        .and_then(Value::as_str)
                        .unwrap_or("corrected command");
                    format!(
                        "In {proj_display}, recover `{tool}` error using: {}",
                        one_line(recovered, 140)
                    )
                }
                "correction" => format!(
                    "Human steering in {proj_display}: {}",
                    one_line(quote, 160)
                ),
                "stall" => format!(
                    "Long-running tasks in {proj_display} stalled ({}x); checkpoint outputs to disk early",
                    seen_sessions
                ),
                _ => one_line(&item.summary, 160),
            };
            verified_facts.push(MaterialFact::new(
                claim,
                one_line(quote, 260),
                item.evidence_ref.clone(),
            ));
        }

        if verified_facts.is_empty() {
            continue;
        }

        // 3-Question Layer Placement Gate: only multi-repo, non-path-confined corrections
        // qualify for the 12-rule global `<!-- orca-soul -->` block.
        let has_multi_project = distinct_projects.len() >= 2;
        let confined_to_repo_path = items.iter().all(|s| looks_repo_confined(&s.quote));
        let is_soul_candidate = first.kind == "correction"
            && seen_sessions >= 2
            && has_multi_project
            && !confined_to_repo_path;
        let (scope, scope_id, kind, authority_level, default_status, expires_at) =
            match first.kind.as_str() {
                "fail_fix" => {
                    // Verified Fail->Fix recoveries auto-activate as scoped advisory scar tissue!
                    let status = if seen_sessions >= 2 || verified_facts.len() >= 1 {
                        "active"
                    } else {
                        "candidate"
                    };
                    (
                        "app".to_string(),
                        Some(project_slug(&proj_display)),
                        "anti_pattern".to_string(),
                        "workaround".to_string(),
                        status.to_string(),
                        Some(now_ms + WORKAROUND_TTL_MS),
                    )
                }
                "correction" if is_soul_candidate => (
                    "global".to_string(),
                    None,
                    "judgment".to_string(),
                    "global_standard".to_string(),
                    "candidate".to_string(),
                    None,
                ),
                "correction" => (
                    "app".to_string(),
                    Some(project_slug(&proj_display)),
                    "ruling".to_string(),
                    "project_adr".to_string(),
                    "candidate".to_string(),
                    None,
                ),
                "stall" => (
                    "app".to_string(),
                    Some(project_slug(&proj_display)),
                    "anti_pattern".to_string(),
                    "project_adr".to_string(),
                    if seen_sessions >= 2 {
                        "active".to_string()
                    } else {
                        "candidate".to_string()
                    },
                    None,
                ),
                _ => continue,
            };

        let title = one_line(&verified_facts[0].claim, 140);
        let body = verified_facts
            .iter()
            .map(|f| format!("- {} (quote: \"{}\", ref: {})", f.claim, f.quote, f.evidence_ref))
            .collect::<Vec<_>>()
            .join("\n");

        let entry_id = format!("kn-exp-{}", sha256_short(&cluster_key));

        // Skip if already retired or locked by human override
        if let Ok(Some(existing)) = core_db.get_knowledge_entry(&entry_id) {
            if existing.status == "retired" || existing.manual_override {
                continue;
            }
        }

        // FTS dedup & contradiction check against existing active entries in same scope
        let mut target_id = entry_id.clone();
        let mut conflict_with: Option<String> = None;
        let title_tokens = token_set(&title);
        if let Ok(hits) = index_db.search_knowledge_fts_terms(&title, false, 6) {
            for hit in hits {
                if hit.id == entry_id || hit.status == "retired" {
                    continue;
                }
                if hit.scope != scope || hit.scope_id != scope_id {
                    continue;
                }
                let hit_tokens = token_set(&hit.title);
                let overlap = jaccard_overlap(&title_tokens, &hit_tokens);
                if overlap >= 0.70 {
                    // Near-duplicate: update existing entry instead of bloating DB
                    target_id = hit.id;
                    break;
                } else if overlap >= 0.35
                    && ((has_negation(&title) && has_affirmation(&hit.title))
                        || (has_affirmation(&title) && has_negation(&hit.title)))
                {
                    conflict_with = Some(hit.id);
                    break;
                }
            }
        }

        let final_status = if conflict_with.is_some() {
            report.conflicts_flagged += 1;
            "candidate".to_string()
        } else {
            default_status
        };

        let input = NewKnowledgeEntryInput {
            id: target_id.clone(),
            scope: scope.clone(),
            scope_id: scope_id.clone(),
            kind: kind.clone(),
            status: final_status.clone(),
            trust_tier: "advisory".into(),
            title: title.clone(),
            body: body.clone(),
            applies_when: Some(format!(
                "Distilled from {seen_sessions} session(s) in {proj_display}"
            )),
            failure_boundary: Some("Verify applicability if codebase structure changed".into()),
            provenance_json: json!({
                "source": "experience_consolidator",
                "cluster_key": cluster_key,
                "seen_sessions": seen_sessions,
                "signal_kind": first.kind,
            })
            .to_string(),
            evidence_status: "verified".into(),
            evidence_ref: Some(first.evidence_ref.clone()),
            conflict_with,
            manual_override: false,
            expires_at,
            now_ms,
            source_file: None,
            source_hash: None,
            trigger_traits: vec![project_slug(&proj_display)],
            authority_level,
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: Some(latest_ts),
            material_facts: verified_facts,
            narrowing_clauses: Vec::new(),
        };

        if let Ok(saved) = core_db.upsert_ledger_knowledge_entry(&input, false) {
            let _ = index_db.upsert_knowledge_fts(
                &saved.id,
                &saved.scope,
                saved.scope_id.as_deref(),
                &saved.kind,
                &saved.status,
                &saved.trust_tier,
                &saved.title,
                &saved.body,
                saved.updated_at,
            );
            report.knowledge_upserted += 1;
            if saved.status == "active" {
                report.knowledge_activated += 1;
            }
            if is_soul_candidate {
                report.soul_candidates_staged += 1;
            }
        }
    }

    report.signals_processed = index_db
        .mark_signals_consolidated(&processed_ids, now_ms)
        .unwrap_or(0);
    report
}

/// Stages a single explicit memory capture (from Chat or `orca_memory_capture` MCP tool),
/// gated by `check_quote_gate` before insertion.
pub fn capture_explicit_memory(
    core_db: &CoreDb,
    index_db: &IndexDb,
    project_name: &str,
    title: &str,
    quote: &str,
    kind: &str,
    evidence_ref: &str,
    now_ms: i64,
) -> Result<orca_storage::KnowledgeEntryRecord, String> {
    let clean_title = one_line(title, 160);
    let clean_quote = one_line(quote, 320);
    if clean_title.is_empty() {
        return Err("memory title cannot be empty".into());
    }
    if check_quote_gate(&clean_quote, &[&clean_quote]) != QuoteGateVerdict::Pass {
        return Err(
            "quote must be at least 16 characters of verbatim supporting evidence".into(),
        );
    }
    let valid_kind = match kind {
        "pattern" | "anti_pattern" | "ruling" | "judgment" => kind,
        _ => "pattern",
    };
    let slug = project_slug(project_name);
    let id = format!(
        "kn-cap-{}",
        sha256_short(&format!("{slug}:{valid_kind}:{clean_title}"))
    );
    let fact = MaterialFact::new(clean_title.clone(), clean_quote.clone(), evidence_ref);
    let input = NewKnowledgeEntryInput {
        id: id.clone(),
        scope: if slug == "global" {
            "global".into()
        } else {
            "app".into()
        },
        scope_id: if slug == "global" { None } else { Some(slug) },
        kind: valid_kind.into(),
        status: "candidate".into(),
        trust_tier: "advisory".into(),
        title: clean_title.clone(),
        body: format!("- {clean_title} (quote: \"{clean_quote}\", ref: {evidence_ref})"),
        applies_when: Some(format!("Captured explicitly for {project_name}")),
        failure_boundary: None,
        provenance_json: json!({ "source": "explicit_capture" }).to_string(),
        evidence_status: "verified".into(),
        evidence_ref: Some(evidence_ref.to_string()),
        conflict_with: None,
        manual_override: false,
        expires_at: None,
        now_ms,
        source_file: None,
        source_hash: None,
        trigger_traits: vec![],
        authority_level: "project_adr".into(),
        superseded_by: None,
        invalidates_when: None,
        last_verified_at: Some(now_ms),
        material_facts: vec![fact],
        narrowing_clauses: vec![],
    };
    let saved = core_db
        .upsert_ledger_knowledge_entry(&input, true)
        .map_err(|e| e.to_string())?;
    let _ = index_db.upsert_knowledge_fts(
        &saved.id,
        &saved.scope,
        saved.scope_id.as_deref(),
        &saved.kind,
        &saved.status,
        &saved.trust_tier,
        &saved.title,
        &saved.body,
        saved.updated_at,
    );
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn consolidates_fail_fix_soul_candidates_and_skill_drafts_with_quote_gate() {
        let dir = tempdir().unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let self_writes = SelfWriteRegistry::new();
        crate::ledger::ensure_ledger_bootstrapped(dir.path()).unwrap();

        let signals = vec![
            // Valid fail_fix recovery -> active advisory scar tissue
            HarvestedSignalRecord {
                id: "s1".into(),
                source_session_id: "sess-1".into(),
                project_id: "localLLM".into(),
                kind: "fail_fix".into(),
                summary: "Recovered powershell failure".into(),
                quote: "UnicodeDecodeError: gbk codec cannot decode byte 0x80".into(),
                evidence_ref: "copilot_event:sess-1:e3".into(),
                metadata_json: json!({
                    "tool": "powershell",
                    "recovered": "$env:PYTHONIOENCODING='utf-8'; python parse.py"
                })
                .to_string(),
                consolidated_at: None,
                created_at: 1_000,
            },
            // Too-short quote (< 16 chars) -> MUST be dropped by quote gate!
            HarvestedSignalRecord {
                id: "s2".into(),
                source_session_id: "sess-1".into(),
                project_id: "localLLM".into(),
                kind: "fail_fix".into(),
                summary: "Short err".into(),
                quote: "err 1".into(),
                evidence_ref: "copilot_event:sess-1:e4".into(),
                metadata_json: json!({ "tool": "edit" }).to_string(),
                consolidated_at: None,
                created_at: 1_001,
            },
            // Repeated human correction across 2 sessions -> Soul candidate (global judgment)
            HarvestedSignalRecord {
                id: "s3".into(),
                source_session_id: "sess-1".into(),
                project_id: "localLLM".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "where is the final output file path".into(),
                evidence_ref: "copilot_event:sess-1:e8".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 1_002,
            },
            HarvestedSignalRecord {
                id: "s4".into(),
                source_session_id: "sess-2".into(),
                project_id: "orca-slim".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "where is the final output file path".into(),
                evidence_ref: "copilot_event:sess-2:e2".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 1_003,
            },
            // Repeated workflow across 2 sessions -> drafts SKILL.md proposal
            HarvestedSignalRecord {
                id: "s5".into(),
                source_session_id: "sess-1".into(),
                project_id: "localLLM".into(),
                kind: "workflow".into(),
                summary: "Multi-subagent".into(),
                quote: "Multi-subagent orchestration (12 subagents)".into(),
                evidence_ref: "copilot_session:sess-1".into(),
                metadata_json: json!({ "signature": "multi-subagent-pipeline" }).to_string(),
                consolidated_at: None,
                created_at: 1_004,
            },
            HarvestedSignalRecord {
                id: "s6".into(),
                source_session_id: "sess-3".into(),
                project_id: "localLLM".into(),
                kind: "workflow".into(),
                summary: "Multi-subagent".into(),
                quote: "Multi-subagent orchestration (18 subagents)".into(),
                evidence_ref: "copilot_session:sess-3".into(),
                metadata_json: json!({ "signature": "multi-subagent-pipeline" }).to_string(),
                consolidated_at: None,
                created_at: 1_005,
            },
        ];
        index_db.insert_harvested_signals_batch(&signals).unwrap();

        let rep = consolidate_harvested_signals(
            &core_db,
            &index_db,
            dir.path(),
            &self_writes,
            None,
            2_000,
        );
        assert_eq!(rep.signals_processed, 6);
        assert_eq!(rep.dropped_quote_gate, 1);
        assert_eq!(rep.knowledge_upserted, 2); // fail_fix + soul candidate
        assert_eq!(rep.knowledge_activated, 1); // fail_fix auto-activated
        assert_eq!(rep.soul_candidates_staged, 1);
        assert_eq!(rep.skill_proposals_drafted, 1);

        // Verify scar tissue is searchable via knowledge_fts and carries MaterialFacts
        let hits = index_db
            .search_knowledge_fts_terms("PYTHONIOENCODING parse", true, 5)
            .unwrap();
        assert_eq!(hits.len(), 1);
        let entry = core_db.get_knowledge_entry(&hits[0].id).unwrap().unwrap();
        assert_eq!(entry.material_facts.len(), 1);
        assert!(entry.material_facts[0].quote.contains("UnicodeDecodeError"));

        // Verify Soul candidate is global judgment candidate
        let all = core_db.list_knowledge_entries(None, None, None, 20).unwrap();
        assert!(all
            .iter()
            .any(|e| e.scope == "global" && e.kind == "judgment" && e.status == "candidate"));

        // Verify draft SKILL.md was written to proposals/skills/
        let draft_path = dir
            .path()
            .join("proposals/skills/localllm-multi-subagent-pipeline/SKILL.md");
        assert!(draft_path.is_file());
        let skill = core_db
            .get_skill("localllm-multi-subagent-pipeline")
            .unwrap()
            .unwrap();
        assert_eq!(skill.status, "candidate");
    }

    #[test]
    fn single_repo_or_path_confined_correction_never_promotes_to_global_soul() {
        let dir = tempdir().unwrap();
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        let self_writes = SelfWriteRegistry::new();
        crate::ledger::ensure_ledger_bootstrapped(dir.path()).unwrap();

        let signals = vec![
            // Same project across 2 sessions -> stays app-scoped
            HarvestedSignalRecord {
                id: "p1".into(),
                source_session_id: "sess-a".into(),
                project_id: "orca-slim".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "always keep responses short and crisp".into(),
                evidence_ref: "ev:1".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 10,
            },
            HarvestedSignalRecord {
                id: "p2".into(),
                source_session_id: "sess-b".into(),
                project_id: "orca-slim".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "always keep responses short and crisp".into(),
                evidence_ref: "ev:2".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 11,
            },
            // Multi-project but path-confined -> stays app-scoped
            HarvestedSignalRecord {
                id: "p3".into(),
                source_session_id: "sess-c".into(),
                project_id: "orca-slim".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "check crates/orca-daemon/src/foo.rs before editing".into(),
                evidence_ref: "ev:3".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 12,
            },
            HarvestedSignalRecord {
                id: "p4".into(),
                source_session_id: "sess-d".into(),
                project_id: "portal-web".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "check crates/orca-daemon/src/foo.rs before editing".into(),
                evidence_ref: "ev:4".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 13,
            },
            // Multi-project general steering phrase -> qualifies for global Soul
            HarvestedSignalRecord {
                id: "p5".into(),
                source_session_id: "sess-e".into(),
                project_id: "orca-slim".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "never summarize diffs without naming unproven gaps".into(),
                evidence_ref: "ev:5".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 14,
            },
            HarvestedSignalRecord {
                id: "p6".into(),
                source_session_id: "sess-f".into(),
                project_id: "portal-web".into(),
                kind: "correction".into(),
                summary: "User steering".into(),
                quote: "never summarize diffs without naming unproven gaps".into(),
                evidence_ref: "ev:6".into(),
                metadata_json: "{}".into(),
                consolidated_at: None,
                created_at: 15,
            },
        ];
        index_db.insert_harvested_signals_batch(&signals).unwrap();

        let rep = consolidate_harvested_signals(
            &core_db,
            &index_db,
            dir.path(),
            &self_writes,
            None,
            2_000,
        );
        assert_eq!(rep.soul_candidates_staged, 1);

        let all = core_db.list_knowledge_entries(None, None, None, 20).unwrap();
        let global_entries: Vec<_> = all.iter().filter(|e| e.scope == "global").collect();
        assert_eq!(global_entries.len(), 1);
        assert!(global_entries[0].title.contains("unproven gaps"));
        assert!(all
            .iter()
            .filter(|e| e.title.contains("responses short") || e.title.contains("foo.rs"))
            .all(|e| e.scope == "app"));
    }
}
