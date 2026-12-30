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

pub const SUMMARY_CONTRACT_FOOTER: &str = "\n\n---\nWhen finished, end your final response concisely with:\n- Why: <one sentence rationale>\n- Changed: <comma-separated file paths, or 'none'>\n- Proof: <exact verification command(s) + result>\n- Unproven: <gaps not checked, or 'none'>\n- Silent decisions: <assumptions made, or 'none'>\n- Needs you: <manual steps or numbered decision options with (default), or 'none'>\nOptionally append a compact ```orca-card JSON micro-capsule matching briefing | merge_lite | decision_fork | benchmark_perf | visual_ui | outbox_action.";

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

fn split_shell_subcommands(cmd: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = cmd.as_bytes();
    let mut start = 0;
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b';' {
            parts.push(&cmd[start..i]);
            i += 1;
            start = i;
            continue;
        }
        if b == b'&' && i + 1 < bytes.len() && bytes[i + 1] == b'&' {
            parts.push(&cmd[start..i]);
            i += 2;
            start = i;
            continue;
        }
        i += 1;
    }
    if start <= cmd.len() {
        parts.push(&cmd[start..]);
    }
    parts
}

fn strip_trailing_display_pipes(sub: &str) -> &str {
    let mut s = sub.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        if let Some(idx) = lower.rfind("| select-object") {
            s = s[..idx].trim();
            continue;
        }
        if let Some(idx) = lower.rfind("| select ") {
            s = s[..idx].trim();
            continue;
        }
        if lower.ends_with("2>&1") {
            s = s[..s.len() - 4].trim();
            continue;
        }
        break;
    }
    s
}

