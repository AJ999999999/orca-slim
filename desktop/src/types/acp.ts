import type {
  AgentKind,
  ContextUsage,
  PendingPromptRecord,
} from '../rpc'

export type ToolCallStatus = 'running' | 'completed' | 'failed' | 'denied'

export interface ToolCallItem {
  callId: string
  name: string
  status: ToolCallStatus
  rawStatus: string
  childAgentId: string | null
  input?: unknown
  output?: unknown
  diff?: string | null
  startedAt: number
  updatedAt: number
  seq: number
}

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

export interface ContextMetrics {
  usage: ContextUsage | null
  occupancyPct: number
  cacheHitRatio: number | null
  cacheSpikeWarning: boolean
}
