import { useCallback, useEffect, useMemo, useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import {
  AlertTriangle,
  ArrowRightLeft,
  Bell,
  Cpu,
  FolderOpen,
  Gauge,
  History,
  Layers,
  Loader2,
  Minimize2,
  Plus,
  RefreshCw,
  RotateCcw,
  Shield,
  Sparkles,
  X,
} from 'lucide-react'
import type { AgentKind, PermissionMode } from '../rpc'
import { useAcpModalStore } from '../stores/acpModalStore'
import { extractMentions, GROUP_CHAT_ID, isBotId, useBotChatStore } from '../stores/botChatStore'
import { useEditorStore } from '../stores/editorStore'
import { useLayoutStore } from '../stores/layoutStore'
import { useSessionStore } from '../stores/sessionStore'
import { useWorkspaceStore } from '../stores/workspaceStore'
import { EmptyState } from './ui/EmptyState'
import { Popover } from './ui/Popover'
import { MessageList } from './acp/MessageList'
import { PromptComposer, type AcpImageAttachment } from './acp/PromptComposer'
import { SessionProgressTray } from './acp/SessionProgressTray'
import { BuildWorkerStrip } from './bots/BuildWorkerStrip'
import { SanguoBuildIcon, SanguoChatFlanks } from './workbench/SanguoArt'
import { SANGUO_ASSETS } from './workbench/sanguoAssets'

const PERMISSION_MODES: { value: PermissionMode; label: string }[] = [
  { value: 'ask', label: 'Ask' },
  { value: 'accept-edits', label: 'Accept Edits' },
  { value: 'auto', label: 'Auto' },
  { value: 'full-access', label: 'Full Access' },
]

const CACHE_SPIKE_MIN_WRITE_TOKENS = 4_000
const CACHE_SPIKE_MAX_HIT_RATIO = 0.25

function formatWindow(tokens: number): string {
  return tokens >= 1_000_000 ? `${tokens / 1_000_000}M` : `${Math.round(tokens / 1000)}k`
}

function formatTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`
  return String(n)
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
    plan,
    checkpoints,
    usage,
    compaction,
    busy,
    promptInFlight,
    promptStartedAt,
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
  } = useSessionStore(
    useShallow((s) => ({
      sessions: s.sessions,
      activeSessionId: s.activeSessionId,
      capabilitiesBySession: s.capabilitiesBySession,
      effortBySession: s.effortBySession,
      catalogByAgent: s.catalogByAgent,
      discoveringAgent: s.discoveringAgent,
      discoveryErrorByAgent: s.discoveryErrorByAgent,
      turns: s.turns,
      plan: s.plan,
      checkpoints: s.checkpoints,
      usage: s.usage,
      compaction: s.compaction,
      busy: s.busy,
      promptInFlight: s.promptInFlight,
      promptStartedAt: s.promptStartedAt,
      restoringCheckpointId: s.restoringCheckpointId,
      error: s.error,
      loadForWorktree: s.loadForWorktree,
      selectSession: s.selectSession,
      discoverModels: s.discoverModels,
      startSession: s.startSession,
      closeSession: s.closeSession,
      sendPrompt: s.sendPrompt,
      cancelSession: s.cancelSession,
      setOption: s.setOption,
      compactSession: s.compactSession,
      restoreCheckpoint: s.restoreCheckpoint,
      clearError: s.clearError,
    })),
  )

  const pickAndRegisterProject = useWorkspaceStore((s) => s.pickAndRegisterProject)
  const pendingCount = useAcpModalStore((s) => s.promptQueue.length)
  const openHandoffModal = useAcpModalStore((s) => s.openHandoffModal)

  const theme = useLayoutStore((s) => s.theme)
  const isSanguo = theme === 'sanguo'
  const openBotChat = useLayoutStore((s) => s.openBotChat)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const openTriage = useLayoutStore((s) => s.openTriage)
  const openFleet = useLayoutStore((s) => s.openFleet)
  const requestConfirm = useLayoutStore((s) => s.requestConfirm)

  const queues = useBotChatStore((s) => s.queues)
  const enqueueMessage = useBotChatStore((s) => s.enqueueMessage)
  const updateQueuedMessage = useBotChatStore((s) => s.updateQueuedMessage)
  const moveQueuedMessage = useBotChatStore((s) => s.moveQueuedMessage)
  const removeQueuedMessage = useBotChatStore((s) => s.removeQueuedMessage)
  const popNextQueuedMessage = useBotChatStore((s) => s.popNextQueuedMessage)
  const dispatchToBot = useBotChatStore((s) => s.dispatchToBot)
  const appendBotMessage = useBotChatStore((s) => s.appendMessage)

  const queueKey = activeSessionId ? `session:${activeSessionId}` : `draft:${worktreeId ?? 'none'}`
  const sessionQueue = queues[queueKey] ?? []

  const [quoteSnippet, setQuoteSnippet] = useState<{ nonce: number; text: string } | null>(null)
  const [delegationToast, setDelegationToast] = useState<string | null>(null)
  const [contextPopoverOpen, setContextPopoverOpen] = useState(false)
  const [rewindPopoverOpen, setRewindPopoverOpen] = useState(false)
  const [confirmCheckpointId, setConfirmCheckpointId] = useState<string | null>(null)
  const [nowMs, setNowMs] = useState(() => Date.now())

  // Pre-launch preferences driven by live ACP model discovery
  const [agent, setAgent] = useState<AgentKind>('copilot')
  const [launchModel, setLaunchModel] = useState<string>('')
  const [launchEffort, setLaunchEffort] = useState<string>('')
  const [launchWindow, setLaunchWindow] = useState<number | null>(null)
  const [launchPermission, setLaunchPermission] = useState<PermissionMode>('auto')

  const activeSession = sessions.find((s) => s.id === activeSessionId) ?? null
  const activeCaps =
    (activeSessionId ? capabilitiesBySession[activeSessionId] : undefined) ??
    (activeSession ? catalogByAgent[activeSession.agent_kind] : undefined)
  const launchCatalog = catalogByAgent[agent]
  const launchDiscoveryError = discoveryErrorByAgent[agent]
  const isDiscoveringLaunch = discoveringAgent === agent

  const autoTitle = useMemo(() => {
    const firstUser = turns.find((t) => t.role === 'user' && t.text.trim())
    if (!firstUser) return null
    const clean = firstUser.text.replace(/\s+/g, ' ').trim()
    return clean.length > 28 ? `${clean.slice(0, 28)}…` : clean
  }, [turns])

  useEffect(() => {
    void loadForWorktree(worktreeId)
  }, [worktreeId, loadForWorktree])

  useEffect(() => {
    return () => useSessionStore.getState().detachSubscription()
  }, [])

  // Defer live model discovery slightly so Wave 1 workspace & session hydration stays fast
  useEffect(() => {
    if (!worktreeId) return
    const timer = window.setTimeout(() => {
      void discoverModels(agent)
    }, 220)
    return () => window.clearTimeout(timer)
  }, [agent, worktreeId, discoverModels])

  useEffect(() => {
    if (compaction.phase !== 'scheduled' || !compaction.deadlineAtMs) return
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [compaction.phase, compaction.deadlineAtMs])

  useEffect(() => {
    if (!launchCatalog) {
      setLaunchModel('')
      setLaunchEffort('')
      setLaunchWindow(null)
      return
    }
    const models = launchCatalog.models ?? []
    const defaultModel = launchCatalog.current_model ?? (models.length > 0 ? models[0].id : '')
    setLaunchModel((prev) => (prev && models.some((m) => m.id === prev) ? prev : defaultModel))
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

  useEffect(() => {
    if (!promptInFlight && activeSessionId && sessionQueue.length > 0) {
      const next = popNextQueuedMessage(queueKey)
      if (next) void sendPrompt(next.text, undefined, next.images)
    }
  }, [promptInFlight, activeSessionId, sessionQueue.length, popNextQueuedMessage, queueKey, sendPrompt])

  const handleOpenFileLine = useCallback(
    (path: string, line: number) => {
      if (!worktreeId) return
      void useEditorStore.getState().openFile(worktreeId, path, line)
      openBuildInspector('editor')
    },
    [worktreeId, openBuildInspector],
  )

  const handleQuote = useCallback((snippet: string) => {
    const quoted = snippet
      .split(/\r?\n/)
      .map((l) => `> ${l}`)
      .join('\n')
    setQuoteSnippet({ nonce: Date.now(), text: `${quoted}\n\n` })
  }, [])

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
          authorBot: t.role === 'user' ? 'user' : 'lead',
          text: t.text,
          createdAt: t.createdAt,
        })
      }
      openBotChat(forkId)
      return true
    }
    if (cmdId === 'review') {
      openBuildInspector('diff')
      return true
    }
    if (cmdId === 'inbox') {
      openTriage('gates')
      return true
    }
    if (cmdId === 'bots') {
      openFleet('overview', 'bots')
      return true
    }
    if (cmdId === 'warroom') {
      openBotChat(GROUP_CHAT_ID)
      return true
    }
    if (cmdId === 'split') {
      useLayoutStore.setState({ activeBotChatId: GROUP_CHAT_ID })
      openBuildInspector('war-room')
      return true
    }
    return false
  }

  const handleStartNewSession = async () => {
    if (!projectId || !worktreeId || busy) return null
    return startSession(projectId, worktreeId, agent, launchPermission, {
      model: launchModel || undefined,
      effort: launchEffort || undefined,
      contextWindow: launchWindow ?? undefined,
    })
  }

  // Zero-friction type-to-start + mid-session `@bot` side-delegation without leaving Build!
  const sendWithBotMentions = async (text: string, images?: AcpImageAttachment[]) => {
    const hasImages = Boolean(images && images.length > 0)
    const leadingBot = !hasImages ? /^@(cos|sre|cicd|triage|app|etl)\b/i.exec(text.trim()) : null
    if (leadingBot) {
      const mentioned = extractMentions(text).filter(isBotId)
      const targets = mentioned.length > 0 ? mentioned : [leadingBot[1].toLowerCase() as ReturnType<typeof extractMentions>[number]].filter(isBotId)
      if (targets.length > 0) {
        const targetChat = targets.length > 1 ? GROUP_CHAT_ID : `bot:${targets[0]}`
        appendBotMessage(targetChat, { role: 'user', authorBot: 'user', text })
        for (const t of targets) {
          void dispatchToBot(targetChat, t, text, null, { isolateWorktree: true })
        }
        setDelegationToast(
          `Delegated in background to ${targets.map((t) => `@${t}`).join(', ')} (Build session untouched)`,
        )
        window.setTimeout(() => setDelegationToast(null), 4500)
        return
      }
    }

    if (!activeSessionId || activeSession?.status === 'closed') {
      if (!projectId || !worktreeId) return
      const created = await handleStartNewSession()
      if (created) {
        await sendPrompt(text, created.id, images)
      }
      return
    }

    await sendPrompt(text, undefined, images)
  }

  const handleCloseOrDeleteSession = (s: { id: string; agent_kind: string; status: string }) => {
    if (s.status === 'closed') {
      requestConfirm({
        title: 'Delete closed session?',
        description: `Permanently delete this closed ${s.agent_kind} session and its journal history?`,
        confirmLabel: 'Delete session',
        destructive: true,
        onConfirm: () => closeSession(s.id, true),
      })
    } else {
      void closeSession(s.id, false)
    }
  }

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
    (activeSessionId && effortBySession[activeSessionId]) || activeCaps?.current_effort || ''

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

  // Context telemetry derived values
  const usedTokens = usage?.used_tokens ?? 0
  const windowSize = activeContextWindow ?? 0
  const occupancyPct = windowSize > 0 ? Math.min(100, Math.round((usedTokens / windowSize) * 100)) : 0
  const fillTone = occupancyPct >= 85 ? 'danger' : occupancyPct >= 65 ? 'warn' : 'normal'
  const cacheRead = usage?.cache_read_tokens ?? 0
  const cacheWrite = usage?.cache_write_tokens ?? 0
  const cacheTotal = cacheRead + cacheWrite
  const cacheHitRatio = cacheTotal > 0 ? cacheRead / cacheTotal : null
  const cacheHitPct = cacheHitRatio !== null ? Math.round(cacheHitRatio * 100) : null
  const cacheSpikeWarning =
    cacheHitRatio !== null &&
    cacheWrite >= CACHE_SPIKE_MIN_WRITE_TOKENS &&
    cacheHitRatio < CACHE_SPIKE_MAX_HIT_RATIO
  const countdownSec =
    compaction.phase === 'scheduled' && compaction.deadlineAtMs
      ? Math.max(0, Math.ceil((compaction.deadlineAtMs - nowMs) / 1000))
      : null

  // First-run calm onboarding when no project is registered yet
  if (!projectId) {
    return (
      <div className="acp-panel">
        {isSanguo && <SanguoChatFlanks />}
        <EmptyState
          icon={
            isSanguo ? (
              <img src={SANGUO_ASSETS.appIcon} alt="" className="sanguo-hero-emblem" />
            ) : (
              <FolderOpen size={22} />
            )
          }
          title={isSanguo ? '虎符已启 · 三国军机处' : 'Welcome to Orca Slim'}
          description={
            isSanguo
              ? '择一本地仓以开军营，调度 Copilot 与 Antigravity 众将协同作战，审阅兵图差异并执掌终端。'
              : 'Open a local repository or folder workspace to start chatting with Copilot or Antigravity, inspect diffs, and run persistent terminals.'
          }
          action={
            <button
              type="button"
              className="primary"
              onClick={() => void pickAndRegisterProject()}
            >
              {isSanguo ? <SanguoBuildIcon size={14} /> : <FolderOpen size={13} />}
              <span>{isSanguo ? '开营入阵 · Open Project' : 'Open Project Folder'}</span>
            </button>
          }
        />
      </div>
    )
  }

  const isLiveSession = Boolean(activeSession && activeSession.status !== 'closed')

  return (
    <div className="acp-panel" data-testid="agent-chat-panel">
      {isSanguo && <SanguoChatFlanks />}
      {error && (
        <div className="acp-error-banner">
          <span>{error}</span>
          <div className="row-tight">
            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
              data-testid="fresh-session-btn"
              disabled={!projectId || !worktreeId}
              title="Start a clean chat session"
              onClick={() => {
                if (!projectId || !worktreeId) return
                clearError()
                void startSession(projectId, worktreeId, agent)
              }}
            >
              Fresh session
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

      {/* Docked Build Worker Strip: live background bots, 1-click Take Over & Hand Back */}
      <BuildWorkerStrip projectId={projectId} worktreeId={worktreeId} />

      {delegationToast && (
        <div
          className="acp-error-banner"
          style={{
            background: 'var(--card)',
            borderColor: 'var(--accent)',
            color: 'var(--foreground)',
          }}
        >
          <span>{delegationToast}</span>
          <div className="row-tight">
            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
              onClick={() => {
                useLayoutStore.setState({ activeBotChatId: GROUP_CHAT_ID })
                openBuildInspector('war-room')
              }}
            >
              Split War Room
            </button>
            <button
              type="button"
              className="icon-btn"
              onClick={() => setDelegationToast(null)}
              aria-label="Dismiss delegation notice"
            >
              <X size={12} />
            </button>
          </div>
        </div>
      )}

      {/* Single slim 34px Session Strip (replaces 4 stacked bars!) */}
      <div className="acp-slim-header">
        <div className="acp-sessions-scroll" role="tablist" aria-label="ACP sessions">
          {sessions.map((s) => {
            const isActive = s.id === activeSessionId
            const isClosed = s.status === 'closed'
            return (
              <div
                key={s.id}
                role="tab"
                aria-selected={isActive}
                className={`acp-session-pill ${isActive ? 'active' : ''}`}
                style={{ opacity: isClosed ? 0.65 : 1 }}
                onClick={() => void selectSession(s.id)}
              >
                <span className={`acp-agent-dot ${s.agent_kind}`} />
                <span
                  className="truncate"
                  style={{ maxWidth: 160 }}
                  title={isActive && autoTitle ? autoTitle : `${s.agent_kind} (${s.model || 'default'})`}
                >
                  {isActive && autoTitle ? autoTitle : s.agent_kind}
                </span>
                {isClosed && (
                  <span className="muted-xs" style={{ opacity: 0.7 }}>
                    closed
                  </span>
                )}
                <button
                  type="button"
                  className="acp-session-close"
                  title={isClosed ? 'Delete closed session' : 'Close session'}
                  aria-label={isClosed ? `Delete ${s.agent_kind} session` : `Close ${s.agent_kind} session`}
                  onClick={(e) => {
                    e.stopPropagation()
                    handleCloseOrDeleteSession(s)
                  }}
                >
                  <X size={11} />
                </button>
              </div>
            )
          })}

          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            disabled={busy || !projectId || !worktreeId}
            onClick={() => void handleStartNewSession()}
            title="Start new ACP session"
          >
            {busy ? <Loader2 size={12} className="spin" /> : <Plus size={12} />}
            <span>{sessions.length === 0 ? 'New Session' : 'New'}</span>
          </button>
        </div>

        <div className="acp-header-actions">
          {pendingCount > 0 && (
            <span className="acp-pill amber" title="Pending approval or elicitation prompts">
              <Bell size={11} />
              <span>{pendingCount}</span>
            </span>
          )}

          {activeSession?.status === 'closed' && activeSession.native_session_id && (
            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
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

          {checkpoints.length > 0 && (
            <div className="popover-anchor">
              <button
                type="button"
                className={`acp-btn acp-btn-ghost acp-btn-xs ${rewindPopoverOpen ? 'active' : ''}`}
                onClick={() => setRewindPopoverOpen((v) => !v)}
                title="Rewind workspace to a git checkpoint"
                aria-expanded={rewindPopoverOpen}
              >
                <History size={12} />
                <span className="mono">{checkpoints.length}</span>
              </button>

              <Popover
                open={rewindPopoverOpen}
                onClose={() => {
                  setRewindPopoverOpen(false)
                  setConfirmCheckpointId(null)
                }}
                align="right"
                side="bottom"
                width={300}
              >
                <div className="popover-title">Rewind Checkpoints ({checkpoints.length})</div>
                <div className="rewind-popover-list">
                  {checkpoints.map((cp, idx) => {
                    const isConfirming = confirmCheckpointId === cp.id
                    const isRestoring = restoringCheckpointId === cp.id
                    const shortSha = cp.git_tree_sha.slice(0, 7)
                    const shortTurn = cp.turn_id.slice(0, 6)
                    return (
                      <div key={cp.id} className="rewind-popover-row">
                        <div className="row-tight" style={{ minWidth: 0 }}>
                          <RotateCcw size={11} className="muted-icon" />
                          <span className="mono truncate">
                            T{idx + 1} · {shortTurn} · {shortSha}
                          </span>
                        </div>
                        {isConfirming ? (
                          <div className="row-tight">
                            <button
                              type="button"
                              className="acp-btn acp-btn-danger acp-btn-xs"
                              disabled={isRestoring}
                              onClick={async () => {
                                const ok = await restoreCheckpoint(cp.id)
                                if (ok) {
                                  setConfirmCheckpointId(null)
                                  setRewindPopoverOpen(false)
                                }
                              }}
                            >
                              {isRestoring ? <Loader2 size={11} className="spin" /> : 'Restore'}
                            </button>
                            <button
                              type="button"
                              className="acp-btn acp-btn-ghost acp-btn-xs"
                              onClick={() => setConfirmCheckpointId(null)}
                            >
                              Cancel
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            className="acp-btn acp-btn-ghost acp-btn-xs"
                            disabled={Boolean(restoringCheckpointId)}
                            onClick={() => setConfirmCheckpointId(cp.id)}
                          >
                            Restore
                          </button>
                        )}
                      </div>
                    )
                  })}
                </div>
              </Popover>
            </div>
          )}

          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            disabled={!projectId || !worktreeId}
            onClick={() => openHandoffModal('handoff')}
            title="Handoff between Copilot/AGY or dispatch parallel worktree workers"
          >
            <ArrowRightLeft size={12} />
            <span>Handoff</span>
          </button>
        </div>
      </div>

      {/* Main Conversation Canvas */}
      <MessageList
        turns={turns}
        hasActiveSession={Boolean(activeSessionId || worktreeId)}
        agentKind={activeSession?.agent_kind ?? agent}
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
              authorBot: t.role === 'user' ? 'user' : 'lead',
              text: t.text,
              createdAt: t.createdAt,
            })
          }
          openBotChat(forkId)
        }}
        onQuote={handleQuote}
        onOpenFileLine={handleOpenFileLine}
      />

      {/* Docked ACP Plan Checklist + Live Turn Working Progress Strip */}
      <SessionProgressTray
        plan={plan}
        turns={turns}
        promptInFlight={promptInFlight}
        promptStartedAt={promptStartedAt}
        onCancel={() => void cancelSession()}
      />

      {/* Streamlined Composer with Integrated Runtime, Model, Effort, Permission & Context Ring */}
      <PromptComposer
        disabled={!worktreeId || busy}
        promptInFlight={promptInFlight}
        draftKey={queueKey}
        placeholder={
          isSanguo
            ? isLiveSession
              ? '主公请下军令… (@lead / @worker / @ea，或 /command)'
              : '主公请下军令，即刻发兵…'
            : isLiveSession
              ? 'Message, @mention, /command, or paste screenshot…'
              : `Start a ${agent === 'copilot' ? 'Copilot' : 'Antigravity'} session by typing below…`
        }
        queuedMessages={sessionQueue}
        appendSnippet={quoteSnippet}
        onSend={(text, images) => void sendWithBotMentions(text, images)}
        onQueue={(text, images) => enqueueMessage(queueKey, text, images)}
        onCancel={() => void cancelSession()}
        onSlashCommand={handleSlashCommand}
        onEditQueued={(id, t) => updateQueuedMessage(queueKey, id, t)}
        onMoveQueued={(id, dir) => moveQueuedMessage(queueKey, id, dir)}
        onRemoveQueued={(id) => removeQueuedMessage(queueKey, id)}
        onSendQueuedNow={(q) => {
          removeQueuedMessage(queueKey, q.id)
          void sendWithBotMentions(q.text, q.images)
        }}
        footerLeft={
          <>
            {!isLiveSession ? (
              <select
                className="composer-pill-select"
                value={agent}
                onChange={(e) => setAgent(e.target.value as AgentKind)}
                aria-label="Agent runtime"
                title="Agent runtime"
              >
                <option value="copilot">Copilot</option>
                <option value="antigravity">Antigravity</option>
              </select>
            ) : (
              <span className="composer-pill-static">
                <span className={`acp-agent-dot ${activeSession!.agent_kind}`} />
                <span>{activeSession!.agent_kind === 'antigravity' ? 'AGY' : 'Copilot'}</span>
              </span>
            )}

            {isLiveSession ? (
              activeModelOptions.length > 0 ? (
                <select
                  className="composer-pill-select"
                  value={activeSession!.model ?? activeModelOptions[0]?.id ?? ''}
                  onChange={(e) => void setOption('model', e.target.value)}
                  aria-label="Active session model"
                  title="Model"
                >
                  {activeModelOptions.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name}
                    </option>
                  ))}
                </select>
              ) : (
                <span className="composer-pill-static mono">
                  {activeSession!.model || 'default'}
                </span>
              )
            ) : (
              <span className="row-tight">
                <select
                  className="composer-pill-select"
                  value={launchModel}
                  disabled={isDiscoveringLaunch}
                  onChange={(e) => {
                    const id = e.target.value
                    setLaunchModel(id)
                    const found = launchCatalog?.models?.find((m) => m.id === id)
                    if (found?.context_window) setLaunchWindow(found.context_window)
                  }}
                  aria-label="Launch model"
                  title="Live models from your account"
                >
                  {isDiscoveringLaunch ? (
                    <option value="">Discovering…</option>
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
                  className="icon-btn"
                  style={{ width: 18, height: 18 }}
                  disabled={isDiscoveringLaunch}
                  onClick={() => void discoverModels(agent, true)}
                  title={`Refresh ${agent} models`}
                  aria-label="Refresh models"
                >
                  <RefreshCw size={10} className={isDiscoveringLaunch ? 'spin' : ''} />
                </button>
              </span>
            )}

            {isLiveSession
              ? activeEffortOptions.length > 0 && (
                  <select
                    className="composer-pill-select"
                    value={activeEffort}
                    onChange={(e) =>
                      void setOption(activeCaps?.effort_config_id || 'effort', e.target.value)
                    }
                    aria-label="Reasoning effort"
                    title="Reasoning effort"
                  >
                    {activeEffortOptions.map((ef) => (
                      <option key={ef.value} value={ef.value}>
                        {ef.label}
                      </option>
                    ))}
                  </select>
                )
              : (launchCatalog?.effort_options?.length ?? 0) > 0 && (
                  <select
                    className="composer-pill-select"
                    value={launchEffort}
                    onChange={(e) => setLaunchEffort(e.target.value)}
                    aria-label="Launch reasoning effort"
                    title="Reasoning effort"
                  >
                    {launchCatalog!.effort_options.map((ef) => (
                      <option key={ef.value} value={ef.value}>
                        {ef.label}
                      </option>
                    ))}
                  </select>
                )}

            <span className="composer-pill-icon-wrap" title="Permission mode">
              <Shield size={11} className="muted-icon" />
              <select
                className="composer-pill-select"
                value={isLiveSession ? activeSession!.permission_mode : launchPermission}
                onChange={(e) => {
                  const val = e.target.value as PermissionMode
                  if (isLiveSession) void setOption('permission_mode', val)
                  else setLaunchPermission(val)
                }}
                aria-label="Permission mode"
              >
                {PERMISSION_MODES.map((pm) => (
                  <option key={pm.value} value={pm.value}>
                    {pm.label}
                  </option>
                ))}
              </select>
            </span>
          </>
        }
        footerRight={
          <>
            {activeSession && (
              <div className="popover-anchor">
                <button
                  type="button"
                  className={`composer-context-trigger tone-${
                    cacheSpikeWarning ? 'danger' : fillTone
                  }`}
                  onClick={() => setContextPopoverOpen((v) => !v)}
                  aria-expanded={contextPopoverOpen}
                  title="Inspect context usage, cache hit rate & compaction"
                >
                  <svg width="13" height="13" viewBox="0 0 16 16" aria-hidden="true">
                    <circle
                      cx="8"
                      cy="8"
                      r="6"
                      fill="none"
                      stroke="currentColor"
                      strokeOpacity="0.22"
                      strokeWidth="2"
                    />
                    <circle
                      cx="8"
                      cy="8"
                      r="6"
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="2"
                      strokeDasharray={37.7}
                      strokeDashoffset={37.7 - (37.7 * occupancyPct) / 100}
                      transform="rotate(-90 8 8)"
                    />
                  </svg>
                  <span className="mono">
                    {windowSize > 0 ? `${occupancyPct}%` : formatTokens(usedTokens)}
                  </span>
                  {compaction.phase === 'running' && <span>Compacting…</span>}
                  {compaction.phase === 'scheduled' && countdownSec !== null && (
                    <span className="mono">{countdownSec}s</span>
                  )}
                  {cacheSpikeWarning && <AlertTriangle size={11} />}
                </button>

                <Popover
                  open={contextPopoverOpen}
                  onClose={() => setContextPopoverOpen(false)}
                  align="right"
                  side="top"
                  width={296}
                >
                  <div className="popover-title">
                    <span className="row-tight">
                      <Cpu size={12} /> Context &amp; Cache
                    </span>
                    <span className="badge badge-muted mono">Epoch {compaction.contextEpoch}</span>
                  </div>

                  <div className="context-pop-body">
                    <div className="context-pop-row">
                      <span className="muted-xs">Occupancy</span>
                      <span className="mono">
                        {windowSize > 0
                          ? `${formatTokens(usedTokens)} / ${formatTokens(windowSize)} (${occupancyPct}%)`
                          : `${formatTokens(usedTokens)} tokens`}
                      </span>
                    </div>
                    <div className="acp-context-track">
                      <div
                        className={`acp-context-fill ${fillTone === 'normal' ? '' : fillTone}`}
                        style={{ width: `${occupancyPct}%` }}
                      />
                    </div>

                    {cacheHitPct !== null && (
                      <div className="context-pop-row">
                        <span className="muted-xs row-tight">
                          <Sparkles size={11} /> Prompt Cache Hit
                        </span>
                        <span
                          className={`badge ${
                            cacheHitPct >= 60
                              ? 'badge-green'
                              : cacheHitPct >= 25
                                ? 'badge-amber'
                                : 'badge-red'
                          } mono`}
                        >
                          {cacheHitPct}% ({formatTokens(cacheRead)}r / {formatTokens(cacheWrite)}w)
                        </span>
                      </div>
                    )}

                    {cacheSpikeWarning && (
                      <div className="warn-banner compact">
                        Large cache write ({formatTokens(cacheWrite)}) with &lt;25% hit ratio.
                      </div>
                    )}

                    {activeWindowOptions.length > 0 && (
                      <div className="context-pop-row">
                        <span className="muted-xs row-tight">
                          <Layers size={11} /> Context Window
                        </span>
                        <select
                          className="acp-select"
                          value={activeContextWindow ?? ''}
                          onChange={(e) => void setOption('context_window', Number(e.target.value))}
                        >
                          {activeWindowOptions.map((cw) => (
                            <option key={cw.value} value={cw.value}>
                              {cw.label}
                            </option>
                          ))}
                        </select>
                      </div>
                    )}

                    <div className="context-pop-actions">
                      <button
                        type="button"
                        className="acp-btn acp-btn-ghost acp-btn-xs"
                        disabled={!isLiveSession}
                        onClick={() =>
                          void compactSession({
                            autoCompactDisabled: !compaction.autoCompactDisabled,
                          })
                        }
                      >
                        <Gauge size={11} />
                        <span>{compaction.autoCompactDisabled ? 'Auto: Off' : 'Auto: On'}</span>
                      </button>
                      <button
                        type="button"
                        className="acp-btn acp-btn-xs"
                        disabled={!isLiveSession || compaction.phase === 'running'}
                        onClick={() => void compactSession({ force: true })}
                      >
                        <Minimize2 size={11} />
                        <span>Compact Now</span>
                      </button>
                    </div>
                  </div>
                </Popover>
              </div>
            )}

            <span className="muted-xs">{promptInFlight ? 'Streaming…' : ''}</span>
          </>
        }
      />
    </div>
  )
}
