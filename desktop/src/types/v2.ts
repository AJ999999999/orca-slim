export type V2MailboxFolder =
  | 'inbox'
  | 'flagged'
  | 'reminders'
  | 'auto_approved'
  | 'ea_maintenance'
  | 'support_queue'
  | 'zpd_digest'
  | 'archive'

export type V2CardSeverity = 'red' | 'yellow' | 'blue' | 'purple' | 'green' | 'gray'

export type V2CardType =
  | 'pilot_review'
  | 'guard_ask'
  | 'pushback'
  | 'review_verdict'
  | 'tournament'
  | 'waiver_reminder'
  | 'sleep_proposal'
  | 'auto_approved_audit'
  | 'ea_maintenance'
  | 'support_triage'
  | 'zpd_digest'

export type V2Difficulty = 'easy' | 'medium' | 'difficult'
export type V2DispatchMode = 'direct' | 'campaign_pilot' | 'tournament' | 'terminal'
export type V2DetailTab = 'summary' | 'diff' | 'milestones' | 'handoff' | 'second_opinion'
export type V2BotPermission = 'read-only' | 'proposal-only' | 'worktree-write'

export interface V2CardHeader {
  title: string
  breadcrumb: string
  executor_model: string
  reviewer_model: string | null
  difficulty: V2Difficulty
}

export interface V2TenSecondBox {
  done: string
  proof: string
  unproven: string[]
  silent_decisions: string[]
}

export interface V2CardGates {
  kripke: 'true' | 'false' | 'ungrounded'
  danger_flags: string[]
  unchecked_paths: string[]
  can_quick_approve: boolean
}

export interface V2CompressedMilestone {
  phase: string
  label: string
  raw_tool_count: number
  status: string
}

export interface V2SecondOpinion {
  reviewer_model: string
  reviewer_family: string
  verdict: string
  note: string
  requested_at: string
}

export interface V2CardAttachments {
  review_html_path: string | null
  diff_ref: string | null
  tournament_gems: string[]
  second_opinion: V2SecondOpinion | null
}

export interface V2CardSummary {
  mailbox_folder: string
  card_type: V2CardType
  severity: V2CardSeverity
  header: V2CardHeader
  ten_second_box: V2TenSecondBox
  gates: V2CardGates
  compressed_milestones: V2CompressedMilestone[]
  attachments: V2CardAttachments
  actions: string[]
}

export interface V2CardReply {
  text: string
  at: string
  from: 'human' | 'bot'
}

export type V2CardArchetype = 'merge' | 'decision' | 'note'

export interface V2ChangedFileStat {
  path: string
  added: number
  removed: number
}

export interface V2VerificationRow {
  command: string
  label: string
  passed: boolean
  summary: string
  output_excerpt: string
}

export interface V2VisualProofItem {
  label: string
  rel_path: string
}

export interface V2DecisionChoice {
  id: string
  label: string
  summary: string
  gets: string
  gives_up: string
  recommended: boolean
  is_default: boolean
}

export interface V2RiskAxis {
  id: string
  label: string
  rating: 'low' | 'medium' | 'high'
  reason: string
}

export interface V2TimeBreakdown {
  working_sec: number
  checks_sec: number
  waiting_sec: number
  total_sec: number
}

export interface V2CardStory {
  why: string
  what_changed: string[]
  not_checked: string[]
  obligations: string[]
}

export interface V2CardResolution {
  status: 'merged' | 'approved' | 'discarded' | 'conflict' | 'revising' | 'revised' | 'reverted' | 'archived' | 'error'
  action: string
  at: string
  summary: string
  task_branch?: string | null
  target_branch?: string | null
  commit_sha?: string | null
  revert_sha?: string | null
  files_merged?: string[]
  worktree_cleaned?: boolean
  worktree_path?: string | null
  precedent_id?: string | null
  choice_label?: string | null
  error?: string | null
  reopened_at?: string | null
}

