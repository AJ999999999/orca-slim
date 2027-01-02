import type {
  ActionOutboxRecord,
  AppCard,
  BotId,
  BotMetrics,
  BotSummary,
  CampaignSummary,
  DaemonLineComment,
  DecisionGate,
  DecisionGateSummary,
  EvalReportResult,
  GovernanceMetrics,
  KnowledgeEntryRecord,
  LedgerSyncReport,
  PinnedComment,
  ReviewDecision,
  WatchdogRunRecord,
  WorkItem,
  WorkItemState,
  WorkdayBriefingRecord,
} from './types/workbench'

export interface DaemonHealth {
  status: string
  version: string
  pid: number
  endpoint: string
  active_ptys: number
  core_db_paused: boolean
}

export type McpTransport = 'stdio' | 'http' | 'sse'

export interface McpServerConfig {
  id: string
  name?: string | null
  transport: McpTransport
  command?: string | null
  args: string[]
  url?: string | null
  env: Record<string, string>
  headers: Record<string, string>
  enabled: boolean
  shared: boolean
  extra_scrub_keys: string[]
}

export interface EditorFormatterConfig {
  command: string
  include: string[]
  format_on_save: boolean
}

export interface ProjectConfig {
  env_vars: Record<string, string>
  secret_connectors: Record<string, string>
  symlink_paths: string[]
  instructions_path?: string | null
  disabled_skills: string[]
  mcp_servers: McpServerConfig[]
  formatter?: EditorFormatterConfig | null
  workspace_domain?: string | null
}

export interface ProjectRecord {
  id: string
  name: string
  root_path: string
  config?: ProjectConfig
  updated_at: number
}

export interface TaskFolderMemberRecord {
  name: string
  source_path: string
  relative_path: string
  is_git: boolean
  branch: string | null
}

export interface TaskFolderMemberInput {
  name: string
  source_path: string
  relative_path: string
  is_git: boolean
  branch?: string | null
  base_ref?: string | null
  symlink_paths?: string[]
  shared_directories?: string[]
  include_copies?: string[]
  copy_budget_bytes?: number
}

export interface WorktreeRecord {
  id: string
  project_id: string
  kind: 'git_worktree' | 'folder' | 'task_folder'
  path: string
  branch: string | null
  members?: TaskFolderMemberRecord[]
  archived_at: number | null
  created_at: number
}

export type AgentKind = 'copilot' | 'antigravity'

export type PermissionMode = 'ask' | 'accept-edits' | 'auto' | 'full-access'

export interface ContextUsage {
  used_tokens: number
  context_window: number | null
  cache_read_tokens: number
  cache_write_tokens: number
  auto_compact_at_tokens: number | null
  cache_ttl_ms: number | null
}

export interface AgentSessionRecord {
  id: string
  project_id: string
  worktree_id: string
  agent_kind: AgentKind
  native_session_id: string | null
  title?: string | null
  labels?: string[]
  hidden?: boolean
  is_project_main?: boolean
  model?: string | null
  effort?: string | null
  permission_mode: PermissionMode | string
  context_epoch: number
  compaction_deadline_at?: number | null
  last_usage?: ContextUsage | null
  status: string
  created_at: number
  updated_at: number
}

export interface JournalEventRecord {
  seq: number
  session_id: string
  epoch: number
  turn_id: string | null
  event_type: string
  payload: Record<string, unknown>
  created_at: number
}

export interface RewindCheckpointRecord {
  id: string
  session_id: string
  worktree_id: string
  turn_id: string
  git_tree_sha: string
  created_at: number
}

export interface PtySessionInfo {
  id: string
  worktree_id: string | null
  cwd: string
  shell: string
  cols: number
  rows: number
  exited: boolean
  exit_code?: number | null
  created_at: number
}

export interface PtySnapshot {
  id: string
  cols: number
  rows: number
  screen_text: string
  raw_ansi_bytes: number
  exited: boolean
}

export interface VaultHit {
  message_id: number
  session_id: string
  project_id: string
  role: string
  snippet: string
  created_at: number
}

export interface VaultPage {
  hits: VaultHit[]
  next_cursor: string | null
  total_in_snapshot: number
}

export interface InsightRecord {
  id: string
  project_id: string
  kind: 'decision' | 'failure_signature' | 'convention' | 'artifact' | 'judgment_asset'
  summary: string
  entities: string[]
  token_cost: number
  created_at: number
}

export interface GitFileStatus {
  path: string
  orig_path?: string | null
  index_status: string
  worktree_status: string
}

export interface GitStatusReport {
  worktree_id: string
  branch: string | null
  head_sha: string | null
  ahead: number
  behind: number
  staged: GitFileStatus[]
  unstaged: GitFileStatus[]
  untracked: string[]
  conflicted: GitFileStatus[]
}

export interface GitDiffFile {
  path: string
  old_path?: string | null
  additions: number
  deletions: number
  is_binary: boolean
}

export interface GitDiffResult {
  files: GitDiffFile[]
  raw_unified: string
  truncated: boolean
  base_ref?: string | null
  merge_base_sha?: string | null
}

export interface FsReadResult {
  path: string
  content: string
  sha256: string
  mtime_ms: number
  size_bytes: number
  truncated: boolean
}

export interface FsWriteResult {
  path: string
  sha256: string
  mtime_ms: number
  size_bytes: number
  content?: string
}

export interface FsStatResult {
  path: string
  exists: boolean
  is_file: boolean
  sha256?: string | null
  mtime_ms?: number | null
  size_bytes?: number | null
}

export interface FsEntry {
  name: string
  path: string
  is_dir: boolean
  size_bytes: number
}

export type FormatResult = { kind: 'skipped' } | { kind: 'formatted'; text: string }

export interface GitBlameLine {
  line: number
  sha: string
  author: string
  summary: string
  timestamp: number
}

export interface GitRefEntry {
  name: string
  kind: 'branch' | 'remote' | 'tag'
  sha: string
}

export interface HookTrustStatus {
  found: boolean
  trust_sha256: string | null
  trusted: boolean
  scripts: Record<string, unknown>
  worktree: Record<string, unknown>
}

export interface HookRunResult {
  hook: string
  trust_sha256: string
  exit_code: number
  stdout: string
  stderr: string
  truncated: boolean
  timed_out: boolean
  duration_ms: number
}

