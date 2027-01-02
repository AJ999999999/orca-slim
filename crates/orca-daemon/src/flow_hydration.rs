//! Polymorphic 5-template Flow Card capsule extraction & zero-trust host hydration.
//!
//! Splits card assembly into ~85% deterministic Rust host hydration (0 LLM tokens,
//! strictly worktree-path-confined) and ~15% word-capped `WorkerCardCapsule` outputs
//! (0–160 tokens, no extra summarizer call).

use crate::card_synthesis::SynthesizedCard;
use orca_protocol::{
    BenchmarkBar, BenchmarkHydration, BenchmarkKpi, BenchmarkReportFile, CodeAnchorSnippet,
    DecisionForkOption, FlowCard, FlowCardHydrated, FlowCardObligation, FlowTelemetry,
    FlowTouchedFile, FlowVisualProof, OutboxTargetRef, ProofPill, RiskRadar, RiskRadarAxis,
    VisualReportHydration, VisualViewportResult, WorkerCardCapsule,
};
use orca_workspace::fs_ops::{open_contained_file_path, read_contained_file};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;

pub const MAX_HYDRATION_FILE_BYTES: usize = 256 * 1024;
#[allow(dead_code)] // Reserved for optional low-effort rescue telemetry metadata.
pub const PROSE_RESCUE_MODEL: &str = "magpie/workbuddy-ai/hy4.1-flash";
pub const PROSE_RESCUE_MAX_TOKENS: usize = 180;

pub struct FlowCardBuildCtx<'a> {
    pub card_id: String,
    pub task_key: String,
    pub project_id: String,
    pub project_name: String,
    pub branch: Option<String>,
    pub isolated_worktree: bool,
    pub priority: String,
    pub title: String,
    pub subtitle: String,
    pub created_at: i64,
    pub session_id: Option<String>,
    pub worktree_id: Option<String>,
    pub worktree_root: &'a Path,
    pub data_dir: &'a Path,
    pub base_sha: Option<&'a str>,
    pub cli_version: &'a str,
    pub raw_diff: &'a str,
    pub critic_badge: Option<String>,
    pub raw_log_ref: Option<String>,
}

fn sanitize_path_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "default".into()
    } else {
        cleaned.chars().take(64).collect()
    }
}

fn truncate_words(s: &str, max_words: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.len() <= max_words {
        words.join(" ")
    } else {
        words[..max_words].join(" ")
    }
}

/// Deterministic fallback converting `SynthesizedCard` into a strict word-capped capsule
/// within `PROSE_RESCUE_MAX_TOKENS` (~180 words) when a worker omitted a JSON capsule.
pub fn rescue_prose_to_capsule(synth: &SynthesizedCard) -> (WorkerCardCapsule, bool) {
    if synth.archetype == "decision" && !synth.choices.is_empty() {
        let options: Vec<DecisionForkOption> = synth
            .choices
            .iter()
            .take(4)
            .map(|c| DecisionForkOption {
                title: c.label.clone(),
                recommended: c.recommended,
                gets: if c.gets.trim().is_empty() {
                    c.summary.clone()
                } else {
                    c.gets.clone()
                },
                trade_off: if c.gives_up.trim().is_empty() {
                    "none noted".into()
                } else {
                    c.gives_up.clone()
                },
                risk: if c.recommended {
                    "low".into()
                } else {
                    "med".into()
                },
                scope: "1-repo".into(),
                reversible: "yes".into(),
            })
            .collect();
        let discovery = if !synth.story.why.trim().is_empty() {
            synth.story.why.clone()
        } else {
            synth.done_line.clone()
        };
        let cap = WorkerCardCapsule::DecisionFork {
            anchor: synth
                .changed_file_stats
                .first()
                .map(|f| format!("{}:1", f.path))
                .unwrap_or_default(),
            discovery: truncate_words(&discovery, PROSE_RESCUE_MAX_TOKENS.min(18)),
            options,
        }
        .sanitize_word_caps();
        return (cap, true);
    }

    if synth.archetype == "note"
        || (synth.changed_file_stats.is_empty() && synth.archetype != "decision")
    {
        let headline_src = if !synth.story.why.trim().is_empty() {
            synth.story.why.as_str()
        } else {
            synth.done_line.as_str()
        };
        let cap = WorkerCardCapsule::Briefing {
            headline: truncate_words(headline_src, 24),
            highlights: synth.story.what_changed.iter().take(6).cloned().collect(),
            recommendation: None,
            suggested_next: synth.story.obligations.iter().take(4).cloned().collect(),
        }
        .sanitize_word_caps();
        return (cap, true);
    }

    let impact_src = if !synth.story.why.trim().is_empty() {
        synth.story.why.as_str()
    } else {
        synth.done_line.as_str()
    };
    let cap = WorkerCardCapsule::MergeLite {
        impact: truncate_words(impact_src, 15),
        silent_decision: synth.silent_decisions.first().and_then(|s| {
            let t = s.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(truncate_words(t, 15))
            }
        }),
        unchecked: synth.story.not_checked.first().and_then(|s| {
            let t = s.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(truncate_words(t, 15))
            }
        }),
        after_merge: synth.story.obligations.first().and_then(|s| {
            let t = s.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(truncate_words(t, 12))
            }
        }),
    }
    .sanitize_word_caps();
    (cap, true)
}

/// Reads a UTF-8 file strictly inside `worktree_root`, rejecting escapes, symlinks, and
/// files larger than `MAX_HYDRATION_FILE_BYTES` (256 KiB).
pub fn read_confined_worktree_file(worktree_root: &Path, rel_path: &str) -> Result<String, String> {
    let res = read_contained_file(worktree_root, rel_path, MAX_HYDRATION_FILE_BYTES)
        .map_err(|e| format!("hydration path rejected for '{rel_path}': {e}"))?;
    if res.truncated {
        return Err(format!(
            "hydration file '{rel_path}' exceeds {} byte limit",
            MAX_HYDRATION_FILE_BYTES
        ));
    }
    Ok(res.content)
}

