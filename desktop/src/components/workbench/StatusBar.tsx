import { AlertTriangle, Bot, CheckCircle2, GitBranch, Inbox, ShieldAlert, TerminalSquare } from 'lucide-react'
import { useShallow } from 'zustand/react/shallow'
import { useAcpModalStore } from '../../stores/acpModalStore'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useReviewInboxStore } from '../../stores/reviewInboxStore'
import { useSchedulerStore } from '../../stores/schedulerStore'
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
  const theme = useLayoutStore((s) => s.theme)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const toggleTerminalDock = useLayoutStore((s) => s.toggleTerminalDock)
  const openTriage = useLayoutStore((s) => s.openTriage)
  const openFleet = useLayoutStore((s) => s.openFleet)
  const openMemory = useLayoutStore((s) => s.openMemory)

  const pendingPromptsCount = useAcpModalStore((s) => s.promptQueue.length)
  const pendingGatesCount = useReviewInboxStore((s) => s.gates.length)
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

  const totalTriage = pendingGatesCount + pendingOutboxCount + reviewWip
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
            onClick={() => openTriage('queue')}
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
            onClick={() =>
              openTriage(
                pendingGatesCount > 0 ? 'gates' : pendingOutboxCount > 0 ? 'outbox' : 'queue',
              )
            }
          >
            <Inbox size={11} />
            <span>{totalTriage} in Triage</span>
          </button>
        )}

        {activeBotsCount > 0 && (
          <button
            type="button"
            className="statusbar-item"
            onClick={() => openFleet('overview', 'bots')}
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
            onClick={() => openMemory('health')}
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
            <span>{theme === 'sanguo' ? '太平 · 无警' : 'Quiet · All clear'}</span>
          </span>
        )}
      </div>
    </footer>
  )
}
