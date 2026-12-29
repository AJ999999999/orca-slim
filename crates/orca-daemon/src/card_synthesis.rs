//! Deterministic Infinitary-inspired Decision Card synthesizer.
//!
//! Compresses raw Copilot ACP journal events, git diff stats, Matzinger flags,
//! and visual-check artifacts into a scannable, structured Decision / Merge / Note card
//! with clean narrative fields, 7-axis risk profile, expandable verification rows,
//! explicit human obligations, and off-card forensic logs.

use crate::gate::MatzingerReport;
use crate::run::{MilestoneCompressor, RawToolEvent};
use crate::store::CompressedMilestone;
use orca_protocol::JournalEventRecord;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangedFileStat {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerificationRow {
    pub command: String,
    pub label: String,
    pub passed: bool,
    pub summary: String,
    pub output_excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VisualProofItem {
    pub label: String,
    pub rel_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionChoice {
    pub id: String,
    pub label: String,
    pub summary: String,
    pub gets: String,
    pub gives_up: String,
    pub recommended: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RiskAxis {
    pub id: String,
    pub label: String,
    pub rating: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TimeBreakdown {
    pub working_sec: u64,
    pub checks_sec: u64,
    pub waiting_sec: u64,
    pub total_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CardStory {
    pub why: String,
    pub what_changed: Vec<String>,
    pub not_checked: Vec<String>,
    pub obligations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SynthesizedCard {
    pub archetype: String,
    pub story: CardStory,
    pub risk_profile: Vec<RiskAxis>,
    pub verification_rows: Vec<VerificationRow>,
    pub visual_proof: Vec<VisualProofItem>,
    pub choices: Vec<DecisionChoice>,
    pub changed_file_stats: Vec<ChangedFileStat>,
    pub time_breakdown: TimeBreakdown,
    pub done_line: String,
    pub proof_line: String,
    pub unproven: Vec<String>,
    pub silent_decisions: Vec<String>,
    pub final_report: String,
    pub raw_log: String,
    pub milestones: Vec<CompressedMilestone>,
}

pub const SUMMARY_CONTRACT_FOOTER: &str = "\n\n---\nWhen finished, end your final response concisely with:\n- Why: <one sentence rationale>\n- Changed: <comma-separated file paths, or 'none'>\n- Proof: <exact verification command(s) + result>\n- Unproven: <gaps not checked, or 'none'>\n- Silent decisions: <assumptions made, or 'none'>\n- Needs you: <manual steps or numbered decision options with (default), or 'none'>\nOptionally append a compact ```orca-card JSON micro-capsule matching merge_lite | decision_fork | benchmark_perf | visual_ui | outbox_action.";

/// Harmony-style canonical footer embedding the compact TypeScript `namespace orca_card` contract
/// from `orca-protocol` (~140 tokens vs. verbose JSON Schema).
pub fn summary_contract_footer() -> String {
    format!(
        "\n\n---\nWhen finished, end with a concise summary and one fenced ```orca-card JSON capsule matching:\n```ts\n{}\n```",
        orca_protocol::render_capsule_ts_contract()
    )
}

const MAX_RAW_LOG_BYTES: usize = 24_576;
const MAX_FINAL_REPORT_BYTES: usize = 8_192;

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated]", &s[..end])
}

/// Strip `<final_answer>...</final_answer>` subagent wrapper blocks completely.
pub fn strip_xml_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<final_answer>") {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + "<final_answer>".len()..];
        if let Some(end) = after_start.find("</final_answer>") {
            rest = &after_start[end + "</final_answer>".len()..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.replace("</final_answer>", "").trim().to_string()
}

fn is_narration_only(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    let short_en_prefixes = [
        "i'll start by",
        "i will start by",
        "let me ",
        "i found the ",
        "the static screenshots look",
        "now implementing",
        "now let me",
        "starting by ",
        "checking ",
        "reading ",
    ];
    let zh_narration = [
        "末将领命",
        "先察",
        "现重跑",
        "正在查看",
        "正在检查",
    ];
    if t.chars().count() < 260 {
        if short_en_prefixes.iter().any(|p| lower.starts_with(p)) {
            return true;
        }
        if zh_narration.iter().any(|p| t.starts_with(p)) {
            return true;
        }
    }
    false
}

fn normalize_dedup_key(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_markdown_decor(s: &str) -> String {
    s.replace("**", "")
        .replace('`', "")
        .trim()
        .trim_end_matches(['。', '.'])
        .trim()
        .to_string()
}

fn is_mutation_tool_name(name: &str, kind: &str) -> bool {
    let kl = kind.to_ascii_lowercase();
    if kl == "edit" || kl == "write" || kl == "modify" {
        return true;
    }
    let nl = name.to_ascii_lowercase();
    [
        "edit",
        "write",
        "create",
        "apply_patch",
        "patch",
        "replace",
        "update_file",
    ]
    .iter()
    .any(|tok| nl == *tok || nl.contains(&format!("{tok}_")) || nl.contains(&format!("_{tok}")))
}

fn is_execute_tool(name: &str, kind: &str) -> bool {
    let kl = kind.to_ascii_lowercase();
    if kl == "execute" {
        return true;
    }
    let nl = name.to_ascii_lowercase();
    nl.contains("powershell")
        || nl.contains("bash")
        || nl.contains("shell")
        || nl.starts_with("run ")
        || nl.contains("build")
        || nl.contains("test")
        || nl.contains("visual")
        || nl.contains("verify")
}

fn is_verify_command(cmd: &str) -> bool {
    let c = cmd.to_ascii_lowercase();
    [
        "build",
        "test",
        "check",
        "lint",
        "tsc",
        "vitest",
        "jest",
        "pytest",
        "cargo",
        "dotnet",
        "visual-check",
        "guardrails",
        "verify",
    ]
    .iter()
    .any(|k| c.contains(k))
}

fn extract_shell_command_from_input(input: &serde_json::Value) -> Option<String> {
    if let Some(s) = input.get("command").and_then(|v| v.as_str()) {
        return Some(s.trim().to_string());
    }
    if let Some(s) = input.get("cmd").and_then(|v| v.as_str()) {
        return Some(s.trim().to_string());
    }
    if let Some(s) = input.as_str() {
        let trimmed = s.trim();
        if let Some(pos) = trimmed.find("'command': '") {
            let rest = &trimmed[pos + "'command': '".len()..];
            if let Some(end) = rest.find('\'') {
                return Some(rest[..end].to_string());
            }
        }
        if let Some(pos) = trimmed.find("\"command\": \"") {
            let rest = &trimmed[pos + "\"command\": \"".len()..];
            if let Some(end) = rest.find('"') {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
}

fn friendly_check_label(cmd: &str) -> String {
    let lower = cmd.to_ascii_lowercase();
    if lower.contains("visual-check") {
        return "Visual & Token Audit".into();
    }
    if lower.contains("guardrails") {
        return "Repo Guardrails".into();
    }
    if lower.contains("run build") || lower.contains("vite build") || lower.contains("tsc") {
        return "Frontend Build".into();
    }
    if lower.contains("cargo test") {
        return "Rust Tests".into();
    }
    if lower.contains("cargo build") || lower.contains("cargo check") {
        return "Rust Build".into();
    }
    if lower.contains("dotnet test") {
        return ".NET Tests".into();
    }
    if lower.contains("pytest") || lower.contains("unittest") {
        return "Python Tests".into();
    }
    if lower.contains("test") {
        return "Unit Tests".into();
    }
    truncate_chars(cmd, 36)
}

/// Extract structured `Key: value` fields from English or Chinese summary reports.
/// Handles multiple inline tags on the same line (e.g. `Proof: ... Unproven: ... Silent decisions: ...`).
fn extract_labeled_fields(text: &str) -> (
    Option<String>, // why
    Vec<String>,    // changed paths
    Option<String>, // proof
    Vec<String>,    // unproven
    Vec<String>,    // silent decisions
    Vec<String>,    // obligations / needs you
) {
    let mut why: Option<String> = None;
    let mut changed: Vec<String> = Vec::new();
    let mut proof: Option<String> = None;
    let mut unproven: Vec<String> = Vec::new();
    let mut silent: Vec<String> = Vec::new();
    let mut obligations: Vec<String> = Vec::new();

    // Split inline tags onto separate virtual lines so `Proof: x Unproven: y Silent decisions: z` parses cleanly.
    let mut normalized = text.to_string();
    for tag in [
        "Why:",
        "Changed:",
        "Proof:",
        "Unproven:",
        "Silent decisions:",
        "Silent Decisions:",
        "Still blocked:",
        "Needs you:",
        "After merging:",
        "After merging, you need to:",
        "原因：",
        "改动：",
        "验证：",
        "未验证：",
        "静默决策：",
        "待主公：",
    ] {
        normalized = normalized.replace(&format!(" {tag}"), &format!("\n{tag}"));
        normalized = normalized.replace(&format!(". {tag}"), &format!(".\n{tag}"));
        normalized = normalized.replace(&format!("。{tag}"), &format!("。\n{tag}"));
    }

    let push_split = |target: &mut Vec<String>, val: &str, dedup_ob: bool| {
        let clean = val.trim().trim_end_matches(['。', '.']).trim();
        if clean.is_empty() || clean.eq_ignore_ascii_case("none") || clean == "无" {
            return;
        }
        for part in clean.split([';', '；']) {
            let p = strip_markdown_decor(part);
            if !p.is_empty() && !p.eq_ignore_ascii_case("none") {
                let trunc = truncate_chars(&p, 160);
                if dedup_ob {
                    push_obligation_dedup(target, trunc);
                } else if !target.contains(&trunc) {
                    target.push(trunc);
                }
            }
        }
    };

    for raw_line in normalized.lines() {
        let line = raw_line
            .trim()
            .trim_start_matches(['-', '*', '•'])
            .trim();
        let line_plain = line.replace("**", "");
        let lower = line_plain.to_ascii_lowercase();

        if let Some(val) = strip_prefix_ci(&line_plain, &["why:", "原因:", "原因："]) {
            if why.is_none() && !val.is_empty() && !val.eq_ignore_ascii_case("none") {
                why = Some(truncate_chars(&strip_markdown_decor(val), 180));
            }
        } else if let Some(val) = strip_prefix_ci(&line_plain, &["changed:", "改动:", "改动："]) {
            if !val.eq_ignore_ascii_case("none") && val != "无" {
                for tok in val.split([',', '，', '、']) {
                    let clean = tok
                        .trim()
                        .trim_matches(['`', '"', '\'', '。', '.'])
                        .replace('\\', "/");
                    if clean.contains('/') || clean.contains('.') {
                        if !changed.contains(&clean) {
                            changed.push(clean);
                        }
                    }
                }
            }
        } else if let Some(val) = strip_prefix_ci(&line_plain, &["proof:", "验证:", "验证："]) {
            if !val.is_empty() && !val.eq_ignore_ascii_case("none") {
                let cleaned = truncate_chars(&strip_markdown_decor(val), 200);
                proof = Some(match proof {
                    Some(existing) if existing.len() >= cleaned.len() => existing,
                    _ => cleaned,
                });
            }
        } else if let Some(val) =
            strip_prefix_ci(&line_plain, &["unproven:", "未验证:", "未验证："])
        {
            push_split(&mut unproven, val, false);
        } else if let Some(val) = strip_prefix_ci(
            &line_plain,
            &[
                "silent decisions:",
                "silent decision:",
                "静默决策:",
                "静默决策：",
            ],
        ) {
            push_split(&mut silent, val, false);
        } else if let Some(val) = strip_prefix_ci(
            &line_plain,
            &[
                "still blocked:",
                "needs you:",
                "after merging:",
                "after merging, you need to:",
                "待主公:",
                "待主公：",
            ],
        ) {
            push_split(&mut obligations, val, true);
        } else if (line_plain.contains("不知主公可准许") || line_plain.contains("待主公准许"))
            && !lower.contains("出兵")
        {
            if let Some(pos) = line_plain.rfind("未将不敢擅专") {
                push_split(&mut obligations, &line_plain[pos..], true);
            } else {
                push_split(&mut obligations, &line_plain, true);
            }
        }
    }

    (why, changed, proof, unproven, silent, obligations)
}

fn obligation_tokens(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let lower = text.to_ascii_lowercase();
    let mut cur = String::new();
    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            cur.push(ch);
        } else {
            if cur.len() >= 3 {
                out.insert(cur.clone());
            }
            cur.clear();
        }
    }
    if cur.len() >= 3 {
        out.insert(cur);
    }
    let cjk: Vec<char> = text
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .collect();
    for w in cjk.windows(2) {
        out.insert(w.iter().collect());
    }
    out
}

fn is_overlapping_obligation(existing: &str, candidate: &str) -> bool {
    let e_lower = existing.to_ascii_lowercase();
    let c_lower = candidate.to_ascii_lowercase();
    if e_lower.contains(&c_lower) || c_lower.contains(&e_lower) {
        return true;
    }
    for marker in ["verify-bots", "artifacts/visual-check"] {
        if e_lower.contains(marker) && c_lower.contains(marker) {
            return true;
        }
    }
    let ta = obligation_tokens(existing);
    let tb = obligation_tokens(candidate);
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let shared = ta.intersection(&tb).count();
    let denom = ta.len().min(tb.len());
    denom > 0 && shared * 100 >= denom * 45
}

fn push_obligation_dedup(target: &mut Vec<String>, candidate: String) {
    if candidate.is_empty() || candidate.eq_ignore_ascii_case("none") {
        return;
    }
    for existing in target.iter_mut() {
        if is_overlapping_obligation(existing, &candidate) {
            if existing.starts_with("末将不敢擅专") && !candidate.starts_with("末将不敢擅专") {
                *existing = candidate;
            }
            return;
        }
    }
    target.push(candidate);
}

fn strip_prefix_ci<'a>(line: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let lower = line.to_ascii_lowercase();
    for p in prefixes {
        let pl = p.to_ascii_lowercase();
        if lower.starts_with(&pl) && line.len() >= p.len() {
            return Some(line[p.len()..].trim());
        }
    }
    None
}

fn extract_bullets(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
        {
            let plain = rest.replace("**", "");
            if strip_prefix_ci(
                &plain,
                &[
                    "why:",
                    "changed:",
                    "proof:",
                    "unproven:",
                    "silent decisions:",
                    "still blocked:",
                    "needs you:",
                    "after merging:",
                ],
            )
            .is_some()
            {
                continue;
            }
            let cleaned = truncate_chars(&strip_markdown_decor(rest), 180);
            if !cleaned.is_empty() && !out.contains(&cleaned) {
                out.push(cleaned);
            }
        }
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// Parse numbered decision questions/options (`1. ...`, `2. ...`, `3. ...`) when asking user.
fn extract_decision_choices(text: &str) -> Vec<DecisionChoice> {
    let mut choices = Vec::new();
    let mut in_fence = false;
    let mut is_question_ctx = text.contains('？')
        || text.contains("准许出兵")
        || text.contains("Options:")
        || text.contains("Decision:")
        || text.contains("确认以下")
        || text.contains("Which option");

    if !is_question_ctx {
        // Also check if numbered items explicitly contain `(默认)` / `(default)` / `(recommended)`.
        let lower = text.to_ascii_lowercase();
        if lower.contains("默认") || lower.contains("(default)") || lower.contains("(recommended)") {
            is_question_ctx = true;
        }
    }
    if !is_question_ctx {
        return choices;
    }

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let Some((num_part, body_part)) = trimmed.split_once(". ") else {
            continue;
        };
        if num_part.is_empty() || !num_part.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let body = body_part.trim();
        if body.len() < 8 {
            continue;
        }
        let body_plain = body.replace("**", "");
        let lower = body_plain.to_ascii_lowercase();
        let is_default = body_plain.contains("默认") || lower.contains("default");
        let recommended = body_plain.contains("推荐") || lower.contains("recommended") || is_default;

        let (label, summary) = if let Some((k, v)) = body_plain
            .split_once('：')
            .or_else(|| body_plain.split_once(": "))
        {
            (
                truncate_chars(k.trim(), 48),
                truncate_chars(strip_markdown_decor(v).as_str(), 150),
            )
        } else {
            (
                truncate_chars(strip_markdown_decor(&body_plain).as_str(), 48),
                truncate_chars(strip_markdown_decor(&body_plain).as_str(), 150),
            )
        };

        let (gets, gives_up) = if is_default {
            (
                "Matches the worker's safest proposed scope with zero extra rework.".to_string(),
                "Skips broader redesign unless you reply with an override.".to_string(),
            )
        } else {
            (
                "Follows this explicit option in the next worker round.".to_string(),
                "Confirm trade-offs before dispatching if this alters scope.".to_string(),
            )
        };

        choices.push(DecisionChoice {
            id: format!("opt-{num_part}"),
            label,
            summary,
            gets,
            gives_up,
            recommended,
            is_default,
        });
        if choices.len() >= 4 {
            break;
        }
    }
    choices
}

fn parse_git_numstat(numstat: &str) -> Vec<ChangedFileStat> {
    let mut stats = Vec::new();
    for line in numstat.lines() {
        let mut parts = line.split('\t');
        let Some(add_s) = parts.next() else { continue };
        let Some(rem_s) = parts.next() else { continue };
        let Some(path_s) = parts.next() else { continue };
        let added = add_s.trim().parse::<usize>().unwrap_or(0);
        let removed = rem_s.trim().parse::<usize>().unwrap_or(0);
        let path = path_s.trim().replace('\\', "/");
        if !path.is_empty() {
            stats.push(ChangedFileStat {
                path,
                added,
                removed,
            });
        }
    }
    stats
}

fn extract_verification_rows_from_report(text: &str) -> Vec<VerificationRow> {
    let mut rows = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        let lower = trimmed.to_ascii_lowercase();
        let is_cmd_head = (trimmed.starts_with("**`") || trimmed.starts_with('`'))
            && is_verify_command(trimmed)
            && (lower.contains("exit 0") || lower.contains("exit 1") || lower.contains("pass") || lower.contains("fail"));
        if is_cmd_head {
            let cmd = trimmed
                .split('`')
                .nth(1)
                .unwrap_or(trimmed)
                .trim()
                .to_string();
            let passed = !lower.contains("exit 1") && !lower.contains("failed");
            let mut excerpt_lines = Vec::new();
            let mut j = i + 1;
            if j < lines.len() && lines[j].trim().starts_with("```") {
                j += 1;
                while j < lines.len() && !lines[j].trim().starts_with("```") {
                    excerpt_lines.push(lines[j]);
                    j += 1;
                }
                i = j;
            }
            let excerpt = excerpt_lines.join("\n").trim().to_string();
            let summary = if let Some(pass_line) = excerpt_lines
                .iter()
                .rev()
                .find(|l| l.contains("PASS") || l.contains("built in") || l.contains("passed"))
            {
                truncate_chars(pass_line.trim(), 90)
            } else if passed {
                "exit 0".into()
            } else {
                "failed".into()
            };
            rows.push(VerificationRow {
                label: friendly_check_label(&cmd),
                command: cmd,
                passed,
                summary,
                output_excerpt: truncate_utf8_bytes(&excerpt, 1_600),
            });
        }
        i += 1;
    }
    rows
}

fn discover_visual_proof(
    worktree_path: &Path,
    report_text: &str,
    run_start_ms: Option<i64>,
) -> Vec<VisualProofItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    // 1. Paths explicitly mentioned in the report (e.g. `artifacts/visual-check/foo.png`).
    for token in report_text.split(|c: char| {
        c.is_whitespace() || matches!(c, '`' | '\'' | '"' | '(' | ')' | '[' | ']' | ',' | ';' | '、')
    }) {
        let norm = token.trim().replace('\\', "/");
        let lower = norm.to_ascii_lowercase();
        if !(lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".webp")) {
            continue;
        }
        if norm.contains("..") || norm.contains(':') {
            continue;
        }
        let candidate = worktree_path.join(&norm);
        if candidate.is_file() && seen.insert(lower) {
            let label = Path::new(&norm)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("screenshot")
                .to_string();
            items.push(VisualProofItem {
                label,
                rel_path: norm,
            });
            if items.len() >= 4 {
                return items;
            }
        }
    }

    // 2. Auto-discover recent screenshots under artifacts/visual-check/ if report mentions visual-check.
    if items.is_empty() && report_text.to_ascii_lowercase().contains("visual-check") {
        let vc_dir = worktree_path.join("artifacts").join("visual-check");
        if let Ok(entries) = std::fs::read_dir(&vc_dir) {
            let mut candidates: Vec<(std::time::SystemTime, String, String)> = Vec::new();
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext != "png" && ext != "jpg" && ext != "webp" {
                    continue;
                }
                let fname = match p.file_name().and_then(|s| s.to_str()) {
                    Some(n) => n.to_string(),
                    None => continue,
                };
                if let Ok(meta) = entry.metadata() {
                    if let Ok(mtime) = meta.modified() {
                        if let Some(start_ms) = run_start_ms {
                            if let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH) {
                                // Allow 60s skew before session start.
                                if (dur.as_millis() as i64) + 60_000 < start_ms {
                                    continue;
                                }
                            }
                        }
                        let label = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&fname)
                            .to_string();
                        candidates.push((mtime, label, format!("artifacts/visual-check/{fname}")));
                    }
                }
            }
            candidates.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, label, rel_path) in candidates.into_iter().take(4) {
                items.push(VisualProofItem { label, rel_path });
            }
        }
    }

    items
}