export interface DiffCommentRecord {
  id: string
  worktree_id: string
  file_path: string
  side: 'old' | 'new'
  line_number: number
  end_line_number?: number | null
  body: string
  author: string
  resolved: boolean
  session_id?: string | null
  created_at: number
  updated_at: number
}

export interface AcpModelOption {
  id: string
  name: string
  context_window?: number | null
}

export interface AcpConfigChoice {
  value: string
  label: string
}

export interface AcpSessionCapabilities {
  current_model?: string | null
  models: AcpModelOption[]
  current_effort?: string | null
  effort_options: AcpConfigChoice[]
  effort_config_id?: string | null
  current_context_window?: number | null
  context_window_options: number[]
  context_window_config_id?: string | null
}

export interface AcpToolLocation {
  path: string
  line?: number | null
}

export interface AcpPlanEntry {
  content: string
  status: string
  priority?: string | null
}

export type AcpEvent =
  | {
      type: 'session_ready'
      native_session_id: string
      capabilities?: AcpSessionCapabilities
    }
  | { type: 'text_delta'; text: string }
  | { type: 'thinking_delta'; text: string }
  | { type: 'native_user_prompt'; text: string; created_at?: number }
  | {
      type: 'tool_update'
      call_id: string
      name: string
      status: string
      kind?: string | null
      child_agent_id: string | null
      locations?: AcpToolLocation[]
      input?: unknown
      output?: unknown
      diff?: string | null
    }
  | {
      type: 'plan_update'
      entries: AcpPlanEntry[]
    }
  | { type: 'usage_update'; usage: ContextUsage }
  | {
      type: 'compaction_state'
      phase: 'scheduled' | 'running' | 'completed' | 'released'
      deadline_at_ms?: number | null
      context_epoch: number
    }
  | {
      type: 'child_session_event'
      child_id: string
      kind: 'artifact' | 'status' | 'step'
      path?: string | null
      summary: string
    }
  | {
      type: 'request_prompt'
      request_id: unknown
      method: string
      params: unknown
    }
  | { type: 'session_exit'; reason: string }

export type NotificationTopic =
  | 'pty.output'
  | 'acp.event'
  | 'acp.prompt_request'
  | 'git.changed'
  | 'fs.changed'
  | 'mailbox.event'
  | 'work_item.changed'
  | 'work_item.progress'
  | 'scheduler.state'
  | 'v2.mindtree.updated'

export interface SubscriptionFilters {
  pty_ids?: string[]
  session_ids?: string[]
  worktree_ids?: string[]
  run_ids?: string[]
  work_item_ids?: string[]
}

export interface SubscriptionFilter {
  topics: NotificationTopic[]
  filters?: SubscriptionFilters
}

export type BridgeStatusState = 'connected' | 'reconnecting' | 'disconnected'

export interface BridgeStatusNotification {
  state: BridgeStatusState
}

export interface PtyOutputNotification {
  pty_id: string
  seq: number
  data_b64: string
  screen_text?: string | null
  cols: number
  rows: number
  exited: boolean
  exit_code?: number | null
}

export interface AcpEventNotification {
  session_id: string
  seq: number
  epoch: number
  turn_id?: string | null
  event: AcpEvent
}

export interface PendingPromptRecord {
  session_id: string
  request_id: unknown
  kind: 'permission' | 'elicitation'
  method: string
  params: unknown
  created_at: number
}

export type AcpPromptRequestNotification = PendingPromptRecord

export interface GitChangedNotification {
  worktree_id: string
  path: string
  branch?: string | null
  dirty_count: number
  ahead: number
  behind: number
  timestamp: number
}

export interface FsChangedNotification {
  worktree_id: string
  paths: string[]
  timestamp: number
}

export interface MailboxEventNotification {
  run_id: string
  seq: number
  from_session_id?: string | null
  to_session_id?: string | null
  kind: string
  body: unknown
  created_at: number
}

export interface WorkItemChangedNotification {
  work_item_id: string
  gate_id?: string | null
  app_id?: string | null
  owner_bot?: string | null
  state: WorkItemState
}

export interface WorkItemProgressNotification {
  work_item_id: string
  chat_id?: string | null
  owner_bot: BotId
  phase: string
  summary: string
  tool_name?: string | null
  timestamp: number
}

export interface SchedulerStateNotification {
  active_agents: number
  review_wip: number
  queued_count: number
  pending_bg_jobs: number
  paused_reason?: string | null
  estimated_rho?: number | null
  timestamp: number
}

export interface ReviewQueueTask {
  task_id: string
  run_id: string
  assigned_agent: string
  status: string
  priority: number
  max_review_minutes: number
  retry_count: number
  drift_commits: number
  submitted_at?: number | null
  review_started_at?: number | null
  age_minutes: number
  score: number
  spec: Record<string, unknown>
}

export interface ReviewQueueResponse {
  blocking_prompts: PendingPromptRecord[]
  deliverables: ReviewQueueTask[]
}

export interface SchedulerMetricsResponse {
  window_minutes: number
  sample_count: number
  resolved_count: number
  avg_wait_ms?: number | null
  avg_service_ms?: number | null
  c_s?: number | null
  rework_rate_p?: number | null
  rho?: number | null
  target_rho: number
  max_review_wip: number
  counts: {
    queued: number
    active_agents: number
    ready_for_review: number
    in_review: number
    pending_bg_jobs: number
  }
  pending_prompts: number
  review_wip: number
  paused_reason?: string | null
  littles_law_check: {
    avg_wip_l: number
    arrival_rate_lambda_per_hr: number
    avg_cycle_w_hr: number
    expected_l: number
  }
}

export interface MindTreeUpdatedNotification {
  tree_id: string
  project_id: string
  node_id?: string | null
  reason: string
  timestamp: number
}

export interface MenuCommandNotification {
  id: string
}