/// Hydrates a 6-line ground-truth code snippet from disk at `path:line`.
pub fn hydrate_code_anchor(worktree_root: &Path, anchor: &str) -> Result<CodeAnchorSnippet, String> {
    let (raw_path, raw_line) = anchor
        .trim()
        .rsplit_once(':')
        .ok_or_else(|| format!("invalid anchor '{anchor}' (expected path:line)"))?;
    let line_no: usize = raw_line
        .trim()
        .parse()
        .map_err(|_| format!("invalid anchor line number in '{anchor}'"))?;
    if line_no == 0 {
        return Err(format!("anchor line number must be >= 1 in '{anchor}'"));
    }
    let content = read_confined_worktree_file(worktree_root, raw_path.trim())?;
    let all_lines: Vec<&str> = content.lines().collect();
    if all_lines.is_empty() {
        return Ok(CodeAnchorSnippet {
            path: raw_path.trim().replace('\\', "/"),
            start_line: 1,
            highlight_line: 1,
            lines: vec![],
        });
    }
    let clamped = line_no.min(all_lines.len());
    let start_line = clamped.saturating_sub(3).max(1);
    let end_line = (start_line + 5).min(all_lines.len());
    let lines = all_lines[start_line - 1..end_line]
        .iter()
        .map(|l| (*l).to_string())
        .collect();
    Ok(CodeAnchorSnippet {
        path: raw_path.trim().replace('\\', "/"),
        start_line,
        highlight_line: clamped,
        lines,
    })
}

fn format_delta(before: f64, after: f64, lower_is_better: bool) -> String {
    if before.abs() < f64::EPSILON {
        return "n/a".into();
    }
    let pct = ((after - before) / before) * 100.0;
    let sign = if pct > 0.0 { "+" } else { "" };
    let improved = if lower_is_better {
        after < before
    } else {
        after > before
    };
    let tag = if improved { " better" } else { " regressed" };
    format!("{sign}{pct:.1}%{tag}")
}

fn validate_benchmark_report(report: &BenchmarkReportFile, label: &str) -> Result<(), String> {
    if report.metric.trim().is_empty() {
        return Err(format!("{label} benchmark report missing metric name"));
    }
    if report.command.trim().is_empty() {
        return Err(format!("{label} benchmark report missing command"));
    }
    Ok(())
}

/// Hydrates `benchmark_perf` KPI deltas using host-owned cached baseline JSON keyed by
/// `(repo_key, base_sha, metric)`.
pub fn hydrate_benchmark_perf(
    worktree_root: &Path,
    data_dir: &Path,
    repo_key: &str,
    base_sha: &str,
    baseline_path: &str,
    candidate_path: &str,
    cli_version: &str,
) -> Result<BenchmarkHydration, String> {
    let cand_raw = read_confined_worktree_file(worktree_root, candidate_path)?;
    let cand: BenchmarkReportFile = serde_json::from_str(&cand_raw)
        .map_err(|e| format!("invalid candidate benchmark JSON '{candidate_path}': {e}"))?;
    validate_benchmark_report(&cand, "candidate")?;

    let cache_dir = data_dir
        .join("bench-baselines")
        .join(sanitize_path_segment(repo_key))
        .join(sanitize_path_segment(base_sha));
    let cache_file = cache_dir.join(format!("{}.json", sanitize_path_segment(&cand.metric)));

    let base: BenchmarkReportFile = if cache_file.is_file() {
        let cached_raw = std::fs::read_to_string(&cache_file)
            .map_err(|e| format!("failed to read cached baseline {}: {e}", cache_file.display()))?;
        let parsed: BenchmarkReportFile = serde_json::from_str(&cached_raw)
            .map_err(|e| format!("invalid cached baseline {}: {e}", cache_file.display()))?;
        validate_benchmark_report(&parsed, "cached baseline")?;
        parsed
    } else {
        let base_raw = read_confined_worktree_file(worktree_root, baseline_path)?;
        let parsed: BenchmarkReportFile = serde_json::from_str(&base_raw)
            .map_err(|e| format!("invalid baseline benchmark JSON '{baseline_path}': {e}"))?;
        validate_benchmark_report(&parsed, "baseline")?;
        if std::fs::create_dir_all(&cache_dir).is_ok() {
            let _ = std::fs::write(&cache_file, serde_json::to_string_pretty(&parsed).unwrap_or_default());
        }
        parsed
    };

    let unit = cand.unit.trim();
    let kpis = vec![
        BenchmarkKpi {
            label: "p50".into(),
            before: format!("{:.1}{unit}", base.p50),
            after: format!("{:.1}{unit}", cand.p50),
            delta: format_delta(base.p50, cand.p50, cand.lower_is_better),
        },
        BenchmarkKpi {
            label: "p95".into(),
            before: format!("{:.1}{unit}", base.p95),
            after: format!("{:.1}{unit}", cand.p95),
            delta: format_delta(base.p95, cand.p95, cand.lower_is_better),
        },
        BenchmarkKpi {
            label: "throughput".into(),
            before: format!("{:.1}/s", base.throughput),
            after: format!("{:.1}/s", cand.throughput),
            delta: format_delta(base.throughput, cand.throughput, false),
        },
    ];
    let bars = vec![
        BenchmarkBar {
            label: format!("{} p50", cand.metric),
            before_ms: base.p50,
            after_ms: cand.p50,
        },
        BenchmarkBar {
            label: format!("{} p95", cand.metric),
            before_ms: base.p95,
            after_ms: cand.p95,
        },
    ];

    Ok(BenchmarkHydration {
        base_sha: base_sha.to_string(),
        cli_version: cli_version.to_string(),
        samples: cand.sample_count.max(base.sample_count),
        host: std::env::consts::OS.to_string(),
        kpis,
        bars,
    })
}