pub fn compute_risk_profile(
    file_stats: &[ChangedFileStat],
    verification_rows: &[VerificationRow],
    matzinger: &MatzingerReport,
    kripke: &str,
    unproven: &[String],
) -> Vec<RiskAxis> {
    let file_count = file_stats.len();
    let total_lines: usize = file_stats.iter().map(|s| s.added + s.removed).sum();
    let paths_lower: Vec<String> = file_stats.iter().map(|s| s.path.to_ascii_lowercase()).collect();

    // 1. Blast radius
    let (blast_rating, blast_reason) = if file_count >= 6 || total_lines >= 600 {
        (
            "high",
            format!("{file_count} files touched ({total_lines} lines changed) across multiple areas."),
        )
    } else if file_count >= 3 || total_lines >= 150 {
        (
            "medium",
            format!("{file_count} files touched ({total_lines} lines changed)."),
        )
    } else if file_count == 0 {
        ("low", "Read-only session; no repository files modified.".into())
    } else {
        (
            "low",
            format!("Scoped to {file_count} file(s) ({total_lines} lines changed)."),
        )
    };

    // 2. Behavior
    let touches_core = paths_lower
        .iter()
        .any(|p| p.contains("crates/") || p.contains("src/stores/") || p.contains("dispatch.rs"));
    let (beh_rating, beh_reason) = if !matzinger.danger_flags.is_empty() {
        (
            "high",
            format!("Matzinger flagged: {}.", matzinger.danger_flags.join(", ")),
        )
    } else if touches_core && total_lines >= 120 {
        ("medium", "Core runtime or state-store logic modified.".into())
    } else if file_count == 0 {
        ("low", "No behavioral change to code.".into())
    } else {
        ("low", "Localized change with no guard flags raised.".into())
    };

    // 3. Undo
    let touches_db = paths_lower
        .iter()
        .any(|p| p.contains("migration") || p.contains("schema") || p.ends_with(".sql"));
    let (undo_rating, undo_reason) = if touches_db {
        ("high", "Schema or migration changes require explicit rollback.".into())
    } else if file_count == 0 {
        ("low", "Nothing to revert.".into())
    } else {
        ("low", "Cleanly reversible with a single git revert.".into())
    };

    // 4. Evidence
    let passed_checks = verification_rows.iter().filter(|r| r.passed).count();
    let failed_checks = verification_rows.iter().filter(|r| !r.passed).count();
    let has_real_unproven = unproven
        .iter()
        .any(|u| !u.trim().is_empty() && !u.eq_ignore_ascii_case("none"));
    let (ev_rating, ev_reason) = if kripke != "true" || failed_checks > 0 {
        (
            "high",
            format!("Gate state is {kripke} ({failed_checks} failed check(s))."),
        )
    } else if passed_checks == 0 && file_count > 0 {
        ("high", "Code modified without a recorded passing build/test.".into())
    } else if has_real_unproven {
        (
            "medium",
            format!("{passed_checks} check(s) passed, with explicit unproven gap(s) noted."),
        )
    } else {
        ("low", format!("{passed_checks} check(s) passed with no gaps flagged."))
    };

    // 5. Sensitivity
    let touches_sensitive = paths_lower.iter().any(|p| {
        p.contains("auth")
            || p.contains("secret")
            || p.contains("token")
            || p.contains("crypto")
            || p.contains("hook_guard")
            || p.contains("gate.rs")
            || p.contains("permission")
    });
    let (sens_rating, sens_reason) = if touches_sensitive {
        (
            "high",
            "Touches auth, guard, permission, or security-sensitive code.".into(),
        )
    } else {
        ("low", "No auth, crypto, or security-boundary files touched.".into())
    };

    // 6. Novelty
    let (nov_rating, nov_reason) = if paths_lower.iter().any(|p| p.ends_with(".toml") && p.contains("bot")) {
        ("medium", "Updates declarative bot configuration.".into())
    } else if total_lines >= 350 {
        ("medium", "Substantial new UI or logic added in one run.".into())
    } else {
        ("low", "Follows existing repository patterns and tokens.".into())
    };

    // 7. Dependencies
    let touches_deps = paths_lower.iter().any(|p| {
        p.ends_with("package.json")
            || p.ends_with("package-lock.json")
            || p.ends_with("cargo.toml")
            || p.ends_with("cargo.lock")
            || p.ends_with("pyproject.toml")
    });
    let (dep_rating, dep_reason) = if touches_deps {
        ("medium", "Package or crate manifest modified.".into())
    } else {
        ("low", "No new external dependencies introduced.".into())
    };

    vec![
        RiskAxis {
            id: "blast_radius".into(),
            label: "Blast radius".into(),
            rating: blast_rating.into(),
            reason: blast_reason,
        },
        RiskAxis {
            id: "behavior".into(),
            label: "Behavior".into(),
            rating: beh_rating.into(),
            reason: beh_reason,
        },
        RiskAxis {
            id: "undo".into(),
            label: "Undo".into(),
            rating: undo_rating.into(),
            reason: undo_reason,
        },
        RiskAxis {
            id: "evidence".into(),
            label: "Evidence".into(),
            rating: ev_rating.into(),
            reason: ev_reason,
        },
        RiskAxis {
            id: "sensitivity".into(),
            label: "Sensitivity".into(),
            rating: sens_rating.into(),
            reason: sens_reason,
        },
        RiskAxis {
            id: "novelty".into(),
            label: "Novelty".into(),
            rating: nov_rating.into(),
            reason: nov_reason,
        },
        RiskAxis {
            id: "dependencies".into(),
            label: "Dependencies".into(),
            rating: dep_rating.into(),
            reason: dep_reason,
        },
    ]
}

