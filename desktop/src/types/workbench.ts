import type { McpServerConfig } from '../rpc'

export type WorkspaceMode = 'home' | 'mailbox' | 'bots' | 'build' | 'triage' | 'fleet' | 'memory'
export type BuildInspectorTab = 'diff' | 'editor' | 'war-room'
export type TriageTab = 'gates' | 'outbox' | 'queue'
export type MemoryTab = 'rules' | 'skills' | 'vault' | 'briefings' | 'health'
export type FleetOverviewTab = 'bots' | 'apps' | 'campaigns'

export type RightPaneTab =
  | 'editor'
  | 'diff'
  | 'vault'
  | 'inbox'
  | 'scorecard'
  | 'review'
  | 'outbox'
  | 'memory'

export interface ActionOutboxRecord {
  id: string
  bot_id: string
  project_id?: string | null
  work_item_id?: string | null
  app_name: string
  target_type:
    | 'jira_reply'
    | 'mr_note'
    | 'mr_create'
    | 'deploy_promote'
    | 'agent_dispatch'
    | 'ledger_write'
  target_ref?: string | null
  title: string
  preview_md: string
  payload_json: string
  evidence_status: 'verified' | 'partial_verified' | 'not_verified'
  likely_failure_point?: string | null
  status: 'pending' | 'approved' | 'executed' | 'rejected' | 'failed'
  edited_by_human: boolean
  decided_by?: string | null
  decided_at?: number | null
  execution_receipt?: string | null
  created_at: number
  updated_at: number
  executed_at?: number | null
}

export interface WorkdayBriefingRecord {
  id: string
  date_key: string
  anchor_kind: 'boot' | 'wrapup' | 'dreaming'
  status: 'quiet' | 'published' | 'notified'
  summary_md: string
  precheck_json: string
  unchecked_paths: string[]
  artifact_path?: string | null
  acknowledged_at?: number | null
  created_at: number
}

export interface WatchdogRunRecord {
  id: number
  overall_status: 'quiet' | 'warn' | 'alert'
  report_json: string
  created_at: number
}

export interface KnowledgeEntryRecord {
  id: string
  scope: 'bot' | 'app' | 'global'
  scope_id?: string | null
  kind: 'pattern' | 'anti_pattern' | 'ruling' | 'judgment'
  status: 'candidate' | 'active' | 'retired'
  trust_tier: 'trusted_kernel' | 'advisory'
  title: string
  body: string
  applies_when?: string | null
  failure_boundary?: string | null
  provenance_json: string
  evidence_status: 'verified' | 'partial_verified' | 'not_verified'
  evidence_ref?: string | null
  conflict_with?: string | null
  manual_override: boolean
  citation_count: number
  distinct_projects: string[]
  expires_at?: number | null
  created_at: number
  updated_at: number
  promoted_by?: string | null
  promoted_at?: number | null
  source_file?: string | null
  source_hash?: string | null
  trigger_traits: string[]
  authority_level: 'workaround' | 'project_adr' | 'stack_rule' | 'global_standard' | string
  superseded_by?: string | null
  invalidates_when?: string | null
  last_verified_at?: number | null
}

export interface LedgerSyncReport {
  files_scanned: number
  entries_upserted: number
  entries_deleted: number
  entries_skipped_manual_override: number
  warnings: string[]
}

export interface GovernanceMetrics {
  briefings_published: number
  briefings_opened: number
  briefings_ignored: number
  ignore_rate: number
  candidates_created: number
  candidates_promoted: number
  candidates_edited: number
  candidates_rejected: number
  handoffs_edited: number
  undo_rate: number
  active_global_entries: number
  reused_global_entries: number
  open_waivers: number
  expired_waivers: number
}

export type WorkItemState =
  | 'queued'
  | 'leased'
  | 'executing'
  | 'waiting_for_answer'
  | 'eval_running'
  | 'critic_review'
  | 'review_ready'
  | 'decided'
  | 'distilled'
  | 'failed'

