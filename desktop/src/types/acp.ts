import type {
  AgentKind,
  ContextUsage,
  PendingPromptRecord,
} from '../rpc'

export type ToolCallStatus = 'running' | 'completed' | 'failed' | 'denied'

export interface ToolCallLocation {
  path: string
  line?: number | null
}

export interface ToolCallItem {
  callId: string
  name: string
  kind?: string | null
  status: ToolCallStatus
  rawStatus: string
  childAgentId: string | null
  locations?: ToolCallLocation[]
  input?: unknown
  output?: unknown
  diff?: string | null
  startedAt: number
  updatedAt: number
  seq: number
}

export type PlanEntryStatus = 'pending' | 'in_progress' | 'completed' | 'failed' | 'skipped'

export interface PlanEntry {
  content: string
  status: PlanEntryStatus
  priority?: string | null
}

export type TurnSegment =
  | { kind: 'text'; text: string }
  | { kind: 'tool'; callId: string }

export interface ChildAgentStep {
  seq: number
  kind: 'artifact' | 'status' | 'step'
  path?: string | null
  summary: string
  timestamp: number
}

export interface ChildAgentItem {
  childId: string
  status: string
  steps: ChildAgentStep[]
  lastSummary: string
  updatedAt: number
}

export interface ChatTurnItem {
  id: string
  role: 'user' | 'assistant' | 'system'
  turnId: string | null
  epoch: number
  createdAt: number
  text: string
  thinking: string
  tools: ToolCallItem[]
  segments?: TurnSegment[]
  childAgents: ChildAgentItem[]
  streaming?: boolean
}

export type CompactionPhase = 'idle' | 'scheduled' | 'running' | 'completed' | 'released' | 'skipped' | 'failed'

export interface CompactionViewState {
  phase: CompactionPhase
  deadlineAtMs: number | null
  contextEpoch: number
  autoCompactDisabled: boolean
}

export interface PromptQueueItem {
  key: string
  record: PendingPromptRecord
}

export type ApprovalDecision = 'allow_once' | 'allow_session' | 'deny'

export type HandoffModalTab = 'handoff' | 'parallel'

export interface HandoffCompileParams {
  goal: string
  keyDecisions?: string[]
  workspaceBranch?: string | null
  dirtyFiles?: string[]
  openBlockers?: string[]
  recentTurnsRaw?: string
  maxRecentBytes?: number
}

export interface ParallelWorkerSpec {
  id: string
  name: string
  agent: AgentKind
  worktreeId: string
  branch: string
  taskPrompt: string
}

export interface ParallelWorkerStatus {
  workerId: string
  name: string
  agent: AgentKind
  taskId: string | null
  dispatchId: string | null
  nonce: string | null
  sessionId: string | null
  state: 'queued' | 'dispatched' | 'running' | 'done' | 'error'
  lastEvent: string | null
  error: string | null
}

export interface AcpImageAttachment {
  mime_type: string
  data: string
  name?: string
}

export interface QueuedMessage {
  id: string
  text: string
  images?: AcpImageAttachment[]
  createdAt: number
}

export interface ContextMetrics {
  usage: ContextUsage | null
  occupancyPct: number
  cacheHitRatio: number | null
  cacheSpikeWarning: boolean
}