export type DaemonNotification =
  | { method: 'bridge.status'; params: BridgeStatusNotification }
  | { method: 'menu.command'; params: MenuCommandNotification }
  | { method: 'pty.output'; params: PtyOutputNotification }
  | { method: 'acp.event'; params: AcpEventNotification }
  | { method: 'acp.prompt_request'; params: AcpPromptRequestNotification }
  | { method: 'git.changed'; params: GitChangedNotification }
  | { method: 'fs.changed'; params: FsChangedNotification }
  | { method: 'mailbox.event'; params: MailboxEventNotification }
  | { method: 'work_item.changed'; params: WorkItemChangedNotification }
  | { method: 'work_item.progress'; params: WorkItemProgressNotification }
  | { method: 'scheduler.state'; params: SchedulerStateNotification }
  | { method: 'v2.mindtree.updated'; params: MindTreeUpdatedNotification }

export interface DialogFilter {
  name: string
  extensions: string[]
}

declare global {
  interface Window {
    orca?: {
      rpc: <T = unknown>(method: string, params?: Record<string, unknown>) => Promise<T>
      onEvent: (cb: (event: DaemonNotification) => void) => () => void
      pickDirectory: (opts?: { title?: string; defaultPath?: string }) => Promise<string | null>
      pickFile: (opts?: {
        title?: string
        defaultPath?: string
        filters?: DialogFilter[]
      }) => Promise<string | null>
      revealInExplorer: (targetPath: string) => Promise<boolean>
      openExternal: (url: string) => Promise<boolean>
      copyText: (text: string) => Promise<boolean>
      readText?: () => Promise<string>
      onWindowState?: (
        cb: (state: { maximized: boolean; platform?: string; titleBarOverlay?: boolean }) => void,
      ) => () => void
      setThemeChrome?: (theme: 'dark' | 'light') => Promise<boolean>
    }
  }
}

export async function daemonRpc<T = unknown>(
  method: string,
  params: Record<string, unknown> = {},
): Promise<T> {
  if (!window.orca) {
    throw new Error('Orca Electron bridge is not available (run inside Electron).')
  }
  return window.orca.rpc<T>(method, params)
}

export const sessionSteer = (session_id: string, text: string) =>
  daemonRpc<{ outcome: string; steered: boolean; reason?: string }>('session.steer', {
    session_id,
    text,
  })

export interface VerdictSubmitParams {
  gate_id: string
  decision: ReviewDecision
  selected_option_id?: string
  note?: string
  pinned_comments: PinnedComment[]
  line_comments?: DaemonLineComment[]
  save_as_golden?: boolean
}

export interface VerdictSubmitResult {
  gate: DecisionGate
  work_item: WorkItem
  distilled: boolean
}

export interface ReviewPackResult {
  gate: DecisionGate
  work_item: WorkItem
  html: string | null
  sha256: string | null
}

export const workItemList = (
  params: { app_id?: string; state?: WorkItemState; owner_bot?: BotId; limit?: number } = {},
) => daemonRpc<WorkItem[]>('work_item.list', params)

export const workItemGet = (work_item_id: string) =>
  daemonRpc<WorkItem>('work_item.get', { work_item_id })

export const workItemTransition = (
  work_item_id: string,
  next_state: WorkItemState,
  opts: {
    lease_owner?: string
    renew_lease_ttl_ms?: number
    last_error?: string
    waiver_note?: string
  } = {},
) => daemonRpc<WorkItem>('work_item.transition', { work_item_id, next_state, ...opts })

export const reviewList = (
  params: { app_id?: string; pending_only?: boolean; limit?: number } = {},
) => daemonRpc<DecisionGateSummary[]>('review.list', params)

export const reviewGetPack = (gate_id: string) =>
  daemonRpc<ReviewPackResult>('review.get_pack', { gate_id })

export const verdictSubmit = (params: VerdictSubmitParams) =>
  daemonRpc<VerdictSubmitResult>('verdict.submit', { ...params })

export interface BatchApproveEligibleGate {
  gate_id: string
  work_item_id: string
  app_id: string
  app_tier: string
  title: string
}

export interface BatchApproveResult {
  dry_run: boolean
  eligible: BatchApproveEligibleGate[]
  approved: string[]
  skipped: Array<{ gate_id: string; reason: string }>
}

export const verdictBatchApprove = (params: {
  gate_ids?: string[]
  dry_run?: boolean
  note?: string
} = {}) => daemonRpc<BatchApproveResult>('verdict.batch_approve', params)

export const botList = () => daemonRpc<BotSummary[]>('bot.list', {})

export const botMetrics = (bot_id?: BotId) =>
  daemonRpc<BotMetrics[]>('bot.metrics', bot_id ? { bot_id } : {})

export const appList = () => daemonRpc<AppCard[]>('app.list', {})

export const campaignList = () => daemonRpc<CampaignSummary[]>('campaign.list', {})

export const evalRun = () => daemonRpc<EvalReportResult>('eval.run', {})

export const evalReport = () => daemonRpc<EvalReportResult>('eval.report', {})

export const waveList = (campaign_id?: string) =>
  daemonRpc<import('./types/workbench').WaveRecord[]>(
    'wave.list',
    campaign_id ? { campaign_id } : {},
  )

export const waveTransition = (id: string, next_state: string, soak_passed?: boolean) =>
  daemonRpc<import('./types/workbench').WaveRecord>('wave.transition', {
    id,
    next_state,
    ...(soak_passed !== undefined ? { soak_passed } : {}),
  })

export const botCheckModelUpgrades = (catalog: Array<{ id: string; name?: string }>) =>
  daemonRpc<import('./types/workbench').ModelUpgradeProposal[]>('bot.check_model_upgrades', {
    catalog,
  })

export const botApplyModelUpgrade = (params: {
  bot_id: BotId
  role?: string
  target_model: string
  eval_passed: boolean
}) =>
  daemonRpc<{ updated: boolean; bot_id: BotId; role: string; pinned_model: string }>(
    'bot.apply_model_upgrade',
    params,
  )

export interface BotFilesResult {
  bot_id: BotId
  soul_md: string
  soul_sha256: string | null
  soul_lines: number
  memory_md: string
  memory_sha256: string | null
  memory_lines: number
  max_lines: number
}

export interface BotScheduleEntry {
  id: string
  bot_id: BotId
  label: string
  interval_mins: number
  action: string
  enabled: boolean
  last_run_at: number | null
}

export const botGetFiles = (bot_id: BotId) =>
  daemonRpc<BotFilesResult>('bot.get_files', { bot_id })

