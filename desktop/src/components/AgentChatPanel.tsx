import { useEffect, useMemo, useState } from 'react'
import {
  ArrowRightLeft,
  Bell,
  Cpu,
  Gauge,
  Layers,
  Plus,
  Shield,
  X,
} from 'lucide-react'
import type { AcpConfigChoice, AcpModelOption, AgentKind, PermissionMode } from '../rpc'
import { useAcpModalStore } from '../stores/acpModalStore'
import { useSessionStore } from '../stores/sessionStore'
import { ContextMeterBar } from './acp/ContextMeterBar'
import { MessageList } from './acp/MessageList'
import { PromptComposer } from './acp/PromptComposer'
import { RewindTimeline } from './acp/RewindTimeline'

const PERMISSION_MODES: { value: PermissionMode; label: string }[] = [
  { value: 'ask', label: 'Ask' },
  { value: 'accept-edits', label: 'Accept Edits' },
  { value: 'auto', label: 'Auto' },
  { value: 'full-access', label: 'Full Access' },
]

const DEFAULT_MODELS: Record<AgentKind, AcpModelOption[]> = {
  copilot: [
    { id: 'claude-sonnet-4.6', name: 'Claude Sonnet 4.6', context_window: 200_000 },
    { id: 'claude-opus-4.6', name: 'Claude Opus 4.6', context_window: 200_000 },
    { id: 'gpt-5.2-codex', name: 'GPT-5.2 Codex', context_window: 200_000 },
    { id: 'gpt-5.1', name: 'GPT-5.1', context_window: 200_000 },
    { id: 'gemini-2.5-pro', name: 'Gemini 2.5 Pro', context_window: 1_000_000 },
    { id: 'o3', name: 'o3', context_window: 200_000 },
  ],
  antigravity: [
    { id: 'gemini-4-neon-medium', name: 'Gemini 4 Neon (Medium)', context_window: 1_000_000 },
    { id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)', context_window: 1_000_000 },
    { id: 'gemini-4-neon-low', name: 'Gemini 4 Neon (Low)', context_window: 1_000_000 },
    { id: 'claude-sonnet-4.6', name: 'Claude Sonnet 4.6', context_window: 200_000 },
    { id: 'claude-opus-4.6', name: 'Claude Opus 4.6', context_window: 200_000 },
  ],
}

const DEFAULT_EFFORTS: AcpConfigChoice[] = [
  { value: 'low', label: 'Low' },
  { value: 'medium', label: 'Medium' },
  { value: 'high', label: 'High' },
  { value: 'max', label: 'Max' },
]

const DEFAULT_CONTEXT_WINDOWS: { value: number; label: string }[] = [
  { value: 200_000, label: '200k' },
  { value: 1_000_000, label: '1M' },
]

function formatWindow(tokens: number): string {
  return tokens >= 1_000_000 ? `${tokens / 1_000_000}M` : `${Math.round(tokens / 1000)}k`
}

interface Props {
  projectId: string | null
  worktreeId: string | null
}