export interface V2CardRecord {
  id: string
  campaign_id: string | null
  project_id: string
  project_name?: string
  run_id: string | null
  session_id?: string | null
  worktree_id?: string | null
  worktree_path?: string | null
  isolated_worktree?: boolean
  task_branch?: string | null
  base_branch?: string | null
  resolution?: V2CardResolution | null
  checked_obligations?: number[]
  flow_card?: FlowCard
  mailbox_folder: Exclude<V2MailboxFolder, 'flagged' | 'reminders'>
  card_type: V2CardType
  severity: V2CardSeverity
  title: string
  summary: V2CardSummary
  diff_preview: string
  assistant_summary?: string
  raw_log?: string
  changed_files?: string[]
  changed_file_stats?: V2ChangedFileStat[]
  archetype?: V2CardArchetype
  story?: V2CardStory
  risk_profile?: V2RiskAxis[]
  verification_rows?: V2VerificationRow[]
  visual_proof?: V2VisualProofItem[]
  choices?: V2DecisionChoice[]
  obligations?: string[]
  time_breakdown?: V2TimeBreakdown
  review_html?: string
  living_handoff: V2LivingHandoff
  replies: V2CardReply[]
  is_read: boolean
  is_flagged: boolean
  remind_at: string | null
  status: 'inbox' | 'approved' | 'rejected' | 'archived'
  created_at: string
  updated_at: string
}

export interface V2RunRecord {
  id: string
  project_id: string
  project_name: string
  worktree_id: string | null
  session_id: string | null
  bot_id?: string | null
  goal: string
  dispatch_mode: string
  difficulty: V2Difficulty
  model: string
  kripke: 'true' | 'false' | 'ungrounded'
  lifecycle: 'staged' | 'sealed' | 'discarded'
  created_at: string
  sealed_at: string | null
}

export interface V2LivingHandoff {
  version: number
  workstream_id: string
  goal: string
  completed: string[]
  in_progress: string[]
  blockers: string[]
  open_questions: string[]
  next_step: string
}

export type V2DagNodeStatus = 'pending' | 'ready' | 'running' | 'sealed' | 'paused' | 'blocked'

export interface V2DagNode {
  id: string
  label: string
  depends_on: string[]
  est_minutes: number
  model: string
  role: string
  is_critical_path: boolean
  status: V2DagNodeStatus
  kripke: 'true' | 'false' | 'ungrounded'
  latest_milestone: string
  handoff: V2LivingHandoff
  milestones: V2CompressedMilestone[]
  danger_flags: string[]
  steering_notes: string[]
}

export interface V2BotManifest {
  id: string
  name: string
  icon: string
  color: string
  enabled: boolean
  trigger: string
  mailbox_folder: string
  default_difficulty: V2Difficulty
  model_override: string | null
  permission: V2BotPermission
  allowed_skills: string[]
  allowed_mcps: string[]
  soul_md: string
  memory_md: string
}

export interface V2MorningHealth {
  daemon_ok: boolean
  expired_waivers: number
  sleep_pending: number
  orphan_worktrees: number
}

export interface V2LiveModelEntry {
  id: string
  name: string
  family: string
  version: [number, number, number]
  is_auto: boolean
  is_paid: boolean
  is_regional: boolean
}

export interface V2ResolvedTierRoute {
  difficulty: V2Difficulty
  executor_id: string
  executor_name: string
  executor_family: string
  reviewer_id: string
  reviewer_name: string
  reviewer_family: string
}

export interface V2RoutingConfig {
  easy_model: string
  medium_model: string
  difficult_model: string
  easy_reviewer: string
  medium_reviewer: string
  difficult_reviewer: string
  auto_upgrade_latest: boolean
  review_preferences: Record<string, string[]>
  max_concurrent_worktrees: number
  clerk_concurrency: number
  sleep_hour_local: number
}

export interface V2LiveModelCatalog {
  source: string
  models: V2LiveModelEntry[]
  routes: Record<string, V2ResolvedTierRoute>
  updated_at: string
}