export const botSaveFile = (bot_id: BotId, file: 'SOUL.md' | 'MEMORY.md', content: string) =>
  daemonRpc<{ bot_id: BotId; file: string; sha256: string; lines: number; max_lines: number }>(
    'bot.save_file',
    { bot_id, file, content },
  )

export const botScheduleList = () => daemonRpc<BotScheduleEntry[]>('bot.schedule_list', {})

export const botScheduleUpsert = (params: {
  id?: string
  bot_id: BotId
  label: string
  interval_mins: number
  action?: string
  enabled?: boolean
}) => daemonRpc<BotScheduleEntry>('bot.schedule_upsert', params)

export const botScheduleRun = (id: string) =>
  daemonRpc<{ schedule: BotScheduleEntry; work_item: WorkItem }>('bot.schedule_run', { id })

export const outboxList = (params: { status?: string; limit?: number } = {}) =>
  daemonRpc<ActionOutboxRecord[]>('outbox.list', params)

export const outboxGet = (id: string) => daemonRpc<ActionOutboxRecord>('outbox.get', { id })

export const outboxCreate = (params: {
  bot_id: string
  app_name: string
  target_type: ActionOutboxRecord['target_type']
  title: string
  preview_md: string
  payload_json: Record<string, unknown>
  evidence_status?: ActionOutboxRecord['evidence_status']
  target_ref?: string
  likely_failure_point?: string
  project_id?: string
  work_item_id?: string
}) => daemonRpc<ActionOutboxRecord>('outbox.create', params)

export const outboxDecide = (params: {
  id: string
  decision: 'approved' | 'rejected'
  decided_by?: string
  edited_preview_md?: string
}) => daemonRpc<ActionOutboxRecord>('outbox.decide', params)

export const outboxMarkExecuted = (params: {
  id: string
  outcome: 'executed' | 'failed'
  receipt: string
}) => daemonRpc<ActionOutboxRecord>('outbox.mark_executed', params)

export const briefingList = (limit = 20) =>
  daemonRpc<WorkdayBriefingRecord[]>('briefing.list', { limit })

export const watchdogListRuns = (limit = 20) =>
  daemonRpc<WatchdogRunRecord[]>('watchdog.list_runs', { limit })

export const knowledgeList = (
  params: {
    scope?: string
    scope_id?: string
    status?: string
    limit?: number
  } = {},
) => daemonRpc<KnowledgeEntryRecord[]>('knowledge.list', params)

export const knowledgePromote = (params: {
  id: string
  target_scope: 'bot' | 'app' | 'global'
  target_scope_id?: string
  target_trust_tier?: 'trusted_kernel' | 'advisory'
  promoted_by?: string
  is_human: boolean
}) => daemonRpc<KnowledgeEntryRecord>('knowledge.promote', params)

export const knowledgeRetire = (params: {
  id: string
  is_human: boolean
  superseded_by?: string
}) => daemonRpc<KnowledgeEntryRecord>('knowledge.retire', params)

export const ledgerSync = () => daemonRpc<LedgerSyncReport>('ledger.sync', {})

export const ledgerExportPhase1 = () =>
  daemonRpc<{ exported: number; ledger_dir: string }>('ledger.export_phase1', {})

export const governanceMetrics = () =>
  daemonRpc<GovernanceMetrics>('governance.metrics', {})

export const workItemEscapeHatch = (params: {
  work_item_id: string
  fresh_brief?: string
}) => daemonRpc<WorkItem>('work_item.escape_hatch', params)

export interface BotChatThreadRecord {
  id: string
  kind: 'bot' | 'group' | 'fork'
  title?: string | null
  members: string[]
  message_count: number
  updated_at: number
}

export interface BotChatMessageRecord {
  id: string
  chat_id: string
  role: 'user' | 'assistant' | 'system'
  author_bot?: string | null
  text: string
  mentions: string[]
  work_item_id?: string | null
  gate_id?: string | null
  outbox_id?: string | null
  meta?: Record<string, unknown> | null
  created_at: number
}

export const botChatListThreads = () =>
  daemonRpc<BotChatThreadRecord[]>('bot_chat.list_threads', {})

export const botChatListMessages = (chat_id: string, limit = 500) =>
  daemonRpc<BotChatMessageRecord[]>('bot_chat.list_messages', { chat_id, limit })

export const botChatAppendMessage = (params: {
  id?: string
  chat_id: string
  role: 'user' | 'assistant' | 'system'
  author_bot?: string | null
  text: string
  mentions?: string[]
  work_item_id?: string | null
  gate_id?: string | null
  outbox_id?: string | null
  meta?: Record<string, unknown> | null
  created_at?: number
}) => daemonRpc<BotChatMessageRecord>('bot_chat.append_message', params)

export const botChatTruncateMessages = (
  chat_id: string,
  anchor_message_id: string,
  keep_anchor = true,
) =>
  daemonRpc<{ deleted: number }>('bot_chat.truncate_messages', {
    chat_id,
    anchor_message_id,
    keep_anchor,
  })

export const botChatForkThread = (params: {
  source_chat_id: string
  through_message_id: string
  new_chat_id?: string
}) =>
  daemonRpc<{ chat_id: string; messages: BotChatMessageRecord[] }>('bot_chat.fork_thread', params)

export const botChatImportLegacy = (params: {
  messages: Array<{
    id?: string
    chat_id: string
    role: 'user' | 'assistant' | 'system'
    author_bot?: string | null
    text: string
    mentions?: string[]
    work_item_id?: string | null
    gate_id?: string | null
    outbox_id?: string | null
    meta?: Record<string, unknown> | null
    created_at?: number
  }>
  group_members?: string[]
}) => daemonRpc<{ imported: number }>('bot_chat.import_legacy', params)

export const botChatSearch = (query: string, limit = 30) =>
  daemonRpc<BotChatMessageRecord[]>('bot_chat.search', { query, limit })

export const questionList = (
  params: {
    pending_only?: boolean
    work_item_id?: string
    owner_bot?: BotId
    limit?: number
  } = {},
) =>
  daemonRpc<import('./types/workbench').PendingQuestionRecord[]>('question.list', {
    pending_only: true,
    ...params,
  })

export const questionAnswer = (question_id: string, answer: string, answered_by = 'human') =>
  daemonRpc<{
    question: import('./types/workbench').PendingQuestionRecord
    work_item: WorkItem
  }>('question.answer', { question_id, answer, answered_by })