export function AgentChatPanel({ projectId, worktreeId }: Props) {
  const {
    sessions,
    activeSessionId,
    capabilitiesBySession,
    effortBySession,
    turns,
    checkpoints,
    usage,
    compaction,
    busy,
    promptInFlight,
    restoringCheckpointId,
    error,
    loadForWorktree,
    selectSession,
    startSession,
    closeSession,
    sendPrompt,
    cancelSession,
    setOption,
    compactSession,
    restoreCheckpoint,
    clearError,
  } = useSessionStore()

  const pendingCount = useAcpModalStore((s) => s.promptQueue.length)
  const openHandoffModal = useAcpModalStore((s) => s.openHandoffModal)

  // Pre-launch configuration
  const [agent, setAgent] = useState<AgentKind>('copilot')
  const [launchModel, setLaunchModel] = useState<string>(DEFAULT_MODELS.copilot[0].id)
  const [launchEffort, setLaunchEffort] = useState<string>('medium')
  const [launchWindow, setLaunchWindow] = useState<number>(200_000)

  const activeSession = sessions.find((s) => s.id === activeSessionId) ?? null
  const activeCaps = activeSessionId ? capabilitiesBySession[activeSessionId] : undefined

  useEffect(() => {
    void loadForWorktree(worktreeId)
  }, [worktreeId, loadForWorktree])

  useEffect(() => {
    return () => useSessionStore.getState().detachSubscription()
  }, [])

  const handleAgentChange = (next: AgentKind) => {
    setAgent(next)
    const first = DEFAULT_MODELS[next][0]
    setLaunchModel(first.id)
    if (first.context_window) setLaunchWindow(first.context_window)
  }

  // Merge live ACP-reported models with curated defaults so known & live models both show up.
  const activeModelOptions = useMemo(() => {
    const kind: AgentKind = activeSession?.agent_kind ?? agent
    const live = activeCaps?.models ?? []
    const base = live.length > 0 ? live : DEFAULT_MODELS[kind]
    const current = activeSession?.model
    if (current && !base.some((m) => m.id === current)) {
      return [{ id: current, name: current }, ...base]
    }
    return base
  }, [activeSession?.agent_kind, activeSession?.model, activeCaps?.models, agent])

  const activeEffortOptions = useMemo(() => {
    const live = activeCaps?.effort_options ?? []
    return live.length > 0 ? live : DEFAULT_EFFORTS
  }, [activeCaps?.effort_options])

  const activeWindowOptions = useMemo(() => {
    const live = activeCaps?.context_window_options ?? []
    const vals = live.length > 0 ? live : DEFAULT_CONTEXT_WINDOWS.map((w) => w.value)
    const current = usage?.context_window ?? activeSession?.last_usage?.context_window
    const merged = current && !vals.includes(current) ? [current, ...vals] : vals
    return merged.map((v) => ({ value: v, label: formatWindow(v) }))
  }, [activeCaps?.context_window_options, usage?.context_window, activeSession?.last_usage?.context_window])

  const activeEffort =
    (activeSessionId && effortBySession[activeSessionId]) ||
    activeCaps?.current_effort ||
    'medium'
  const activeContextWindow =
    usage?.context_window ??
    activeSession?.last_usage?.context_window ??
    activeCaps?.current_context_window ??
    200_000

  return (
    <div className="acp-panel">
      {error && (
        <div className="acp-error-banner">
          <span>{error}</span>
          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            onClick={clearError}
            aria-label="Dismiss error"
          >
            <X size={13} />
          </button>
        </div>
      )}

      <div className="acp-header" style={{ flexWrap: 'wrap', gap: 8 }}>
        <div className="acp-header-group" style={{ flexWrap: 'wrap' }}>
          <select
            className="acp-select"
            value={agent}
            onChange={(e) => handleAgentChange(e.target.value as AgentKind)}
            aria-label="Agent runtime"
          >
            <option value="copilot">GitHub Copilot (ACP)</option>
            <option value="antigravity">Antigravity / AGY (ACP)</option>
          </select>

          <select
            className="acp-select"
            value={launchModel}
            onChange={(e) => {
              const id = e.target.value
              setLaunchModel(id)
              const found = DEFAULT_MODELS[agent].find((m) => m.id === id)
              if (found?.context_window) setLaunchWindow(found.context_window)
            }}
            title="Model for new session"
            aria-label="Launch model"
          >
            {DEFAULT_MODELS[agent].map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
          </select>

          <select
            className="acp-select"
            value={launchEffort}
            onChange={(e) => setLaunchEffort(e.target.value)}
            title="Reasoning effort for new session"
            aria-label="Launch reasoning effort"
          >
            {DEFAULT_EFFORTS.map((ef) => (
              <option key={ef.value} value={ef.value}>
                Effort: {ef.label}
              </option>
            ))}
          </select>

          <select
            className="acp-select"
            value={launchWindow}
            onChange={(e) => setLaunchWindow(Number(e.target.value))}
            title="Context window for new session"
            aria-label="Launch context window"
          >
            {DEFAULT_CONTEXT_WINDOWS.map((cw) => (
              <option key={cw.value} value={cw.value}>
                Ctx: {cw.label}
              </option>
            ))}
          </select>

          <button
            type="button"
            className="acp-btn acp-btn-primary"
            disabled={busy || !projectId || !worktreeId}
            onClick={() => {
              if (projectId && worktreeId) {
                void startSession(projectId, worktreeId, agent, 'auto', {
                  model: launchModel,
                  effort: launchEffort,
                  contextWindow: launchWindow,
                })
              }
            }}
          >
            <Plus size={13} />
            <span>Start Session</span>
          </button>
        </div>

        <div className="acp-header-group" style={{ flexWrap: 'wrap' }}>
          {pendingCount > 0 && (
            <span className="acp-pill amber" title="Pending approval or elicitation prompts">
              <Bell size={11} />
              <span>{pendingCount} pending</span>
            </span>
          )}

          <button
            type="button"
            className="acp-btn"
            disabled={!projectId || !worktreeId}
            onClick={() => openHandoffModal('handoff')}
            title="Handoff between Copilot/AGY or dispatch parallel worktree workers"
          >
            <ArrowRightLeft size={13} />
            <span>Handoff / Dispatch</span>
          </button>
        </div>
      </div>

      {sessions.length > 0 && (
        <div className="acp-sessions-bar" role="tablist" aria-label="ACP sessions">
          {sessions.map((s) => {
            const isActive = s.id === activeSessionId
            return (
              <div
                key={s.id}
                role="tab"
                aria-selected={isActive}
                className={`acp-session-pill ${isActive ? 'active' : ''}`}
                style={{ display: 'inline-flex', alignItems: 'center', gap: 6, cursor: 'pointer' }}
                onClick={() => void selectSession(s.id)}
              >
                <span className={`acp-agent-dot ${s.agent_kind}`} />
                <span>{s.agent_kind}</span>
                <span className="mono" style={{ color: 'var(--accent)', fontSize: 11 }}>
                  {s.model || 'default'}
                </span>
                <span style={{ color: 'var(--text-subtle)', fontSize: 11 }}>e{s.context_epoch}</span>
                <button
                  type="button"
                  className="acp-btn acp-btn-ghost acp-btn-xs"
                  style={{ padding: '0 2px', marginLeft: 2 }}
                  title="Close session"
                  aria-label={`Close ${s.agent_kind} session`}
                  onClick={(e) => {
                    e.stopPropagation()
                    void closeSession(s.id, true)
                  }}
                >
                  <X size={11} />
                </button>
              </div>
            )
          })}
        </div>
      )}

      {activeSession && (
        <div
          className="acp-header"
          style={{
            padding: '6px 12px',
            borderBottom: '1px solid var(--border)',
            background: 'var(--surface)',
            gap: 10,
            flexWrap: 'wrap',
          }}
        >
          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
            <Cpu size={12} style={{ color: 'var(--muted)' }} />
            <select
              className="acp-select"
              value={activeSession.model ?? activeModelOptions[0]?.id ?? ''}
              onChange={(e) => void setOption('model', e.target.value)}
              title="Active session model"
              aria-label="Active session model"
            >
              {activeModelOptions.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name}
                </option>
              ))}
            </select>
          </span>

          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
            <Gauge size={12} style={{ color: 'var(--muted)' }} />
            <select
              className="acp-select"
              value={activeEffort}
              onChange={(e) => void setOption('effort', e.target.value)}
              title="Reasoning effort"
              aria-label="Active reasoning effort"
            >
              {activeEffortOptions.map((ef) => (
                <option key={ef.value} value={ef.value}>
                  Effort: {ef.label}
                </option>
              ))}
            </select>
          </span>

          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
            <Layers size={12} style={{ color: 'var(--muted)' }} />
            <select
              className="acp-select"
              value={activeContextWindow}
              onChange={(e) => void setOption('context_window', Number(e.target.value))}
              title="Context window size"
              aria-label="Active context window"
            >
              {activeWindowOptions.map((cw) => (
                <option key={cw.value} value={cw.value}>
                  Context: {cw.label}
                </option>
              ))}
            </select>
          </span>

          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
            <Shield size={12} style={{ color: 'var(--muted)' }} />
            <select
              className="acp-select"
              value={activeSession.permission_mode}
              onChange={(e) => void setOption('permission_mode', e.target.value)}
              title="Permission mode"
              aria-label="Permission mode"
            >
              {PERMISSION_MODES.map((pm) => (
                <option key={pm.value} value={pm.value}>
                  {pm.label}
                </option>
              ))}
            </select>
          </span>

          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            style={{ marginLeft: 'auto', color: 'var(--red)' }}
            onClick={() => void closeSession(activeSession.id, true)}
            title="Close and remove active session"
          >
            <X size={12} />
            <span>Close Session</span>
          </button>
        </div>
      )}

      {activeSession && (
        <ContextMeterBar
          usage={usage}
          compaction={compaction}
          disabled={!activeSessionId}
          onCompactNow={() => void compactSession({ force: true })}
          onToggleAutoCompact={(disabled) =>
            void compactSession({ autoCompactDisabled: disabled })
          }
        />
      )}

      <RewindTimeline
        checkpoints={checkpoints}
        restoringId={restoringCheckpointId}
        onRestore={(checkpointId) => restoreCheckpoint(checkpointId)}
      />

      <MessageList
        turns={turns}
        hasActiveSession={Boolean(activeSessionId)}
        agentKind={activeSession?.agent_kind}
      />

      <PromptComposer
        disabled={!activeSessionId || busy}
        promptInFlight={promptInFlight}
        onSend={(text) => void sendPrompt(text)}
        onCancel={() => void cancelSession()}
      />
    </div>
  )
}
