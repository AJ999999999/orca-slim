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