export const skillSync = () =>
  daemonRpc<{ synced_count: number; skills: import('./types/workbench').SkillRecord[] }>(
    'skill.sync',
    {},
  )

export const skillList = (
  params: { status?: string; refresh?: boolean; limit?: number } = {},
) => daemonRpc<import('./types/workbench').SkillRecord[]>('skill.list', params)

export const skillLoad = (skill_id: string, include_retired = true) =>
  daemonRpc<{
    skill: import('./types/workbench').SkillRecord
    body_fenced: string
    body_raw: string
  }>('skill.load', { skill_id, include_retired })

export const skillSetStatus = (
  skill_id: string,
  status: 'active' | 'candidate' | 'retired',
  manual_override?: boolean,
) =>
  daemonRpc<import('./types/workbench').SkillRecord>('skill.set_status', {
    skill_id,
    status,
    ...(manual_override !== undefined ? { manual_override } : {}),
  })

export const skillSave = (skill_id: string, content: string) =>
  daemonRpc<{ ok: boolean; skill: import('./types/workbench').SkillRecord }>('skill.save', {
    skill_id,
    content,
  })

export const skillHealth = (stale_days = 60) =>
  daemonRpc<{ alerts: import('./types/workbench').SkillHealthAlert[]; stale_days: number }>(
    'skill.health',
    { stale_days },
  )

export const cleanupBotWorktrees = (params: { dry_run?: boolean; min_age_hours?: number } = {}) =>
  daemonRpc<import('./types/workbench').BotWorktreeCleanupResult>(
    'worktree.cleanup_bot_worktrees',
    params,
  )

export async function pickDirectory(opts?: {
  title?: string
  defaultPath?: string
}): Promise<string | null> {
  if (!window.orca?.pickDirectory) return null
  return window.orca.pickDirectory(opts)
}

export async function pickFile(opts?: {
  title?: string
  defaultPath?: string
  filters?: DialogFilter[]
}): Promise<string | null> {
  if (!window.orca?.pickFile) return null
  return window.orca.pickFile(opts)
}

export async function revealInExplorer(targetPath: string): Promise<boolean> {
  if (!window.orca?.revealInExplorer) return false
  return window.orca.revealInExplorer(targetPath)
}

export async function copyToClipboard(text: string): Promise<boolean> {
  if (window.orca?.copyText) return window.orca.copyText(text)
  if (navigator.clipboard) {
    await navigator.clipboard.writeText(text)
    return true
  }
  return false
}

export async function readFromClipboard(): Promise<string> {
  if (window.orca?.readText) return (await window.orca.readText()) ?? ''
  if (navigator.clipboard?.readText) {
    return (await navigator.clipboard.readText()) ?? ''
  }
  return ''
}

export function pathBasename(p: string): string {
  const trimmed = p.replace(/[\\/]+$/, '')
  const parts = trimmed.split(/[\\/]/)
  return parts[parts.length - 1] || trimmed
}

export function pathParent(p: string): string {
  const trimmed = p.replace(/[\\/]+$/, '')
  const idx = Math.max(trimmed.lastIndexOf('\\'), trimmed.lastIndexOf('/'))
  return idx > 0 ? trimmed.slice(0, idx) : trimmed
}

export function joinPath(base: string, ...segments: string[]): string {
  const sep = base.includes('\\') ? '\\' : '/'
  let out = base.replace(/[\\/]+$/, '')
  for (const seg of segments) {
    const clean = seg.replace(/^[\\/]+|[\\/]+$/g, '')
    if (clean) out = `${out}${sep}${clean}`
  }
  return out
}

export interface VaultStats {
  sessions: number
  messages: number
  signals: number
  unconsolidated_signals: number
  insights: number
}

export interface HarvestReport {
  sessions_scanned: number
  sessions_skipped_unchanged: number
  sessions_skipped_noise: number
  vault_messages_indexed: number
  signals_extracted: number
  skill_events_recorded: number
  state_cards_updated: number
  ledger_dir: string
  vault_stats: VaultStats
}

export interface ProjectWorkingStateResponse {
  project_slug: string
  state_md: string | null
  state_card: Record<string, unknown> | null
  active_knowledge_count: number
  vault_stats: VaultStats
  ledger_dir: string
}

export interface ConsolidationReport {
  signals_processed: number
  knowledge_upserted: number
  knowledge_activated: number
  soul_candidates_staged: number
  skill_proposals_drafted: number
  conflicts_flagged: number
  dropped_quote_gate: number
}

export interface PulseCandidateItem {
  id: string
  axis?: 'personal' | 'env' | 'project'
  domain?: string | null
  kind: string
  scope: string
  scope_id: string | null
  is_soul_candidate: boolean
  title: string
  quote: string
  evidence_ref: string | null
  conflict_with: string | null
  updated_at: number
}

export interface PulseSkillItem {
  id: string
  name: string
  description: string
  applies_when: string | null
  skill_file: string
}

export interface PulseGraduateItem {
  id: string
  title: string
  helped_count: number
  used_count: number
}

export interface LifecycleGcReport {
  promoted: string[]
  retired_falsified: string[]
  retired_stale: string[]
  retired_expired: string[]
  skipped_manual_override: number
  graduation_ready_count: number
}

export interface ExperiencePulseResponse {
  project_slug: string
  state_md: string | null
  active_count: number
  pinned_count: number
  pending_candidates: PulseCandidateItem[]
  pending_skills: PulseSkillItem[]
  graduation_candidates?: PulseGraduateItem[]
  copilot_mcp_synced: boolean
  vault_stats: VaultStats
  ledger_dir: string
}

export interface SoulSyncReceipt {
  instructions_path: string
  rule_id: string
  total_rules: number
  synced_to_copilot: boolean
  pinned_in_ledger: boolean
}

export interface SkillActivateReceipt {
  skill_id: string
  copilot_skill_path: string
  status: string
}

export interface CopilotMcpSyncReceipt {
  config_path: string
  command: string
  endpoint: string
  synced: boolean
}

export function memoryHarvest(): Promise<HarvestReport> {
  return daemonRpc<HarvestReport>('memory.harvest', {})
}