#[derive(Debug, Deserialize)]
struct RawVisualViewport {
    size: String,
    #[serde(default = "default_true")]
    dark_passed: bool,
    #[serde(default = "default_true")]
    light_passed: bool,
    #[serde(default)]
    before_png: String,
    #[serde(default)]
    after_png: String,
    #[serde(default)]
    pixel_delta_pct: f64,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct RawVisualReport {
    #[serde(default)]
    viewports: Vec<RawVisualViewport>,
    #[serde(default)]
    console_errors: usize,
    #[serde(default)]
    overflow_px: i64,
    #[serde(default = "default_true")]
    tokens_valid: bool,
}

/// Hydrates `visual_ui` metadata strictly from local JSON + path-confined PNG paths (0 vision tokens).
pub fn hydrate_visual_ui(
    worktree_root: &Path,
    report_path: &str,
    base_sha: Option<&str>,
) -> Result<VisualReportHydration, String> {
    let trimmed = report_path.trim();
    if trimmed.is_empty() {
        return Ok(VisualReportHydration {
            viewports: vec![],
            console_errors: 0,
            overflow_px: 0,
            tokens_valid: true,
            note: Some("No visual baseline configured".into()),
        });
    }
    let raw = match read_confined_worktree_file(worktree_root, trimmed) {
        Ok(content) => content,
        Err(err) if err.contains("cannot find") || err.contains("os error 2") || err.contains("os error 3") || err.contains("No such file") => {
            return Ok(VisualReportHydration {
                viewports: vec![],
                console_errors: 0,
                overflow_px: 0,
                tokens_valid: true,
                note: Some("No visual baseline configured".into()),
            });
        }
        Err(err) => return Err(err),
    };
    let parsed: RawVisualReport =
        serde_json::from_str(&raw).map_err(|e| format!("invalid visual report '{trimmed}': {e}"))?;

    let base_prefix = base_sha
        .map(|s| s.chars().take(8).collect::<String>())
        .filter(|s| !s.is_empty())
        .map(|s| format!("artifacts/visual-check/base-{s}"));

    let mut viewports = Vec::with_capacity(parsed.viewports.len());
    for vp in parsed.viewports {
        let before_rel = if !vp.before_png.trim().is_empty() {
            vp.before_png.trim().replace('\\', "/")
        } else if let Some(ref pfx) = base_prefix {
            let candidate = format!("{pfx}/{}.png", sanitize_path_segment(&vp.size));
            if open_contained_file_path(worktree_root, &candidate).is_ok() {
                candidate
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        if !before_rel.is_empty() {
            open_contained_file_path(worktree_root, &before_rel)
                .map_err(|e| format!("beforePng path rejected '{before_rel}': {e}"))?;
        }
        let after_rel = vp.after_png.trim().replace('\\', "/");
        if !after_rel.is_empty() {
            open_contained_file_path(worktree_root, &after_rel)
                .map_err(|e| format!("afterPng path rejected '{after_rel}': {e}"))?;
        }
        viewports.push(VisualViewportResult {
            size: vp.size,
            dark_passed: vp.dark_passed,
            light_passed: vp.light_passed,
            before_png: before_rel,
            after_png: after_rel,
            pixel_delta_pct: vp.pixel_delta_pct,
        });
    }

    Ok(VisualReportHydration {
        viewports,
        console_errors: parsed.console_errors,
        overflow_px: parsed.overflow_px,
        tokens_valid: parsed.tokens_valid,
        note: None,
    })
}

/// Deterministic SHA-256 over canonical `(targets, command, message_md)` for outbox idempotency.
pub fn compute_outbox_payload_sha256(
    targets: &[OutboxTargetRef],
    command: Option<&str>,
    message_md: Option<&str>,
) -> String {
    let canonical_targets: Vec<(&str, &str)> = targets
        .iter()
        .map(|t| (t.target_type.as_str(), t.target_ref.as_str()))
        .collect();
    let canonical = json!({
        "targets": canonical_targets,
        "command": command.unwrap_or(""),
        "message_md": message_md.unwrap_or(""),
    });
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

/// Maps FlowCard `outbox_action` target types onto `action_outbox`'s SQLite CHECK values.
pub fn map_outbox_target_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "deploy_promote" => "deploy_promote",
        "jira_reply" => "jira_reply",
        "mr_create" => "mr_create",
        "agent_dispatch" | "worktree_prune" => "agent_dispatch",
        "ledger_write" => "ledger_write",
        _ => "mr_note",
    }
}

/// Re-validates outbound payloads (including human-edited payloads) against hard red-lines.
pub fn validate_outbox_payload_guardrails(
    command: Option<&str>,
    message_md: Option<&str>,
) -> Result<(), String> {
    let combined = format!("{}\n{}", command.unwrap_or(""), message_md.unwrap_or(""));
    let lower = combined.to_ascii_lowercase();

    let destructive_needles = [
        "rm -rf /",
        "rm -rf *",
        "drop database",
        "truncate table",
    ];
    for needle in destructive_needles {
        if lower.contains(needle) {
            return Err(format!(
                "outbox guardrail blocked destructive payload containing '{needle}'"
            ));
        }
    }

    let is_force_push = lower.contains("git push")
        && (lower.contains("--force") || lower.contains(" -f "));
    let hits_protected = ["main", "master", "prod", "production", "release"]
        .iter()
        .any(|b| lower.contains(b));
    if is_force_push && hits_protected {
        return Err(
            "outbox guardrail blocked force-push targeting a protected branch".into(),
        );
    }

    let secret_prefixes = [
        "-----begin ",
        "ghp_",
        "gho_",
        "glpat-",
        "akia",
    ];
    for pfx in secret_prefixes {
        if lower.contains(pfx) {
            return Err(format!(
                "outbox guardrail blocked potential leaked secret matching '{pfx}'"
            ));
        }
    }

    Ok(())
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Builds a concise, non-duplicate Flow Card subtitle combining model route, diff totals, and duration.
pub fn format_flow_subtitle(
    executor: &str,
    reviewer: &str,
    stats: &[crate::card_synthesis::ChangedFileStat],
    total_sec: u64,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let exec = executor.trim();
    let rev = reviewer.trim();
    if !exec.is_empty() && !rev.is_empty() && !exec.eq_ignore_ascii_case(rev) {
        parts.push(format!("{exec} → {rev}"));
    } else if !exec.is_empty() {
        parts.push(exec.to_string());
    }
    if !stats.is_empty() {
        let added: usize = stats.iter().map(|s| s.added).sum();
        let removed: usize = stats.iter().map(|s| s.removed).sum();
        parts.push(format!("+{added} −{removed} across {} file(s)", stats.len()));
    }
    if total_sec > 0 {
        let m = total_sec / 60;
        let s = total_sec % 60;
        parts.push(if m > 0 { format!("{m}m {s}s") } else { format!("{s}s") });
    }
    parts.join(" · ")
}

fn is_low_signal_diff_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md")
        || lower.ends_with(".lock")
        || lower.ends_with("package-lock.json")
        || lower.ends_with("cargo.lock")
}

/// Picks the highest-signal code file hunk (preferring non-`.md`/`.lock` files with the most
/// changed lines) instead of naively showing the first 6 lines of `README.md`.
fn build_diff_peek(raw_diff: &str) -> Option<String> {
    if raw_diff.trim().is_empty() {
        return None;
    }
    let sections: Vec<&str> = raw_diff
        .split("diff --git ")
        .filter(|s| !s.trim().is_empty())
        .collect();
    if sections.is_empty() {
        let lines: Vec<&str> = raw_diff
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(14)
            .collect();
        return if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        };
    }

    let mut best: Option<(bool, usize, &str, String)> = None;
    for sec in sections {
        let first_line = sec.lines().next().unwrap_or("");
        let path = first_line
            .split(" b/")
            .nth(1)
            .unwrap_or(first_line)
            .trim();
        let is_code = !is_low_signal_diff_path(path);
        let delta_lines = sec
            .lines()
            .filter(|l| {
                (l.starts_with('+') && !l.starts_with("+++"))
                    || (l.starts_with('-') && !l.starts_with("---"))
            })
            .count();
        let candidate_key = (is_code, delta_lines);
        if best
            .as_ref()
            .map(|(bc, bd, _, _)| candidate_key > (*bc, *bd))
            .unwrap_or(true)
        {
            best = Some((is_code, delta_lines, path, sec.to_string()));
        }
    }

    let (_, _, path, body) = best?;
    let mut out = vec![format!("--- {path}")];
    let mut in_hunk = false;
    for line in body.lines().skip(1) {
        if line.starts_with("@@") {
            in_hunk = true;
            out.push(line.to_string());
        } else if in_hunk {
            out.push(line.to_string());
        }
        if out.len() >= 15 {
            break;
        }
    }
    if out.len() == 1 {
        for line in body.lines().skip(1).take(13) {
            out.push(line.to_string());
        }
    }
    Some(out.join("\n"))
}

fn map_risk_radar(synth: &SynthesizedCard) -> RiskRadar {
    let mut total: u32 = 0;
    let axes: Vec<RiskRadarAxis> = synth
        .risk_profile
        .iter()
        .map(|a| {
            let score: u8 = match a.rating.trim().to_ascii_lowercase().as_str() {
                "high" => 3,
                "medium" | "med" => 2,
                "low" => 1,
                _ => 0,
            };
            total += score as u32;
            RiskRadarAxis {
                axis: a.label.clone(),
                score,
                reason: a.reason.clone(),
            }
        })
        .collect();
    let has_high = axes.iter().any(|a| a.score >= 3);
    let med_or_higher = axes.iter().filter(|a| a.score >= 2).count();
    let level = if has_high || med_or_higher >= 3 {
        "high"
    } else if med_or_higher > 0 {
        "medium"
    } else {
        "low"
    }
    .to_string();
    RiskRadar {
        level,
        score: total,
        axes,
    }
}

/// Builds a hydrated `FlowCard` deterministically from `SynthesizedCard` (0 extra LLM calls).
/// Returns `(flow_card, used_prose_rescue)`.
pub fn build_flow_card_from_synthesis(
    ctx: FlowCardBuildCtx<'_>,
    synth: &SynthesizedCard,
) -> (FlowCard, bool) {
    let mut parser = orca_protocol::StreamableCardParser::new();
    parser.push_delta(&synth.final_report);
    let parsed_stream = parser.finish();
    let (capsule, used_rescue) = match parsed_stream.capsule {
        Some(cap) => (cap, false),
        None => rescue_prose_to_capsule(synth),
    };
    let clean_report_md = parsed_stream.final_text.trim();
    let full_report_md = if clean_report_md.is_empty() {
        None
    } else {
        Some(truncate_utf8_bytes(clean_report_md, 16 * 1024))
    };

    let touched_files: Vec<FlowTouchedFile> = synth
        .changed_file_stats
        .iter()
        .map(|f| FlowTouchedFile {
            path: f.path.clone(),
            added: f.added,
            removed: f.removed,
        })
        .collect();
    let proof_pills: Vec<ProofPill> = synth
        .verification_rows
        .iter()
        .map(|v| ProofPill {
            label: v.label.clone(),
            status: if v.passed { "passed".into() } else { "failed".into() },
            command: if v.command.is_empty() {
                None
            } else {
                Some(v.command.clone())
            },
            summary: if v.summary.is_empty() {
                None
            } else {
                Some(v.summary.clone())
            },
            raw_output: if v.output_excerpt.is_empty() {
                None
            } else {
                Some(v.output_excerpt.clone())
            },
        })
        .collect();
    let what_changed: Vec<String> = synth.story.what_changed.iter().take(6).cloned().collect();
    let visual_proof: Vec<FlowVisualProof> = synth
        .visual_proof
        .iter()
        .take(4)
        .map(|v| FlowVisualProof {
            label: v.label.clone(),
            rel_path: v.rel_path.clone(),
        })
        .collect();
    let obligations: Vec<FlowCardObligation> = synth
        .story
        .obligations
        .iter()
        .enumerate()
        .map(|(i, text)| FlowCardObligation {
            id: format!("obl-{i}"),
            text: text.clone(),
            checked: false,
            run_id: None,
        })
        .collect();

    let mut hydrated = FlowCardHydrated {
        touched_files: if touched_files.is_empty() {
            None
        } else {
            Some(touched_files)
        },
        what_changed: if what_changed.is_empty() {
            None
        } else {
            Some(what_changed)
        },
        visual_proof: if visual_proof.is_empty() {
            None
        } else {
            Some(visual_proof)
        },
        diff_peek: build_diff_peek(ctx.raw_diff),
        diff_full: if ctx.raw_diff.trim().is_empty() {
            None
        } else {
            Some(truncate_utf8_bytes(ctx.raw_diff, 24 * 1024))
        },
        full_report_md,
        proof_pills: if proof_pills.is_empty() {
            None
        } else {
            Some(proof_pills)
        },
        risk_radar: Some(map_risk_radar(synth)),
        telemetry: Some(FlowTelemetry {
            work_sec: synth.time_breakdown.working_sec,
            checks_sec: synth.time_breakdown.checks_sec,
            review_sec: 0,
            credits: 0.0,
            critic_badge: ctx.critic_badge,
            ..FlowTelemetry::default()
        }),
        raw_log_ref: ctx.raw_log_ref,
        ..FlowCardHydrated::default()
    };

    match &capsule {
        WorkerCardCapsule::DecisionFork { anchor, .. } => {
            if !anchor.trim().is_empty() {
                if let Ok(snippet) = hydrate_code_anchor(ctx.worktree_root, anchor) {
                    hydrated.code_anchor_snippet = Some(snippet);
                }
            }
        }
        WorkerCardCapsule::BenchmarkPerf {
            baseline_path,
            candidate_path,
            ..
        } => {
            let sha = ctx.base_sha.unwrap_or("unknown");
            if let Ok(bench) = hydrate_benchmark_perf(
                ctx.worktree_root,
                ctx.data_dir,
                &ctx.project_id,
                sha,
                baseline_path,
                candidate_path,
                ctx.cli_version,
            ) {
                hydrated.benchmark = Some(bench);
            }
        }
        WorkerCardCapsule::VisualUi { report_path, .. } => {
            if let Ok(vis) = hydrate_visual_ui(ctx.worktree_root, report_path, ctx.base_sha) {
                hydrated.visual_report = Some(vis);
            }
        }
        WorkerCardCapsule::OutboxAction {
            targets,
            command,
            message_md,
            ..
        } => {
            let sha = compute_outbox_payload_sha256(
                targets,
                command.as_deref(),
                message_md.as_deref(),
            );
            hydrated.outbox_id = Some(format!("outbox-{}", &sha[..16]));
            hydrated.payload_sha256 = Some(sha);
        }
        WorkerCardCapsule::MergeLite { .. }
        | WorkerCardCapsule::Briefing { .. }
        | WorkerCardCapsule::Watchdog { .. } => {}
    }

    let card = FlowCard {
        id: ctx.card_id,
        task_key: ctx.task_key,
        project_id: ctx.project_id,
        project_name: ctx.project_name,
        branch: ctx.branch,
        isolated_worktree: ctx.isolated_worktree,
        kind: capsule.kind_str().to_string(),
        priority: ctx.priority,
        status: "needs_you".into(),
        title: ctx.title,
        subtitle: ctx.subtitle,
        created_at: ctx.created_at,
        session_id: ctx.session_id,
        worktree_id: ctx.worktree_id,
        capsule,
        resolution: None,
        put_aside: None,
        obligations,
        pinned_annotations: vec![],
        thread: vec![],
        hydrated,
    };

    (card, used_rescue)
}

/// Reclassifies a card (typically a misclassified read-only `decision_fork`) into the
/// universal `briefing` archetype while preserving prior options as `suggested_next`
/// and keeping `full_report_md` and `verification_review` intact.
pub fn reclassify_card_to_briefing(card: &mut FlowCard, headline_override: Option<&str>) {
    let (fallback_headline, highlights, suggested_next) = match &card.capsule {
        WorkerCardCapsule::DecisionFork {
            discovery, options, ..
        } => (
            if discovery.trim().is_empty() {
                card.title.clone()
            } else {
                discovery.clone()
            },
            Vec::new(),
            options.iter().take(4).map(|o| o.title.clone()).collect(),
        ),
        WorkerCardCapsule::MergeLite { impact, .. } => (
            if impact.trim().is_empty() {
                card.title.clone()
            } else {
                impact.clone()
            },
            card.hydrated.what_changed.clone().unwrap_or_default(),
            Vec::new(),
        ),
        WorkerCardCapsule::Briefing {
            headline,
            highlights,
            suggested_next,
            ..
        } => (headline.clone(), highlights.clone(), suggested_next.clone()),
        _ => (card.title.clone(), Vec::new(), Vec::new()),
    };
    let headline = headline_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(fallback_headline);
    card.capsule = WorkerCardCapsule::Briefing {
        headline,
        highlights,
        recommendation: None,
        suggested_next,
    }
    .sanitize_char_caps();
    card.kind = "briefing".into();
}

/// Host-generated 2-Strike Watchdog card (0 LLM calls).
#[allow(dead_code)] // Wired into Campaign Live DAG drawer in Phase 4.
pub fn build_watchdog_flow_card(
    id: String,
    task_key: String,
    project_id: String,
    project_name: String,
    severity: &str,
    trigger: &str,
    recommended_action: &str,
    created_at: i64,
) -> FlowCard {
    let capsule = WorkerCardCapsule::Watchdog {
        severity: severity.to_string(),
        trigger: trigger.to_string(),
        recommended_action: recommended_action.to_string(),
    }
    .sanitize_word_caps();
    FlowCard {
        id,
        task_key,
        project_id,
        project_name,
        branch: None,
        isolated_worktree: false,
        kind: "watchdog".into(),
        priority: "urgent".into(),
        status: "needs_you".into(),
        title: trigger.chars().take(72).collect(),
        subtitle: "Host Watchdog".into(),
        created_at,
        session_id: None,
        worktree_id: None,
        capsule,
        resolution: None,
        put_aside: None,
        obligations: vec![],
        pinned_annotations: vec![],
        thread: vec![],
        hydrated: FlowCardHydrated::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card_synthesis::{CardStory, ChangedFileStat, TimeBreakdown};

    fn sample_synth(final_report: &str) -> SynthesizedCard {
        SynthesizedCard {
            archetype: "merge".into(),
            story: CardStory {
                why: "Optimized batch export latency by removing redundant allocations".into(),
                what_changed: vec!["Batched row serialization".into()],
                not_checked: vec!["PROD 100k-row runtime".into()],
                obligations: vec!["Clean temp files after merge".into()],
            },
            risk_profile: vec![],
            verification_rows: vec![],
            visual_proof: vec![],
            choices: vec![],
            changed_file_stats: vec![ChangedFileStat {
                path: "src/export.rs".into(),
                added: 12,
                removed: 4,
            }],
            time_breakdown: TimeBreakdown {
                working_sec: 42,
                checks_sec: 12,
                waiting_sec: 0,
                total_sec: 54,
            },
            done_line: "Optimized batch export".into(),
            proof_line: "cargo test -> 12 passed".into(),
            unproven: vec!["PROD 100k-row runtime".into()],
            silent_decisions: vec!["Kept legacy CSV column order".into()],
            final_report: final_report.into(),
            raw_log: "full log".into(),
            milestones: vec![],
        }
    }

    #[test]
    fn structured_merge_lite_capsule_uses_zero_prose_rescue() {
        let dir = tempfile::tempdir().unwrap();
        let report = r#"Done!
```orca-card
{
  "kind": "merge_lite",
  "impact": "Cut export allocation churn without altering CSV columns",
  "silent_decision": "Kept existing date format",
  "unchecked": "100k row benchmark",
  "after_merge": "Verify nightly job"
}
```"#;
        let synth = sample_synth(report);
        let (card, used_rescue) = build_flow_card_from_synthesis(
            FlowCardBuildCtx {
                card_id: "c1".into(),
                task_key: "ORCA-1".into(),
                project_id: "p1".into(),
                project_name: "orca-slim".into(),
                branch: Some("helm/r1".into()),
                isolated_worktree: true,
                priority: "normal".into(),
                title: "Optimize export".into(),
                subtitle: "helm/r1".into(),
                created_at: 100,
                session_id: Some("s1".into()),
                worktree_id: Some("wt1".into()),
                worktree_root: dir.path(),
                data_dir: dir.path(),
                base_sha: Some("abc12345"),
                cli_version: "1.0.129",
                raw_diff: "diff --git a/x b/x\n+hello\n",
                critic_badge: Some("MiniMax Passed".into()),
                raw_log_ref: Some("log://c1".into()),
            },
            &synth,
        );
        assert!(!used_rescue);
        assert_eq!(card.kind, "merge_lite");
        assert!(card.hydrated.diff_peek.is_some());
        assert_eq!(card.obligations.len(), 1);
    }

    #[test]
    fn prose_rescue_caps_output_within_180_token_budget() {
        let long = (0..400).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
        let synth = sample_synth(&long);
        let (cap, rescued) = rescue_prose_to_capsule(&synth);
        assert!(rescued);
        let serialized = serde_json::to_string(&cap).unwrap();
        assert!(serialized.split_whitespace().count() <= PROSE_RESCUE_MAX_TOKENS);
    }

    #[test]
    fn decision_fork_anchor_hydrates_6_line_snippet_and_rejects_escapes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/lib.rs"),
            "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("src/huge.txt"),
            vec![b'a'; MAX_HYDRATION_FILE_BYTES + 16],
        )
        .unwrap();

        let snap = hydrate_code_anchor(dir.path(), "src/lib.rs:5").unwrap();
        assert_eq!(snap.highlight_line, 5);
        assert_eq!(snap.start_line, 2);
        assert_eq!(snap.lines.len(), 6);
        assert_eq!(snap.lines[0], "l2");

        assert!(hydrate_code_anchor(dir.path(), "../outside.rs:1").is_err());
        assert!(hydrate_code_anchor(dir.path(), "/etc/passwd:1").is_err());
        assert!(hydrate_code_anchor(dir.path(), "src/huge.txt:1").is_err());
    }

