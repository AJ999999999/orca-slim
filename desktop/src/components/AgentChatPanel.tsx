import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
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
  MessagesSquare,
  Minimize2,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Shield,
  Sparkles,
  TerminalSquare,
  Trash2,
  X,
} from 'lucide-react'
import type { AgentKind, PermissionMode } from '../rpc'
import { useAcpModalStore } from '../stores/acpModalStore'
import { extractMentions, GROUP_CHAT_ID, isBotId, useBotChatStore } from '../stores/botChatStore'
import { useEditorStore } from '../stores/editorStore'
import { useLayoutStore } from '../stores/layoutStore'
import { useSessionStore } from '../stores/sessionStore'
import { useTerminalStore } from '../stores/terminalStore'
import { useWorkspaceStore } from '../stores/workspaceStore'
import { EmptyState } from './ui/EmptyState'
import { Popover } from './ui/Popover'
import { MessageList } from './acp/MessageList'
import {
  ExperiencePulseBar,
  MemoryHeaderPill,
  useExperiencePulse,
} from './acp/ExperiencePulseBar'
import { PromptComposer, type AcpImageAttachment } from './acp/PromptComposer'
import { SessionProgressTray } from './acp/SessionProgressTray'
import { BuildWorkerStrip } from './bots/BuildWorkerStrip'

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
    syncingNative,
    nativeCliSessions,
    promptInFlight,
    promptStartedAt,
    restoringCheckpointId,
    error,
    loadForWorktree,
    selectSession,
    syncNativeSession,
    openInCli,
    listNativeCliSessions,
    attachNativeCliSession,
    updateSessionMeta,
    deleteSession,
    resendOrEditTurn,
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
      syncingNative: s.syncingNative,
      nativeCliSessions: s.nativeCliSessions,
      promptInFlight: s.promptInFlight,
      promptStartedAt: s.promptStartedAt,
      restoringCheckpointId: s.restoringCheckpointId,
      error: s.error,
      loadForWorktree: s.loadForWorktree,
      selectSession: s.selectSession,
      syncNativeSession: s.syncNativeSession,
      openInCli: s.openInCli,
      listNativeCliSessions: s.listNativeCliSessions,
      attachNativeCliSession: s.attachNativeCliSession,
      updateSessionMeta: s.updateSessionMeta,
      deleteSession: s.deleteSession,
      resendOrEditTurn: s.resendOrEditTurn,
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
  const projects = useWorkspaceStore((s) => s.projects)
  const worktrees = useWorkspaceStore((s) => s.worktrees)
  const activeProject = useMemo(
    () => projects.find((p) => p.id === projectId) ?? null,
    [projects, projectId],
  )
  const activeWorktree = useMemo(
    () => worktrees.find((w) => w.id === worktreeId) ?? null,
    [worktrees, worktreeId],
  )
  const experiencePulse = useExperiencePulse(projectId, activeProject?.name ?? null, turns.length)
  const pendingCount = useAcpModalStore((s) => s.promptQueue.length)
  const openHandoffModal = useAcpModalStore((s) => s.openHandoffModal)

  const terminalDockOpen = useLayoutStore((s) => s.terminalDockOpen)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)
  const openBotChat = useLayoutStore((s) => s.openBotChat)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const openTriage = useLayoutStore((s) => s.openTriage)
  const openFleet = useLayoutStore((s) => s.openFleet)
  const setSessionsModalOpen = useLayoutStore((s) => s.setSessionsModalOpen)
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
  const [cliSyncToast, setCliSyncToast] = useState<string | null>(null)
  const [cliPopoverOpen, setCliPopoverOpen] = useState(false)
  const [renamingTabId, setRenamingTabId] = useState<string | null>(null)
  const [tabRenameDraft, setTabRenameDraft] = useState('')
  const [contextPopoverOpen, setContextPopoverOpen] = useState(false)
  const [rewindPopoverOpen, setRewindPopoverOpen] = useState(false)
  const [confirmCheckpointId, setConfirmCheckpointId] = useState<string | null>(null)
  const [nowMs, setNowMs] = useState(() => Date.now())
  const prevTerminalOpenRef = useRef(terminalDockOpen)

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

  // Auto-sync external Copilot CLI turns when window regains focus or Terminal dock closes.
  useEffect(() => {
    if (!activeSessionId || activeSession?.agent_kind !== 'copilot' || !activeSession.native_session_id) {
      return
    }
    const triggerSync = () => {
      if (useSessionStore.getState().promptInFlight) return
      void syncNativeSession(activeSessionId)
    }
    window.addEventListener('focus', triggerSync)
    return () => window.removeEventListener('focus', triggerSync)
  }, [activeSessionId, activeSession?.agent_kind, activeSession?.native_session_id, syncNativeSession])

  useEffect(() => {
    const wasOpen = prevTerminalOpenRef.current
    prevTerminalOpenRef.current = terminalDockOpen
    if (
      wasOpen &&
      !terminalDockOpen &&
      activeSessionId &&
      activeSession?.agent_kind === 'copilot' &&
      activeSession.native_session_id &&
      !promptInFlight
    ) {
      void syncNativeSession(activeSessionId)
    }
  }, [
    terminalDockOpen,
    activeSessionId,
    activeSession?.agent_kind,
    activeSession?.native_session_id,
    promptInFlight,
    syncNativeSession,
  ])

  const showCliToast = useCallback((msg: string) => {
    setCliSyncToast(msg)
    window.setTimeout(() => {
      setCliSyncToast((cur) => (cur === msg ? null : cur))
    }, 4500)
  }, [])

  const handleOpenInTerminalCli = useCallback(async () => {
    if (!activeSession || activeSession.agent_kind !== 'copilot' || !activeSession.native_session_id) {
      return
    }
    const nativeId = activeSession.native_session_id
    const res = await openInCli({
      sessionId: activeSession.id,
      nativeSessionId: nativeId,
      cwd: activeWorktree?.path ?? null,
      worktreeId,
      permissionMode: String(activeSession.permission_mode || 'auto'),
    })
    if (!res) return
    setTerminalDockOpen(true)
    const termStore = useTerminalStore.getState()
    await termStore.refresh()
    if (res.ptyId) {
      useTerminalStore.getState().selectPty(res.ptyId)
    }
    showCliToast(
      `Opened ${nativeId.slice(0, 8)} in dedicated CLI terminal${res.watching ? ' · live sync active' : ''}`,
    )
  }, [activeSession, activeWorktree?.path, openInCli, setTerminalDockOpen, showCliToast, worktreeId])

  const handleSyncCliNow = useCallback(async () => {
    if (worktreeId) {
      void listNativeCliSessions(worktreeId)
    }
    if (!activeSessionId) return
    const report = await syncNativeSession(activeSessionId)
    if (!report) return
    if (report.imported > 0) {
      showCliToast(
        `Synced ${report.imported} event${report.imported === 1 ? '' : 's'} from Copilot CLI`,
      )
    } else {
      showCliToast('Chat is up to date with Copilot CLI')
    }
  }, [activeSessionId, listNativeCliSessions, showCliToast, syncNativeSession, worktreeId])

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

  const handleCloseOrDeleteSession = (s: {
    id: string
    agent_kind: string
    status: string
    title?: string | null
    native_session_id: string | null
  }) => {
    void closeSession(s.id, false)
  }

  const handleRealDeleteSession = (s: {
    id: string
    agent_kind: string
    title?: string | null
    native_session_id: string | null
  }) => {
    const label = s.title || s.native_session_id?.slice(0, 8) || s.agent_kind
    const diskNote = s.native_session_id
      ? ` This also permanently deletes ~/.copilot/session-state/${s.native_session_id} from disk.`
      : ''
    requestConfirm({
      title: `Delete session "${label}"?`,
      description: `Removes the session record and its history from Orca Slim.${diskNote}`,
      confirmLabel: 'Delete permanently',
      destructive: true,
      onConfirm: () =>
        void deleteSession({
          sessionId: s.id,
          nativeSessionId: s.native_session_id,
          deleteNativeFolder: true,
        }),
    })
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
        <EmptyState
          icon={<FolderOpen size={22} />}
          title="Welcome to Orca Slim"
          description="Open a local repository or folder workspace to start chatting with Copilot or Antigravity, inspect diffs, and run persistent terminals."
          action={
            <button
              type="button"
              className="primary"
              onClick={() => void pickAndRegisterProject()}
            >
              <FolderOpen size={13} />
              <span>Open Project Folder</span>
            </button>
          }
        />
      </div>
    )
  }

  const isLiveSession = Boolean(activeSession && activeSession.status !== 'closed')

  return (
    <div className="acp-panel" data-testid="agent-chat-panel">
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

      {cliSyncToast && (
        <div
          className="acp-error-banner"
          style={{
            background: 'var(--card)',
            borderColor: 'var(--border-strong)',
            color: 'var(--foreground)',
          }}
        >
          <span>{cliSyncToast}</span>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setCliSyncToast(null)}
            aria-label="Dismiss CLI sync notice"
          >
            <X size={12} />
          </button>
        </div>
      )}

      {/* Single slim 34px Session Strip (replaces 4 stacked bars!) */}
      <div className="acp-slim-header">
        <div className="acp-sessions-scroll" role="tablist" aria-label="ACP sessions">
          {[...sessions]
            .filter(
              (s) =>
                (!s.hidden && (s.status !== 'closed' || Boolean(s.is_project_main))) ||
                s.id === activeSessionId,
            )
            .sort((a, b) =>
              Boolean(a.is_project_main) === Boolean(b.is_project_main)
                ? 0
                : a.is_project_main
                  ? -1
                  : 1,
            )
            .map((s) => {
            const isActive = s.id === activeSessionId
            const isClosed = s.status === 'closed'
            const isRenaming = renamingTabId === s.id
            const tabLabel =
              s.title ||
              (isActive && autoTitle) ||
              s.native_session_id?.slice(0, 8) ||
              s.agent_kind
            const firstLabel = s.labels && s.labels.length > 0 ? s.labels[0] : null
            return (
              <div
                key={s.id}
                role="tab"
                aria-selected={isActive}
                className={`acp-session-pill ${isActive ? 'active' : ''}`}
                style={{ opacity: isClosed ? 0.65 : 1 }}
                onClick={() => void selectSession(s.id)}
                onDoubleClick={(e) => {
                  e.stopPropagation()
                  setRenamingTabId(s.id)
                  setTabRenameDraft(s.title || (isActive && autoTitle ? autoTitle : ''))
                }}
              >
                <span className={`acp-agent-dot ${s.agent_kind}`} />
                {isRenaming ? (
                  <input
                    className="acp-select"
                    style={{ width: 150, height: 20, fontSize: 'var(--text-2xs)' }}
                    value={tabRenameDraft}
                    autoFocus
                    onClick={(e) => e.stopPropagation()}
                    onChange={(e) => setTabRenameDraft(e.target.value)}
                    onBlur={() => setRenamingTabId(null)}
                    onKeyDown={(e) => {
                      e.stopPropagation()
                      if (e.key === 'Enter') {
                        e.preventDefault()
                        void updateSessionMeta({
                          sessionId: s.id,
                          nativeSessionId: s.native_session_id,
                          title: tabRenameDraft,
                        }).then(() => setRenamingTabId(null))
                      } else if (e.key === 'Escape') {
                        setRenamingTabId(null)
                      }
                    }}
                  />
                ) : (
                  <>
                    <span
                      className="truncate"
                      style={{ maxWidth: 180 }}
                      title={`${tabLabel} (${s.model || 'default'})${s.labels?.length ? ` · [${s.labels.join(', ')}]` : ''} — double-click to rename`}
                    >
                      {tabLabel}
                    </span>
                    {s.is_project_main && (
                      <span className="acp-pill cyan mono" style={{ padding: '0 var(--space-1)' }}>
                        MAIN
                      </span>
                    )}
                    {firstLabel && (
                      <span className="acp-pill" style={{ padding: '0 var(--space-1)' }}>
                        {firstLabel}
                      </span>
                    )}
                    {isClosed && (
                      <span className="muted-xs" style={{ opacity: 0.7 }}>
                        closed
                      </span>
                    )}
                    {isActive && (
                      <>
                        <button
                          type="button"
                          className="acp-session-close"
                          title="Rename session"
                          aria-label="Rename session"
                          onClick={(e) => {
                            e.stopPropagation()
                            setRenamingTabId(s.id)
                            setTabRenameDraft(s.title || autoTitle || '')
                          }}
                        >
                          <Pencil size={10} />
                        </button>
                        <button
                          type="button"
                          className="acp-session-close"
                          title="Delete session and Copilot folder"
                          aria-label={`Delete ${s.agent_kind} session permanently`}
                          onClick={(e) => {
                            e.stopPropagation()
                            handleRealDeleteSession(s)
                          }}
                        >
                          <Trash2 size={10} />
                        </button>
                      </>
                    )}
                    <button
                      type="button"
                      className="acp-session-close"
                      title="Close & hide session tab"
                      aria-label={`Close and hide ${s.agent_kind} session`}
                      onClick={(e) => {
                        e.stopPropagation()
                        handleCloseOrDeleteSession(s)
                      }}
                    >
                      <X size={11} />
                    </button>
                  </>
                )}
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
          <MemoryHeaderPill controller={experiencePulse} />

          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            onClick={() => setSessionsModalOpen(true)}
            title="All Copilot sessions across workspaces and CLI (rename & label)"
            data-testid="chat-all-sessions-btn"
          >
            <MessagesSquare size={12} />
            <span>Sessions</span>
          </button>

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

          {activeSession?.agent_kind === 'copilot' && activeSession.native_session_id && (
            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
              disabled={busy || promptInFlight}
              onClick={() => void handleOpenInTerminalCli()}
              title={`Continue session ${activeSession.native_session_id.slice(0, 8)} in Terminal (copilot --resume)`}
            >
              <TerminalSquare size={12} />
              <span>CLI</span>
            </button>
          )}

          {worktreeId && (
            <div className="popover-anchor">
              <button
                type="button"
                className={`acp-btn acp-btn-ghost acp-btn-xs ${cliPopoverOpen ? 'active' : ''}`}
                disabled={syncingNative || promptInFlight}
                onClick={() => {
                  const next = !cliPopoverOpen
                  setCliPopoverOpen(next)
                  if (next) {
                    void listNativeCliSessions(worktreeId)
                    if (
                      !promptInFlight &&
                      activeSession?.agent_kind === 'copilot' &&
                      activeSession.native_session_id
                    ) {
                      void syncNativeSession(activeSession.id)
                    }
                  }
                }}
                title={
                  promptInFlight
                    ? 'Sync paused while a Chat turn is streaming'
                    : 'Sync turns from Copilot CLI or attach a terminal session'
                }
                aria-expanded={cliPopoverOpen}
              >
                <RefreshCw size={12} className={syncingNative ? 'acp-spin' : undefined} />
                <span>Sync CLI</span>
              </button>

              <Popover
                open={cliPopoverOpen}
                onClose={() => setCliPopoverOpen(false)}
                align="right"
                side="bottom"
                width={320}
              >
                <div className="popover-title">
                  <span>Copilot Dual-Mode Sync</span>
                  {activeSession?.agent_kind === 'copilot' && activeSession.native_session_id && (
                    <button
                      type="button"
                      className="acp-btn acp-btn-primary acp-btn-xs"
                      disabled={syncingNative || promptInFlight}
                      onClick={() => {
                        void handleSyncCliNow()
                        setCliPopoverOpen(false)
                      }}
                    >
                      {syncingNative ? <Loader2 size={11} className="acp-spin" /> : <RefreshCw size={11} />}
                      <span>Sync Now</span>
                    </button>
                  )}
                </div>
                <div className="rewind-popover-list">
                  {nativeCliSessions.length === 0 ? (
                    <div className="muted-xs" style={{ padding: 'var(--space-1-5)' }}>
                      No Copilot CLI sessions found for this workspace yet.
                    </div>
                  ) : (
                    nativeCliSessions.map((cli) => {
                      const isCurrent =
                        activeSession?.native_session_id === cli.native_session_id
                      const sizeMb = (cli.events_size_bytes / (1024 * 1024)).toFixed(1)
                      return (
                        <div key={cli.native_session_id} className="rewind-popover-row">
                          <div style={{ minWidth: 0, flex: 1 }}>
                            <div className="truncate" style={{ fontWeight: isCurrent ? 600 : 500 }}>
                              {cli.name || cli.native_session_id.slice(0, 12)}
                            </div>
                            <div className="muted-xs mono truncate">
                              {cli.native_session_id.slice(0, 8)} · {cli.last_client_name || 'cli'} · {sizeMb}MB
                            </div>
                          </div>
                          {isCurrent ? (
                            <span className="acp-pill green">Active</span>
                          ) : (
                            <button
                              type="button"
                              className="acp-btn acp-btn-ghost acp-btn-xs"
                              disabled={busy || !projectId || !worktreeId}
                              onClick={async () => {
                                if (!projectId || !worktreeId) return
                                setCliPopoverOpen(false)
                                await attachNativeCliSession(
                                  projectId,
                                  worktreeId,
                                  cli.native_session_id,
                                )
                                showCliToast(`Attached Copilot session ${cli.native_session_id.slice(0, 8)}`)
                              }}
                            >
                              {cli.linked_session_id ? 'Open' : 'Attach'}
                            </button>
                          )}
                        </div>
                      )
                    })
                  )}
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
        promptInFlight={promptInFlight}
        agentKind={activeSession?.agent_kind ?? agent}
        onEditResend={(turn, newText) => {
          const isBotTarget = /^@(lead|worker|ea|cos|sre|cicd|triage|app|etl)\b/i.test(
            newText.trim(),
          )
          void (isLiveSession && !isBotTarget
            ? resendOrEditTurn(turn, newText)
            : sendWithBotMentions(newText))
        }}
        onResend={(turn) =>
          void (isLiveSession ? resendOrEditTurn(turn, turn.text) : sendWithBotMentions(turn.text))
        }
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

      {/* 10-Second Non-Blocking Experience Pulse Swipe Bar (Soul / Memory / Skill Drafts) */}
      <ExperiencePulseBar controller={experiencePulse} />

      {/* Streamlined Composer with Integrated Runtime, Model, Effort, Permission & Context Ring */}
      <PromptComposer
        disabled={!worktreeId || busy}
        promptInFlight={promptInFlight}
        draftKey={queueKey}
        placeholder={
          isLiveSession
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
