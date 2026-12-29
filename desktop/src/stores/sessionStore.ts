import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import {
  type AcpEvent,
  type AcpEventNotification,
  type AcpSessionCapabilities,
  type AgentKind,
  type AgentSessionRecord,
  type ContextUsage,
  daemonRpc,
  type JournalEventRecord,
  type PermissionMode,
  type RewindCheckpointRecord,
  sessionDelete,
  sessionGetOrStartProjectMain,
  sessionSetHidden,
} from '../rpc'
import type {
  ChatTurnItem,
  ChildAgentItem,
  CompactionViewState,
  HandoffCompileParams,
  PlanEntry,
  PlanEntryStatus,
  ToolCallItem,
  ToolCallLocation,
  ToolCallStatus,
  TurnSegment,
} from '../types/acp'

export function normalizeToolStatus(raw: string): ToolCallStatus {
  const s = raw.toLowerCase()
  if (s === 'completed' || s === 'ok' || s === 'done' || s === 'success' || s === 'succeeded') {
    return 'completed'
  }
  if (s === 'denied' || s === 'rejected' || s === 'cancelled' || s === 'canceled') {
    return 'denied'
  }
  if (s === 'failed' || s === 'error' || s === 'errored') {
    return 'failed'
  }
  return 'running'
}

export function normalizePlanStatus(raw: string): PlanEntryStatus {
  const s = raw.toLowerCase().trim()
  if (s === 'completed' || s === 'done' || s === 'finished') return 'completed'
  if (s === 'in_progress' || s === 'in-progress' || s === 'running' || s === 'active') {
    return 'in_progress'
  }
  if (s === 'failed' || s === 'error') return 'failed'
  if (s === 'skipped' || s === 'cancelled' || s === 'canceled') return 'skipped'
  return 'pending'
}

function isGenericToolName(name: string): boolean {
  const trimmed = name.trim().toLowerCase()
  return trimmed.length === 0 || trimmed === 'tool' || trimmed === 'unknown'
}

function mergeToolName(prevName: string, nextName: string | undefined): string {
  const cleaned = (nextName ?? '').trim()
  if (!cleaned) return prevName || 'tool'
  // Never overwrite a descriptive initial tool title with a generic fallback ("tool")
  if (isGenericToolName(cleaned) && !isGenericToolName(prevName)) {
    return prevName
  }
  return cleaned
}

function mergeToolLocations(
  prev: ToolCallLocation[] | undefined,
  next: ToolCallLocation[] | undefined,
): ToolCallLocation[] | undefined {
  if (!next || next.length === 0) return prev
  const base = prev ? [...prev] : []
  const seen = new Set(base.map((l) => `${l.path}:${l.line ?? ''}`))
  for (const loc of next) {
    if (!loc.path) continue
    const key = `${loc.path}:${loc.line ?? ''}`
    if (!seen.has(key)) {
      seen.add(key)
      base.push(loc)
    }
  }
  return base.length > 0 ? base : undefined
}

function appendTextSegment(segments: TurnSegment[] | undefined, delta: string): TurnSegment[] {
  if (!delta) return segments ?? []
  const next = segments ? segments.slice() : []
  const last = next[next.length - 1]
  if (last && last.kind === 'text') {
    next[next.length - 1] = { kind: 'text', text: last.text + delta }
  } else {
    next.push({ kind: 'text', text: delta })
  }
  return next
}

function appendToolSegment(segments: TurnSegment[] | undefined, callId: string): TurnSegment[] {
  const next = segments ? segments.slice() : []
  if (!next.some((s) => s.kind === 'tool' && s.callId === callId)) {
    next.push({ kind: 'tool', callId })
  }
  return next
}