export function memoryConsolidate(projectId?: string | null): Promise<ConsolidationReport> {
  return daemonRpc<ConsolidationReport>('memory.consolidate', { project_id: projectId ?? null })
}

export function memoryPulse(params: {
  project_id?: string | null
  project_name?: string | null
}): Promise<ExperiencePulseResponse> {
  return daemonRpc<ExperiencePulseResponse>('memory.pulse', params)
}

export function memoryApproveSoulRule(params: {
  knowledge_id?: string | null
  rule_text?: string | null
}): Promise<SoulSyncReceipt> {
  return daemonRpc<SoulSyncReceipt>('memory.approve_soul_rule', params)
}

export function memoryActivateSkill(
  skillId: string,
  markdown?: string | null,
): Promise<SkillActivateReceipt> {
  return daemonRpc<SkillActivateReceipt>('memory.activate_skill', {
    skill_id: skillId,
    markdown: markdown ?? null,
  })
}

export function memorySyncCopilotMcp(): Promise<CopilotMcpSyncReceipt> {
  return daemonRpc<CopilotMcpSyncReceipt>('memory.sync_copilot_mcp', {})
}

export function memoryLifecycleRun(): Promise<LifecycleGcReport> {
  return daemonRpc<LifecycleGcReport>('memory.lifecycle_run', {})
}

export function memoryGraduate(
  knowledgeId: string,
  ruleRef?: string | null,
): Promise<{ entry: Record<string, unknown>; rule_path: string }> {
  return daemonRpc('memory.graduate', { knowledge_id: knowledgeId, rule_ref: ruleRef ?? null })
}

export function memoryStateGet(params: {
  project_id?: string | null
  project_name?: string | null
}): Promise<ProjectWorkingStateResponse> {
  return daemonRpc<ProjectWorkingStateResponse>('memory.state_get', params)
}

export function toRepoRelativePath(repoRoot: string, fullPath: string): string {
  const normRoot = repoRoot.replace(/[\\/]+$/, '').replace(/\\/g, '/')
  const normFull = fullPath.replace(/\\/g, '/')
  if (normFull.toLowerCase().startsWith(`${normRoot.toLowerCase()}/`)) {
    return normFull.slice(normRoot.length + 1)
  }
  return fullPath
}

// ---------------------------------------------------------------------------
// Orca Slim v2 RPC wrappers
// ---------------------------------------------------------------------------

export const v2DashboardGet = () =>
  daemonRpc<{
    health: {
      daemon_ok: boolean
      inbox_count: number
      sleep_pending: number
      runs_count: number
      notes_count: number
      cards_count: number
    }
    urgent_cards: Record<string, unknown>[]
    recent_runs: Record<string, unknown>[]
    bots: import('./types/v2').V2BotManifest[]
  }>('v2.dashboard.get', {})

export const v2HelmDispatch = (params: {
  prompt: string
  project_id: string
  worktree_id?: string
  dispatch_mode: import('./types/v2').V2DispatchMode
  difficulty?: import('./types/v2').V2Difficulty
  model_override?: string
  campaign_id?: string
  read_only?: boolean
  pinned_skills?: string[]
  bot_id?: 'ea' | 'lead' | 'worker'
  images?: Array<{ data: string; mime_type: string }>
  explicit_shortcut?: boolean
}) =>
  daemonRpc<{
    run?: Record<string, unknown>
    runs?: Record<string, unknown>[]
    card?: Record<string, unknown>
    mindtree?: import('./types/v2').MindTreeSnapshot
    tree_id?: string
    answer?: string
    citations?: string[]
    worker_count?: number
    heuristic?: { slug: string; version: number; latency_ms: number; evidence: string }
    session_id?: string
    worktree_id?: string
    worktree_path?: string
    isolated_worktree?: boolean
    task_branch?: string | null
    base_branch?: string | null
    project_id?: string
    project_name?: string
    route: Record<string, unknown>
    status?: string
  }>('v2.helm.dispatch', params)

export const v2FirstMateDispatch = v2HelmDispatch

export const v2RunsList = (params: { campaign_id?: string; project_id?: string } = {}) =>
  daemonRpc<{ runs: Record<string, unknown>[] }>('v2.runs.list', params)

export const v2CardsList = (params: { folder?: string; flagged_only?: boolean } = {}) =>
  daemonRpc<{ cards: Record<string, unknown>[] }>('v2.cards.list', params)

export const v2CardsAction = (params: {
  id: string
  action:
    | 'approve'
    | 'approve_as_precedent'
    | 'reject'
    | 'archive'
    | 'flag'
    | 'remind_later'
    | 'mark_read'
    | 'ask_second_model'
    | 'revert'
    | 'reopen'
    | 'toggle_obligation'
    | 'run_obligation'
    | 'answer_fork'
    | 'put_aside'
    | 'save_pins'
    | 'execute_outbox'
    | 'rerun_bench'
  remind_at?: string
  allowed_prefixes?: string[]
  allowed_suffixes?: string[]
  choice_id?: string
  choice_text?: string
  index?: number
  indices?: number[]
  option_index?: number
  custom_text?: string
  until_iso?: string
  draft_reply?: string
  selected_option_id?: string
  pinned_annotations?: import('./types/v2').PinnedAnnotation[]
  edited_command?: string
  edited_message_md?: string
  edited_by_human?: boolean
  run_command?: boolean
}) => daemonRpc<Record<string, unknown>>('v2.cards.action', params)

export const v2OpsWorktreeAudit = (params: { project_id?: string } = {}) =>
  daemonRpc<{
    ok: boolean
    card_id: string
    card: Record<string, unknown>
    safe_count: number
    skipped_count: number
    scanned_projects: number
  }>('v2.ops.worktree_audit', params)

export interface WeeklyDigestCardItem {
  id: string
  task_key: string
  project_id: string
  project_name: string
  title: string
  kind: string
  status: string
  resolution_action?: string | null
  resolution_summary: string
  changed_files_count: number
  jira_keys: string[]
  updated_at: string
}

export interface WeeklyDigestCandidate {
  id: string
  axis?: 'personal' | 'env' | 'project'
  domain?: string | null
  scope: string
  scope_id?: string | null
  status: string
  title: string
  quote: string
  helped_count: number
  distinct_projects: string[]
  is_soul_candidate: boolean
  is_graduation_ready: boolean
}

