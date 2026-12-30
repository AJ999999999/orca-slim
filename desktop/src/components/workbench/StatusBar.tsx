import { AlertTriangle, Bot, CheckCircle2, GitBranch, Inbox, ShieldAlert, TerminalSquare } from 'lucide-react'
import { useShallow } from 'zustand/react/shallow'
import { useAcpModalStore } from '../../stores/acpModalStore'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useSchedulerStore } from '../../stores/schedulerStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'

export function StatusBar() {
  const { health, activeWorktree, gitSummary } = useWorkspaceStore(
    useShallow((s) => ({
      health: s.health,
      activeWorktree: s.worktrees.find((w) => w.id === s.activeWorktreeId) ?? null,
      gitSummary: s.activeWorktreeId ? s.gitSummaries[s.activeWorktreeId] : undefined,
    })),
  )
  const bridgeStatus = useLayoutStore((s) => s.bridgeStatus)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const toggleTerminalDock = useLayoutStore((s) => s.toggleTerminalDock)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const openSettings = useLayoutStore((s) => s.openSettings)

  const pendingPromptsCount = useAcpModalStore((s) => s.promptQueue.length)
  const needsYouCardsCount = useV2Store((s) =>
    s.cards.filter((c) => {
      if (
        c.status === 'approved' ||
        c.status === 'rejected' ||
        c.status === 'archived' ||
        c.mailbox_folder === 'archive'
      ) {
        return false
      }
      const fcStatus = c.flow_card?.status
      if (fcStatus) return fcStatus === 'needs_you' || fcStatus === 'revising'
      return c.status === 'inbox'
    }).length,
  )
  const reviewWip = useSchedulerStore(
    (s) => s.liveState?.review_wip ?? s.blockingPrompts.length + s.deliverables.length,
  )
  const pausedReason = useSchedulerStore((s) => s.liveState?.paused_reason ?? null)

  const pendingOutboxCount = useAmbientStore((s) => s.pendingOutboxCount)
  const activeBotsCount = useAmbientStore((s) => s.activeBotsCount)
  const watchdogStatus = useAmbientStore((s) => s.watchdogStatus)
  const unreadBriefingsCount = useAmbientStore((s) => s.unreadBriefingsCount)

  const branchLabel = activeWorktree
    ? activeWorktree.branch || activeWorktree.path.split(/[\\/]/).pop() || activeWorktree.id
    : null

  const totalTriage = needsYouCardsCount + pendingOutboxCount + reviewWip
  const activePtys = health?.active_ptys ?? 0
  const hasAttention =
    pendingPromptsCount > 0 ||
    totalTriage > 0 ||
    activeBotsCount > 0 ||
    watchdogStatus === 'warn' ||
    watchdogStatus === 'alert' ||
    unreadBriefingsCount > 0 ||
    Boolean(pausedReason)

  return (
    <footer className="wb-statusbar" data-testid="workbench-statusbar">
      <div className="statusbar-group">
        {branchLabel && (
          <button
            type="button"
            className="statusbar-item"
            onClick={() => openBuildInspector('diff')}
            title="Inspect git diff for active worktree"
          >
            <GitBranch size={11} />
            <span className="mono">{branchLabel}</span>
            {gitSummary && gitSummary.dirtyCount > 0 && (
              <span className="statusbar-amber mono">· {gitSummary.dirtyCount} dirty</span>
            )}
            {gitSummary && (gitSummary.ahead > 0 || gitSummary.behind > 0) && (
              <span className="mono muted-xs">
                {gitSummary.ahead > 0 ? `+${gitSummary.ahead}` : ''}
                {gitSummary.behind > 0 ? `-${gitSummary.behind}` : ''}
              </span>
            )}
          </button>
        )}

        {activePtys > 0 && (
          <button
            type="button"
            className="statusbar-item"
            onClick={toggleTerminalDock}
            title="Toggle Terminal Dock"
          >
            <TerminalSquare size={11} />
            <span className="mono">{activePtys} PTY</span>
          </button>
        )}
      </div>

      <div className="statusbar-group">
        {pendingPromptsCount > 0 && (
          <span className="statusbar-item statusbar-amber">
            <ShieldAlert size={11} />
            <span>{pendingPromptsCount} approval pending</span>
          </span>
        )}

        {pausedReason && (
          <button
            type="button"
            className="statusbar-item statusbar-amber"
            onClick={() => setActiveWorkspace('flow')}
            title={`Dispatch paused: ${pausedReason}`}
          >
            <AlertTriangle size={11} />
            <span>Paused: {pausedReason}</span>
          </button>
        )}

        {totalTriage > 0 && (
          <button
            type="button"
            className="statusbar-item"
            onClick={() => setActiveWorkspace('flow')}
            title="Review pending bot & decision items in Flow Deck"
          >
            <Inbox size={11} />
            <span>{totalTriage} in Flow Deck</span>
          </button>
        )}

        {activeBotsCount > 0 && (
          <button
            type="button"
            className="statusbar-item"
            onClick={() => setActiveWorkspace('flow')}
            title="View active bot outcomes in Flow Deck"
          >
            <Bot size={11} />
            <span>
              {activeBotsCount} bot{activeBotsCount === 1 ? '' : 's'} active
            </span>
          </button>
        )}

        {(watchdogStatus === 'warn' || watchdogStatus === 'alert') && (
          <button
            type="button"
            className={`statusbar-item ${watchdogStatus === 'alert' ? 'statusbar-red' : 'statusbar-amber'}`}
            onClick={() => openSettings('hooks')}
          >
            <AlertTriangle size={11} />
            <span>Watchdog: {watchdogStatus}</span>
          </button>
        )}

        {!hasAttention && bridgeStatus === 'connected' && (
          <span
            className="statusbar-quiet"
            title={health ? `Daemon v${health.version} · PID ${health.pid}` : 'Connected'}
          >
            <CheckCircle2 size={11} />
            <span>Quiet · All clear</span>
          </span>
        )}
      </div>
    </footer>
  )
}