// ============================================================================
// Orca Slim v2.2 Polymorphic Flow Card Contracts (mirrors orca-protocol/flow_card.rs)
// ============================================================================

export interface DecisionForkOption {
  title: string
  recommended?: boolean
  gets: string
  trade_off: string
  risk: 'low' | 'med' | 'high' | string
  scope: string
  reversible: 'yes' | 'partial' | 'no' | string
}

export interface OutboxTargetRef {
  type: 'deploy_promote' | 'jira_reply' | 'gitlab_mr' | string
  ref: string
  status?: 'pending' | 'succeeded' | 'failed'
}

export type WorkerCardCapsule =
  | {
      kind: 'merge_lite'
      impact: string
      silent_decision?: string
      unchecked?: string
      after_merge?: string
    }
  | {
      kind: 'decision_fork'
      anchor: string
      discovery: string
      options: DecisionForkOption[]
    }
  | {
      kind: 'benchmark_perf'
      baseline_path: string
      candidate_path: string
      change_chips: string[]
      unchecked?: string
    }
  | {
      kind: 'visual_ui'
      report_path: string
      unchecked?: string
    }
  | {
      kind: 'outbox_action'
      targets: OutboxTargetRef[]
      command?: string
      message_md?: string
      likely_failure_point: string
      rollback_cmd: string
      edited_by_human?: boolean
    }
  | {
      kind: 'briefing'
      headline: string
      highlights?: string[]
      recommendation?: string
      suggested_next?: string[]
    }
  | {
      kind: 'watchdog'
      severity: 'info' | 'warn' | 'critical' | string
      trigger: string
      recommended_action: string
    }

export interface CardVerificationReview {
  status: 'running' | 'done' | 'error' | string
  verdict: 'aligned' | 'partial' | 'misaligned' | 'pending' | 'error' | string
  answeredPrompt: boolean
  reviewerModel: string
  reviewerFamily: string
  summary: string
  gaps: string[]
  suggestedKind?: 'briefing' | 'decision_fork' | 'merge_lite' | string
  verifiedAt: string
}

export interface FlowCardResolution {
  action: 'merge' | 'discard' | 'revert' | 'execute_outbox' | 'answer_fork' | 'mark_done' | string
  commitSha?: string
  revertSha?: string
  payloadSha256?: string
  summary?: string
  error?: string
  resolvedAt: string
}

export interface FlowCardPutAside {
  untilIso?: string
  draftReply?: string
  selectedOptionId?: string
}

export interface FlowCardObligation {
  id: string
  text: string
  checked: boolean
  runId?: string
}

export interface PinnedAnnotation {
  id: string
  viewport: 'desktop' | 'compact' | 'mobile' | string
  xPct: number
  yPct: number
  note: string
}

export interface FlowCardThreadEntry {
  role: 'human' | 'helm' | 'worker' | string
  text: string
  createdAt: string
}

export interface FlowCardHydrated {
  touchedFiles?: Array<{ path: string; added: number; removed: number }>
  whatChanged?: string[]
  visualProof?: Array<{ label: string; relPath: string }>
  diffPeek?: string
  diffFull?: string
  fullReportMd?: string
  verificationReview?: CardVerificationReview
  codeAnchorSnippet?: {
    path: string
    startLine: number
    highlightLine: number
    lines: string[]
  }
  proofPills?: Array<{
    label: string
    status: 'passed' | 'failed' | 'not_verified' | string
    command?: string
    summary?: string
    rawOutput?: string
  }>
  riskRadar?: {
    level: 'low' | 'medium' | 'high' | string
    score: number
    axes: Array<{ axis: string; score: number; reason: string }>
  }
  benchmark?: {
    baseSha: string
    cliVersion: string
    samples: number
    host: string
    kpis: Array<{ label: string; before: string; after: string; delta: string }>
    bars: Array<{ label: string; beforeMs: number; afterMs: number }>
  }
  visualReport?: {
    viewports: Array<{
      size: string
      darkPassed: boolean
      lightPassed: boolean
      beforePng: string
      afterPng: string
      pixelDeltaPct: number
    }>
    consoleErrors: number
    overflowPx: number
    tokensValid: boolean
    note?: string
  }
  telemetry?: {
    workSec: number
    checksSec: number
    reviewSec: number
    credits: number
    criticBadge?: string
    cardAuthor?: string
    firstMateModel?: string
    synthesisLatencyMs?: number
  }
  outboxId?: string
  payloadSha256?: string
  rawLogRef?: string
}

