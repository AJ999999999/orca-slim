use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Validates a strict identifier slug (`^[A-Za-z0-9_-]{1,64}$`), rejecting `..`, `/`, `\`, and empty strings.
pub fn validate_slug(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("slug cannot be empty".into());
    }
    if id.len() > 64 {
        return Err(format!("slug exceeds 64 characters: {}", id.len()));
    }
    if id.contains("..") || id.contains('/') || id.contains('\\') {
        return Err(format!("slug contains forbidden path characters: {id}"));
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!("slug contains invalid characters: {id}"));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemState {
    Queued,
    Leased,
    Executing,
    WaitingForAnswer,
    EvalRunning,
    CriticReview,
    ReviewReady,
    Decided,
    Distilled,
    Failed,
}

impl WorkItemState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Leased => "leased",
            Self::Executing => "executing",
            Self::WaitingForAnswer => "waiting_for_answer",
            Self::EvalRunning => "eval_running",
            Self::CriticReview => "critic_review",
            Self::ReviewReady => "review_ready",
            Self::Decided => "decided",
            Self::Distilled => "distilled",
            Self::Failed => "failed",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(Self::Queued),
            "leased" => Some(Self::Leased),
            "executing" => Some(Self::Executing),
            "waiting_for_answer" => Some(Self::WaitingForAnswer),
            "eval_running" => Some(Self::EvalRunning),
            "critic_review" => Some(Self::CriticReview),
            "review_ready" => Some(Self::ReviewReady),
            "decided" => Some(Self::Decided),
            "distilled" => Some(Self::Distilled),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub fn allowed_transitions(&self) -> &'static [WorkItemState] {
        match self {
            Self::Queued => &[Self::Leased, Self::Failed],
            Self::Leased => &[Self::Executing, Self::Queued, Self::Failed],
            Self::Executing => &[
                Self::WaitingForAnswer,
                Self::EvalRunning,
                Self::Queued,
                Self::Failed,
            ],
            Self::WaitingForAnswer => &[Self::Queued, Self::Failed],
            Self::EvalRunning => &[
                Self::CriticReview,
                Self::Executing,
                Self::Queued,
                Self::Failed,
            ],
            Self::CriticReview => &[
                Self::ReviewReady,
                Self::Executing,
                Self::Queued,
                Self::Failed,
            ],
            Self::ReviewReady => &[Self::Decided, Self::Executing, Self::Failed],
            Self::Decided => &[Self::Distilled, Self::Queued, Self::Failed],
            Self::Distilled => &[],
            Self::Failed => &[Self::Queued],
        }
    }

    pub fn can_transition_to(&self, next: WorkItemState) -> bool {
        self.allowed_transitions().contains(&next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppKind {
    Web,
    Service,
    Etl,
    Openshift,
}

impl AppKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Service => "service",
            Self::Etl => "etl",
            Self::Openshift => "openshift",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "web" => Some(Self::Web),
            "service" => Some(Self::Service),
            "etl" => Some(Self::Etl),
            "openshift" => Some(Self::Openshift),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotId {
    #[serde(alias = "cos")]
    Lead,
    #[serde(
        alias = "app",
        alias = "etl",
        alias = "sre",
        alias = "cicd",
        alias = "triage"
    )]
    Worker,
    Ea,
}

impl BotId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Worker => "worker",
            Self::Ea => "ea",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "lead" | "cos" => Some(Self::Lead),
            "worker" | "app" | "etl" | "sre" | "cicd" | "triage" => Some(Self::Worker),
            "ea" => Some(Self::Ea),
            _ => None,
        }
    }

    /// Maps legacy specialist bot slugs (`sre`, `cicd`, `triage`, `app`, `etl`) to their
    /// default runtime `role_profile` on the universal `worker`.
    pub fn legacy_profile(raw: &str) -> Option<&'static str> {
        match raw {
            "sre" => Some("readonly-diag"),
            "triage" => Some("issue-triage"),
            "app" => Some("code-builder"),
            "etl" => Some("data-builder"),
            "cicd" => Some("ci-builder"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkLane {
    #[default]
    Ops,
    Campaign,
}

impl WorkLane {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ops => "ops",
            Self::Campaign => "campaign",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "ops" => Some(Self::Ops),
            "campaign" => Some(Self::Campaign),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Infra,
    Code,
    Data,
    Qa,
}

impl TrackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Infra => "infra",
            Self::Code => "code",
            Self::Data => "data",
            Self::Qa => "qa",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "infra" => Some(Self::Infra),
            "code" => Some(Self::Code),
            "data" => Some(Self::Data),
            "qa" => Some(Self::Qa),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextScope {
    Session,
    App,
    Campaign,
    Global,
}

impl ContextScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::App => "app",
            Self::Campaign => "campaign",
            Self::Global => "global",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    Code,
    TestSpec,
    FixtureData,
    EnvInfra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveState {
    Planned,
    Ready,
    Active,
    Soak,
    WaveGate,
    Completed,
    RolledBack,
}

impl WaveState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Ready => "ready",
            Self::Active => "active",
            Self::Soak => "soak",
            Self::WaveGate => "wave_gate",
            Self::Completed => "completed",
            Self::RolledBack => "rolled_back",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "planned" => Some(Self::Planned),
            "ready" => Some(Self::Ready),
            "active" => Some(Self::Active),
            "soak" => Some(Self::Soak),
            "wave_gate" => Some(Self::WaveGate),
            "completed" => Some(Self::Completed),
            "rolled_back" => Some(Self::RolledBack),
            _ => None,
        }
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Planned, Self::Ready | Self::RolledBack)
                | (Self::Ready, Self::Active | Self::RolledBack)
                | (Self::Active, Self::Soak | Self::WaveGate | Self::RolledBack)
                | (Self::Soak, Self::WaveGate | Self::Active | Self::RolledBack)
                | (Self::WaveGate, Self::Completed | Self::Active | Self::RolledBack)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveRecord {
    pub id: String,
    pub campaign_id: String,
    pub name: String,
    pub state: WaveState,
    pub order_index: i32,
    #[serde(default)]
    pub app_ids: Vec<String>,
    #[serde(default)]
    pub soak_passed: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemonstrationPlan {
    pub restatement: String,
    pub concrete_example: String,
    #[serde(default)]
    pub open_questions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkItem {
    pub id: String,
    pub app_id: String,
    pub app_kind: AppKind,
    pub owner_bot: BotId,
    pub dedupe_key: String,
    pub title: String,
    pub state: WorkItemState,
    #[serde(default)]
    pub lane: WorkLane,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wave_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackKind>,
    pub priority: i32,
    pub attempt: i32,
    pub max_attempts: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default)]
    pub payload: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critic_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_soul_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_memory_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_card_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critic_wrong_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critic_doubtful_count: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLock {
    pub app_id: String,
    pub owner_id: String,
    pub work_item_id: String,
    pub acquired_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedFact {
    pub claim: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

fn default_evidence_status() -> String {
    "not_verified".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkHandoffPacket {
    pub work_item_id: String,
    pub app_id: String,
    pub owner_bot: BotId,
    pub goal: String,
    #[serde(default)]
    pub verified_facts: Vec<VerifiedFact>,
    #[serde(default)]
    pub modified_files: Vec<String>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default = "default_evidence_status")]
    pub evidence_status: String,
    #[serde(default)]
    pub unchecked_paths: Vec<String>,
    #[serde(default)]
    pub excluded_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub likely_failure_point: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strongest_counter_argument: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalCheck {
    pub name: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub duration_ms: u64,
    #[serde(default = "default_evidence_status")]
    pub evidence_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalReport {
    pub work_item_id: String,
    pub passed: bool,
    #[serde(default)]
    pub checks: Vec<EvalCheck>,
    pub summary: String,
    pub created_at: i64,
    #[serde(default = "default_evidence_status")]
    pub evidence_status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimVerdict {
    Pass,
    Doubtful,
    Wrong,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimCheck {
    pub claim: String,
    pub verdict: ClaimVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriticReport {
    pub work_item_id: String,
    pub writer_session_id: String,
    pub critic_session_id: String,
    #[serde(default)]
    pub claims: Vec<ClaimCheck>,
    pub wrong_count: u32,
    pub doubtful_count: u32,
    pub summary: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictDecision {
    Approve,
    ApproveWithNote,
    RequestChanges,
    Skip,
    Reject,
}

impl VerdictDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::ApproveWithNote => "approve_with_note",
            Self::RequestChanges => "request_changes",
            Self::Skip => "skip",
            Self::Reject => "reject",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "approve" => Some(Self::Approve),
            "approve_with_note" => Some(Self::ApproveWithNote),
            "request_changes" => Some(Self::RequestChanges),
            "skip" => Some(Self::Skip),
            "reject" => Some(Self::Reject),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinnedComment {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub viewport: String,
    pub note: String,
}

impl PinnedComment {
    pub fn validate_coords(&self) -> Result<(), String> {
        for (name, val) in [("x", self.x), ("y", self.y), ("w", self.w), ("h", self.h)] {
            if !val.is_finite() || !(0.0..=1.0).contains(&val) {
                return Err(format!("pinned comment coordinate {name} out of [0, 1]: {val}"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineComment {
    pub file: String,
    pub start_line: u32,
    pub end_line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<u32>,
    pub note: String,
}

impl LineComment {
    pub fn validate(&self) -> Result<(), String> {
        let f = self.file.trim();
        if f.is_empty() || f.len() > 300 || f.contains('\0') || f.contains("..") {
            return Err(format!("invalid line comment file: {}", self.file));
        }
        if self.start_line == 0 || self.end_line < self.start_line {
            return Err(format!(
                "invalid line comment range: {}-{}",
                self.start_line, self.end_line
            ));
        }
        if self.note.trim().is_empty() || self.note.len() > 2000 {
            return Err("line comment note must be 1..=2000 chars".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewVerdict {
    pub decision: VerdictDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_option_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default)]
    pub pinned_comments: Vec<PinnedComment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line_comments: Vec<LineComment>,
    #[serde(default)]
    pub save_as_golden: bool,
    pub decided_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionOption {
    pub id: String,
    pub label: String,
    pub description: String,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionSummary {
    pub headline: String,
    pub recommendation: String,
    pub rationale: String,
    #[serde(default)]
    pub risks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub likely_failure_point: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strongest_counter_argument: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRef {
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionGate {
    pub id: String,
    pub work_item_id: String,
    pub app_id: String,
    pub owner_bot: BotId,
    pub title: String,
    pub summary: DecisionSummary,
    #[serde(default)]
    pub options: Vec<DecisionOption>,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<ReviewVerdict>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionGateSummary {
    pub id: String,
    pub work_item_id: String,
    pub app_id: String,
    pub owner_bot: BotId,
    pub title: String,
    pub state: WorkItemState,
    pub has_verdict: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<VerdictDecision>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpgradePolicy {
    Exact,
    #[default]
    ProposeAfterEval,
    AutoAfterEval,
}

impl UpgradePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::ProposeAfterEval => "propose_after_eval",
            Self::AutoAfterEval => "auto_after_eval",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MissingPinBehavior {
    #[default]
    FailClosed,
    FallbackAndAlert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPolicy {
    pub provider: String,
    pub family: String,
    pub pinned_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default)]
    pub upgrade_policy: UpgradePolicy,
    #[serde(default)]
    pub fallback_models: Vec<String>,
    #[serde(default)]
    pub on_missing_pin: MissingPinBehavior,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPipelineExit {
    #[serde(default)]
    pub wrong_count: u64,
    #[serde(default)]
    pub blocking_doubtful_count: u64,
}

impl Default for ReviewPipelineExit {
    fn default() -> Self {
        Self {
            wrong_count: 0,
            blocking_doubtful_count: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPipelineStep {
    pub role: String,
    #[serde(default)]
    pub use_bot_model: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default)]
    pub upgrade_policy: UpgradePolicy,
    #[serde(default)]
    pub shared_chat_history: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soul_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPipelineConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_max_rounds")]
    pub max_rounds: u32,
    #[serde(default)]
    pub exit_when: ReviewPipelineExit,
    #[serde(default = "default_on_exhausted")]
    pub on_exhausted: String,
    #[serde(default = "default_true")]
    pub dispatch_only_after_review: bool,
    #[serde(default)]
    pub steps: Vec<ReviewPipelineStep>,
}

fn default_max_rounds() -> u32 {
    3
}

fn default_on_exhausted() -> String {
    "escalate_decision_gate".into()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelUpgradeProposal {
    pub bot_id: BotId,
    pub role: String,
    pub family: String,
    pub current_model: String,
    pub candidate_model: String,
    pub policy: UpgradePolicy,
    /// `"available"` | `"logged_only"` | `"awaiting_eval"` | `"ready_for_gate"` | `"auto_eligible"` | `"applied"`
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotSummary {
    pub bot_id: BotId,
    pub display_name: String,
    pub active_items: u64,
    pub review_ready_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_policy: Option<ModelPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_pair: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_upgrade: Option<ModelUpgradeProposal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotMetrics {
    pub bot_id: BotId,
    pub total_decided: u64,
    pub false_pass_rate: f64,
    pub false_escalation_rate: f64,
    pub root_cause_hit_rate: f64,
    pub avg_gate_time_ms: f64,
    pub clean_streak: u64,
    /// Human rejected a gate that the critic had passed (`critic_wrong_count == 0`).
    #[serde(default)]
    pub critic_false_pass_count: u64,
    /// Work items bounced at the critic stage (`critic_wrong_count > 0`).
    #[serde(default)]
    pub writer_rejected_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCard {
    pub app_id: String,
    pub name: String,
    pub app_kind: AppKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked_by: Option<String>,
    pub active_work_items: u64,
    pub pending_gates: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CampaignSummary {
    pub id: String,
    pub title: String,
    pub total_items: u64,
    pub decided_items: u64,
    pub failed_items: u64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenEvalCase {
    pub id: String,
    pub app_id: String,
    pub work_item_id: String,
    pub title: String,
    pub expected_decision: VerdictDecision,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenEvalSummary {
    pub total_cases: u64,
    pub passed_cases: u64,
    pub failed_cases: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingQuestionOption {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingQuestionRecord {
    pub id: String,
    pub work_item_id: String,
    pub owner_bot: BotId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    pub question: String,
    #[serde(default)]
    pub options: Vec<PendingQuestionOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_option: Option<String>,
    /// `"open"` | `"answered"` | `"dismissed"`
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<String>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_packet_defaults_to_not_verified_and_carries_anti_gricean_fields() {
        let legacy = r#"{"work_item_id":"wi-1","app_id":"app","owner_bot":"app","goal":"g","created_at":1}"#;
        let packet: WorkHandoffPacket = serde_json::from_str(legacy).unwrap();
        assert_eq!(packet.evidence_status, "not_verified");
        assert!(packet.unchecked_paths.is_empty());
        assert!(packet.excluded_scopes.is_empty());
        let value = serde_json::to_value(&packet).unwrap();
        assert_eq!(value["evidence_status"], "not_verified");
        assert!(value.get("unchecked_paths").is_some());
        assert!(value.get("excluded_scopes").is_some());
    }

    #[test]
    fn eval_report_defaults_missing_evidence_status_to_not_verified() {
        let legacy = r#"{"work_item_id":"wi-1","passed":true,"checks":[{"name":"unit","passed":true,"duration_ms":1}],"summary":"ok","created_at":1}"#;
        let report: EvalReport = serde_json::from_str(legacy).unwrap();
        assert_eq!(report.evidence_status, "not_verified");
        assert_eq!(report.checks[0].evidence_status, "not_verified");
    }

    #[test]
    fn validate_slug_rejects_traversal_and_invalid_chars() {
        assert!(validate_slug("app-1_test").is_ok());
        assert!(validate_slug("a").is_ok());
        assert!(validate_slug(&"x".repeat(64)).is_ok());

        assert!(validate_slug("").is_err());
        assert!(validate_slug(&"x".repeat(65)).is_err());
        assert!(validate_slug("../etc").is_err());
        assert!(validate_slug("foo..bar").is_err());
        assert!(validate_slug("foo/bar").is_err());
        assert!(validate_slug("foo\\bar").is_err());
        assert!(validate_slug("foo bar").is_err());
    }
}