fn extract_verify_subcommand(cmd: &str) -> Option<String> {
    let rejected_heads = [
        "cd",
        "set-location",
        "test-path",
        "get-content",
        "get-childitem",
        "select-string",
        "remove-item",
        "new-item",
        "copy-item",
        "move-item",
        "git",
        "ls",
        "cat",
        "head",
        "tail",
        "dir",
        "rm",
        "del",
        "echo",
    ];
    let script_verify_tokens = ["test", "check", "verify", "lint", "guardrails"];
    for raw in split_shell_subcommands(cmd) {
        let cleaned = strip_trailing_display_pipes(raw);
        if cleaned.is_empty() {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        let head = lower
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_start_matches('(');
        if rejected_heads.contains(&head) {
            continue;
        }
        if lower == "node --version"
            || lower == "npm --version"
            || lower == "node -v"
            || lower == "npm -v"
        {
            continue;
        }
        let explicit_runner = lower.contains("cargo test")
            || lower.contains("cargo build")
            || lower.contains("cargo check")
            || lower.contains("cargo clippy")
            || (lower.contains("npm ")
                && (lower.contains("build") || lower.contains("test") || lower.contains("lint")))
            || (lower.contains("pnpm ")
                && (lower.contains("build")
                    || lower.contains("test")
                    || lower.contains("check")
                    || lower.contains("tc:")
                    || lower.contains("lint")))
            || (lower.contains("yarn ") && (lower.contains("build") || lower.contains("test")))
            || lower.contains("dotnet test")
            || lower.contains("dotnet build")
            || lower.contains("pytest")
            || lower.contains("unittest")
            || lower.contains("vitest")
            || lower.contains("jest")
            || lower.contains("tsc")
            || lower.contains("eslint")
            || lower.contains("oxlint")
            || lower.contains("ruff")
            || lower.contains("mypy")
            || lower.contains("playwright")
            || lower.contains("verify.ps1")
            || lower.contains("visual-check")
            || lower.contains("guardrails");
        let is_verify_script = matches!(head, "node" | "python" | "python3" | "pwsh" | "powershell")
            && cleaned
                .split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
                .filter(|tok| !tok.is_empty())
                .skip(1)
                .any(|tok| {
                    let base = tok
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or(tok)
                        .to_ascii_lowercase();
                    script_verify_tokens.iter().any(|k| base.contains(k))
                });
        if explicit_runner || is_verify_script {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn is_verify_command(cmd: &str) -> bool {
    extract_verify_subcommand(cmd).is_some()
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
    for tok in cmd.split(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        let t = tok.trim();
        let tl = t.to_ascii_lowercase();
        if tl.ends_with(".mjs")
            || tl.ends_with(".js")
            || tl.ends_with(".ts")
            || tl.ends_with(".py")
            || tl.ends_with(".ps1")
        {
            let base = t.rsplit(['/', '\\']).next().unwrap_or(t);
            if !base.is_empty() {
                return base.to_string();
            }
        }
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

fn unwrap_json_content_str(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.starts_with('{') {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(inner) = parsed.get("content").and_then(|v| v.as_str()) {
                return inner.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

fn extract_output_excerpt_from_payload(payload: &serde_json::Value) -> String {
    if let Some(out) = payload.get("output") {
        if let Some(s) = out.as_str() {
            return truncate_utf8_bytes(&unwrap_json_content_str(s), 800);
        }
        if let Some(inner) = out.get("content").and_then(|v| v.as_str()) {
            return truncate_utf8_bytes(&unwrap_json_content_str(inner), 800);
        }
    }
    if let Some(s) = payload.get("content").and_then(|v| v.as_str()) {
        return truncate_utf8_bytes(&unwrap_json_content_str(s), 800);
    }
    if let Some(arr) = payload.get("content").and_then(|v| v.as_array()) {
        let joined: Vec<&str> = arr
            .iter()
            .filter_map(|item| item.get("text").and_then(|v| v.as_str()))
            .collect();
        if !joined.is_empty() {
            return truncate_utf8_bytes(joined.join("\n").trim(), 800);
        }
    }
    String::new()
}

fn extract_verification_rows_from_report(text: &str) -> Vec<VerificationRow> {
    let mut rows = Vec::new();
    let mut seen_cmds: HashSet<String> = HashSet::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    let mut in_verify_section = false;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        let lower = trimmed.to_ascii_lowercase();
        let plain_trimmed = trimmed.replace("**", "").trim().to_string();
        let plain_lower = plain_trimmed.to_ascii_lowercase();

        if trimmed.starts_with('#')
            || (plain_trimmed.ends_with(':') || plain_trimmed.ends_with('：'))
                && plain_trimmed.chars().count() <= 32
                && !trimmed.starts_with('-')
                && !trimmed.starts_with('*')
        {
            in_verify_section = plain_lower.contains("验证")
                || plain_lower.contains("verification")
                || plain_lower.contains("proof")
                || plain_lower.contains("tested");
        } else if trimmed.starts_with("```") {
            in_verify_section = false;
        }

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
            if seen_cmds.insert(cmd.to_ascii_lowercase()) {
                rows.push(VerificationRow {
                    label: friendly_check_label(&cmd),
                    command: cmd,
                    passed,
                    summary,
                    output_excerpt: truncate_utf8_bytes(&excerpt, 1_600),
                });
            }
            i += 1;
            continue;
        }

        if let Some(bullet_raw) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
        {
            let plain_bullet = strip_markdown_decor(bullet_raw);
            let bl = plain_bullet.to_ascii_lowercase();
            let is_unchecked = bl.starts_with("未验证")
                || bl.starts_with("not checked")
                || bl.starts_with("unproven")
                || bl.starts_with("unchecked");
            if !is_unchecked {
                let backtick_cmd = bullet_raw
                    .split('`')
                    .nth(1)
                    .map(str::trim)
                    .filter(|c| !c.is_empty() && is_verify_command(c));
                let has_pass_word = bl.contains("通过")
                    || bl.contains("pass")
                    || bl.contains("passed")
                    || bl.contains("exit 0")
                    || bl.contains("green")
                    || bl.contains(" ok");
                let has_fail_word = bl.contains("失败")
                    || bl.contains("failed")
                    || bl.contains("exit 1");

                if (backtick_cmd.is_some() && (has_pass_word || has_fail_word))
                    || (in_verify_section && (has_pass_word || has_fail_word))
                {
                    let passed = !has_fail_word;
                    let (label, command, summary) = if let Some(cmd) = backtick_cmd {
                        let remainder = bullet_raw
                            .split_once(&format!("`{cmd}`"))
                            .map(|(_, after)| {
                                after
                                    .trim()
                                    .trim_start_matches([':', '：', '-', '—'])
                                    .trim()
                            })
                            .unwrap_or(plain_bullet.as_str());
                        (
                            friendly_check_label(cmd),
                            cmd.to_string(),
                            truncate_chars(if remainder.is_empty() { if passed { "passed" } else { "failed" } } else { remainder }, 100),
                        )
                    } else {
                        let (lbl, rest) = plain_bullet
                            .split_once('：')
                            .or_else(|| plain_bullet.split_once(": "))
                            .unwrap_or((plain_bullet.as_str(), ""));
                        (
                            truncate_chars(lbl.trim(), 36),
                            truncate_chars(lbl.trim(), 80),
                            truncate_chars(if rest.trim().is_empty() { if passed { "passed" } else { "failed" } } else { rest.trim() }, 100),
                        )
                    };
                    if seen_cmds.insert(command.to_ascii_lowercase()) {
                        rows.push(VerificationRow {
                            label,
                            command,
                            passed,
                            summary,
                            output_excerpt: String::new(),
                        });
                    }
                }
            }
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
    } else if file_count == 0 {
        (
            "low",
            "Read-only session; no code changes require verification.".into(),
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
    let mut pending_verify_by_call: std::collections::HashMap<String, (usize, i64)> =
        std::collections::HashMap::new();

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

                        let call_id = ev
                            .payload
                            .get("call_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let status_lower = status.to_ascii_lowercase();
                        let is_start = matches!(
                            status_lower.as_str(),
                            "pending" | "running" | "in_progress"
                        );
                        if is_execute_tool(name, kind) && is_start {
                            let cmd = ev
                                .payload
                                .get("input")
                                .and_then(extract_shell_command_from_input)
                                .unwrap_or_else(|| name.to_string());
                            if let Some(norm_cmd) = extract_verify_subcommand(&cmd) {
                                pending_check_start = Some(ev.created_at);
                                let key = norm_cmd.to_ascii_lowercase();
                                let row_idx = if let Some(idx) = observed_verify_rows
                                    .iter()
                                    .position(|r| r.command.eq_ignore_ascii_case(&norm_cmd))
                                {
                                    idx
                                } else {
                                    seen_verify_cmds.insert(key);
                                    observed_verify_rows.push(VerificationRow {
                                        label: friendly_check_label(&norm_cmd),
                                        command: truncate_chars(&norm_cmd, 120),
                                        passed: true,
                                        summary: "ran".into(),
                                        output_excerpt: String::new(),
                                    });
                                    observed_verify_rows.len() - 1
                                };
                                if !call_id.is_empty() {
                                    pending_verify_by_call
                                        .insert(call_id.to_string(), (row_idx, ev.created_at));
                                }
                            }
                        } else if matches!(status_lower.as_str(), "completed" | "failed" | "error") {
                            let mut passed = status_lower == "completed";
                            if !call_id.is_empty() {
                                if let Some((row_idx, start_ms)) =
                                    pending_verify_by_call.remove(call_id)
                                {
                                    checks_ms += (ev.created_at - start_ms).max(0);
                                    pending_check_start = None;
                                    let excerpt = extract_output_excerpt_from_payload(&ev.payload);
                                    if passed && excerpt.contains("[FAIL]") && !excerpt.contains("[PASS]") {
                                        passed = false;
                                    }
                                    if let Some(row) = observed_verify_rows.get_mut(row_idx) {
                                        row.passed = passed;
                                        row.summary = if passed { "passed".into() } else { "failed".into() };
                                        if !excerpt.is_empty() {
                                            row.output_excerpt = excerpt;
                                        }
                                    }
                                }
                            } else if let Some(cs) = pending_check_start.take() {
                                checks_ms += (ev.created_at - cs).max(0);
                            }
                            if !passed {
                                comp.push(RawToolEvent::CommandFailure {
                                    command: name.to_string(),
                                    error_summary: status.to_string(),
                                });
                            }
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
    for obs in observed_verify_rows {
        let lower = obs.command.to_ascii_lowercase();
        let matched = verification_rows.iter_mut().find(|r| {
            let rc = r.command.to_ascii_lowercase();
            rc.contains(&lower)
                || lower.contains(&rc)
                || r.label.eq_ignore_ascii_case(&obs.label)
        });
        if let Some(row) = matched {
            if row.output_excerpt.is_empty() && !obs.output_excerpt.is_empty() {
                row.output_excerpt = obs.output_excerpt;
            }
            if row.command == row.label && !obs.command.is_empty() {
                row.command = obs.command;
            }
        } else {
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

    let archetype = if !choices.is_empty() {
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

    #[test]
    fn tracks_copilot_acp_pending_to_completed_verify_calls_by_call_id() {
        let events = vec![
            ev(1, "acp.event", json!({"type": "tool_update", "call_id": "c1", "name": "edit_file", "kind": "edit", "status": "completed"}), 1_000),
            ev(2, "acp.event", json!({"type": "tool_update", "call_id": "c2", "name": "powershell", "kind": "execute", "status": "pending", "input": {"command": "npm --prefix desktop run build"}}), 2_000),
            ev(3, "acp.event", json!({"type": "tool_update", "call_id": "c2", "name": "", "kind": null, "status": "completed", "output": "built in 6.4s"}), 9_000),
            ev(4, "acp.event", json!({"type": "text_delta", "text": "Updated attachments.\n- Added paste & drop support"}), 10_000),
        ];
        let dir = tempfile::tempdir().unwrap();
        let card = synthesize_card_from_run(
            "Fix paste",
            &events,
            dir.path(),
            "direct",
            "MiniMax M4",
            "DeepSeek",
            &empty_matzinger(),
            None,
            None,
        );
        assert_eq!(card.verification_rows.len(), 1);
        assert!(card.verification_rows[0].passed);
        assert_eq!(card.verification_rows[0].summary, "passed");
        assert!(card.verification_rows[0].output_excerpt.contains("built in 6.4s"));
        assert_eq!(card.time_breakdown.checks_sec, 7);
        let ev_risk = card.risk_profile.iter().find(|r| r.id == "evidence").unwrap();
        assert_eq!(ev_risk.rating, "low");
        assert!(ev_risk.reason.contains("Read-only session"), "unexpected reason: {}", ev_risk.reason);
    }

    #[test]
    fn extracts_bullet_verification_rows_and_skips_unchecked() {
        let report = r#"
修复内容：
- 新增 desktop/src/utils/attachments.ts：统一附件读取
验证：
- `npm --prefix desktop run build`（tsc + vite）通过。
- `node scripts/visual-check.mjs`：CSS token 0 违规，13/13 场景 PASS。
- 无头 Chromium 功能验证 5/5 通过：Ask Helm 粘贴截图、拖放文件。
- 未验证：真实 Electron 下图片送达 daemon 的端到端。
"#;
        let rows = extract_verification_rows_from_report(report);
        assert_eq!(rows.len(), 3, "expected 3 passing verify rows, got {rows:?}");
        assert!(rows.iter().all(|r| r.passed));
        assert!(rows[0].command.contains("npm --prefix desktop run build"));
        assert!(rows[1].command.contains("visual-check.mjs"));
        assert!(rows[2].label.contains("Chromium"));
    }

    #[test]
    fn ignores_powershell_probe_commands_and_extracts_nested_acp_output() {
        let events = vec![
            ev(1, "acp.event", json!({"type": "tool_update", "call_id": "p1", "name": "powershell", "kind": "execute", "status": "pending", "input": {"command": "Test-Path desktop\\node_modules; Get-Content scripts\\visual-check.mjs -TotalCount 60"}}), 1_000),
            ev(2, "acp.event", json!({"type": "tool_update", "call_id": "p1", "status": "completed", "output": {"content": "False"}}), 2_000),
            ev(3, "acp.event", json!({"type": "tool_update", "call_id": "p2", "name": "powershell", "kind": "execute", "status": "pending", "input": {"command": "Remove-Item 'C:\\tmp\\attach-check.mjs' -Force; git commit -q -m 'fix'"}}), 2_500),
            ev(4, "acp.event", json!({"type": "tool_update", "call_id": "p2", "status": "completed", "output": {"content": "ok"}}), 3_000),
            ev(5, "acp.event", json!({"type": "tool_update", "call_id": "b1", "name": "powershell", "kind": "execute", "status": "pending", "input": {"command": "cd 'D:\\wt'; npm --prefix desktop run build 2>&1 | Select-Object -Last 40"}}), 4_000),
            ev(6, "acp.event", json!({"type": "tool_update", "call_id": "b1", "status": "completed", "output": {"content": "built in 6.4s"}}), 10_000),
            ev(7, "acp.event", json!({"type": "tool_update", "call_id": "v1", "name": "powershell", "kind": "execute", "status": "pending", "input": {"command": "cd 'D:\\wt'; node scripts/visual-check.mjs 2>&1 | Select-Object -Last 60"}}), 11_000),
            ev(8, "acp.event", json!({"type": "tool_update", "call_id": "v1", "status": "completed", "output": "{\"content\":\"13/13 PASS\"}"}), 16_000),
            ev(9, "acp.event", json!({"type": "tool_update", "call_id": "a1", "name": "powershell", "kind": "execute", "status": "pending", "input": {"command": "node \"C:\\Users\\demo\\attach-check.mjs\" \"D:\\wt\" 2>&1 | Select-Object -Last 30"}}), 17_000),
            ev(10, "acp.event", json!({"type": "tool_update", "call_id": "a1", "status": "completed", "output": {"content": "[FAIL] Ask Helm: input not found"}}), 20_000),
            ev(11, "acp.event", json!({"type": "tool_update", "call_id": "a2", "name": "powershell", "kind": "execute", "status": "pending", "input": {"command": "node \"C:\\Users\\demo\\attach-check.mjs\" \"D:\\wt\" 2>&1 | Select-Object -Last 8"}}), 21_000),
            ev(12, "acp.event", json!({"type": "tool_update", "call_id": "a2", "status": "completed", "output": {"content": "[PASS] Ask Helm: Ctrl+V screenshot attaches"}}), 26_000),
            ev(13, "acp.event", json!({"type": "text_delta", "text": "验证：\n- `npm --prefix desktop run build`（tsc + vite）通过。\n- `node scripts/visual-check.mjs`：13/13 场景 PASS。"}), 27_000),
        ];
        let dir = tempfile::tempdir().unwrap();
        let card = synthesize_card_from_run(
            "Fix paste",
            &events,
            dir.path(),
            "direct",
            "MiniMax M4",
            "DeepSeek",
            &empty_matzinger(),
            None,
            None,
        );
        assert_eq!(card.verification_rows.len(), 3, "got {:?}", card.verification_rows);
        assert_eq!(card.verification_rows[0].label, "Frontend Build");
        assert!(card.verification_rows[0].output_excerpt.contains("built in 6.4s"));
        assert_eq!(card.verification_rows[1].label, "Visual & Token Audit");
        assert!(card.verification_rows[1].output_excerpt.contains("13/13 PASS"));
        assert_eq!(card.verification_rows[2].label, "attach-check.mjs");
        assert!(card.verification_rows[2].passed);
        assert!(card.verification_rows[2].output_excerpt.contains("[PASS]"));
        assert_eq!(card.time_breakdown.checks_sec, 19);
    }

    #[test]
    fn readonly_chinese_status_report_with_question_mark_stays_note_and_low_risk() {
        let report = "主公，末将已勘遍全 workspace。未改动任何文件。\n\n一、当前主线\n- 最新产物 v2 完整保留。\n\n末将建议：先定验收口径。不知主公可准许出兵？";
        let events = vec![ev(
            1,
            "acp.event",
            json!({"type": "text_delta", "text": report}),
            1_000,
        )];
        let dir = tempfile::tempdir().unwrap();
        let card = synthesize_card_from_run(
            "analyze the codebase and give me status update",
            &events,
            dir.path(),
            "direct",
            "Hy4.1 flash",
            "DeepSeek V4.1 Flash",
            &empty_matzinger(),
            None,
            None,
        );
        assert_eq!(card.archetype, "note");
        assert!(card.unproven.is_empty(), "read-only report must not inject fake unproven gap: {:?}", card.unproven);
        let ev_axis = card.risk_profile.iter().find(|r| r.id == "evidence").unwrap();
        assert_eq!(ev_axis.rating, "low");
        assert!(card.risk_profile.iter().all(|r| r.rating == "low"));
    }
}