function settleTurn(
  turn: ChatTurnItem,
  fallbackToolStatus: 'completed' | 'denied' = 'completed',
): ChatTurnItem {
  const hasRunningTools = turn.tools.some((t) => t.status === 'running')
  if (!turn.streaming && !hasRunningTools) return turn
  const lastToolUpdated = turn.tools.reduce(
    (max, t) => (t.updatedAt > max ? t.updatedAt : max),
    turn.createdAt,
  )
  return {
    ...turn,
    streaming: false,
    tools: hasRunningTools
      ? turn.tools.map((t) =>
          t.status === 'running'
            ? {
                ...t,
                status: fallbackToolStatus,
                rawStatus: fallbackToolStatus,
                updatedAt: Math.max(t.updatedAt, t.startedAt, lastToolUpdated),
              }
            : t,
        )
      : turn.tools,
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function parseAcpEvent(payload: unknown): AcpEvent | null {
  if (!isRecord(payload) || typeof payload.type !== 'string') return null
  return payload as unknown as AcpEvent
}

function ensureAssistantTurn(
  turns: ChatTurnItem[],
  epoch: number,
  turnId: string | null,
  timestamp: number,
  seq: number,
): ChatTurnItem[] {
  const last = turns[turns.length - 1]
  if (last && last.role === 'assistant' && (!turnId || !last.turnId || last.turnId === turnId)) {
    if (turnId && !last.turnId) {
      const copy = turns.slice()
      copy[copy.length - 1] = { ...last, turnId }
      return copy
    }
    return turns
  }
  const next: ChatTurnItem = {
    id: `assistant-${seq}-${timestamp}`,
    role: 'assistant',
    turnId,
    epoch,
    createdAt: timestamp,
    text: '',
    thinking: '',
    tools: [],
    segments: [],
    childAgents: [],
    streaming: true,
  }
  return [...turns, next]
}

function updateLastAssistant(
  turns: ChatTurnItem[],
  epoch: number,
  turnId: string | null,
  timestamp: number,
  seq: number,
  updater: (turn: ChatTurnItem) => ChatTurnItem,
): ChatTurnItem[] {
  const ensured = ensureAssistantTurn(turns, epoch, turnId, timestamp, seq)
  const idx = ensured.length - 1
  const updated = updater(ensured[idx])
  if (updated === ensured[idx]) return ensured
  const copy = ensured.slice()
  copy[idx] = updated
  return copy
}

export interface ReducedSessionView {
  turns: ChatTurnItem[]
  plan: PlanEntry[]
  usage: ContextUsage | null
  compaction: CompactionViewState
  lastSeq: number
  nativeSessionId: string | null
  exitedReason: string | null
}

export function applyAcpEventToView(
  view: ReducedSessionView,
  ev: AcpEvent,
  meta: { seq: number; epoch: number; turnId: string | null; timestamp: number },
): ReducedSessionView {
  const { seq, epoch, turnId, timestamp } = meta
  const nextSeq = Math.max(view.lastSeq, seq)

  switch (ev.type) {
    case 'session_ready':
      return {
        ...view,
        lastSeq: nextSeq,
        nativeSessionId: ev.native_session_id,
      }

    case 'native_user_prompt': {
      const finalized = view.turns.map((t) => settleTurn(t, 'completed'))
      finalized.push({
        id: `user-${seq}`,
        role: 'user',
        turnId,
        epoch,
        createdAt: typeof ev.created_at === 'number' ? ev.created_at : timestamp,
        text: ev.text,
        thinking: '',
        tools: [],
        childAgents: [],
      })
      return { ...view, turns: finalized, lastSeq: nextSeq }
    }

    case 'text_delta': {
      const turns = updateLastAssistant(view.turns, epoch, turnId, timestamp, seq, (turn) => ({
        ...turn,
        text: turn.text + ev.text,
        segments: appendTextSegment(turn.segments, ev.text),
        streaming: true,
      }))
      return { ...view, turns, lastSeq: nextSeq }
    }

    case 'thinking_delta': {
      const turns = updateLastAssistant(view.turns, epoch, turnId, timestamp, seq, (turn) => ({
        ...turn,
        thinking: turn.thinking + ev.text,
        streaming: true,
      }))
      return { ...view, turns, lastSeq: nextSeq }
    }

    case 'tool_update': {
      const turns = updateLastAssistant(view.turns, epoch, turnId, timestamp, seq, (turn) => {
        const idx = turn.tools.findIndex((t) => t.callId === ev.call_id)
        const hasStatus = typeof ev.status === 'string' && ev.status.trim().length > 0
        if (idx >= 0) {
          const prev = turn.tools[idx]
          const merged: ToolCallItem = {
            ...prev,
            name: mergeToolName(prev.name, ev.name),
            kind: ev.kind || prev.kind,
            status: hasStatus ? normalizeToolStatus(ev.status) : prev.status,
            rawStatus: hasStatus ? ev.status : prev.rawStatus,
            childAgentId: ev.child_agent_id ?? prev.childAgentId,
            locations: mergeToolLocations(prev.locations, ev.locations),
            input: ev.input !== undefined ? ev.input : prev.input,
            output: ev.output !== undefined ? ev.output : prev.output,
            diff: ev.diff !== undefined ? ev.diff : prev.diff,
            updatedAt: timestamp,
            seq,
          }
          const tools = turn.tools.slice()
          tools[idx] = merged
          return {
            ...turn,
            tools,
            segments: appendToolSegment(turn.segments, ev.call_id),
          }
        }
        const normalized = hasStatus ? normalizeToolStatus(ev.status) : 'running'
        const created: ToolCallItem = {
          callId: ev.call_id,
          name: (ev.name ?? '').trim() || 'tool',
          kind: ev.kind ?? null,
          status: normalized,
          rawStatus: hasStatus ? ev.status : 'running',
          childAgentId: ev.child_agent_id ?? null,
          locations: mergeToolLocations(undefined, ev.locations),
          input: ev.input,
          output: ev.output,
          diff: ev.diff ?? null,
          startedAt: timestamp,
          updatedAt: timestamp,
          seq,
        }
        return {
          ...turn,
          tools: [...turn.tools, created],
          segments: appendToolSegment(turn.segments, ev.call_id),
        }
      })
      return { ...view, turns, lastSeq: nextSeq }
    }

    case 'plan_update': {
      const plan: PlanEntry[] = Array.isArray(ev.entries)
        ? ev.entries
            .filter((e) => e && typeof e.content === 'string' && e.content.trim().length > 0)
            .map((e) => ({
              content: e.content.trim(),
              status: normalizePlanStatus(e.status || 'pending'),
              priority: e.priority ?? null,
            }))
        : []
      return { ...view, plan, lastSeq: nextSeq }
    }

    case 'child_session_event': {
      const turns = updateLastAssistant(view.turns, epoch, turnId, timestamp, seq, (turn) => {
        const idx = turn.childAgents.findIndex((c) => c.childId === ev.child_id)
        const step = {
          seq,
          kind: ev.kind,
          path: ev.path ?? null,
          summary: ev.summary,
          timestamp,
        }
        if (idx >= 0) {
          const prev = turn.childAgents[idx]
          const updated: ChildAgentItem = {
            ...prev,
            status: ev.kind === 'status' ? ev.summary : prev.status,
            steps: [...prev.steps, step],
            lastSummary: ev.summary,
            updatedAt: timestamp,
          }
          const childAgents = turn.childAgents.slice()
          childAgents[idx] = updated
          return { ...turn, childAgents }
        }
        const created: ChildAgentItem = {
          childId: ev.child_id,
          status: ev.kind === 'status' ? ev.summary : 'active',
          steps: [step],
          lastSummary: ev.summary,
          updatedAt: timestamp,
        }
        return { ...turn, childAgents: [...turn.childAgents, created] }
      })
      return { ...view, turns, lastSeq: nextSeq }
    }

    case 'usage_update':
      return {
        ...view,
        usage: ev.usage,
        lastSeq: nextSeq,
      }

    case 'compaction_state':
      return {
        ...view,
        lastSeq: nextSeq,
        compaction: {
          ...view.compaction,
          phase: ev.phase,
          deadlineAtMs: ev.deadline_at_ms ?? null,
          contextEpoch: ev.context_epoch,
        },
      }

    case 'session_exit': {
      const finalized = view.turns.map((t) => settleTurn(t, 'denied'))
      finalized.push({
        id: `system-exit-${seq}-${timestamp}`,
        role: 'system',
        turnId,
        epoch,
        createdAt: timestamp,
        text: `Session exited: ${ev.reason}`,
        thinking: '',
        tools: [],
        childAgents: [],
      })
      return {
        ...view,
        turns: finalized,
        lastSeq: nextSeq,
        exitedReason: ev.reason,
      }
    }

    case 'request_prompt':
    default:
      return { ...view, lastSeq: nextSeq }
  }
}

/**
 * O(N) single-pass mutable reducer for batch journal hydration (replaces O(N^2) per-event cloning).
 */
export function reduceJournalToView(
  events: JournalEventRecord[],
  session?: AgentSessionRecord | null,
  initialView?: ReducedSessionView | null,
): ReducedSessionView {
  const turns: ChatTurnItem[] = initialView ? initialView.turns.map((t) => ({ ...t, tools: t.tools.slice(), segments: t.segments ? t.segments.slice() : [], childAgents: t.childAgents.slice() })) : []
  let plan: PlanEntry[] = initialView ? initialView.plan.slice() : []
  let usage: ContextUsage | null = initialView ? initialView.usage : (session?.last_usage ?? null)
  let compaction: CompactionViewState = initialView
    ? { ...initialView.compaction }
    : {
        phase: session?.compaction_deadline_at ? 'scheduled' : 'idle',
        deadlineAtMs: session?.compaction_deadline_at ?? null,
        contextEpoch: session?.context_epoch ?? 1,
        autoCompactDisabled: false,
      }
  let lastSeq = initialView ? initialView.lastSeq : 0
  let nativeSessionId = initialView ? initialView.nativeSessionId : (session?.native_session_id ?? null)
  let exitedReason: string | null = initialView ? initialView.exitedReason : null

  // Per-turn O(1) tool/segment/child lookup maps for the active assistant turn.
  let activeAssistantRef: ChatTurnItem | null = null
  let activeToolIdx = new Map<string, number>()
  let activeSegToolIds = new Set<string>()
  let activeChildIdx = new Map<string, number>()

  const syncActiveMaps = (turn: ChatTurnItem) => {
    if (activeAssistantRef === turn) return
    activeAssistantRef = turn
    activeToolIdx = new Map()
    turn.tools.forEach((t, i) => activeToolIdx.set(t.callId, i))
    activeSegToolIds = new Set()
    for (const seg of turn.segments ?? []) {
      if (seg.kind === 'tool') activeSegToolIds.add(seg.callId)
    }
    activeChildIdx = new Map()
    turn.childAgents.forEach((c, i) => activeChildIdx.set(c.childId, i))
  }

  const getOrCreateAssistant = (
    epoch: number,
    turnId: string | null,
    timestamp: number,
    seq: number,
  ): ChatTurnItem => {
    const last = turns[turns.length - 1]
    if (last && last.role === 'assistant' && (!turnId || !last.turnId || last.turnId === turnId)) {
      if (turnId && !last.turnId) last.turnId = turnId
      syncActiveMaps(last)
      return last
    }
    const created: ChatTurnItem = {
      id: `assistant-${seq}-${timestamp}`,
      role: 'assistant',
      turnId,
      epoch,
      createdAt: timestamp,
      text: '',
      thinking: '',
      tools: [],
      segments: [],
      childAgents: [],
      streaming: true,
    }
    turns.push(created)
    syncActiveMaps(created)
    return created
  }

  const settlePreviousIfNeeded = (fallbackStatus: 'completed' | 'denied') => {
    const last = turns[turns.length - 1]
    if (last && (last.streaming || last.tools.some((t) => t.status === 'running'))) {
      turns[turns.length - 1] = settleTurn(last, fallbackStatus)
      activeAssistantRef = null
    }
  }

  for (const record of events) {
    if (record.seq > lastSeq) lastSeq = record.seq
    if (record.event_type === 'user.prompt') {
      const text = typeof record.payload.text === 'string' ? record.payload.text : ''
      settlePreviousIfNeeded('completed')
      turns.push({
        id: `user-${record.seq}`,
        role: 'user',
        turnId: record.turn_id,
        epoch: record.epoch,
        createdAt: record.created_at,
        text,
        thinking: '',
        tools: [],
        childAgents: [],
      })
      activeAssistantRef = null
    } else if (record.event_type === 'user.reply') {
      const kind = typeof record.payload.kind === 'string' ? record.payload.kind : 'prompt'
      const decision =
        typeof record.payload.decision === 'string' ? record.payload.decision : 'submitted'
      turns.push({
        id: `reply-${record.seq}`,
        role: 'system',
        turnId: record.turn_id,
        epoch: record.epoch,
        createdAt: record.created_at,
        text: `Replied to ${kind} request: ${decision}`,
        thinking: '',
        tools: [],
        childAgents: [],
      })
      activeAssistantRef = null
    } else if (record.event_type === 'acp.event') {
      const ev = parseAcpEvent(record.payload)
      if (!ev) continue
      const ts = record.created_at
      switch (ev.type) {
        case 'session_ready':
          nativeSessionId = ev.native_session_id
          break
        case 'native_user_prompt':
          settlePreviousIfNeeded('completed')
          turns.push({
            id: `user-${record.seq}`,
            role: 'user',
            turnId: record.turn_id,
            epoch: record.epoch,
            createdAt: typeof ev.created_at === 'number' ? ev.created_at : ts,
            text: ev.text,
            thinking: '',
            tools: [],
            childAgents: [],
          })
          activeAssistantRef = null
          break
        case 'text_delta': {
          const turn = getOrCreateAssistant(record.epoch, record.turn_id, ts, record.seq)
          turn.text += ev.text
          turn.streaming = true
          const segs = turn.segments ?? (turn.segments = [])
          const lastSeg = segs[segs.length - 1]
          if (lastSeg && lastSeg.kind === 'text') {
            lastSeg.text += ev.text
          } else {
            segs.push({ kind: 'text', text: ev.text })
          }
          break
        }
        case 'thinking_delta': {
          const turn = getOrCreateAssistant(record.epoch, record.turn_id, ts, record.seq)
          turn.thinking += ev.text
          turn.streaming = true
          break
        }
        case 'tool_update': {
          const turn = getOrCreateAssistant(record.epoch, record.turn_id, ts, record.seq)
          const hasStatus = typeof ev.status === 'string' && ev.status.trim().length > 0
          const existingIdx = activeToolIdx.get(ev.call_id)
          if (existingIdx !== undefined) {
            const prev = turn.tools[existingIdx]
            turn.tools[existingIdx] = {
              ...prev,
              name: mergeToolName(prev.name, ev.name),
              kind: ev.kind || prev.kind,
              status: hasStatus ? normalizeToolStatus(ev.status) : prev.status,
              rawStatus: hasStatus ? ev.status : prev.rawStatus,
              childAgentId: ev.child_agent_id ?? prev.childAgentId,
              locations: mergeToolLocations(prev.locations, ev.locations),
              input: ev.input !== undefined ? ev.input : prev.input,
              output: ev.output !== undefined ? ev.output : prev.output,
              diff: ev.diff !== undefined ? ev.diff : prev.diff,
              updatedAt: ts,
              seq: record.seq,
            }
          } else {
            const normalized = hasStatus ? normalizeToolStatus(ev.status) : 'running'
            activeToolIdx.set(ev.call_id, turn.tools.length)
            turn.tools.push({
              callId: ev.call_id,
              name: (ev.name ?? '').trim() || 'tool',
              kind: ev.kind ?? null,
              status: normalized,
              rawStatus: hasStatus ? ev.status : 'running',
              childAgentId: ev.child_agent_id ?? null,
              locations: mergeToolLocations(undefined, ev.locations),
              input: ev.input,
              output: ev.output,
              diff: ev.diff ?? null,
              startedAt: ts,
              updatedAt: ts,
              seq: record.seq,
            })
          }
          if (!activeSegToolIds.has(ev.call_id)) {
            activeSegToolIds.add(ev.call_id)
            const segs = turn.segments ?? (turn.segments = [])
            segs.push({ kind: 'tool', callId: ev.call_id })
          }
          break
        }
        case 'plan_update':
          plan = Array.isArray(ev.entries)
            ? ev.entries
                .filter((e) => e && typeof e.content === 'string' && e.content.trim().length > 0)
                .map((e) => ({
                  content: e.content.trim(),
                  status: normalizePlanStatus(e.status || 'pending'),
                  priority: e.priority ?? null,
                }))
            : []
          break
        case 'child_session_event': {
          const turn = getOrCreateAssistant(record.epoch, record.turn_id, ts, record.seq)
          const step = {
            seq: record.seq,
            kind: ev.kind,
            path: ev.path ?? null,
            summary: ev.summary,
            timestamp: ts,
          }
          const cIdx = activeChildIdx.get(ev.child_id)
          if (cIdx !== undefined) {
            const prev = turn.childAgents[cIdx]
            prev.status = ev.kind === 'status' ? ev.summary : prev.status
            prev.steps.push(step)
            prev.lastSummary = ev.summary
            prev.updatedAt = ts
          } else {
            activeChildIdx.set(ev.child_id, turn.childAgents.length)
            turn.childAgents.push({
              childId: ev.child_id,
              status: ev.kind === 'status' ? ev.summary : 'active',
              steps: [step],
              lastSummary: ev.summary,
              updatedAt: ts,
            })
          }
          break
        }
        case 'usage_update':
          usage = ev.usage
          break
        case 'compaction_state':
          compaction = {
            ...compaction,
            phase: ev.phase,
            deadlineAtMs: ev.deadline_at_ms ?? null,
            contextEpoch: ev.context_epoch,
          }
          break
        case 'session_exit':
          settlePreviousIfNeeded('denied')
          turns.push({
            id: `system-exit-${record.seq}-${ts}`,
            role: 'system',
            turnId: record.turn_id,
            epoch: record.epoch,
            createdAt: ts,
            text: `Session exited: ${ev.reason}`,
            thinking: '',
            tools: [],
            childAgents: [],
          })
          exitedReason = ev.reason
          activeAssistantRef = null
          break
        default:
          break
      }
    }
  }

  for (let i = 0; i < turns.length; i += 1) {
    turns[i] = settleTurn(turns[i], 'completed')
  }

  return {
    turns,
    plan,
    usage,
    compaction,
    lastSeq,
    nativeSessionId,
    exitedReason,
  }
}

export interface NativeSyncReport {
  imported: number
  healed_tools: number
  healed_unanswered?: boolean
  file_size: number
  synced_offset: number
  min_imported_ts?: number | null
  last_seq?: number | null
  last_client_name: string | null
  model: string | null
  stale_acp_detached: boolean
  skipped_active_acp?: boolean
}

export interface NativeCliSessionInfo {
  native_session_id: string
  cwd: string
  name: string | null
  client_name: string | null
  last_client_name: string | null
  updated_at: string | null
  updated_at_ms: number
  events_size_bytes: number
  linked_session_id: string | null
}

export interface CopilotSessionCatalogItem {
  key: string
  source: 'orca' | 'cli'
  session_id: string | null
  native_session_id: string | null
  title: string | null
  auto_name: string | null
  labels: string[]
  hidden?: boolean
  is_project_main?: boolean
  project_id: string | null
  project_name: string | null
  worktree_id: string | null
  cwd: string | null
  branch: string | null
  model: string | null
  permission_mode: string
  status: string
  last_client_name: string | null
  events_size_bytes: number
  created_at: number
  updated_at: number
}

const NOISE_SESSION_MIN_BYTES = 4096
const NOISE_PATH_SEGMENTS = [
  '/appdata/local/temp/',
  '/tmp/',
  '/temp/',
  '/scratchpad',
  'fusion-runtime-',
  'af-replay-exec',
  'orca-slim-probe',
]

/** Identifies low-signal CLI clutter (empty <4 KB sessions or temp/harness directories)
 *  so `All Copilot Sessions` stays focused on real workspace sessions by default. */
export function isNoiseCopilotSession(item: CopilotSessionCatalogItem): boolean {
  if (item.source === 'orca' || item.session_id) return false
  if ((item.labels?.length ?? 0) > 0) return false
  if ((item.events_size_bytes ?? 0) < NOISE_SESSION_MIN_BYTES) return true
  if (item.project_id) return false
  const norm = (item.cwd ?? '').replace(/\\/g, '/').toLowerCase()
  if (!norm) return true
  if (norm.endsWith('/testorca') || norm.includes('/testorca/')) return true
  return NOISE_PATH_SEGMENTS.some((seg) => norm.includes(seg))
}

let activeEventUnsub: (() => void) | null = null

interface SessionState {
  worktreeId: string | null
  sessions: AgentSessionRecord[]
  activeSessionId: string | null
  turns: ChatTurnItem[]
  plan: PlanEntry[]
  checkpoints: RewindCheckpointRecord[]
  usage: ContextUsage | null
  compaction: CompactionViewState
  lastSeq: number
  handoffPreview: string | null
  busy: boolean
  syncingNative: boolean
  lastNativeSync: NativeSyncReport | null
  nativeCliSessions: NativeCliSessionInfo[]
  allCopilotSessions: CopilotSessionCatalogItem[]
  loadingAllCopilot: boolean
  promptInFlight: boolean
  promptStartedAt: number | null
  restoringCheckpointId: string | null
  error: string | null
  loadForWorktree: (worktreeId: string | null) => Promise<void>
  selectSession: (sessionId: string) => Promise<void>
  syncNativeSession: (sessionIdOverride?: string) => Promise<NativeSyncReport | null>
  detachSession: (sessionIdOverride?: string) => Promise<boolean>
  openInCli: (params: {
    sessionId?: string | null
    nativeSessionId?: string | null
    cwd?: string | null
    worktreeId?: string | null
    permissionMode?: string | null
  }) => Promise<{ ptyId: string | null; watching: boolean } | null>
  listNativeCliSessions: (worktreeId: string) => Promise<NativeCliSessionInfo[]>
  loadAllCopilotSessions: () => Promise<CopilotSessionCatalogItem[]>
  updateSessionMeta: (params: {
    sessionId?: string | null
    nativeSessionId?: string | null
    title?: string | null
    labels?: string[]
  }) => Promise<boolean>
  setSessionHidden: (params: {
    sessionId?: string | null
    nativeSessionId?: string | null
    hidden: boolean
  }) => Promise<boolean>
  deleteSession: (params: {
    sessionId?: string | null
    nativeSessionId?: string | null
    deleteNativeFolder?: boolean
  }) => Promise<boolean>
  openProjectMainSession: (projectId: string) => Promise<{ sessionId: string; worktreeId: string } | null>
  attachNativeCliSession: (
    projectId: string,
    worktreeId: string,
    nativeSessionId: string,
  ) => Promise<AgentSessionRecord | null>
  resendOrEditTurn: (turn: ChatTurnItem, newText: string) => Promise<void>
  startSession: (
    projectId: string,
    worktreeId: string,
    agent: AgentKind,
    permissionMode?: PermissionMode,
    launchPrefs?: {
      model?: string
      effort?: string
      contextWindow?: number
      resumeNativeId?: string
    },
  ) => Promise<AgentSessionRecord | null>
  closeSession: (sessionId: string, deleteRecord?: boolean) => Promise<void>
  capabilitiesBySession: Record<string, AcpSessionCapabilities>
  effortBySession: Record<string, string>
  catalogByAgent: Partial<Record<AgentKind, AcpSessionCapabilities>>
  discoveringAgent: AgentKind | null
  discoveryErrorByAgent: Partial<Record<AgentKind, string | null>>
  discoverModels: (agent: AgentKind, force?: boolean) => Promise<AcpSessionCapabilities | null>
  sendPrompt: (
    text: string,
    sessionIdOverride?: string,
    images?: Array<{ mime_type: string; data: string; name?: string }>,
  ) => Promise<void>
  cancelSession: (sessionIdOverride?: string) => Promise<void>
  setOption: (
    configId: string,
    value: unknown,
    sessionIdOverride?: string,
  ) => Promise<void>
  compactSession: (options?: {
    instructions?: string
    autoCompactDisabled?: boolean
    force?: boolean
    sessionIdOverride?: string
  }) => Promise<void>
  restoreCheckpoint: (
    checkpointId: string,
    options?: { createSafetyBackup?: boolean; cleanUntracked?: boolean },
  ) => Promise<boolean>
  compileHandoff: (params: HandoffCompileParams | string) => Promise<string | null>
  handleLiveAcpEvent: (notif: AcpEventNotification) => void
  clearError: () => void
  detachSubscription: () => void
}

const DEFAULT_COMPACTION: CompactionViewState = {
  phase: 'idle',
  deadlineAtMs: null,
  contextEpoch: 1,
  autoCompactDisabled: false,
}

export const useSessionStore = create<SessionState>((set, get) => ({
  worktreeId: null,
  sessions: [],
  activeSessionId: null,
  capabilitiesBySession: {},
  effortBySession: {},
  catalogByAgent: {},
  discoveringAgent: null,
  discoveryErrorByAgent: {},
  turns: [],
  plan: [],
  checkpoints: [],
  usage: null,
  compaction: DEFAULT_COMPACTION,
  lastSeq: 0,
  handoffPreview: null,
  busy: false,
  syncingNative: false,
  lastNativeSync: null,
  nativeCliSessions: [],
  allCopilotSessions: [],
  loadingAllCopilot: false,
  promptInFlight: false,
  promptStartedAt: null,
  restoringCheckpointId: null,
  error: null,

  detachSubscription: () => {
    activeEventUnsub?.()
    activeEventUnsub = null
  },

  clearError: () => set({ error: null }),

  loadForWorktree: async (worktreeId) => {
    if (!worktreeId) {
      get().detachSubscription()
      set({
        worktreeId: null,
        sessions: [],
        activeSessionId: null,
        turns: [],
        plan: [],
        checkpoints: [],
        usage: null,
        compaction: DEFAULT_COMPACTION,
        lastSeq: 0,
        promptInFlight: false,
        promptStartedAt: null,
      })
      return
    }
    try {
      const sessions = await daemonRpc<AgentSessionRecord[]>('session.list', {
        worktree_id: worktreeId,
      })
      const isVisible = (s: AgentSessionRecord) =>
        !s.hidden && (s.status !== 'closed' || Boolean(s.is_project_main))
      const visible = sessions.filter(isVisible)
      const activeSessionId = sessions.some((s) => s.id === get().activeSessionId)
        ? get().activeSessionId
        : (visible.find((s) => s.is_project_main)?.id ?? visible[0]?.id ?? null)
      set({ worktreeId, sessions, activeSessionId, error: null })
      if (activeSessionId) {
        await get().selectSession(activeSessionId)
      } else {
        get().detachSubscription()
        set({
          turns: [],
          plan: [],
          checkpoints: [],
          usage: null,
          compaction: DEFAULT_COMPACTION,
          lastSeq: 0,
        })
      }
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  selectSession: async (sessionId) => {
    get().detachSubscription()
    const session = get().sessions.find((s) => s.id === sessionId) ?? null
    set({ activeSessionId: sessionId, error: null })

    // Buffer live push events arriving during hydration so none are overwritten
    let hydrating = true
    const buffered: AcpEventNotification[] = []
    activeEventUnsub = eventBus.subscribe(
      'acp.event',
      (notif) => {
        if (hydrating) buffered.push(notif)
        else get().handleLiveAcpEvent(notif)
      },
      { session_ids: [sessionId] },
    )

    try {
      // Pull any external Copilot CLI turns and attach live file watcher before hydrating journal events.
      if (session?.agent_kind === 'copilot' && session.native_session_id) {
        const [syncReport] = await Promise.all([
          daemonRpc<NativeSyncReport>('session.sync_native', {
            session_id: sessionId,
          }).catch(() => null),
          daemonRpc('session.watch_native', {
            session_id: sessionId,
          }).catch(() => null),
        ])
        if (syncReport && get().activeSessionId === sessionId) {
          set({ lastNativeSync: syncReport })
        }
      }
      const [events, checkpoints, caps] = await Promise.all([
        daemonRpc<JournalEventRecord[]>('session.events', { session_id: sessionId, since_seq: 0 }),
        daemonRpc<RewindCheckpointRecord[]>('session.checkpoints', { session_id: sessionId }),
        daemonRpc<AcpSessionCapabilities | null>('session.capabilities', {
          session_id: sessionId,
        }).catch(() => null),
      ])
      if (get().activeSessionId !== sessionId) return
      const reduced = reduceJournalToView(events, session)
      const persistedEffort = caps?.current_effort ?? session?.effort ?? null
      set((s) => ({
        turns: reduced.turns,
        plan: reduced.plan,
        checkpoints,
        usage: reduced.usage,
        compaction: reduced.compaction,
        lastSeq: reduced.lastSeq,
        capabilitiesBySession: caps
          ? { ...s.capabilitiesBySession, [sessionId]: caps }
          : s.capabilitiesBySession,
        effortBySession: persistedEffort
          ? { ...s.effortBySession, [sessionId]: persistedEffort }
          : s.effortBySession,
      }))
      hydrating = false
      for (const notif of buffered) {
        if (notif.seq === 0 || notif.seq > reduced.lastSeq) {
          get().handleLiveAcpEvent(notif)
        }
      }
    } catch (err) {
      hydrating = false
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  syncNativeSession: async (sessionIdOverride) => {
    const state = get()
    // Re-entrancy & live-ACP-turn guard: never race concurrent syncs or interrupt an in-flight Chat turn.
    if (state.syncingNative || state.promptInFlight) return null
    const sid = sessionIdOverride ?? state.activeSessionId
    if (!sid) return null
    const session = state.sessions.find((s) => s.id === sid) ?? null
    if (!session || session.agent_kind !== 'copilot' || !session.native_session_id) {
      return null
    }
    set({ syncingNative: true })
    try {
      const report = await daemonRpc<NativeSyncReport>('session.sync_native', {
        session_id: sid,
      })
      if (report.skipped_active_acp) return report
      set((s) => ({
        lastNativeSync: report,
        sessions: s.sessions.map((rec) => {
          if (rec.id !== sid) return rec
          return {
            ...rec,
            ...(report.model ? { model: report.model } : {}),
            ...(report.stale_acp_detached && rec.status === 'live' ? { status: 'detached' } : {}),
          }
        }),
      }))
      if (
        (report.imported > 0 || report.healed_tools > 0 || report.healed_unanswered) &&
        get().activeSessionId === sid
      ) {
        const cur = get()
        const lastTurnTs = cur.turns.length > 0 ? cur.turns[cur.turns.length - 1].createdAt : 0
        const canIncrementalTail =
          cur.lastSeq > 0 &&
          !report.healed_tools &&
          !report.healed_unanswered &&
          typeof report.min_imported_ts === 'number' &&
          report.min_imported_ts >= lastTurnTs

        const events = await daemonRpc<JournalEventRecord[]>('session.events', {
          session_id: sid,
          since_seq: canIncrementalTail ? cur.lastSeq : 0,
        })
        if (get().activeSessionId === sid) {
          const updatedSession = get().sessions.find((s) => s.id === sid) ?? session
          const baseView: ReducedSessionView | null = canIncrementalTail
            ? {
                turns: cur.turns,
                plan: cur.plan,
                usage: cur.usage,
                compaction: cur.compaction,
                lastSeq: cur.lastSeq,
                nativeSessionId: updatedSession.native_session_id ?? null,
                exitedReason: null,
              }
            : null
          const reduced = reduceJournalToView(events, updatedSession, baseView)
          set({
            turns: reduced.turns,
            plan: reduced.plan,
            usage: reduced.usage,
            compaction: reduced.compaction,
            lastSeq: reduced.lastSeq,
          })
        }
      }
      return report
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    } finally {
      set({ syncingNative: false })
    }
  },

  detachSession: async (sessionIdOverride) => {
    const sid = sessionIdOverride ?? get().activeSessionId
    if (!sid) return false
    try {
      await daemonRpc('session.detach', { session_id: sid })
      set((s) => ({
        sessions: s.sessions.map((rec) =>
          rec.id === sid && rec.status === 'live' ? { ...rec, status: 'detached' } : rec,
        ),
      }))
      return true
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return false
    }
  },

  openInCli: async ({ sessionId, nativeSessionId, cwd, worktreeId, permissionMode }) => {
    try {
      const res = await daemonRpc<{
        pty?: { id: string }
        detached?: boolean
        watching?: boolean
      }>('session.open_in_cli', {
        session_id: sessionId || undefined,
        native_session_id: nativeSessionId || undefined,
        cwd: cwd || undefined,
        worktree_id: worktreeId || undefined,
        permission_mode: permissionMode || undefined,
      })
      if (sessionId) {
        set((s) => ({
          sessions: s.sessions.map((rec) =>
            rec.id === sessionId && rec.status === 'live' ? { ...rec, status: 'detached' } : rec,
          ),
        }))
      }
      return { ptyId: res.pty?.id ?? null, watching: Boolean(res.watching) }
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    }
  },

  listNativeCliSessions: async (worktreeId) => {
    if (!worktreeId) {
      set({ nativeCliSessions: [] })
      return []
    }
    try {
      const list = await daemonRpc<NativeCliSessionInfo[]>('session.list_native_cli', {
        worktree_id: worktreeId,
      })
      set({ nativeCliSessions: list })
      return list
    } catch {
      return []
    }
  },

  loadAllCopilotSessions: async () => {
    set({ loadingAllCopilot: true })
    try {
      const list = await daemonRpc<CopilotSessionCatalogItem[]>('session.list_all_copilot')
      set({ allCopilotSessions: list, loadingAllCopilot: false })
      return list
    } catch (err) {
      set({
        loadingAllCopilot: false,
        error: err instanceof Error ? err.message : String(err),
      })
      return []
    }
  },

  updateSessionMeta: async ({ sessionId, nativeSessionId, title, labels }) => {
    try {
      const res = await daemonRpc<{
        ok?: boolean
        title?: string | null
        labels?: string[]
      }>('session.update_meta', {
        session_id: sessionId || undefined,
        native_session_id: nativeSessionId || undefined,
        ...(title !== undefined ? { title } : {}),
        ...(labels !== undefined ? { labels } : {}),
      })
      const resolvedTitle = res.title ?? null
      const resolvedLabels = Array.isArray(res.labels) ? res.labels : undefined
      set((s) => ({
        sessions: s.sessions.map((rec) => {
          const match =
            (sessionId && rec.id === sessionId) ||
            (nativeSessionId && rec.native_session_id === nativeSessionId)
          if (!match) return rec
          return {
            ...rec,
            title: title !== undefined ? resolvedTitle : rec.title,
            labels: resolvedLabels ?? rec.labels,
          }
        }),
        allCopilotSessions: s.allCopilotSessions.map((item) => {
          const match =
            (sessionId && item.session_id === sessionId) ||
            (nativeSessionId && item.native_session_id === nativeSessionId)
          if (!match) return item
          return {
            ...item,
            title: title !== undefined ? (resolvedTitle ?? item.auto_name) : item.title,
            labels: resolvedLabels ?? item.labels,
          }
        }),
      }))
      return true
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return false
    }
  },

  setSessionHidden: async ({ sessionId, nativeSessionId, hidden }) => {
    try {
      await sessionSetHidden({
        session_id: sessionId,
        native_session_id: nativeSessionId,
        hidden,
      })
      const prevActive = get().activeSessionId
      let nextActive = prevActive
      set((s) => {
        const nextSessions = s.sessions.map((rec) => {
          const match =
            (sessionId && rec.id === sessionId) ||
            (nativeSessionId && rec.native_session_id === nativeSessionId)
          return match ? { ...rec, hidden } : rec
        })
        const nextCatalog = s.allCopilotSessions.map((item) => {
          const match =
            (sessionId && item.session_id === sessionId) ||
            (nativeSessionId && item.native_session_id === nativeSessionId)
          return match ? { ...item, hidden } : item
        })
        if (
          hidden &&
          prevActive &&
          ((sessionId && prevActive === sessionId) ||
            nextSessions.find((r) => r.id === prevActive)?.hidden)
        ) {
          const fallback = nextSessions.find((r) => !r.hidden && r.id !== prevActive)
          nextActive = fallback?.id ?? null
        }
        return {
          sessions: nextSessions,
          allCopilotSessions: nextCatalog,
          activeSessionId: nextActive,
        }
      })
      if (hidden && prevActive && nextActive !== prevActive) {
        if (nextActive) {
          await get().selectSession(nextActive)
        } else {
          get().detachSubscription()
          set({
            turns: [],
            plan: [],
            checkpoints: [],
            usage: null,
            compaction: DEFAULT_COMPACTION,
            lastSeq: 0,
            promptInFlight: false,
          })
        }
      }
      return true
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return false
    }
  },

  deleteSession: async ({ sessionId, nativeSessionId, deleteNativeFolder = true }) => {
    set({ error: null })
    try {
      if (sessionId && get().activeSessionId === sessionId) {
        get().detachSubscription()
      }
      await sessionDelete({
        session_id: sessionId,
        native_session_id: nativeSessionId,
        delete_native_folder: deleteNativeFolder,
      })
      const prevActive = get().activeSessionId
      const matchesRecord = (rec: AgentSessionRecord) =>
        Boolean(
          (sessionId && rec.id === sessionId) ||
            (nativeSessionId && rec.native_session_id === nativeSessionId),
        )
      const matchesCatalog = (item: CopilotSessionCatalogItem) =>
        Boolean(
          (sessionId && item.session_id === sessionId) ||
            (nativeSessionId && item.native_session_id === nativeSessionId),
        )
      const removedIds = new Set(get().sessions.filter(matchesRecord).map((r) => r.id))
      const remaining = get().sessions.filter((r) => !matchesRecord(r))
      const nextActive =
        prevActive && (prevActive === sessionId || removedIds.has(prevActive))
          ? (remaining.find((r) => !r.hidden)?.id ?? remaining[0]?.id ?? null)
          : prevActive
      set((s) => {
        const nextCaps = { ...s.capabilitiesBySession }
        const nextEffort = { ...s.effortBySession }
        for (const id of removedIds) {
          delete nextCaps[id]
          delete nextEffort[id]
        }
        return {
          sessions: remaining,
          allCopilotSessions: s.allCopilotSessions.filter((item) => !matchesCatalog(item)),
          activeSessionId: nextActive,
          capabilitiesBySession: nextCaps,
          effortBySession: nextEffort,
          promptInFlight:
            prevActive && (prevActive === sessionId || removedIds.has(prevActive))
              ? false
              : s.promptInFlight,
        }
      })
      if (nextActive && nextActive !== prevActive) {
        await get().selectSession(nextActive)
      } else if (!nextActive) {
        set({
          turns: [],
          plan: [],
          checkpoints: [],
          usage: null,
          compaction: DEFAULT_COMPACTION,
          lastSeq: 0,
        })
      }
      return true
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return false
    }
  },

  openProjectMainSession: async (projectId) => {
    set({ busy: true, error: null })
    try {
      const res = await sessionGetOrStartProjectMain({ project_id: projectId })
      const sessions = await daemonRpc<AgentSessionRecord[]>('session.list', {
        worktree_id: res.worktree_id,
      })
      set({ worktreeId: res.worktree_id, sessions, activeSessionId: res.session_id })
      await get().selectSession(res.session_id)
      return { sessionId: res.session_id, worktreeId: res.worktree_id }
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    } finally {
      set({ busy: false })
    }
  },

  attachNativeCliSession: async (projectId, worktreeId, nativeSessionId) => {
    set({ busy: true, error: null })
    try {
      const rec = await daemonRpc<AgentSessionRecord>('session.attach_native', {
        project_id: projectId,
        worktree_id: worktreeId,
        native_session_id: nativeSessionId,
      })
      const sessions = await daemonRpc<AgentSessionRecord[]>('session.list', {
        worktree_id: worktreeId,
      })
      set({ worktreeId, sessions })
      await get().selectSession(rec.id)
      return rec
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    } finally {
      set({ busy: false })
    }
  },

  resendOrEditTurn: async (turn, newText) => {
    const trimmed = newText.trim()
    if (!trimmed) return
    const state = get()
    if (state.promptInFlight) {
      await state.cancelSession()
    }
    // If retrying/editing the unanswered final user turn, supersede both SQLite and local UI cleanly.
    const sid = get().activeSessionId
    const latest = get().turns[get().turns.length - 1]
    if (latest && latest.id === turn.id && latest.role === 'user') {
      if (sid) {
        await daemonRpc('session.supersede_last_user_turn', { session_id: sid }).catch(() => null)
      }
      set((s) => ({
        turns: s.turns.slice(0, -1),
      }))
    }
    await get().sendPrompt(trimmed)
  },

  handleLiveAcpEvent: (notif) => {
    const state = get()
    if (notif.session_id !== state.activeSessionId) return
    if (notif.seq > 0 && notif.seq <= state.lastSeq) return

    const currentView: ReducedSessionView = {
      turns: state.turns,
      plan: state.plan,
      usage: state.usage,
      compaction: state.compaction,
      lastSeq: state.lastSeq,
      nativeSessionId:
        state.sessions.find((s) => s.id === notif.session_id)?.native_session_id ?? null,
      exitedReason: null,
    }
    const nextView = applyAcpEventToView(currentView, notif.event, {
      seq: notif.seq,
      epoch: notif.epoch,
      turnId: notif.turn_id ?? null,
      timestamp: Date.now(),
    })

    const nextSessions = state.sessions.map((s) => {
      if (s.id !== notif.session_id) return s
      let updated = s
      if (notif.event.type === 'usage_update') {
        updated = { ...updated, last_usage: notif.event.usage }
      } else if (notif.event.type === 'compaction_state') {
        updated = {
          ...updated,
          context_epoch: notif.event.context_epoch,
          compaction_deadline_at: notif.event.deadline_at_ms ?? null,
        }
      } else if (notif.event.type === 'session_ready') {
        updated = { ...updated, native_session_id: notif.event.native_session_id }
      } else if (notif.event.type === 'session_exit') {
        updated = { ...updated, status: 'exited' }
      }
      return updated
    })

    set({
      sessions: nextSessions,
      turns: nextView.turns,
      plan: nextView.plan,
      usage: nextView.usage,
      compaction: nextView.compaction,
      lastSeq: nextView.lastSeq,
      promptInFlight:
        notif.event.type === 'session_exit' ? false : state.promptInFlight,
      promptStartedAt:
        notif.event.type === 'session_exit' ? null : state.promptStartedAt,
    })
  },

  discoverModels: async (agent, force = false) => {
    if (!force && get().catalogByAgent[agent]) {
      return get().catalogByAgent[agent] ?? null
    }
    set((s) => ({
      discoveringAgent: agent,
      discoveryErrorByAgent: { ...s.discoveryErrorByAgent, [agent]: null },
    }))
    try {
      const caps = await daemonRpc<AcpSessionCapabilities>('agent.discover_models', {
        agent,
        force,
      })
      set((s) => ({
        catalogByAgent: { ...s.catalogByAgent, [agent]: caps },
        discoveringAgent: s.discoveringAgent === agent ? null : s.discoveringAgent,
        discoveryErrorByAgent: { ...s.discoveryErrorByAgent, [agent]: null },
      }))
      return caps
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      set((s) => ({
        discoveringAgent: s.discoveringAgent === agent ? null : s.discoveringAgent,
        discoveryErrorByAgent: { ...s.discoveryErrorByAgent, [agent]: msg },
      }))
      return null
    }
  },

  startSession: async (projectId, worktreeId, agent, permissionMode = 'auto', launchPrefs) => {
    set({ busy: true, error: null })
    try {
      const rec = await daemonRpc<AgentSessionRecord & { capabilities?: AcpSessionCapabilities }>(
        'session.start',
        {
          project_id: projectId,
          worktree_id: worktreeId,
          agent,
          permission_mode: permissionMode,
          model: launchPrefs?.model || undefined,
          effort: launchPrefs?.effort || undefined,
          context_window: launchPrefs?.contextWindow || undefined,
          resume_native_id: launchPrefs?.resumeNativeId || undefined,
        },
      )
      const sessions = await daemonRpc<AgentSessionRecord[]>('session.list', {
        worktree_id: worktreeId,
      })
      set((s) => ({
        worktreeId,
        sessions,
        capabilitiesBySession: rec.capabilities
          ? { ...s.capabilitiesBySession, [rec.id]: rec.capabilities }
          : s.capabilitiesBySession,
        effortBySession:
          launchPrefs?.effort || rec.capabilities?.current_effort
            ? {
                ...s.effortBySession,
                [rec.id]: (launchPrefs?.effort || rec.capabilities?.current_effort) as string,
              }
            : s.effortBySession,
      }))
      await get().selectSession(rec.id)
      return rec
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    } finally {
      set({ busy: false })
    }
  },

  closeSession: async (sessionId, deleteRecord = false) => {
    set({ error: null })
    try {
      if (get().activeSessionId === sessionId) {
        get().detachSubscription()
      }
      await daemonRpc('session.close', {
        session_id: sessionId,
        delete: deleteRecord,
      })
      if (!deleteRecord) {
        await sessionSetHidden({ session_id: sessionId, hidden: true }).catch(() => null)
      }
      const prevActive = get().activeSessionId
      const remaining = deleteRecord
        ? get().sessions.filter((s) => s.id !== sessionId)
        : get().sessions.map((s) =>
            s.id === sessionId ? { ...s, status: 'closed', hidden: true } : s,
          )
      const nextActive =
        prevActive === sessionId
          ? (remaining.find((s) => !s.hidden)?.id ?? null)
          : prevActive
      set((s) => {
        const nextCaps = { ...s.capabilitiesBySession }
        const nextEffort = { ...s.effortBySession }
        delete nextCaps[sessionId]
        delete nextEffort[sessionId]
        return {
          sessions: remaining,
          activeSessionId: nextActive,
          capabilitiesBySession: nextCaps,
          effortBySession: nextEffort,
          promptInFlight: s.activeSessionId === sessionId ? false : s.promptInFlight,
        }
      })
      if (nextActive && nextActive !== prevActive) {
        await get().selectSession(nextActive)
      } else if (!nextActive) {
        set({
          turns: [],
          plan: [],
          checkpoints: [],
          usage: null,
          compaction: DEFAULT_COMPACTION,
          lastSeq: 0,
        })
      }
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  sendPrompt: async (text, sessionIdOverride, images) => {
    const sid = sessionIdOverride ?? get().activeSessionId
    const trimmed = text.trim()
    const validImages = Array.isArray(images) ? images : []
    if (!sid || (!trimmed && validImages.length === 0)) return

    const activeEpoch = get().compaction.contextEpoch
    const displayText =
      validImages.length > 0
        ? `${trimmed}${trimmed ? '\n\n' : ''}${validImages.map((img) => `[Image: ${img.name ?? img.mime_type}]`).join(' ')}`
        : trimmed
    const optimisticUserTurn: ChatTurnItem = {
      id: `user-local-${Date.now()}`,
      role: 'user',
      turnId: null,
      epoch: activeEpoch,
      createdAt: Date.now(),
      text: displayText,
      thinking: '',
      tools: [],
      childAgents: [],
    }

    if (sid === get().activeSessionId) {
      set((s) => ({
        turns: [
          ...s.turns.map((t) => settleTurn(t, 'completed')),
          optimisticUserTurn,
        ],
        promptInFlight: true,
        promptStartedAt: Date.now(),
        error: null,
      }))
    } else {
      set({ error: null })
    }

    try {
      await daemonRpc<{ turn_id: string; result: unknown }>('session.prompt', {
        session_id: sid,
        text: trimmed,
        ...(validImages.length > 0 ? { images: validImages } : {}),
      })
      if (sid === get().activeSessionId) {
        const checkpoints = await daemonRpc<RewindCheckpointRecord[]>('session.checkpoints', {
          session_id: sid,
        })
        set((s) => ({
          checkpoints,
          turns: s.turns.map((t) => settleTurn(t, 'completed')),
        }))
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      // If session.prompt failed before persisting (e.g. CLI lock contention), remove the phantom local bubble.
      set((s) => {
        const last = s.turns[s.turns.length - 1]
        const removeOptimistic =
          sid === s.activeSessionId && last && last.id === optimisticUserTurn.id
        return {
          error: msg,
          turns: removeOptimistic ? s.turns.slice(0, -1) : s.turns,
        }
      })
    } finally {
      if (sid === get().activeSessionId) {
        set((s) => ({
          promptInFlight: false,
          promptStartedAt: null,
          turns: s.turns.map((t) => settleTurn(t, 'completed')),
        }))
      }
    }
  },

  cancelSession: async (sessionIdOverride) => {
    const sid = sessionIdOverride ?? get().activeSessionId
    if (!sid) return
    try {
      await daemonRpc('session.cancel', { session_id: sid })
      set((s) => ({
        promptInFlight: false,
        promptStartedAt: null,
        turns: s.turns.map((t) => settleTurn(t, 'denied')),
      }))
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  setOption: async (configId, value, sessionIdOverride) => {
    const sid = sessionIdOverride ?? get().activeSessionId
    if (!sid) return
    set({ error: null })
    try {
      const res = await daemonRpc<{
        ok?: boolean
        capabilities?: AcpSessionCapabilities | null
      }>('session.set_option', {
        session_id: sid,
        config_id: configId,
        value,
      })
      set((s) => {
        let nextUsage = s.usage
        const nextEffort = { ...s.effortBySession }
        const nextCaps = { ...s.capabilitiesBySession }
        if (res?.capabilities) {
          nextCaps[sid] = res.capabilities
          if (res.capabilities.current_effort) {
            nextEffort[sid] = res.capabilities.current_effort
          }
        }
        if (
          (configId === 'effort' ||
            configId === 'reasoning_effort' ||
            configId === 'thought_level') &&
          typeof value === 'string'
        ) {
          nextEffort[sid] = value
        }
        if (configId === 'context_window' && typeof value === 'number' && s.activeSessionId === sid) {
          nextUsage = {
            used_tokens: s.usage?.used_tokens ?? 0,
            cache_read_tokens: s.usage?.cache_read_tokens ?? 0,
            cache_write_tokens: s.usage?.cache_write_tokens ?? 0,
            auto_compact_at_tokens: s.usage?.auto_compact_at_tokens ?? null,
            cache_ttl_ms: s.usage?.cache_ttl_ms ?? null,
            context_window: value,
          }
        }
        return {
          usage: nextUsage,
          effortBySession: nextEffort,
          capabilitiesBySession: nextCaps,
          sessions: s.sessions.map((rec) => {
            if (rec.id !== sid) return rec
            if (configId === 'model' && typeof value === 'string') {
              return { ...rec, model: value }
            }
            if (configId === 'context_window' && typeof value === 'number') {
              return {
                ...rec,
                last_usage: {
                  used_tokens: rec.last_usage?.used_tokens ?? 0,
                  cache_read_tokens: rec.last_usage?.cache_read_tokens ?? 0,
                  cache_write_tokens: rec.last_usage?.cache_write_tokens ?? 0,
                  auto_compact_at_tokens: rec.last_usage?.auto_compact_at_tokens ?? null,
                  cache_ttl_ms: rec.last_usage?.cache_ttl_ms ?? null,
                  context_window: value,
                },
              }
            }
            if (
              (configId === 'permission_mode' || configId === 'allow_all') &&
              typeof value === 'string'
            ) {
              return { ...rec, permission_mode: value }
            }
            return rec
          }),
        }
      })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  compactSession: async (options) => {
    const sid = options?.sessionIdOverride ?? get().activeSessionId
    if (!sid) return
    set({ error: null })
    try {
      const payload: Record<string, unknown> = { session_id: sid }
      if (options?.instructions) payload.instructions = options.instructions
      if (options?.autoCompactDisabled !== undefined) {
        payload.auto_compact_disabled = options.autoCompactDisabled
      }
      if (options?.force !== undefined) payload.force = options.force

      const res = await daemonRpc<{
        session_id: string
        context_epoch: number
        auto_compact_disabled?: boolean
      }>('session.compact', payload)

      set((s) => ({
        compaction: {
          ...s.compaction,
          contextEpoch: res.context_epoch ?? s.compaction.contextEpoch,
          autoCompactDisabled:
            res.auto_compact_disabled ?? s.compaction.autoCompactDisabled,
          phase: options?.autoCompactDisabled !== undefined && !options?.force ? 'idle' : 'completed',
          deadlineAtMs: null,
        },
        sessions: s.sessions.map((rec) =>
          rec.id === sid
            ? {
                ...rec,
                context_epoch: res.context_epoch ?? rec.context_epoch,
                compaction_deadline_at: null,
              }
            : rec,
        ),
      }))
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  restoreCheckpoint: async (checkpointId, options) => {
    set({ restoringCheckpointId: checkpointId, error: null })
    try {
      await daemonRpc('session.rewind_restore', {
        checkpoint_id: checkpointId,
        create_safety_backup: options?.createSafetyBackup ?? true,
        clean_untracked: options?.cleanUntracked ?? false,
      })
      const sid = get().activeSessionId
      if (sid) {
        const checkpoints = await daemonRpc<RewindCheckpointRecord[]>('session.checkpoints', {
          session_id: sid,
        })
        set({ checkpoints })
      }
      return true
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return false
    } finally {
      set({ restoringCheckpointId: null })
    }
  },

  compileHandoff: async (paramsOrGoal) => {
    const params: HandoffCompileParams =
      typeof paramsOrGoal === 'string' ? { goal: paramsOrGoal } : paramsOrGoal
    const sid = get().activeSessionId ?? 'current-session'
    const recent =
      params.recentTurnsRaw ??
      get()
        .turns.slice(-6)
        .map((t) => `[${t.role}] ${t.text}`)
        .join('\n\n')
    try {
      const res = await daemonRpc<{ prompt: string }>('context.compile_handoff', {
        source_session_id: sid,
        goal: params.goal || 'Continue active task',
        key_decisions: params.keyDecisions ?? [],
        workspace_branch: params.workspaceBranch ?? null,
        dirty_files: params.dirtyFiles ?? [],
        open_blockers: params.openBlockers ?? [],
        recent_turns_raw: recent,
        max_recent_bytes: params.maxRecentBytes ?? 16_384,
      })
      set({ handoffPreview: res.prompt, error: null })
      return res.prompt
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    }
  },
}))