fn extract_first_substantive_sentence(text: &str) -> String {
    for raw in text.lines() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with("```") || t.starts_with('#') || t.starts_with("http") {
            continue;
        }
        let plain = strip_markdown_decor(t.trim_start_matches(['-', '*', '•']).trim());
        if plain.is_empty() || is_narration_only(&plain) {
            continue;
        }
        return truncate_chars(&plain, 170);
    }
    String::new()
}

const MAX_SYNTHETIC_UNTRACKED_DIFF_BYTES: usize = 256 * 1024;
const MAX_TOTAL_DIFF_BYTES: usize = 512 * 1024;

/// Collects both tracked diff (`git diff <base>` or `git diff`) and untracked non-ignored files
/// inside `worktree_path`, returning `(unified_diff, changed_file_stats)`.
pub fn collect_worktree_diff_and_stats(
    worktree_path: &Path,
    base_sha: Option<&str>,
) -> (String, Vec<ChangedFileStat>) {
    let (mut diff, numstat) = match base_sha {
        Some(base) => (
            orca_workspace::git_ops::run_git(worktree_path, &["diff", "--no-color", base])
                .unwrap_or_default(),
            orca_workspace::git_ops::run_git(worktree_path, &["diff", "--numstat", base])
                .unwrap_or_default(),
        ),
        None => (
            orca_workspace::git_ops::run_git(worktree_path, &["diff", "--no-color"])
                .unwrap_or_default(),
            orca_workspace::git_ops::run_git(worktree_path, &["diff", "--numstat"])
                .unwrap_or_default(),
        ),
    };

    let mut stats = parse_git_numstat(&numstat);
    let mut seen: HashSet<String> = stats
        .iter()
        .map(|s| s.path.to_ascii_lowercase())
        .collect();

    if let Ok(untracked_out) =
        orca_workspace::git_ops::run_git(worktree_path, &["ls-files", "--others", "--exclude-standard"])
    {
        for raw in untracked_out.lines() {
            let rel = raw.trim().replace('\\', "/");
            if rel.is_empty()
                || rel.starts_with("artifacts/visual-check/")
                || !seen.insert(rel.to_ascii_lowercase())
            {
                continue;
            }
            let full = worktree_path.join(&rel);
            let Ok(meta) = std::fs::metadata(&full) else { continue };
            if !meta.is_file() || meta.len() > MAX_SYNTHETIC_UNTRACKED_DIFF_BYTES as u64 {
                continue;
            }
            let Ok(bytes) = std::fs::read(&full) else { continue };
            if bytes.contains(&0) {
                continue;
            }
            let Ok(text) = std::str::from_utf8(&bytes) else { continue };
            let line_count = text.lines().count().max(1);
            stats.push(ChangedFileStat {
                path: rel.clone(),
                added: line_count,
                removed: 0,
            });
            if diff.len() < MAX_TOTAL_DIFF_BYTES {
                if !diff.is_empty() && !diff.ends_with('\n') {
                    diff.push('\n');
                }
                diff.push_str(&format!(
                    "diff --git a/{rel} b/{rel}\nnew file mode 100644\n--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,{line_count} @@\n"
                ));
                for line in text.lines() {
                    if diff.len() >= MAX_TOTAL_DIFF_BYTES {
                        break;
                    }
                    diff.push('+');
                    diff.push_str(line);
                    diff.push('\n');
                }
            }
        }
    }

    (diff, stats)
}