export interface FlowCard {
  id: string
  taskKey: string
  projectId: string
  projectName: string
  branch?: string
  isolatedWorktree: boolean
  kind: WorkerCardCapsule['kind']
  priority: 'urgent' | 'normal' | string
  status:
    | 'needs_you'
    | 'revising'
    | 'put_aside'
    | 'merged'
    | 'discarded'
    | 'reverted'
    | 'conflict'
    | 'failed'
    | string
  title: string
  subtitle: string
  createdAt: number
  sessionId?: string
  worktreeId?: string
  capsule: WorkerCardCapsule
  resolution?: FlowCardResolution
  putAside?: FlowCardPutAside
  obligations: FlowCardObligation[]
  pinnedAnnotations: PinnedAnnotation[]
  thread: FlowCardThreadEntry[]
  hydrated: FlowCardHydrated
}

// ============================================================================
// Phase 5 Harmony-Inspired Protocol Envelopes (mirrors orca-protocol/envelope.rs)
// ============================================================================

export type OrcaRole =
  | 'system'
  | 'developer'
  | 'user'
  | 'assistant'
  | 'tool'
  | 'untrusted_external'

export type OrcaChannel = 'analysis' | 'commentary' | 'final'

export type OrcaRecipient = 'human' | 'helm' | 'critic' | 'outbox' | 'memory'

export interface OrcaEnvelope {
  role: OrcaRole
  channel: OrcaChannel
  recipient: OrcaRecipient
  content_type?: string
  droppable_after_final: boolean
  payload: string
}

// ============================================================================
// Native MindTree Contracts (mirrors orca-protocol/mindtree.rs)
// ============================================================================

export type MindNodeRole = 'root' | 'explore' | 'decision' | 'implement'

export type MindNodeStatus =
  | 'todo'
  | 'queued'
  | 'running'
  | 'waiting'
  | 'decided'
  | 'rejected'

export interface MindTreeRecord {
  id: string
  project_id: string
  campaign_id?: string | null
  title: string
  root_node_id: string
  main_plan_md: string
  main_plan_summary: string
  main_session_id?: string | null
  status: 'active' | 'archived' | string
  created_at: string
  updated_at: string
}

export interface MindNodeRecord {
  id: string
  tree_id: string
  parent_id?: string | null
  sort_order: number
  role: MindNodeRole
  status: MindNodeStatus
  title: string
  prompt: string
  bot_id?: string | null
  difficulty: V2Difficulty
  conclusion: string
  conclusion_edited_by_user: boolean
  pending_auto_conclusion?: string | null
  reject_reason: string
  ref_node_ids: string[]
  run_id?: string | null
  card_id?: string | null
  session_id?: string | null
  worktree_id?: string | null
  dispatch_count: number
  created_at: string
  updated_at: string
}

export interface MindTreeLinkedCardSummary {
  id: string
  title: string
  kind: string
  status: string
  card_status: string
  isolated_worktree: boolean
  task_branch?: string | null
  done: string
  proof: string
  can_quick_approve: boolean
  session_id?: string | null
  worktree_id?: string | null
}

export interface MindTreeSnapshot {
  tree: MindTreeRecord
  nodes: MindNodeRecord[]
  linked_cards?: Record<string, MindTreeLinkedCardSummary>
}