export interface PendingQuestionOption {
  id: string
  label: string
  description?: string | null
  recommended: boolean
}

export interface PendingQuestionRecord {
  id: string
  work_item_id: string
  owner_bot: BotId
  chat_id?: string | null
  question: string
  options: PendingQuestionOption[]
  recommended_option?: string | null
  status: 'open' | 'answered' | 'dismissed' | string
  answer_text?: string | null
  answered_by?: string | null
  created_at: number
  answered_at?: number | null
}

export interface SkillRecord {
  id: string
  name: string
  description: string
  traits: string[]
  bot_roles: string[]
  path_globs: string[]
  applies_when?: string | null
  failure_boundary?: string | null
  dir_path: string
  skill_file: string
  source: string
  status: 'active' | 'candidate' | 'retired' | string
  manual_override: boolean
  assigned_count: number
  invoked_count: number
  helped_count: number
  harmed_count: number
  last_used_at?: number | null
  content_sha256: string
  updated_at: number
}

export interface SkillHealthAlert {
  skill_id: string
  name: string
  reason: string
  assigned_count: number
  invoked_count: number
  helped_count: number
  harmed_count: number
}

export interface BotWorktreeCleanupResult {
  dry_run: boolean
  candidates: Array<{
    worktree_id: string
    project_id: string
    branch: string
    path: string
    created_at: number
  }>
  cleaned: string[]
  skipped: Array<{
    worktree_id: string
    branch: string
    reason: string
  }>
}

export type AppKind = 'web' | 'service' | 'etl' | 'openshift'
export type BotId = 'lead' | 'worker' | 'ea'

export type ReviewDecision = 'approve' | 'approve_with_note' | 'request_changes' | 'skip' | 'reject'
export type ReviewViewport = 'desktop' | 'mobile' | string

export interface WorkItem {
  id: string
  app_id: string
  app_kind: AppKind
  owner_bot: BotId
  dedupe_key: string
  title: string
  state: WorkItemState
  priority: number
  attempt: number
  max_attempts: number
  lease_owner?: string | null
  lease_expires_at?: number | null
  last_error?: string | null
  payload?: unknown
  eval_digest?: string | null
  critic_digest?: string | null
  gate_digest?: string | null
  pack_digest?: string | null
  created_at: number
  updated_at: number
}

export interface DecisionOption {
  id: string
  label: string
  description: string
  recommended: boolean
}

export interface DecisionSummary {
  headline: string
  recommendation: string
  rationale: string
  risks: string[]
  likely_failure_point?: string | null
  strongest_counter_argument?: string | null
}

export interface EvidenceRef {
  id: string
  kind: string
  title: string
  path?: string | null
  digest?: string | null
}

export interface PinnedComment {
  id: string
  x: number
  y: number
  w: number
  h: number
  viewport: ReviewViewport
  note: string
}

export interface LineComment {
  file: string
  startLine: number
  endLine: number
  chapter?: number
  note: string
}

export interface DaemonLineComment {
  file: string
  start_line: number
  end_line: number
  chapter?: number | null
  note: string
}

/** Rust daemon ReviewVerdict shape (snake_case). */
export interface DaemonReviewVerdict {
  decision: ReviewDecision
  selected_option_id?: string | null
  note?: string | null
  pinned_comments: PinnedComment[]
  line_comments?: DaemonLineComment[]
  save_as_golden: boolean
  decided_at: number
}

/** Iframe postMessage ReviewVerdict payload shape (camelCase per #5). */
export interface ReviewVerdict {
  decision: ReviewDecision
  selectedOptionId?: string
  note?: string
  pinnedComments: PinnedComment[]
  lineComments?: LineComment[]
  saveAsGolden?: boolean
}

export interface DecisionGate {
  id: string
  work_item_id: string
  app_id: string
  owner_bot: BotId
  title: string
  summary: DecisionSummary
  options: DecisionOption[]
  evidence: EvidenceRef[]
  verdict?: DaemonReviewVerdict | null
  created_at: number
  updated_at: number
}

