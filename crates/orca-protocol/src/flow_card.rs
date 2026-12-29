use serde::{Deserialize, Serialize};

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
    pub raw_output: Option<String>,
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
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FlowCardHydrated {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touched_files: Option<Vec<FlowTouchedFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_peek: Option<String>,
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
}