export interface WeeklyDigestResponse {
  days: number
  generated_at: string
  counts: {
    total_cards: number
    merged: number
    briefings: number
    outbox: number
    discarded: number
    open: number
    candidates: number
    soul_candidates: number
    personal_candidates?: number
    env_candidates?: number
    project_candidates?: number
    graduation_ready: number
  }
  projects: Array<{ id: string; name: string }>
  cards: WeeklyDigestCardItem[]
  candidates: WeeklyDigestCandidate[]
}

export const memoryWeeklyDigest = (params: { days?: number; project_id?: string } = {}) =>
  daemonRpc<WeeklyDigestResponse>('memory.weekly_digest', params)

export const memoryPromoteEnv = (params: {
  knowledge_id?: string
  domain: string
  title?: string
  rule_text: string
}) =>
  daemonRpc<{
    ok: boolean
    domain: string
    target_path: string
    entry: Record<string, unknown>
  }>('memory.promote_env', params)

export const memoryPromoteToRepo = (params: {
  project_id: string
  rule_text: string
  target_kind?: 'agents_md' | 'skill'
  skill_slug?: string
  knowledge_id?: string
}) =>
  daemonRpc<{
    target_path: string
    target_kind: string
    rule_text: string
    added: boolean
  }>('memory.promote_to_repo', params)

export const v2RoutingGet = () =>
  daemonRpc<{
    config: import('./types/v2').V2RoutingConfig
    catalog: import('./types/v2').V2LiveModelCatalog | null
    config_path: string
  }>('v2.routing.get', {})

export const v2RoutingSave = (params: {
  easy_model: string
  medium_model: string
  difficult_model: string
  easy_reviewer: string
  medium_reviewer: string
  difficult_reviewer: string
  auto_upgrade_latest: boolean
  review_preferences?: Record<string, string[]>
}) =>
  daemonRpc<{
    ok: boolean
    config: import('./types/v2').V2RoutingConfig
    catalog: import('./types/v2').V2LiveModelCatalog | null
    config_path: string
  }>('v2.routing.save', params)

export const v2CardsReply = (params: { id: string; text: string }) =>
  daemonRpc<{ ok: boolean; payload: Record<string, unknown>; card?: Record<string, unknown> }>('v2.cards.reply', params)

export const v2CampaignDag = () =>
  daemonRpc<{ nodes: Record<string, unknown>[]; counts: Record<string, number> }>('v2.campaign.dag', {})

export const v2CampaignPauseNode = (node_id: string) =>
  daemonRpc<{ ok: boolean; node_id: string }>('v2.campaign.pause_node', { node_id })

export const v2CampaignPauseDownstream = (node_id: string) =>
  daemonRpc<{ ok: boolean; affected: string[] }>('v2.campaign.pause_downstream', { node_id })

export const v2CampaignSteer = (params: { node_id: string; project_id?: string; instruction: string }) =>
  daemonRpc<{ ok: boolean }>('v2.campaign.steer', params)

export const v2BotsList = () =>
  daemonRpc<{ bots: import('./types/v2').V2BotManifest[] }>('v2.bots.list', {})

export const v2BotsToggle = (id: string, enabled: boolean) =>
  daemonRpc<{ bot: import('./types/v2').V2BotManifest }>('v2.bots.toggle', { id, enabled })

export const v2BotsSave = (bot: import('./types/v2').V2BotManifest) =>
  daemonRpc<{ bot: import('./types/v2').V2BotManifest }>('v2.bots.save', { bot })

export const v2ModelsCatalog = (force = false) =>
  daemonRpc<import('./types/v2').V2LiveModelCatalog>('v2.models.catalog', { force })

export const v2MediaPreview = (params: {
  project_id: string
  worktree_id?: string | null
  rel_path: string
}) =>
  daemonRpc<{ mime_type: string; data_url: string; size_bytes: number }>('v2.media.preview', params)

export const v2CardsResynthesize = (params: { card_id?: string } = {}) =>
  daemonRpc<{ updated: Record<string, unknown>[] }>('v2.cards.resynthesize', params)

export const v2CardsVerify = (params: { card_id: string; auto_reclassify?: boolean }) =>
  daemonRpc<{
    ok: boolean
    status: string
    reviewer_model?: string
    reviewer_family?: string
  }>('v2.cards.verify', params)

export const v2CardsReclassify = (params: { card_id: string; target_kind: 'briefing' }) =>
  daemonRpc<{ ok: boolean; card_id: string; kind: string }>('v2.cards.reclassify', params)

export const sessionSetHidden = (params: {
  session_id?: string | null
  native_session_id?: string | null
  hidden: boolean
}) =>
  daemonRpc<{
    ok: boolean
    meta_key: string
    session_id?: string | null
    native_session_id?: string | null
    hidden: boolean
  }>('session.set_hidden', {
    session_id: params.session_id || undefined,
    native_session_id: params.native_session_id || undefined,
    hidden: params.hidden,
  })

export const sessionDelete = (params: {
  session_id?: string | null
  native_session_id?: string | null
  delete_native_folder?: boolean
}) =>
  daemonRpc<{
    deleted: boolean
    deleted_native_folder: boolean
    deleted_path?: string | null
    session_id?: string | null
    native_session_id?: string | null
  }>('session.delete', {
    session_id: params.session_id || undefined,
    native_session_id: params.native_session_id || undefined,
    delete_native_folder: params.delete_native_folder ?? false,
  })

export const sessionGetOrStartProjectMain = (params: {
  project_id: string
  model?: string
  effort?: string
}) =>
  daemonRpc<{
    session_id: string
    native_session_id: string
    project_id: string
    worktree_id: string
    worktree_path: string
    model: string
    is_project_main: boolean
    created: boolean
  }>('session.get_or_start_project_main', params)

// Native MindTree RPC wrappers (`v2.mindtree.*`)
export const v2MindTreeList = (params: { project_id?: string; include_archived?: boolean } = {}) =>
  daemonRpc<{ trees: import('./types/v2').MindTreeRecord[] }>('v2.mindtree.list', params)

export const v2MindTreeGet = (tree_id: string) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.get', { tree_id })