export interface DecisionGateSummary {
  id: string
  work_item_id: string
  app_id: string
  owner_bot: BotId
  title: string
  state: WorkItemState
  has_verdict: boolean
  decision?: ReviewDecision | null
  created_at: number
  updated_at: number
}

export type ReviewTheme = 'dark' | 'light' | 'sanguo'
export type ReviewHostAction = 'next' | 'prev' | 'palette' | 'toggle_sidebar'

export type UpgradePolicy = 'exact' | 'propose_after_eval' | 'auto_after_eval'

export interface ModelPolicy {
  provider: string
  family: string
  pinned_model: string
  effort?: string | null
  upgrade_policy: UpgradePolicy
  fallback_models: string[]
  on_missing_pin: 'fail_closed' | 'fallback_and_alert'
}

export interface ModelUpgradeProposal {
  bot_id: BotId
  role: string
  family: string
  current_model: string
  candidate_model: string
  policy: UpgradePolicy
  status: string
}

export type WorkLane = 'ops' | 'campaign'
export type TrackKind = 'infra' | 'code' | 'data' | 'qa'
export type WaveState =
  | 'planned'
  | 'ready'
  | 'active'
  | 'soak'
  | 'wave_gate'
  | 'completed'
  | 'rolled_back'

export interface WaveRecord {
  id: string
  campaign_id: string
  name: string
  state: WaveState
  order_index: number
  app_ids: string[]
  soak_passed: boolean
  created_at: number
  updated_at: number
}

export interface BotSummary {
  bot_id: BotId
  display_name: string
  active_items: number
  review_ready_count: number
  last_run_at?: number | null
  model_policy?: ModelPolicy | null
  review_pair?: string | null
  pending_upgrade?: ModelUpgradeProposal | null
}

export interface BotMetrics {
  bot_id: BotId
  total_decided: number
  false_pass_rate: number
  false_escalation_rate: number
  root_cause_hit_rate: number
  avg_gate_time_ms: number
  clean_streak: number
}

export interface AppCard {
  app_id: string
  name: string
  app_kind: AppKind
  locked_by?: string | null
  active_work_items: number
  pending_gates: number
}

export interface CampaignSummary {
  id: string
  title: string
  total_items: number
  decided_items: number
  failed_items: number
  created_at: number
}

export interface GoldenEvalCase {
  id: string
  app_id: string
  work_item_id: string
  title: string
  expected_decision: ReviewDecision
  created_at: number
}

export interface GoldenEvalSummary {
  total_cases: number
  passed_cases: number
  failed_cases: number
  last_run_at?: number | null
}

export interface EvalReportResult {
  summary: GoldenEvalSummary
  cases: GoldenEvalCase[]
}

export type DiffViewMode = 'unified' | 'side-by-side' | 'combined'
export type DiffScope = 'unstaged' | 'staged' | 'branch'
export type SettingsTab = 'project' | 'routing' | 'skills' | 'mcp' | 'hooks'

export interface WorktreeGitSummary {
  dirtyCount: number
  ahead: number
  behind: number
  branch?: string | null
  timestamp: number
}

export interface McpRuntimeStatus {
  id?: string
  running?: boolean
  pid?: number | null
  config_digest?: string | null
  started_at?: number | null
  last_error?: string | null
  [key: string]: unknown
}

export interface McpServerListItem {
  config: McpServerConfig
  config_digest: string
  source: string
  runtime: McpRuntimeStatus | null
}

export interface ParsedDiffLine {
  type: 'context' | 'add' | 'del' | 'meta'
  content: string
  oldLine: number | null
  newLine: number | null
}

export interface ParsedDiffHunk {
  header: string
  oldStart: number
  oldCount: number
  newStart: number
  newCount: number
  lines: ParsedDiffLine[]
}

export interface ParsedDiffFile {
  oldPath: string
  newPath: string
  displayPath: string
  hunks: ParsedDiffHunk[]
  additions: number
  deletions: number
  isBinary: boolean
}