    #[test]
    fn benchmark_perf_caches_host_baseline_and_computes_deltas() {
        let wt = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let base_json = serde_json::json!({
            "metric": "export_ms",
            "unit": "ms",
            "lower_is_better": true,
            "p50": 1000.0,
            "p95": 1400.0,
            "throughput": 80.0,
            "mem_mb": 200.0,
            "sample_count": 20,
            "command": "cargo bench"
        });
        let cand_json = serde_json::json!({
            "metric": "export_ms",
            "unit": "ms",
            "lower_is_better": true,
            "p50": 600.0,
            "p95": 840.0,
            "throughput": 120.0,
            "mem_mb": 160.0,
            "sample_count": 25,
            "command": "cargo bench"
        });
        std::fs::write(wt.path().join("base.json"), base_json.to_string()).unwrap();
        std::fs::write(wt.path().join("cand.json"), cand_json.to_string()).unwrap();

        let h1 = hydrate_benchmark_perf(
            wt.path(),
            data.path(),
            "repo1",
            "sha111",
            "base.json",
            "cand.json",
            "1.0.129",
        )
        .unwrap();
        assert_eq!(h1.kpis[0].delta, "-40.0% better");
        assert_eq!(h1.kpis[2].delta, "+50.0% better");

        // Host cache survives even if worker tampers with or deletes worktree baseline.json.
        std::fs::remove_file(wt.path().join("base.json")).unwrap();
        let h2 = hydrate_benchmark_perf(
            wt.path(),
            data.path(),
            "repo1",
            "sha111",
            "base.json",
            "cand.json",
            "1.0.129",
        )
        .unwrap();
        assert_eq!(h2, h1);

        // Missing command rejected.
        let bad = serde_json::json!({
            "metric": "bad",
            "unit": "ms",
            "lower_is_better": true,
            "p50": 1.0, "p95": 2.0, "throughput": 1.0, "mem_mb": 1.0,
            "sample_count": 1, "command": ""
        });
        std::fs::write(wt.path().join("bad.json"), bad.to_string()).unwrap();
        assert!(hydrate_benchmark_perf(
            wt.path(),
            data.path(),
            "repo1",
            "sha222",
            "base.json",
            "bad.json",
            "1.0.129",
        )
        .is_err());
    }