export const v2MindTreeCreate = (params: {
  project_id?: string
  title: string
  prompt?: string
  main_plan_md?: string
  campaign_id?: string
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.create', params)

export const v2MindTreeUpdate = (params: {
  tree_id: string
  title?: string
  main_plan_md?: string
  main_plan_summary?: string
  main_session_id?: string
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.update', params)

export const v2MindTreeArchive = (tree_id: string, archived = true) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.archive', { tree_id, archived })

export const v2MindTreeForkFromCard = (card_id: string) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.fork_from_card', { card_id })

export const v2MindTreeNodeAdd = (params: {
  tree_id: string
  parent_id?: string
  role?: import('./types/v2').MindNodeRole
  title: string
  prompt?: string
  bot_id?: string
  difficulty?: import('./types/v2').V2Difficulty
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.add', params)

export const v2MindTreeNodeSplitOptions = (params: {
  tree_id: string
  parent_id?: string
  role?: import('./types/v2').MindNodeRole
  raw_text?: string
  options?: Array<string | { title: string; prompt?: string; role?: import('./types/v2').MindNodeRole }>
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.split_options', params)

export const v2MindTreeNodeUpdate = (params: {
  tree_id: string
  node_id: string
  title?: string
  prompt?: string
  role?: import('./types/v2').MindNodeRole
  bot_id?: string
  difficulty?: import('./types/v2').V2Difficulty
  conclusion?: string
  ref_node_ids?: string[]
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.update', params)

export const v2MindTreeNodeReparent = (params: {
  tree_id: string
  node_id: string
  new_parent_id: string
  sort_order?: number
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.reparent', params)

export const v2MindTreeNodeDelete = (tree_id: string, node_id: string) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.delete', { tree_id, node_id })

export const v2MindTreeNodeDispatch = (params: {
  tree_id: string
  node_id: string
  bot_id?: string
  difficulty?: import('./types/v2').V2Difficulty
  prompt_override?: string
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.dispatch', params)

export const v2MindTreeNodeContinue = (params: {
  tree_id: string
  node_id: string
  message: string
  bot_id?: string
  difficulty?: import('./types/v2').V2Difficulty
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.continue', params)

export const v2MindTreeNodeFinalize = (params: {
  tree_id: string
  node_id: string
  status: 'decided' | 'rejected'
  conclusion?: string
  reject_reason?: string
}) => daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.finalize', params)

export const v2MindTreeNodeReset = (tree_id: string, node_id: string) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.reset', { tree_id, node_id })

export const v2MindTreeNodeAdoptPending = (tree_id: string, node_id: string) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.adopt_pending', {
    tree_id,
    node_id,
  })

export const v2MindTreeNodeDismissPending = (tree_id: string, node_id: string) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.dismiss_pending', {
    tree_id,
    node_id,
  })

export const v2MindTreeNodeRedestill = (tree_id: string, node_id: string) =>
  daemonRpc<import('./types/v2').MindTreeSnapshot>('v2.mindtree.node.redestill', {
    tree_id,
    node_id,
  })

export const v2MindTreeMergeToMain = (params: {
  tree_id: string
  main_plan_md?: string
  send_to_session?: boolean
}) =>
  daemonRpc<{
    ok: boolean
    tree_id: string
    project_id: string
    session_id: string
    worktree_id: string
    markdown: string
  }>('v2.mindtree.merge_to_main', params)

export const v2MindTreePromoteCampaign = (tree_id: string, node_ids?: string[]) =>
  daemonRpc<{
    ok: boolean
    campaign_id: string
    dispatched_node_ids: string[]
    snapshot: import('./types/v2').MindTreeSnapshot
  }>('v2.mindtree.promote_campaign', { tree_id, node_ids })

export interface HeuristicEvalReport {
  version: number
  tested_sha256: string
  passed: number
  total: number
  pass_rate: number
  median_ms: number
  failures: Array<{ fixture_id: string; reason: string }>
  evaluated_at: string
}

export interface HeuristicSummary {
  id: string
  version: number
  scope: string
  runtime: 'python' | 'node' | string
  entry: string
  description: string
  triggers: string[]
  timeout_ms: number
  max_memory_mb: number
  sha256: string
  live_sha256: string
  sha256_valid: boolean
  status: 'draft' | 'active' | 'deprecated' | string
  approved_at?: string | null
  approved_by?: string | null
  fixture_count: number
  failing_fixture_count: number
  eval_report?: HeuristicEvalReport | null
  dir_path: string
  source_layer: string
  script_preview: string
}

export interface HeuristicListResponse {
  heuristics: HeuristicSummary[]
  runtimes: { python?: string | null; node?: string | null }
}

export const v2HeuristicsList = (project_id?: string | null) =>
  daemonRpc<HeuristicListResponse>('v2.heuristics.list', project_id ? { project_id } : {})

export const v2HeuristicsPropose = (params: {
  slug: string
  runtime: 'python' | 'node'
  description?: string
  triggers?: string[]
  scope?: string
  script?: string
  project_id?: string
}) => daemonRpc<{ ok: boolean; heuristic: HeuristicSummary }>('v2.heuristics.propose', params)

export const v2HeuristicsCompile = (params: {
  slug: string
  script?: string
  bump_version?: boolean
  project_id?: string
}) =>
  daemonRpc<{
    ok: boolean
    heuristic: HeuristicSummary
    eval_report: HeuristicEvalReport
    review_card_id?: string | null
  }>('v2.heuristics.compile', params)

export const v2HeuristicsApprove = (params: {
  slug: string
  approved_by?: string
  project_id?: string
}) => daemonRpc<{ ok: boolean; heuristic: HeuristicSummary }>('v2.heuristics.approve', params)

export const v2HeuristicsDeprecate = (params: { slug: string; project_id?: string }) =>
  daemonRpc<{ ok: boolean; heuristic: HeuristicSummary }>('v2.heuristics.deprecate', params)

export const v2HeuristicsRun = (params: {
  slug: string
  prompt?: string
  input?: Record<string, unknown>
  allow_draft?: boolean
  project_id?: string
}) =>
  daemonRpc<{
    ok: boolean
    result: {
      slug: string
      version: number
      sha256: string
      output_sha256: string
      evidence: string
      summary: string
      details: string[]
      output: string
      latency_ms: number
    }
  }>('v2.heuristics.run', params)
