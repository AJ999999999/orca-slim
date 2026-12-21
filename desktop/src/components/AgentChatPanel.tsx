import { useEffect, useMemo, useState } from 'react'
import {
  ArrowRightLeft,
  Bell,
  Cpu,
  Gauge,
  Layers,
  Plus,
  RefreshCw,
  Shield,
  X,
} from 'lucide-react'
import type { AgentKind, PermissionMode } from '../rpc'
import { useAcpModalStore } from '../stores/acpModalStore'
import { extractMentions, GROUP_CHAT_ID, isBotId, useBotChatStore } from '../stores/botChatStore'
import { useEditorStore } from '../stores/editorStore'
import { useLayoutStore } from '../stores/layoutStore'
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
    catalogByAgent,
    discoveringAgent,
    discoveryErrorByAgent,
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
    discoverModels,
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
  const openBotChat = useLayoutStore((s) => s.openBotChat)
  const setRightPaneTab = useLayoutStore((s) => s.setRightPaneTab)
  const queues = useBotChatStore((s) => s.queues)
  const enqueueMessage = useBotChatStore((s) => s.enqueueMessage)
  const updateQueuedMessage = useBotChatStore((s) => s.updateQueuedMessage)
  const moveQueuedMessage = useBotChatStore((s) => s.moveQueuedMessage)
  const removeQueuedMessage = useBotChatStore((s) => s.removeQueuedMessage)
  const popNextQueuedMessage = useBotChatStore((s) => s.popNextQueuedMessage)
  const dispatchToBot = useBotChatStore((s) => s.dispatchToBot)
  const appendBotMessage = useBotChatStore((s) => s.appendMessage)
  const queueKey = activeSessionId ? `session:${activeSessionId}` : 'session:none'
  const sessionQueue = queues[queueKey] ?? []
  const [quoteSnippet, setQuoteSnippet] = useState<{ nonce: number; text: string } | null>(null)
  const autoTitle = useMemo(() => {
    const firstUser = turns.find((t) => t.role === 'user' && t.text.trim())
    if (!firstUser) return null
    const clean = firstUser.text.replace(/\s+/g, ' ').trim()
    return clean.length > 28 ? `${clean.slice(0, 28)}…` : clean
  }, [turns])

  const handleOpenFileLine = (path: string, line: number) => {
    if (!worktreeId) return
    void useEditorStore.getState().openFile(worktreeId, path, line)
    setRightPaneTab('editor')
  }

  const handleQuote = (snippet: string) => {
    const quoted = snippet
      .split(/\r?\n/)
      .map((l) => `> ${l}`)
      .join('\n')
    setQuoteSnippet({ nonce: Date.now(), text: `${quoted}\n\n` })
  }

  const handleSlashCommand = (cmdId: string): boolean => {
    if (cmdId === 'compact' && activeSessionId) {
      void compactSession({ force: true })
      return true
    }
    if (cmdId === 'rewind') {
      const latest = checkpoints[checkpoints.length - 1]
      if (latest) void restoreCheckpoint(latest.id)
      return true
    }
    if (cmdId === 'fork' && turns.length > 0) {
      const forkId = `fork:session:${Date.now().toString(36)}`
      for (const t of turns) {
        appendBotMessage(forkId, {
          role: t.role,
          authorBot: t.role === 'user' ? 'user' : 'cos',
          text: t.text,
          createdAt: t.createdAt,
        })
      }
      openBotChat(forkId)
      return true
    }
    if (cmdId === 'review') {
      setRightPaneTab('diff')
      return true
    }
    if (cmdId === 'inbox') {
      setRightPaneTab('inbox')
      return true
    }
    if (cmdId === 'bots') {
      setRightPaneTab('scorecard')
      return true
    }
    if (cmdId === 'warroom') {
      openBotChat(GROUP_CHAT_ID)
      return true
    }
    return false
  }

  // Auto-flush next queued message once streaming finishes
  useEffect(() => {
    if (!promptInFlight && activeSessionId && sessionQueue.length > 0) {
      const next = popNextQueuedMessage(queueKey)
      if (next) void sendPrompt(next.text)
    }
  }, [promptInFlight, activeSessionId, sessionQueue.length, popNextQueuedMessage, queueKey, sendPrompt])

  const sendWithBotMentions = (text: string) => {
    const mentioned = extractMentions(text).filter(isBotId)
    if (mentioned.length > 0 && !activeSessionId) {
      const target = mentioned[0]
      appendBotMessage(`bot:${target}`, { role: 'user', authorBot: 'user', text })
      void dispatchToBot(`bot:${target}`, target, text)
      openBotChat(`bot:${target}`)
      return
    }
    void sendPrompt(text)
  }

  // Pre-launch selection driven 100% by live ACP model discovery (zero hardcoded fake models)
  const [agent, setAgent] = useState<AgentKind>('copilot')
  const [launchModel, setLaunchModel] = useState<string>('')
  const [launchEffort, setLaunchEffort] = useState<string>('')
  const [launchWindow, setLaunchWindow] = useState<number | null>(null)

  const activeSession = sessions.find((s) => s.id === activeSessionId) ?? null
  const activeCaps =
    (activeSessionId ? capabilitiesBySession[activeSessionId] : undefined) ??
    (activeSession ? catalogByAgent[activeSession.agent_kind] : undefined)
  const launchCatalog = catalogByAgent[agent]
  const launchDiscoveryError = discoveryErrorByAgent[agent]
  const isDiscoveringLaunch = discoveringAgent === agent

  useEffect(() => {
    void loadForWorktree(worktreeId)
  }, [worktreeId, loadForWorktree])

  useEffect(() => {
    return () => useSessionStore.getState().detachSubscription()
  }, [])

  // Auto-discover live models for the selected agent
  useEffect(() => {
    void discoverModels(agent)
  }, [agent, discoverModels])

  // Sync pre-launch defaults whenever live catalog arrives for the selected agent
  useEffect(() => {
    if (!launchCatalog) {
      setLaunchModel('')
      setLaunchEffort('')
      setLaunchWindow(null)
      return
    }
    const models = launchCatalog.models ?? []
    const defaultModel =
      launchCatalog.current_model ??
      (models.length > 0 ? models[0].id : '')
    setLaunchModel((prev) =>
      prev && models.some((m) => m.id === prev) ? prev : defaultModel,
    )
    const efforts = launchCatalog.effort_options ?? []
    setLaunchEffort((prev) =>
      prev && efforts.some((e) => e.value === prev)
        ? prev
        : (launchCatalog.current_effort ?? efforts[0]?.value ?? ''),
    )
    const windows = launchCatalog.context_window_options ?? []
    setLaunchWindow((prev) =>
      prev && windows.includes(prev)
        ? prev
        : (launchCatalog.current_context_window ?? windows[0] ?? null),
    )
  }, [agent, launchCatalog])

  const activeModelOptions = useMemo(() => {
    const live = activeCaps?.models ?? []
    const current = activeSession?.model
    if (current && !live.some((m) => m.id === current)) {
      return [{ id: current, name: current }, ...live]
    }
    return live
  }, [activeCaps?.models, activeSession?.model])

  const activeEffortOptions = activeCaps?.effort_options ?? []
  const activeEffort =
    (activeSessionId && effortBySession[activeSessionId]) ||
    activeCaps?.current_effort ||
    ''

  const activeWindowOptions = useMemo(() => {
    const live = activeCaps?.context_window_options ?? []
    const current = usage?.context_window ?? activeSession?.last_usage?.context_window
    const merged = current && !live.includes(current) ? [current, ...live] : live
    return merged.map((v) => ({ value: v, label: formatWindow(v) }))
  }, [
    activeCaps?.context_window_options,
    usage?.context_window,
    activeSession?.last_usage?.context_window,
  ])

  const activeContextWindow =
    usage?.context_window ??
    activeSession?.last_usage?.context_window ??
    activeCaps?.current_context_window ??
    null

  return (
    <div className="acp-panel">
      {error && (
        <div className="acp-error-banner">
          <span>{error}</span>
          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            data-testid="escape-hatch-btn"
            disabled={!projectId || !worktreeId}
            title="2-strike Escape Hatch: start a clean zero-history session"
            onClick={() => {
              if (!projectId || !worktreeId) return
              clearError()
              void startSession(projectId, worktreeId, agent)
            }}
          >
            Escape Hatch (fresh)
          </button>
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

      {launchDiscoveryError && (
        <div className="acp-error-banner" style={{ opacity: 0.9 }}>
          <span>
            Model discovery ({agent}): {launchDiscoveryError}
          </span>
          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            onClick={() => void discoverModels(agent, true)}
            title="Retry model discovery"
          >
            <RefreshCw size={12} />
          </button>
        </div>
      )}

      <div className="acp-header" style={{ flexWrap: 'wrap', gap: 8 }}>
        <div className="acp-header-group" style={{ flexWrap: 'wrap' }}>
          <select
            className="acp-select"
            value={agent}
            onChange={(e) => setAgent(e.target.value as AgentKind)}
            aria-label="Agent runtime"
          >
            <option value="copilot">GitHub Copilot (ACP)</option>
            <option value="antigravity">Antigravity / AGY (ACP)</option>
          </select>

          <select
            className="acp-select"
            value={launchModel}
            disabled={isDiscoveringLaunch}
            onChange={(e) => {
              const id = e.target.value
              setLaunchModel(id)
              const found = launchCatalog?.models?.find((m) => m.id === id)
              if (found?.context_window) setLaunchWindow(found.context_window)
            }}
            title="Live models detected from your account"
            aria-label="Launch model"
          >
            {isDiscoveringLaunch ? (
              <option value="">Discovering models...</option>
            ) : (launchCatalog?.models?.length ?? 0) === 0 ? (
              <option value="">Account default</option>
            ) : (
              launchCatalog!.models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name}
                </option>
              ))
            )}
          </select>

          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            disabled={isDiscoveringLaunch}
            onClick={() => void discoverModels(agent, true)}
            title={`Refresh available ${agent} models from live CLI`}
            aria-label="Refresh available models"
          >
            <RefreshCw size={12} className={isDiscoveringLaunch ? 'spin' : ''} />
          </button>

          {(launchCatalog?.effort_options?.length ?? 0) > 0 && (
            <select
              className="acp-select"
              value={launchEffort}
              onChange={(e) => setLaunchEffort(e.target.value)}
              title="Reasoning effort for new session"
              aria-label="Launch reasoning effort"
            >
              {launchCatalog!.effort_options.map((ef) => (
                <option key={ef.value} value={ef.value}>
                  Effort: {ef.label}
                </option>
              ))}
            </select>
          )}

          {(launchCatalog?.context_window_options?.length ?? 0) > 0 && (
            <select
              className="acp-select"
              value={launchWindow ?? ''}
              onChange={(e) => setLaunchWindow(Number(e.target.value) || null)}
              title="Context window for new session"
              aria-label="Launch context window"
            >
              {launchCatalog!.context_window_options.map((cw) => (
                <option key={cw} value={cw}>
                  Ctx: {formatWindow(cw)}
                </option>
              ))}
            </select>
          )}

          <button
            type="button"
            className="acp-btn acp-btn-primary"
            disabled={busy || !projectId || !worktreeId}
            onClick={() => {
              if (projectId && worktreeId) {
                void startSession(projectId, worktreeId, agent, 'auto', {
                  model: launchModel || undefined,
                  effort: launchEffort || undefined,
                  contextWindow: launchWindow ?? undefined,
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
            const isClosed = s.status === 'closed'
            return (
              <div
                key={s.id}
                role="tab"
                aria-selected={isActive}
                className={`acp-session-pill ${isActive ? 'active' : ''}`}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 6,
                  cursor: 'pointer',
                  opacity: isClosed ? 0.65 : 1,
                }}
                onClick={() => void selectSession(s.id)}
              >
                <span className={`acp-agent-dot ${s.agent_kind}`} />
                <span>{isActive && autoTitle ? autoTitle : s.agent_kind}</span>
                <span className="mono" style={{ color: 'var(--muted-foreground)', fontSize: 11 }}>
                  {s.model || 'default'}
                </span>
                <span style={{ color: 'var(--muted-foreground)', opacity: 0.65, fontSize: 10 }}>
                  {isClosed ? 'closed' : `e${s.context_epoch}`}
                </span>
                <button
                  type="button"
                  className="acp-btn acp-btn-ghost acp-btn-xs"
                  style={{ padding: '0 2px', marginLeft: 2 }}
                  title={isClosed ? 'Delete closed session history' : 'Close session (keeps journal history)'}
                  aria-label={isClosed ? `Delete ${s.agent_kind} session` : `Close ${s.agent_kind} session`}
                  onClick={(e) => {
                    e.stopPropagation()
                    if (isClosed) {
                      if (window.confirm(`Permanently delete closed ${s.agent_kind} session and its journal history?`)) {
                        void closeSession(s.id, true)
                      }
                    } else {
                      void closeSession(s.id, false)
                    }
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
        <div className="acp-session-meta-bar">
          <span className="acp-meta-control">
            <Cpu size={12} />
            {activeModelOptions.length > 0 ? (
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
            ) : (
              <span className="mono" style={{ fontSize: 12, color: 'var(--muted)' }}>
                {activeSession.model || 'Account default'}
              </span>
            )}
          </span>

          {activeEffortOptions.length > 0 && (
            <span className="acp-meta-control">
              <Gauge size={12} />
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
          )}

          {activeWindowOptions.length > 0 && (
            <span className="acp-meta-control">
              <Layers size={12} />
              <select
                className="acp-select"
                value={activeContextWindow ?? ''}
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
          )}

          <span className="acp-meta-control">
            <Shield size={12} />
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

          {activeSession.status === 'closed' && activeSession.native_session_id && (
            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
              style={{ marginLeft: 'auto' }}
              disabled={busy}
              onClick={() => {
                void startSession(
                  activeSession.project_id,
                  activeSession.worktree_id,
                  activeSession.agent_kind,
                  (activeSession.permission_mode as PermissionMode) || 'auto',
                  {
                    model: activeSession.model || undefined,
                    resumeNativeId: activeSession.native_session_id || undefined,
                  },
                )
              }}
              title="Resume this closed session with its native session ID"
            >
              <RefreshCw size={12} />
              <span>Resume</span>
            </button>
          )}

          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            style={
              activeSession.status === 'closed' && activeSession.native_session_id
                ? undefined
                : { marginLeft: 'auto' }
            }
            onClick={() => {
              if (activeSession.status === 'closed') {
                if (
                  window.confirm(
                    `Permanently delete closed ${activeSession.agent_kind} session and its journal history?`,
                  )
                ) {
                  void closeSession(activeSession.id, true)
                }
              } else {
                void closeSession(activeSession.id, false)
              }
            }}
            title={
              activeSession.status === 'closed'
                ? 'Delete closed session history'
                : 'Close session (keeps journal history)'
            }
          >
            <X size={12} />
            <span>{activeSession.status === 'closed' ? 'Delete' : 'Close'}</span>
          </button>
        </div>
      )}

      {activeSession && (
        <ContextMeterBar
          usage={usage}
          compaction={compaction}
          disabled={!activeSessionId || activeSession.status === 'closed'}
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
        onEditResend={(_turn, newText) => void sendWithBotMentions(newText)}
        onRewindTo={(turn) => {
          const exact =
            checkpoints.find((c) => turn.turnId && c.turn_id === turn.turnId) ??
            checkpoints.find((c) => c.created_at <= turn.createdAt) ??
            checkpoints[checkpoints.length - 1]
          if (exact) void restoreCheckpoint(exact.id)
        }}
        onForkFrom={(turn) => {
          const idx = turns.findIndex((t) => t.id === turn.id)
          const forkId = `fork:session:${Date.now().toString(36)}`
          for (const t of idx >= 0 ? turns.slice(0, idx + 1) : turns) {
            appendBotMessage(forkId, {
              role: t.role,
              authorBot: t.role === 'user' ? 'user' : 'cos',
              text: t.text,
              createdAt: t.createdAt,
            })
          }
          openBotChat(forkId)
        }}
        onQuote={handleQuote}
        onOpenFileLine={handleOpenFileLine}
      />

      <PromptComposer
        disabled={!activeSessionId || busy || activeSession?.status === 'closed'}
        promptInFlight={promptInFlight}
        draftKey={queueKey}
        queuedMessages={sessionQueue}
        appendSnippet={quoteSnippet}
        onSend={(text) => void sendWithBotMentions(text)}
        onQueue={(text) => enqueueMessage(queueKey, text)}
        onCancel={() => void cancelSession()}
        onSlashCommand={handleSlashCommand}
        onEditQueued={(id, t) => updateQueuedMessage(queueKey, id, t)}
        onMoveQueued={(id, dir) => moveQueuedMessage(queueKey, id, dir)}
        onRemoveQueued={(id) => removeQueuedMessage(queueKey, id)}
        onSendQueuedNow={(q) => {
          removeQueuedMessage(queueKey, q.id)
          void sendWithBotMentions(q.text)
        }}
      />
    </div>
  )
}
