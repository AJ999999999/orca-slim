use serde::{Deserialize, Serialize};

fn truncate_chars_cap(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

fn truncate_opt_chars(opt: Option<String>, max_chars: usize) -> Option<String> {
    opt.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(truncate_chars_cap(trimmed, max_chars))
        }
    })
}

fn truncate_words(s: &str, max_words: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.len() <= max_words {
        return words.join(" ");
    }
    words[..max_words].join(" ")
}

fn truncate_opt_words(opt: Option<String>, max_words: usize) -> Option<String> {
    opt.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(truncate_words(trimmed, max_words))
        }
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionForkOption {
    pub title: String,
    #[serde(default)]
    pub recommended: bool,
    pub gets: String,
    pub trade_off: String,
    pub risk: String,
    pub scope: String,
    pub reversible: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutboxTargetRef {
    #[serde(rename = "type")]
    pub target_type: String,
    #[serde(rename = "ref")]
    pub target_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// Polymorphic micro-capsule emitted by a worker (0–160 tokens) or host Watchdog (0 tokens).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkerCardCapsule {
    MergeLite {
        impact: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        silent_decision: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unchecked: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_merge: Option<String>,
    },
    DecisionFork {
        anchor: String,
        discovery: String,
        options: Vec<DecisionForkOption>,
    },
    BenchmarkPerf {
        baseline_path: String,
        candidate_path: String,
        #[serde(default)]
        change_chips: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unchecked: Option<String>,
    },
    VisualUi {
        report_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unchecked: Option<String>,
    },
    OutboxAction {
        targets: Vec<OutboxTargetRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_md: Option<String>,
        likely_failure_point: String,
        rollback_cmd: String,
        #[serde(default)]
        edited_by_human: bool,
    },
    Briefing {
        headline: String,
        #[serde(default)]
        highlights: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recommendation: Option<String>,
        #[serde(default)]
        suggested_next: Vec<String>,
    },
    Watchdog {
        severity: String,
        trigger: String,
        recommended_action: String,
    },
}

impl WorkerCardCapsule {
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::MergeLite { .. } => "merge_lite",
            Self::DecisionFork { .. } => "decision_fork",
            Self::BenchmarkPerf { .. } => "benchmark_perf",
            Self::VisualUi { .. } => "visual_ui",
            Self::OutboxAction { .. } => "outbox_action",
            Self::Briefing { .. } => "briefing",
            Self::Watchdog { .. } => "watchdog",
        }
    }

    /// Enforces v2.2 strict word-count caps across all worker-authored prose fields.
    pub fn sanitize_word_caps(self) -> Self {
        match self {
            Self::MergeLite {
                impact,
                silent_decision,
                unchecked,
                after_merge,
            } => Self::MergeLite {
                impact: truncate_words(&impact, 15),
                silent_decision: truncate_opt_words(silent_decision, 15),
                unchecked: truncate_opt_words(unchecked, 15),
                after_merge: truncate_opt_words(after_merge, 12),
            },
            Self::DecisionFork {
                anchor,
                discovery,
                options,
            } => Self::DecisionFork {
                anchor: anchor.trim().to_string(),
                discovery: truncate_words(&discovery, 18),
                options: options
                    .into_iter()
                    .take(4)
                    .map(|mut o| {
                        o.title = truncate_words(&o.title, 7);
                        o.gets = truncate_words(&o.gets, 8);
                        o.trade_off = truncate_words(&o.trade_off, 8);
                        o.risk = match o.risk.trim().to_ascii_lowercase().as_str() {
                            "high" => "high".into(),
                            "med" | "medium" => "med".into(),
                            _ => "low".into(),
                        };
                        o.reversible = match o.reversible.trim().to_ascii_lowercase().as_str() {
                            "no" => "no".into(),
                            "partial" => "partial".into(),
                            _ => "yes".into(),
                        };
                        o
                    })
                    .collect(),
            },
            Self::BenchmarkPerf {
                baseline_path,
                candidate_path,
                change_chips,
                unchecked,
            } => Self::BenchmarkPerf {
                baseline_path: baseline_path.trim().to_string(),
                candidate_path: candidate_path.trim().to_string(),
                change_chips: change_chips
                    .into_iter()
                    .take(3)
                    .map(|c| truncate_words(&c, 4))
                    .filter(|c| !c.is_empty())
                    .collect(),
                unchecked: truncate_opt_words(unchecked, 15),
            },
            Self::VisualUi {
                report_path,
                unchecked,
            } => Self::VisualUi {
                report_path: report_path.trim().to_string(),
                unchecked: truncate_opt_words(unchecked, 12),
            },
            Self::OutboxAction {
                targets,
                command,
                message_md,
                likely_failure_point,
                rollback_cmd,
                edited_by_human,
            } => Self::OutboxAction {
                targets,
                command,
                message_md,
                likely_failure_point: truncate_words(&likely_failure_point, 18),
                rollback_cmd: rollback_cmd.trim().to_string(),
                edited_by_human,
            },
            Self::Briefing {
                headline,
                highlights,
                recommendation,
                suggested_next,
            } => Self::Briefing {
                headline: truncate_words(&headline, 24),
                highlights: highlights
                    .into_iter()
                    .map(|h| h.trim().to_string())
                    .filter(|h| !h.is_empty())
                    .take(6)
                    .map(|h| truncate_words(&h, 30))
                    .collect(),
                recommendation: truncate_opt_words(recommendation, 30),
                suggested_next: suggested_next
                    .into_iter()
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .take(4)
                    .map(|n| truncate_words(&n, 16))
                    .collect(),
            },
            Self::Watchdog {
                severity,
                trigger,
                recommended_action,
            } => Self::Watchdog {
                severity: match severity.trim().to_ascii_lowercase().as_str() {
                    "critical" => "critical".into(),
                    "warn" | "warning" => "warn".into(),
                    _ => "info".into(),
                },
                trigger: truncate_words(&trigger, 24),
                recommended_action: truncate_words(&recommended_action, 20),
            },
        }
    }

    /// CJK-safe character-budget sanitization for AI-authored (First Mate) Flow Cards.
    pub fn sanitize_char_caps(self) -> Self {
        match self {
            Self::MergeLite {
                impact,
                silent_decision,
                unchecked,
                after_merge,
            } => Self::MergeLite {
                impact: truncate_chars_cap(&impact, 280),
                silent_decision: truncate_opt_chars(silent_decision, 220),
                unchecked: truncate_opt_chars(unchecked, 220),
                after_merge: truncate_opt_chars(after_merge, 200),
            },
            Self::DecisionFork {
                anchor,
                discovery,
                options,
            } => Self::DecisionFork {
                anchor: anchor.trim().to_string(),
                discovery: truncate_chars_cap(&discovery, 280),
                options: options
                    .into_iter()
                    .take(4)
                    .map(|mut o| {
                        o.title = truncate_chars_cap(&o.title, 90);
                        o.gets = truncate_chars_cap(&o.gets, 160);
                        o.trade_off = truncate_chars_cap(&o.trade_off, 160);
                        o.risk = match o.risk.trim().to_ascii_lowercase().as_str() {
                            "high" => "high".into(),
                            "med" | "medium" => "med".into(),
                            _ => "low".into(),
                        };
                        o.reversible = match o.reversible.trim().to_ascii_lowercase().as_str() {
                            "no" => "no".into(),
                            "partial" => "partial".into(),
                            _ => "yes".into(),
                        };
                        o
                    })
                    .collect(),
            },
            Self::BenchmarkPerf {
                baseline_path,
                candidate_path,
                change_chips,
                unchecked,
            } => Self::BenchmarkPerf {
                baseline_path: baseline_path.trim().to_string(),
                candidate_path: candidate_path.trim().to_string(),
                change_chips: change_chips
                    .into_iter()
                    .take(3)
                    .map(|c| truncate_chars_cap(&c, 48))
                    .filter(|c| !c.is_empty())
                    .collect(),
                unchecked: truncate_opt_chars(unchecked, 220),
            },
            Self::VisualUi {
                report_path,
                unchecked,
            } => Self::VisualUi {
                report_path: report_path.trim().to_string(),
                unchecked: truncate_opt_chars(unchecked, 220),
            },
            Self::OutboxAction {
                targets,
                command,
                message_md,
                likely_failure_point,
                rollback_cmd,
                edited_by_human,
            } => Self::OutboxAction {
                targets,
                command,
                message_md,
                likely_failure_point: truncate_chars_cap(&likely_failure_point, 220),
                rollback_cmd: rollback_cmd.trim().to_string(),
                edited_by_human,
            },
            Self::Briefing {
                headline,
                highlights,
                recommendation,
                suggested_next,
            } => Self::Briefing {
                headline: truncate_chars_cap(&headline, 280),
                highlights: highlights
                    .into_iter()
                    .map(|h| h.trim().to_string())
                    .filter(|h| !h.is_empty())
                    .take(6)
                    .map(|h| truncate_chars_cap(&h, 240))
                    .collect(),
                recommendation: truncate_opt_chars(recommendation, 280),
                suggested_next: suggested_next
                    .into_iter()
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .take(4)
                    .map(|n| truncate_chars_cap(&n, 140))
                    .collect(),
            },
            Self::Watchdog {
                severity,
                trigger,
                recommended_action,
            } => Self::Watchdog {
                severity: match severity.trim().to_ascii_lowercase().as_str() {
                    "critical" => "critical".into(),
                    "warn" | "warning" => "warn".into(),
                    _ => "info".into(),
                },
                trigger: truncate_chars_cap(&trigger, 240),
                recommended_action: truncate_chars_cap(&recommended_action, 200),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FlowCardResolution {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub resolved_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FlowCardPutAside {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_iso: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_option_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FlowCardObligation {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PinnedAnnotation {
    pub id: String,
    pub viewport: String,
    pub x_pct: f64,
    pub y_pct: f64,
    pub note: String,
}

impl PinnedAnnotation {
    pub fn format_for_revision(&self) -> String {
        format!(
            "[Pin @ {} ({:.0}%, {:.0}%): \"{}\"]",
            self.viewport.trim(),
            self.x_pct.clamp(0.0, 100.0),
            self.y_pct.clamp(0.0, 100.0),
            self.note.trim().replace('"', "'")
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FlowCardThreadEntry {
    pub role: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FlowTouchedFile {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeAnchorSnippet {
    pub path: String,
    pub start_line: usize,
    pub highlight_line: usize,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProofPill {
    pub label: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FlowVisualProof {
    pub label: String,
    pub rel_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RiskRadarAxis {
    pub axis: String,
    pub score: u8,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RiskRadar {
    pub level: String,
    pub score: u32,
    pub axes: Vec<RiskRadarAxis>,
}

/// Fixed JSON schema for host-verified `benchmark_perf` baseline/candidate reports.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BenchmarkReportFile {
    pub metric: String,
    pub unit: String,
    pub lower_is_better: bool,
    pub p50: f64,
    pub p95: f64,
    pub throughput: f64,
    pub mem_mb: f64,
    pub sample_count: u64,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkKpi {
    pub label: String,
    pub before: String,
    pub after: String,
    pub delta: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkBar {
    pub label: String,
    pub before_ms: f64,
    pub after_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkHydration {
    pub base_sha: String,
    pub cli_version: String,
    pub samples: u64,
    pub host: String,
    pub kpis: Vec<BenchmarkKpi>,
    pub bars: Vec<BenchmarkBar>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VisualViewportResult {
    pub size: String,
    pub dark_passed: bool,
    pub light_passed: bool,
    pub before_png: String,
    pub after_png: String,
    pub pixel_delta_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct VisualReportHydration {
    #[serde(default)]
    pub viewports: Vec<VisualViewportResult>,
    #[serde(default)]
    pub console_errors: usize,
    #[serde(default)]
    pub overflow_px: i64,
    #[serde(default)]
    pub tokens_valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FlowTelemetry {
    pub work_sec: u64,
    pub checks_sec: u64,
    pub review_sec: u64,
    pub credits: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critic_badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_mate_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synthesis_latency_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CardVerificationReview {
    pub status: String,
    pub verdict: String,
    pub answered_prompt: bool,
    pub reviewer_model: String,
    pub reviewer_family: String,
    pub summary: String,
    #[serde(default)]
    pub gaps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_kind: Option<String>,
    pub verified_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FlowCardHydrated {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touched_files: Option<Vec<FlowTouchedFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what_changed: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_proof: Option<Vec<FlowVisualProof>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_peek: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_full: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_report_md: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_review: Option<CardVerificationReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_anchor_snippet: Option<CodeAnchorSnippet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_pills: Option<Vec<ProofPill>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_radar: Option<RiskRadar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub benchmark: Option<BenchmarkHydration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_report: Option<VisualReportHydration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<FlowTelemetry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbox_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_log_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FlowCard {
    pub id: String,
    pub task_key: String,
    pub project_id: String,
    pub project_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub isolated_worktree: bool,
    pub kind: String,
    pub priority: String,
    pub status: String,
    pub title: String,
    pub subtitle: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    pub capsule: WorkerCardCapsule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<FlowCardResolution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put_aside: Option<FlowCardPutAside>,
    #[serde(default)]
    pub obligations: Vec<FlowCardObligation>,
    #[serde(default)]
    pub pinned_annotations: Vec<PinnedAnnotation>,
    #[serde(default)]
    pub thread: Vec<FlowCardThreadEntry>,
    pub hydrated: FlowCardHydrated,
}

// ============================================================================
// Harmony-Inspired Single Rust Codec (Compact TS Contract + StreamableCardParser)
// ============================================================================

/// Renders `WorkerCardCapsule` as a compact Harmony-style TypeScript `namespace`
/// (~140 tokens vs. verbose JSON Schema) for injection into `SessionStable` PromptIR.
pub fn render_capsule_ts_contract() -> String {
    r#"namespace orca_card {
  // Append one fenced ```orca-card JSON object (omit watchdog).
  // Use "briefing" for read-only analysis, status updates, research, or Q&A (0 files edited). Never use "decision_fork" for polite closing recommendations; reserve it strictly when blocked mid-edit.
  type Risk = "low" | "med" | "high";
  type Rev = "yes" | "partial" | "no";
  type OutboxTarget = { type: "deploy_promote" | "jira_reply" | "gitlab_mr"; ref: string };
  type ForkOption = { title: string; recommended?: boolean; gets: string; trade_off: string; risk: Risk; scope: string; reversible: Rev };
  type WorkerCardCapsule =
    | { kind: "briefing"; headline: string; highlights?: string[]; recommendation?: string; suggested_next?: string[] }
    | { kind: "merge_lite"; impact: string; silent_decision?: string; unchecked?: string; after_merge?: string }
    | { kind: "decision_fork"; anchor: string; discovery: string; options: ForkOption[] }
    | { kind: "benchmark_perf"; baseline_path: string; candidate_path: string; change_chips: string[]; unchecked?: string }
    | { kind: "visual_ui"; report_path: string; unchecked?: string }
    | { kind: "outbox_action"; targets: OutboxTarget[]; command?: string; message_md?: string; likely_failure_point: string; rollback_cmd: string };
}"#
        .to_string()
}

/// Renders compact Harmony-style TypeScript tool declarations inside `namespace <name>`.
/// Each entry in `decls` is `(fn_name, params_ts, doc_comment)`.
pub fn render_tool_ts_namespace(namespace_name: &str, decls: &[(&str, &str, &str)]) -> String {
    let mut lines = Vec::with_capacity(decls.len() + 2);
    lines.push(format!("namespace {namespace_name} {{"));
    for (name, params_ts, doc) in decls {
        if !doc.trim().is_empty() {
            lines.push(format!("  // {}", doc.trim()));
        }
        lines.push(format!("  type {name} = (_: {params_ts}) => any;"));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

/// Result produced by `StreamableCardParser::finish`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCardStream {
    pub envelopes: Vec<crate::OrcaEnvelope>,
    pub final_text: String,
    pub capsule: Option<WorkerCardCapsule>,
    pub used_lenient_fallback: bool,
}

/// Stateful, lenient streaming parser for worker outputs (`orca-card` / `json` capsules
/// + `<final_answer>` XML stripping into `OrcaChannel::Analysis`).
///
/// Avoids the strict-PEG trap (e.g. llama.cpp #25321): if a worker omits capsule markup
/// or leaves a fence unclosed, trailing text cleanly falls back to `Final` prose with
/// `used_lenient_fallback: true` rather than returning an error.
#[derive(Debug, Clone, Default)]
pub struct StreamableCardParser {
    raw: String,
}

impl StreamableCardParser {
    pub fn new() -> Self {
        Self { raw: String::new() }
    }

    pub fn push_delta(&mut self, delta: &str) {
        self.raw.push_str(delta);
    }

    pub fn finish(self) -> ParsedCardStream {
        use crate::{OrcaChannel, OrcaEnvelope, OrcaRecipient, OrcaRole};

        let normalized = self.raw.replace("\r\n", "\n");
        let mut envelopes: Vec<OrcaEnvelope> = Vec::new();
        let mut without_xml = String::with_capacity(normalized.len());

        // 1. Strip `<final_answer>...</final_answer>` blocks into Analysis (auto-droppable).
        let mut rest = normalized.as_str();
        while let Some(start) = rest.find("<final_answer>") {
            without_xml.push_str(&rest[..start]);
            let after_open = &rest[start + "<final_answer>".len()..];
            if let Some(end) = after_open.find("</final_answer>") {
                let inner = after_open[..end].trim();
                if !inner.is_empty() {
                    envelopes.push(OrcaEnvelope {
                        role: OrcaRole::Assistant,
                        channel: OrcaChannel::Analysis,
                        recipient: OrcaRecipient::Helm,
                        content_type: Some("xml/final_answer".into()),
                        droppable_after_final: true,
                        payload: inner.to_string(),
                    });
                }
                rest = &after_open[end + "</final_answer>".len()..];
            } else {
                let inner = after_open.trim();
                if !inner.is_empty() {
                    envelopes.push(OrcaEnvelope {
                        role: OrcaRole::Assistant,
                        channel: OrcaChannel::Analysis,
                        recipient: OrcaRecipient::Helm,
                        content_type: Some("xml/final_answer".into()),
                        droppable_after_final: true,
                        payload: inner.to_string(),
                    });
                }
                rest = "";
                break;
            }
        }
        without_xml.push_str(rest);
        let without_xml = without_xml.replace("</final_answer>", "");

        // 2. Extract fenced `orca-card` / `json` capsules; keep clean non-capsule prose.
        let mut final_buf = String::with_capacity(without_xml.len());
        let mut capsule: Option<WorkerCardCapsule> = None;
        let mut cursor = without_xml.as_str();

        while let Some(open_idx) = cursor.find("```") {
            let before = &cursor[..open_idx];
            final_buf.push_str(before);
            let after_open = &cursor[open_idx + 3..];
            let Some(nl_idx) = after_open.find('\n') else {
                // Unclosed fence header — stop gracefully (lenient fallback).
                break;
            };
            let lang = after_open[..nl_idx].trim();
            let body_start = &after_open[nl_idx + 1..];
            let Some(close_idx) = body_start.find("```") else {
                // Unclosed fence body — drop truncated fence payload without erroring.
                cursor = "";
                break;
            };
            let body = body_start[..close_idx].trim();
            let is_card_lang =
                lang.eq_ignore_ascii_case("orca-card") || lang.eq_ignore_ascii_case("json");
            let mut consumed_capsule = false;
            if is_card_lang {
                if let Ok(parsed) = serde_json::from_str::<WorkerCardCapsule>(body) {
                    if !matches!(parsed, WorkerCardCapsule::Watchdog { .. }) {
                        let capped = parsed.sanitize_word_caps();
                        let recipient = if matches!(capped, WorkerCardCapsule::OutboxAction { .. })
                        {
                            OrcaRecipient::Outbox
                        } else {
                            OrcaRecipient::Human
                        };
                        if let Ok(json_str) = serde_json::to_string(&capped) {
                            envelopes.push(OrcaEnvelope {
                                role: OrcaRole::Assistant,
                                channel: OrcaChannel::Final,
                                recipient,
                                content_type: Some("orca-card+json".into()),
                                droppable_after_final: false,
                                payload: json_str,
                            });
                        }
                        capsule = Some(capped);
                        consumed_capsule = true;
                    } else {
                        // Host-only watchdog emitted by a worker is rejected cleanly.
                        consumed_capsule = true;
                    }
                }
            }
            if !consumed_capsule {
                final_buf.push_str(&cursor[open_idx..open_idx + 3 + nl_idx + 1 + close_idx + 3]);
            }
            cursor = &body_start[close_idx + 3..];
        }
        final_buf.push_str(cursor);

        let final_text = final_buf.trim().to_string();
        let used_lenient_fallback = capsule.is_none();

        if used_lenient_fallback && !final_text.is_empty() {
            envelopes.push(OrcaEnvelope {
                role: OrcaRole::Assistant,
                channel: OrcaChannel::Final,
                recipient: OrcaRecipient::Human,
                content_type: None,
                droppable_after_final: false,
                payload: final_text.clone(),
            });
        }

        ParsedCardStream {
            envelopes,
            final_text,
            capsule,
            used_lenient_fallback,
        }
    }
}

/// Convenience helper extracting the last valid worker `WorkerCardCapsule` via
/// the canonical `StreamableCardParser`.
pub fn extract_worker_capsule(raw_text: &str) -> Option<WorkerCardCapsule> {
    let mut parser = StreamableCardParser::new();
    parser.push_delta(raw_text);
    parser.finish().capsule
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_capsule_variants_round_trip_and_cap_words() {
        let capsules = vec![
            WorkerCardCapsule::MergeLite {
                impact: (0..22).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" "),
                silent_decision: Some("one two three".into()),
                unchecked: Some("gap".into()),
                after_merge: Some("a b c d e f g h i j k l m n".into()),
            },
            WorkerCardCapsule::DecisionFork {
                anchor: "src/lib.rs:42".into(),
                discovery: "Found ambiguous retry behavior under timeout".into(),
                options: (0..5)
                    .map(|i| DecisionForkOption {
                        title: format!("Option {i} very long extra words here now"),
                        recommended: i == 0,
                        gets: "fast safe deterministic retry path with extra words".into(),
                        trade_off: "adds one small extra config field here now".into(),
                        risk: "medium".into(),
                        scope: "1-repo".into(),
                        reversible: "yes".into(),
                    })
                    .collect(),
            },
            WorkerCardCapsule::BenchmarkPerf {
                baseline_path: "bench/base.json".into(),
                candidate_path: "bench/cand.json".into(),
                change_chips: vec![
                    "one two three four five six".into(),
                    "batched io".into(),
                    "cache hit".into(),
                    "dropped".into(),
                ],
                unchecked: None,
            },
            WorkerCardCapsule::VisualUi {
                report_path: "artifacts/visual-check/report.json".into(),
                unchecked: None,
            },
            WorkerCardCapsule::OutboxAction {
                targets: vec![OutboxTargetRef {
                    target_type: "gitlab_mr".into(),
                    target_ref: "!412".into(),
                    status: Some("pending".into()),
                }],
                command: None,
                message_md: Some("LGTM".into()),
                likely_failure_point: "token expired".into(),
                rollback_cmd: "glab mr note delete".into(),
                edited_by_human: false,
            },
            WorkerCardCapsule::Briefing {
                headline: "Workspace status summary".into(),
                highlights: vec![
                    "Main line intact".into(),
                    "No files edited".into(),
                ],
                recommendation: Some("Define acceptance threshold first".into()),
                suggested_next: vec!["Draft threshold doc".into()],
            },
            WorkerCardCapsule::Watchdog {
                severity: "critical".into(),
                trigger: "2-Strike repeated compile failure".into(),
                recommended_action: "Use Zero-History Escape Hatch".into(),
            },
        ];

        for cap in capsules {
            let capped = cap.sanitize_word_caps();
            let raw = serde_json::to_string(&capped).unwrap();
            let back: WorkerCardCapsule = serde_json::from_str(&raw).unwrap();
            assert_eq!(back, capped);
        }

        let capped_merge = WorkerCardCapsule::MergeLite {
            impact: (0..22).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" "),
            silent_decision: None,
            unchecked: None,
            after_merge: Some("1 2 3 4 5 6 7 8 9 10 11 12 13 14".into()),
        }
        .sanitize_word_caps();
        if let WorkerCardCapsule::MergeLite {
            impact, after_merge, ..
        } = capped_merge
        {
            assert_eq!(impact.split_whitespace().count(), 15);
            assert_eq!(after_merge.unwrap().split_whitespace().count(), 12);
        } else {
            panic!("expected MergeLite");
        }
    }

    #[test]
    fn pinned_annotation_formats_deterministically_for_revision() {
        let pin = PinnedAnnotation {
            id: "pin-1".into(),
            viewport: "desktop".into(),
            x_pct: 42.4,
            y_pct: 18.2,
            note: "Badge overlaps \"title\"".into(),
        };
        assert_eq!(
            pin.format_for_revision(),
            "[Pin @ desktop (42%, 18%): \"Badge overlaps 'title'\"]"
        );
    }

    #[test]
    fn renders_compact_ts_capsule_and_tool_namespaces() {
        let ts = render_capsule_ts_contract();
        assert!(ts.contains("namespace orca_card"));
        assert!(ts.contains("\"briefing\""));
        assert!(ts.contains("\"merge_lite\""));
        assert!(ts.contains("\"decision_fork\""));
        assert!(ts.contains("\"benchmark_perf\""));
        assert!(ts.contains("\"visual_ui\""));
        assert!(ts.contains("\"outbox_action\""));
        assert!(ts.contains("risk: Risk"));
        assert!(ts.len() < 1400, "TS contract should stay compact, got {} bytes", ts.len());

        let tools = render_tool_ts_namespace(
            "orca_work",
            &[(
                "dispatch",
                "{ goal: string; mode?: \"direct\" | \"campaign_pilot\" }",
                "Dispatch isolated worktree task",
            )],
        );
        assert!(tools.contains("namespace orca_work"));
        assert!(tools.contains("// Dispatch isolated worktree task"));
        assert!(tools.contains("type dispatch = (_:"));
    }

    #[test]
    fn streamable_card_parser_matches_shared_golden_fixtures() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/harmony_codec_golden.jsonl");
        let raw = std::fs::read_to_string(&path).expect("golden fixture must exist");
        let mut count = 0usize;

        for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let fx: serde_json::Value = serde_json::from_str(line).unwrap();
            let id = fx["id"].as_str().unwrap();
            let mut parser = StreamableCardParser::new();
            for chunk in fx["chunks"].as_array().unwrap() {
                parser.push_delta(chunk.as_str().unwrap());
            }
            let parsed = parser.finish();

            let expected_kind = fx["expected_kind"].as_str();
            assert_eq!(
                parsed.capsule.as_ref().map(|c| c.kind_str()),
                expected_kind,
                "fixture {id}: kind mismatch"
            );
            assert_eq!(
                parsed.used_lenient_fallback,
                fx["expected_lenient_fallback"].as_bool().unwrap(),
                "fixture {id}: lenient fallback mismatch"
            );

            let analysis_count = parsed
                .envelopes
                .iter()
                .filter(|e| e.channel == crate::OrcaChannel::Analysis)
                .count();
            assert_eq!(
                analysis_count,
                fx["expected_analysis_count"].as_u64().unwrap() as usize,
                "fixture {id}: analysis count mismatch"
            );

            let final_env = parsed
                .envelopes
                .iter()
                .rev()
                .find(|e| e.channel == crate::OrcaChannel::Final)
                .expect("every fixture should emit a Final envelope");
            assert_eq!(
                final_env.recipient.as_str(),
                fx["expected_recipient"].as_str().unwrap(),
                "fixture {id}: recipient mismatch"
            );
            assert_eq!(
                final_env.content_type.as_deref(),
                fx["expected_content_type"].as_str(),
                "fixture {id}: content_type mismatch"
            );

            if let Some(needle) = fx.get("expected_final_contains").and_then(|v| v.as_str()) {
                assert!(
                    parsed.final_text.contains(needle),
                    "fixture {id}: expected final_text to contain {needle:?}, got {:?}",
                    parsed.final_text
                );
            }
            if let Some(exp_words) = fx.get("expected_impact_words").and_then(|v| v.as_u64()) {
                match &parsed.capsule {
                    Some(WorkerCardCapsule::MergeLite { impact, .. }) => {
                        assert_eq!(impact.split_whitespace().count(), exp_words as usize);
                    }
                    other => panic!("fixture {id}: expected MergeLite, got {other:?}"),
                }
            }
            if let Some(exp_words) = fx.get("expected_after_merge_words").and_then(|v| v.as_u64()) {
                match &parsed.capsule {
                    Some(WorkerCardCapsule::MergeLite { after_merge, .. }) => {
                        assert_eq!(
                            after_merge.as_deref().unwrap().split_whitespace().count(),
                            exp_words as usize
                        );
                    }
                    other => panic!("fixture {id}: expected MergeLite, got {other:?}"),
                }
            }
            if let Some(exp_opts) = fx.get("expected_options_count").and_then(|v| v.as_u64()) {
                match &parsed.capsule {
                    Some(WorkerCardCapsule::DecisionFork { options, .. }) => {
                        assert_eq!(options.len(), exp_opts as usize);
                        if let Some(risk) = fx.get("expected_first_risk").and_then(|v| v.as_str()) {
                            assert_eq!(options[0].risk, risk);
                        }
                    }
                    other => panic!("fixture {id}: expected DecisionFork, got {other:?}"),
                }
            }
            count += 1;
        }
        assert_eq!(count, 6, "expected 6 shared golden fixtures");
    }

    #[test]
    fn briefing_capsule_and_verification_review_round_trip_preserve_markdown() {
        let raw = r#"## 一、当前主线
- 最新产物 `Novel_Project_v2/` 完整保留。

```rs
fn ok() -> bool { true }
```

```orca-card
{"kind":"briefing","headline":"工作区状态汇总","highlights":["主线完整","未修改文件"],"recommendation":"先定验收口径","suggested_next":["编写阈值表"]}
```"#;
        let mut parser = StreamableCardParser::new();
        parser.push_delta(raw);
        let parsed = parser.finish();
        assert!(!parsed.used_lenient_fallback);
        assert_eq!(parsed.capsule.as_ref().map(|c| c.kind_str()), Some("briefing"));
        assert!(parsed.final_text.contains("## 一、当前主线"));
        assert!(parsed.final_text.contains("fn ok() -> bool { true }"));
        assert!(!parsed.final_text.contains("orca-card"));

        let review = CardVerificationReview {
            status: "done".into(),
            verdict: "aligned".into(),
            answered_prompt: true,
            reviewer_model: "DeepSeek V4.1 Flash".into(),
            reviewer_family: "deepseek".into(),
            summary: "Directly answered status update request.".into(),
            gaps: vec![],
            suggested_kind: Some("briefing".into()),
            verified_at: "2026-12-29T19:00:00Z".into(),
        };
        let encoded = serde_json::to_string(&review).unwrap();
        let decoded: CardVerificationReview = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, review);
        assert!(encoded.contains("\"answeredPrompt\":true"));
        assert!(encoded.contains("\"suggestedKind\":\"briefing\""));
    }
}