    #[test]
    fn visual_ui_hydrates_report_and_falls_back_when_unconfigured() {
        let dir = tempfile::tempdir().unwrap();
        let fallback = hydrate_visual_ui(dir.path(), "missing/report.json", None).unwrap();
        assert!(fallback.viewports.is_empty());
        assert_eq!(
            fallback.note.as_deref(),
            Some("No visual baseline configured")
        );

        std::fs::write(dir.path().join("before.png"), b"png1").unwrap();
        std::fs::write(dir.path().join("after.png"), b"png2").unwrap();
        let rep = serde_json::json!({
            "viewports": [{
                "size": "1440x900",
                "dark_passed": true,
                "light_passed": true,
                "before_png": "before.png",
                "after_png": "after.png",
                "pixel_delta_pct": 1.2
            }],
            "console_errors": 0,
            "overflow_px": 0,
            "tokens_valid": true
        });
        std::fs::write(dir.path().join("report.json"), rep.to_string()).unwrap();
        let ok = hydrate_visual_ui(dir.path(), "report.json", None).unwrap();
        assert_eq!(ok.viewports.len(), 1);
        assert_eq!(ok.viewports[0].before_png, "before.png");

        // Escaped PNG path rejected.
        let evil = serde_json::json!({
            "viewports": [{
                "size": "1440x900",
                "before_png": "../secret.png",
                "after_png": "after.png"
            }]
        });
        std::fs::write(dir.path().join("evil.json"), evil.to_string()).unwrap();
        assert!(hydrate_visual_ui(dir.path(), "evil.json", None).is_err());
    }