/// Main deterministic synthesis entry point used by both live dispatch and `v2.cards.resynthesize`.
#[allow(clippy::too_many_arguments)] // https://doc.rust-lang.org/clippy/
pub fn synthesize_card_from_run(
    goal: &str,
    events: &[JournalEventRecord],
    worktree_path: &Path,
    dispatch_mode: &str,
    executor_label: &str,
    reviewer_label: &str,
    matzinger: &MatzingerReport,
    prompt_err: Option<&str>,
    base_sha: Option<&str>,
) -> SynthesizedCard {
    let mut comp = MilestoneCompressor::new();
    let mut segments: Vec<String> = Vec::new();
    let mut current_seg = String::new();
    let mut seen_seg_keys: HashSet<String> = HashSet::new();

    let mut had_mutation_tool = false;
    let mut observed_verify_rows: Vec<VerificationRow> = Vec::new();
    let mut seen_verify_cmds: HashSet<String> = HashSet::new();

    // Time breakdown tracking from real journal timestamps.
    let run_start_ms = events.first().map(|e| e.created_at);
    let run_end_ms = events.last().map(|e| e.created_at);
    let mut waiting_ms: i64 = 0;
    let mut checks_ms: i64 = 0;
    let mut wait_started: Option<i64> = None;
    let mut pending_check_start: Option<i64> = None;

    let flush_seg = |seg: &mut String, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        let cleaned = strip_xml_blocks(seg);
        seg.clear();
        if cleaned.is_empty() {
            return;
        }
        let key = normalize_dedup_key(&cleaned);
        if seen.insert(key) {
            out.push(cleaned);
        }
    };

    for ev in events {
        // Harmony 3-channel guard: internal reasoning never enters synthesized Flow Cards.
        if ev.channel == orca_protocol::OrcaChannel::Analysis {
            continue;
        }
        match ev.event_type.as_str() {
            "user.prompt" => {
                flush_seg(&mut current_seg, &mut segments, &mut seen_seg_keys);
            }
            "user.reply" => {
                if let Some(ws) = wait_started.take() {
                    waiting_ms += (ev.created_at - ws).max(0);
                }
            }
            "acp.event" => {
                let ty = ev
                    .payload
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match ty {
                    "request_prompt" => {
                        if wait_started.is_none() {
                            wait_started = Some(ev.created_at);
                        }
                    }
                    "text_delta" | "message" => {
                        if let Some(t) = ev.payload.get("text").and_then(|v| v.as_str()) {
                            let t_trim = t.trim();
                            if !t_trim.is_empty() {
                                let cur_trim = current_seg.trim();
                                let is_dup_block = t_trim.len() >= 24
                                    && (cur_trim == t_trim || cur_trim.ends_with(t_trim));
                                if !is_dup_block {
                                    current_seg.push_str(t);
                                }
                            }
                        }
                    }
                    "tool_update" => {
                        flush_seg(&mut current_seg, &mut segments, &mut seen_seg_keys);
                        let name = ev
                            .payload
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let kind = ev
                            .payload
                            .get("kind")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let status = ev
                            .payload
                            .get("status")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");

                        if is_mutation_tool_name(name, kind) {
                            had_mutation_tool = true;
                            comp.push(RawToolEvent::FileEdit {
                                path: name.to_string(),
                                lines_added: 0,
                                lines_removed: 0,
                            });
                        } else if kind.eq_ignore_ascii_case("read")
                            || name.to_ascii_lowercase().contains("read")
                            || name.to_ascii_lowercase().contains("view")
                            || name.to_ascii_lowercase().contains("search")
                            || name.to_ascii_lowercase().contains("grep")
                            || name.to_ascii_lowercase().contains("glob")
                        {
                            comp.push(RawToolEvent::ReadExplore {
                                tool: name.to_string(),
                                target: name.to_string(),
                                duration_ms: 0,
                            });
                        }

                        if is_execute_tool(name, kind) && status.eq_ignore_ascii_case("running") {
                            let cmd = ev
                                .payload
                                .get("input")
                                .and_then(extract_shell_command_from_input)
                                .unwrap_or_else(|| name.to_string());
                            if is_verify_command(&cmd) {
                                pending_check_start = Some(ev.created_at);
                                let key = cmd.to_ascii_lowercase();
                                if seen_verify_cmds.insert(key) {
                                    observed_verify_rows.push(VerificationRow {
                                        label: friendly_check_label(&cmd),
                                        command: truncate_chars(&cmd, 120),
                                        passed: true,
                                        summary: "ran".into(),
                                        output_excerpt: String::new(),
                                    });
                                }
                            }
                        } else if status.eq_ignore_ascii_case("completed") {
                            if let Some(cs) = pending_check_start.take() {
                                checks_ms += (ev.created_at - cs).max(0);
                            }
                        } else if status.eq_ignore_ascii_case("failed")
                            || status.eq_ignore_ascii_case("error")
                        {
                            if let Some(cs) = pending_check_start.take() {
                                checks_ms += (ev.created_at - cs).max(0);
                            }
                            comp.push(RawToolEvent::CommandFailure {
                                command: name.to_string(),
                                error_summary: status.to_string(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    flush_seg(&mut current_seg, &mut segments, &mut seen_seg_keys);

    let raw_log = truncate_utf8_bytes(&segments.join("\n\n---\n\n"), MAX_RAW_LOG_BYTES);

    // Filter to substantive segments (skipping narration-only progress lines).
    let substantive: Vec<String> = segments
        .into_iter()
        .filter(|s| !is_narration_only(s))
        .collect();

    // Combine the last 2 substantive blocks when the final block is a stop-gate verification addendum
    // so both "what changed" and "proof output" are parsed accurately.
    let final_report_raw = match substantive.len() {
        0 => String::new(),
        1 => substantive[0].clone(),
        n => {
            let last = &substantive[n - 1];
            let prev = &substantive[n - 2];
            if (last.contains("停门已解") || last.to_ascii_lowercase().contains("exit 0"))
                && !prev.is_empty()
            {
                format!("{prev}\n\n{last}")
            } else {
                last.clone()
            }
        }
    };
    let final_report = truncate_utf8_bytes(&final_report_raw, MAX_FINAL_REPORT_BYTES);

    let (parsed_why, parsed_changed, parsed_proof, parsed_unproven, parsed_silent, parsed_obligations) =
        extract_labeled_fields(&final_report_raw);
    let mut what_changed = extract_bullets(&final_report_raw);
    let choices = extract_decision_choices(&final_report_raw);

    // Merge verification rows parsed from fenced command output with observed journal commands.
    let mut verification_rows = extract_verification_rows_from_report(&final_report_raw);
    let report_cmds: HashSet<String> = verification_rows
        .iter()
        .map(|r| r.command.to_ascii_lowercase())
        .collect();
    for obs in observed_verify_rows {
        let lower = obs.command.to_ascii_lowercase();
        if !report_cmds
            .iter()
            .any(|rc| rc.contains(&lower) || lower.contains(rc))
        {
            verification_rows.push(obs);
        }
    }

    // In an isolated worktree (base_sha is Some), diff against base_sha is strictly scoped to this run.
    // On legacy non-isolated worktrees, scope only when the session mutated or named files.
    let session_mutated = had_mutation_tool || !parsed_changed.is_empty();
    let changed_file_stats: Vec<ChangedFileStat> = if base_sha.is_some() {
        let (_diff, stats) = collect_worktree_diff_and_stats(worktree_path, base_sha);
        stats
    } else if session_mutated {
        let numstat = orca_workspace::git_ops::run_git(worktree_path, &["diff", "--numstat"])
            .unwrap_or_default();
        let all_stats = parse_git_numstat(&numstat);
        if !parsed_changed.is_empty() {
            let filtered: Vec<ChangedFileStat> = all_stats
                .iter()
                .filter(|s| {
                    let sl = s.path.to_ascii_lowercase();
                    parsed_changed
                        .iter()
                        .any(|pc| sl.ends_with(&pc.to_ascii_lowercase()) || pc.to_ascii_lowercase().ends_with(&sl))
                })
                .cloned()
                .collect();
            if filtered.is_empty() {
                all_stats
            } else {
                filtered
            }
        } else {
            all_stats
        }
    } else {
        Vec::new()
    };

    if what_changed.is_empty() && !changed_file_stats.is_empty() {
        for st in changed_file_stats.iter().take(5) {
            what_changed.push(format!("{} (+{} / -{})", st.path, st.added, st.removed));
        }
    }

    let visual_proof = discover_visual_proof(worktree_path, &final_report_raw, run_start_ms);

    let kripke = if prompt_err.is_some() {
        "false"
    } else if !matzinger.danger_flags.is_empty() {
        "ungrounded"
    } else {
        "true"
    };

    let mut unproven = parsed_unproven;
    if let Some(err) = prompt_err {
        unproven.push(truncate_chars(err, 120));
    } else if unproven.is_empty() && changed_file_stats.is_empty() && choices.is_empty() {
        unproven.push("Read-only run; no code diff produced".into());
    }

    let risk_profile = compute_risk_profile(
        &changed_file_stats,
        &verification_rows,
        matzinger,
        kripke,
        &unproven,
    );

    let total_sec = match (run_start_ms, run_end_ms) {
        (Some(s), Some(e)) if e > s => ((e - s) / 1000) as u64,
        _ => 0,
    };
    let checks_sec = (checks_ms.max(0) / 1000) as u64;
    let waiting_sec = (waiting_ms.max(0) / 1000) as u64;
    let working_sec = total_sec.saturating_sub(checks_sec + waiting_sec);
    let time_breakdown = TimeBreakdown {
        working_sec,
        checks_sec,
        waiting_sec,
        total_sec,
    };

    let archetype = if !choices.is_empty()
        || (dispatch_mode == "direct" && !session_mutated && final_report_raw.contains('？'))
    {
        "decision"
    } else if !changed_file_stats.is_empty() || dispatch_mode == "campaign_pilot" {
        "merge"
    } else {
        "note"
    }
    .to_string();

    let why = parsed_why
        .or_else(|| {
            if let Some(err) = prompt_err {
                Some(format!("Worker encountered an error: {}", truncate_chars(err, 140)))
            } else {
                let first = extract_first_substantive_sentence(&final_report_raw);
                if first.is_empty() {
                    Some(truncate_chars(goal, 160))
                } else {
                    Some(first)
                }
            }
        })
        .unwrap_or_else(|| truncate_chars(goal, 160));

    let done_line = if let Some(err) = prompt_err {
        truncate_chars(&format!("Worker error: {err}"), 160)
    } else if !what_changed.is_empty() && archetype == "merge" {
        truncate_chars(
            &format!(
                "{} file(s) updated: {}",
                changed_file_stats.len().max(1),
                what_changed[0]
            ),
            160,
        )
    } else if archetype == "decision" && !choices.is_empty() {
        truncate_chars(
            &format!("{} decision(s) waiting for your call before editing.", choices.len()),
            160,
        )
    } else {
        truncate_chars(&why, 160)
    };

    let proof_line = if let Some(p) = parsed_proof {
        p
    } else if !verification_rows.is_empty() {
        verification_rows
            .iter()
            .take(3)
            .map(|r| format!("{} {}", r.label, if r.passed { "✓" } else { "✕" }))
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        format!(
            "{executor_label} · {} file(s) · Reviewer: {reviewer_label}",
            changed_file_stats.len()
        )
    };

    SynthesizedCard {
        archetype,
        story: CardStory {
            why,
            what_changed,
            not_checked: unproven.clone(),
            obligations: parsed_obligations,
        },
        risk_profile,
        verification_rows,
        visual_proof,
        choices,
        changed_file_stats,
        time_breakdown,
        done_line,
        proof_line,
        unproven,
        silent_decisions: parsed_silent,
        final_report,
        raw_log,
        milestones: comp.to_compressed_cards(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(seq: i64, et: &str, payload: serde_json::Value, ts: i64) -> JournalEventRecord {
        let (channel, recipient, droppable_after_final) =
            orca_protocol::classify_journal_event(et, &payload);
        JournalEventRecord {
            seq,
            session_id: "s1".into(),
            epoch: 1,
            turn_id: None,
            event_type: et.into(),
            channel,
            recipient,
            droppable_after_final,
            payload,
            created_at: ts,
        }
    }

    fn empty_matzinger() -> MatzingerReport {
        MatzingerReport {
            kripke: crate::store::KripkeState::True,
            danger_flags: vec![],
            assertion_delta: 0,
            unauthorized_test_or_ci_edits: vec![],
            added_suppressions: vec![],
        }
    }

    #[test]
    fn strips_subagent_xml_narration_and_deduplicates_synced_turns() {
        let events = vec![
            ev(1, "acp.event", json!({"type": "text_delta", "text": "I'll start by reading DESIGN.md."}), 1_000),
            ev(2, "acp.event", json!({"type": "tool_update", "name": "view", "kind": "read", "status": "completed"}), 2_000),
            ev(3, "acp.event", json!({"type": "text_delta", "text": "<final_answer>\nD:/repo/a.tsx:1-20\n</final_answer>"}), 3_000),
            ev(4, "acp.event", json!({"type": "tool_update", "name": "edit", "kind": "edit", "status": "completed"}), 4_000),
            ev(5, "acp.event", json!({"type": "text_delta", "text": "Bot Studio updated:\n\n- **Skills**: multi-select dropdown\n- **SOUL**: full-screen editor modal\n\nChanged: `desktop/src/components/v2/BotStudioPanel.tsx`\nProof: `npm --prefix desktop run build` OK\nUnproven: Live daemon IPC\nSilent decisions: Kept 6-field grid"}), 5_000),
            ev(6, "user.prompt", json!({"text": "Stop gate"}), 6_000),
            ev(7, "acp.event", json!({"type": "text_delta", "text": "末将领命，现重跑构建与视觉检查自证。"}), 7_000),
            ev(8, "acp.event", json!({"type": "tool_update", "name": "Build", "kind": "execute", "status": "running", "input": {"command": "npm --prefix desktop run build"}}), 8_000),
            ev(9, "acp.event", json!({"type": "tool_update", "name": "Build", "kind": "execute", "status": "completed"}), 14_000),
            ev(10, "acp.event", json!({"type": "text_delta", "text": "停门已解，本轮实测输出如下：\n\n**`npm --prefix desktop run build`（exit 0）**\n```\n✓ built in 13.04s\n```\nStill blocked: 4 temp PNGs awaiting delete approval."}), 15_000),
            ev(11, "acp.event", json!({"type": "text_delta", "text": "停门已解，本轮实测输出如下：\n\n**`npm --prefix desktop run build`（exit 0）**\n```\n✓ built in 13.04s\n```\nStill blocked: 4 temp PNGs awaiting delete approval."}), 16_000),
        ];

        let dir = tempfile::tempdir().unwrap();
        let matz = empty_matzinger();
        let card = synthesize_card_from_run(
            "Update Bot Studio",
            &events,
            dir.path(),
            "direct",
            "Hy4.1",
            "DeepSeek",
            &matz,
            None,
            None,
        );

        assert!(!card.done_line.to_lowercase().contains("i'll start by"));
        assert!(!card.final_report.contains("<final_answer>"));
        assert_eq!(card.story.what_changed.len(), 2);
        assert_eq!(card.unproven, vec!["Live daemon IPC"]);
        assert_eq!(card.silent_decisions, vec!["Kept 6-field grid"]);
        assert_eq!(card.story.obligations, vec!["4 temp PNGs awaiting delete approval"]);
        assert_eq!(card.verification_rows.len(), 1);
        assert!(card.verification_rows[0].passed);
        assert_eq!(card.time_breakdown.checks_sec, 6);
    }

    #[test]
    fn parses_numbered_decision_choices_without_inheriting_unrelated_dirty_files() {
        let events = vec![
            ev(1, "acp.event", json!({"type": "tool_update", "name": "grep", "kind": "read", "status": "completed"}), 1_000),
            ev(2, "acp.event", json!({"type": "text_delta", "text": "先报军情：请确认以下方案：\n1. 模型覆盖：在 SettingsModal 新增路由选择（默认），不改动现有 UI？\n2. 技能目录：复用现有 skill.list（默认），不含草稿？\n不知主公可准许出兵？"}), 5_000),
        ];
        let dir = tempfile::tempdir().unwrap();
        let matz = empty_matzinger();
        let card = synthesize_card_from_run(
            "Where can I change model presets?",
            &events,
            dir.path(),
            "direct",
            "Hy4.1",
            "DeepSeek",
            &matz,
            None,
            None,
        );

        assert_eq!(card.archetype, "decision");
        assert!(card.changed_file_stats.is_empty());
        assert_eq!(card.choices.len(), 2);
        assert!(card.choices[0].is_default);
        assert!(card.choices[0].recommended);
    }

    #[test]
    fn risk_profile_escalates_on_sensitive_deps_and_missing_evidence() {
        let stats = vec![
            ChangedFileStat { path: "crates/orca-daemon/src/gate.rs".into(), added: 220, removed: 40 },
            ChangedFileStat { path: "desktop/package.json".into(), added: 2, removed: 1 },
            ChangedFileStat { path: "src/auth/login.ts".into(), added: 180, removed: 20 },
        ];
        let risks = compute_risk_profile(&stats, &[], &empty_matzinger(), "ungrounded", &["Missing tests".into()]);
        assert_eq!(risks.len(), 7);
        let find = |id: &str| risks.iter().find(|r| r.id == id).unwrap().rating.as_str();
        assert_eq!(find("sensitivity"), "high");
        assert_eq!(find("dependencies"), "medium");
        assert_eq!(find("evidence"), "high");
        assert_eq!(find("blast_radius"), "medium");
    }

    #[test]
    fn deduplicates_overlapping_cleanup_obligations() {
        let report = "末将不敢擅专：清理守卫拦截了 artifacts/visual-check/ 下 4 张临时验证图（已 gitignore）：verify-bots-dropdown-open.png、verify-bots-doc-modal.png。不知主公可准许删除？\nStill blocked: 4 张临时验证图待主公准许删除（artifacts/visual-check/verify-bots-*.png，已 gitignore）";
        let (_why, _chg, _proof, _unp, _sil, obs) = extract_labeled_fields(report);
        assert_eq!(obs.len(), 1, "overlapping cleanup obligations must collapse to 1: {obs:?}");
        assert!(!obs[0].starts_with("末将不敢擅专"), "should keep cleaner line: {:?}", obs[0]);
    }
}
