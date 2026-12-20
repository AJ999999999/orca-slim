import type { McpServerConfig } from '../rpc'

export type RightPaneTab = 'editor' | 'diff' | 'vault' | 'inbox' | 'scorecard' | 'review'

export type WorkItemState =
  | 'queued'
  | 'leased'
  | 'executing'
  | 'eval_running'
  | 'critic_review'
  | 'review_ready'
  | 'decided'
  | 'distilled'
  | 'failed'

export type AppKind = 'web' | 'service' | 'etl' | 'openshift'
export type BotId = 'cos' | 'sre' | 'cicd' | 'triage' | 'app' | 'etl'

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

/** Rust daemon ReviewVerdict shape (snake_case). */
export interface DaemonReviewVerdict {
  decision: ReviewDecision
  selected_option_id?: string | null
  note?: string | null
  pinned_comments: PinnedComment[]
  save_as_golden: boolean
  decided_at: number
}

/** Iframe postMessage ReviewVerdict payload shape (camelCase per #5). */
export interface ReviewVerdict {
  decision: ReviewDecision
  selectedOptionId?: string
  note?: string
  pinnedComments: PinnedComment[]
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

export type ReviewTheme = 'dark' | 'light'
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
export type SettingsTab = 'project' | 'mcp' | 'hooks'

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