    #[test]
    fn outbox_action_guardrails_block_unsafe_human_edits_and_hash_is_deterministic() {
        let targets = vec![OutboxTargetRef {
            target_type: "deploy_promote".into(),
            target_ref: "prod-api".into(),
            status: Some("pending".into()),
        }];
        let h1 = compute_outbox_payload_sha256(&targets, Some("echo ok"), None);
        let h2 = compute_outbox_payload_sha256(&targets, Some("echo ok"), None);
        let h3 = compute_outbox_payload_sha256(&targets, Some("echo changed"), None);
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);

        assert!(validate_outbox_payload_guardrails(Some("git status"), Some("Looks good")).is_ok());
        assert!(validate_outbox_payload_guardrails(Some("rm -rf /tmp-bad"), None).is_err());
        assert!(validate_outbox_payload_guardrails(Some("git push --force origin main"), None).is_err());
        assert!(validate_outbox_payload_guardrails(None, Some("token=ghp_1234567890")).is_err());
    }

    #[test]
    fn watchdog_card_is_host_generated_with_zero_llm_calls() {
        let card = build_watchdog_flow_card(
            "wd-1".into(),
            "ORCA-9".into(),
            "p1".into(),
            "orca-slim".into(),
            "critical",
            "2-Strike repeated compile failure",
            "Trigger Zero-History Escape Hatch",
            12345,
        );
        assert_eq!(card.kind, "watchdog");
        assert_eq!(card.priority, "urgent");
        assert!(!card.isolated_worktree);
        assert!(matches!(card.capsule, WorkerCardCapsule::Watchdog { .. }));
    }

    #[test]
    fn diff_peek_prefers_code_hunk_over_readme_and_hydrates_rich_merge_fields() {
        let dir = tempfile::tempdir().unwrap();
        let diff = "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1,2 +1,3 @@\n # App\n+one doc line\ndiff --git a/desktop/src/utils/attachments.ts b/desktop/src/utils/attachments.ts\n--- a/desktop/src/utils/attachments.ts\n+++ b/desktop/src/utils/attachments.ts\n@@ -1,2 +1,5 @@\n export function readFile() {\n+  return base64;\n+  // handle paste\n+  // handle drop\n }\n";
        let peek = build_diff_peek(diff).unwrap();
        assert!(peek.starts_with("--- desktop/src/utils/attachments.ts"), "got {peek}");
        assert!(peek.contains("+  return base64;"));

        let synth = SynthesizedCard {
            archetype: "merge".into(),
            story: crate::card_synthesis::CardStory {
                why: "Added paste & drop".into(),
                what_changed: vec!["Added attachments.ts helper".into()],
                not_checked: vec![],
                obligations: vec![],
            },
            risk_profile: vec![],
            verification_rows: vec![crate::card_synthesis::VerificationRow {
                command: "npm run build".into(),
                label: "Frontend Build".into(),
                passed: true,
                summary: "built in 5s".into(),
                output_excerpt: "ok".into(),
            }],
            visual_proof: vec![],
            choices: vec![],
            changed_file_stats: vec![crate::card_synthesis::ChangedFileStat {
                path: "desktop/src/utils/attachments.ts".into(),
                added: 3,
                removed: 0,
            }],
            time_breakdown: crate::card_synthesis::TimeBreakdown {
                working_sec: 60,
                checks_sec: 12,
                waiting_sec: 0,
                total_sec: 72,
            },
            done_line: "Added paste & drop".into(),
            proof_line: "npm run build".into(),
            unproven: vec![],
            silent_decisions: vec![],
            final_report: "```orca-card\n{\"kind\":\"merge_lite\",\"impact\":\"Paste and drop work\"}\n```".into(),
            raw_log: String::new(),
            milestones: vec![],
        };
        let sub = format_flow_subtitle("MiniMax M4", "DeepSeek V4.1", &synth.changed_file_stats, 72);
        assert!(sub.contains("MiniMax M4 → DeepSeek V4.1"));
        assert!(sub.contains("+3 −0 across 1 file(s)"));
        assert!(sub.contains("1m 12s"));

        let (card, used_rescue) = build_flow_card_from_synthesis(
            FlowCardBuildCtx {
                card_id: "c1".into(),
                task_key: "ORCA-1".into(),
                project_id: "p1".into(),
                project_name: "orca-slim".into(),
                branch: Some("helm/run-1".into()),
                isolated_worktree: true,
                priority: "normal".into(),
                title: "Paste & drop".into(),
                subtitle: sub,
                created_at: 1,
                session_id: None,
                worktree_id: None,
                worktree_root: dir.path(),
                data_dir: dir.path(),
                base_sha: None,
                cli_version: "1.0.129",
                raw_diff: diff,
                critic_badge: Some("DeepSeek".into()),
                raw_log_ref: None,
            },
            &synth,
        );
        assert!(!used_rescue);
        assert_eq!(card.hydrated.what_changed.unwrap(), vec!["Added attachments.ts helper"]);
        assert_eq!(card.hydrated.proof_pills.as_ref().unwrap()[0].command.as_deref(), Some("npm run build"));
        assert_eq!(card.hydrated.proof_pills.as_ref().unwrap()[0].summary.as_deref(), Some("built in 5s"));
        assert!(card.hydrated.diff_full.unwrap().contains("attachments.ts"));
    }

    #[test]
    fn briefing_hydration_preserves_full_report_and_reclassify_keeps_options() {
        let dir = tempfile::tempdir().unwrap();
        let report = "## 一、当前主线\n- `novel_writer/` 正常。\n\n```orca-card\n{\"kind\":\"briefing\",\"headline\":\"工作区现状汇总\",\"highlights\":[\"主线完整\"]}\n```";
        let mut synth = sample_synth(report);
        synth.archetype = "note".into();
        synth.risk_profile = crate::card_synthesis::compute_risk_profile(
            &[],
            &[],
            &crate::gate::MatzingerReport {
                kripke: crate::store::KripkeState::True,
                danger_flags: vec![],
                assertion_delta: 0,
                unauthorized_test_or_ci_edits: vec![],
                added_suppressions: vec![],
            },
            "true",
            &[],
        );

        let (card, used_rescue) = build_flow_card_from_synthesis(
            FlowCardBuildCtx {
                card_id: "b1".into(),
                task_key: "LOCA-1".into(),
                project_id: "p1".into(),
                project_name: "localLLM".into(),
                branch: None,
                isolated_worktree: false,
                priority: "normal".into(),
                title: "Status update".into(),
                subtitle: "Hy4.1".into(),
                created_at: 1,
                session_id: None,
                worktree_id: None,
                worktree_root: dir.path(),
                data_dir: dir.path(),
                base_sha: None,
                cli_version: "1.0.129",
                raw_diff: "",
                critic_badge: None,
                raw_log_ref: None,
            },
            &synth,
        );
        assert!(!used_rescue);
        assert_eq!(card.kind, "briefing");
        let full = card.hydrated.full_report_md.as_deref().unwrap();
        assert!(full.contains("## 一、当前主线"));
        assert!(!full.contains("orca-card"));
        let rr = card.hydrated.risk_radar.as_ref().unwrap();
        assert_eq!(rr.level, "low");
        assert_eq!(rr.score, 7);

        let mut fork_card = card.clone();
        fork_card.kind = "decision_fork".into();
        fork_card.capsule = WorkerCardCapsule::DecisionFork {
            anchor: "report.md:88".into(),
            discovery: "v2 drifted on punctuation".into(),
            options: vec![DecisionForkOption {
                title: "机械校准v2".into(),
                recommended: true,
                gets: "fast".into(),
                trade_off: "not 100%".into(),
                risk: "low".into(),
                scope: "1-repo".into(),
                reversible: "yes".into(),
            }],
        };
        reclassify_card_to_briefing(&mut fork_card, None);
        assert_eq!(fork_card.kind, "briefing");
        match &fork_card.capsule {
            WorkerCardCapsule::Briefing {
                headline,
                suggested_next,
                ..
            } => {
                assert_eq!(headline, "v2 drifted on punctuation");
                assert_eq!(suggested_next, &vec!["机械校准v2".to_string()]);
            }
            other => panic!("expected Briefing, got {other:?}"),
        }
        assert!(fork_card.hydrated.full_report_md.is_some());
    }
}
