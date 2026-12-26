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
      const finalized = view.turns.map((t) => (t.streaming ? { ...t, streaming: false } : t))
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

export function reduceJournalToView(
  events: JournalEventRecord[],
  session?: AgentSessionRecord | null,
): ReducedSessionView {
  let view: ReducedSessionView = {
    turns: [],
    plan: [],
    usage: session?.last_usage ?? null,
    compaction: {
      phase: session?.compaction_deadline_at ? 'scheduled' : 'idle',
      deadlineAtMs: session?.compaction_deadline_at ?? null,
      contextEpoch: session?.context_epoch ?? 1,
      autoCompactDisabled: false,
    },
    lastSeq: 0,
    nativeSessionId: session?.native_session_id ?? null,
    exitedReason: null,
  }

  for (const record of events) {
    view.lastSeq = Math.max(view.lastSeq, record.seq)
    if (record.event_type === 'user.prompt') {
      const text = typeof record.payload.text === 'string' ? record.payload.text : ''
      const finalized = view.turns.map((t) => (t.streaming ? { ...t, streaming: false } : t))
      finalized.push({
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
      view = { ...view, turns: finalized }
    } else if (record.event_type === 'user.reply') {
      const kind = typeof record.payload.kind === 'string' ? record.payload.kind : 'prompt'
      const decision =
        typeof record.payload.decision === 'string' ? record.payload.decision : 'submitted'
      view = {
        ...view,
        turns: [
          ...view.turns,
          {
            id: `reply-${record.seq}`,
            role: 'system',
            turnId: record.turn_id,
            epoch: record.epoch,
            createdAt: record.created_at,
            text: `Replied to ${kind} request: ${decision}`,
            thinking: '',
            tools: [],
            childAgents: [],
          },
        ],
      }
    } else if (record.event_type === 'acp.event') {
      const parsed = parseAcpEvent(record.payload)
      if (parsed) {
        view = applyAcpEventToView(view, parsed, {
          seq: record.seq,
          epoch: record.epoch,
          turnId: record.turn_id,
          timestamp: record.created_at,
        })
      }
    }
  }

  // Mark historical loaded turns as non-streaming
  view = {
    ...view,
    turns: view.turns.map((t) => (t.streaming ? { ...t, streaming: false } : t)),
  }
  return view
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
  promptInFlight: boolean
  promptStartedAt: number | null
  restoringCheckpointId: string | null
  error: string | null
  loadForWorktree: (worktreeId: string | null) => Promise<void>
  selectSession: (sessionId: string) => Promise<void>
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
      const activeSessionId = sessions.some((s) => s.id === get().activeSessionId)
        ? get().activeSessionId
        : (sessions[0]?.id ?? null)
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
      const [events, checkpoints, caps] = await Promise.all([
        daemonRpc<JournalEventRecord[]>('session.events', { session_id: sessionId, since_seq: 0 }),
        daemonRpc<RewindCheckpointRecord[]>('session.checkpoints', { session_id: sessionId }),
        daemonRpc<AcpSessionCapabilities | null>('session.capabilities', {
          session_id: sessionId,
        }).catch(() => null),
      ])
      if (get().activeSessionId !== sessionId) return
      const reduced = reduceJournalToView(events, session)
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
        effortBySession:
          caps?.current_effort
            ? { ...s.effortBySession, [sessionId]: caps.current_effort }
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
      const prevActive = get().activeSessionId
      const remaining = get().sessions.filter((s) => s.id !== sessionId)
      const nextActive = prevActive === sessionId ? (remaining[0]?.id ?? null) : prevActive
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
          ...s.turns.map((t) => (t.streaming ? { ...t, streaming: false } : t)),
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
          turns: s.turns.map((t) => (t.streaming ? { ...t, streaming: false } : t)),
        }))
      }
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    } finally {
      if (sid === get().activeSessionId) {
        set((s) => ({
          promptInFlight: false,
          promptStartedAt: null,
          turns: s.turns.map((t) => (t.streaming ? { ...t, streaming: false } : t)),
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
        turns: s.turns.map((t) => (t.streaming ? { ...t, streaming: false } : t)),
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
