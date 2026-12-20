import {
  Command,
  Database,
  GitCompare,
  ListChecks,
  PanelLeft,
  Settings,
  TerminalSquare,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useSchedulerStore } from '../../stores/schedulerStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'

export function Topbar() {
  const {
    sidebarOpen,
    rightPaneOpen,
    rightPaneTab,
    bottomPaneOpen,
    bridgeStatus,
    toggleSidebar,
    toggleRightPane,
    toggleBottomPane,
    setCommandPaletteOpen,
    openSettings,
  } = useLayoutStore()

  const { health, projects, worktrees, activeProjectId, activeWorktreeId } = useWorkspaceStore()
  const reviewWip = useSchedulerStore(
    (s) => s.liveState?.review_wip ?? s.blockingPrompts.length + s.deliverables.length,
  )
  const pausedReason = useSchedulerStore((s) => s.liveState?.paused_reason ?? null)

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null
  const activeWorktree = worktrees.find((w) => w.id === activeWorktreeId) ?? null

  const statusTone =
    bridgeStatus === 'connected'
      ? 'connected'
      : bridgeStatus === 'reconnecting'
        ? 'reconnecting'
        : 'disconnected'

  return (
    <header className="wb-topbar" data-testid="workbench-topbar">
      <div className="topbar-left">
        <button
          className={`icon-btn ${sidebarOpen ? 'active' : ''}`}
          onClick={toggleSidebar}
          title="Toggle Sidebar (Ctrl+B)"
        >
          <PanelLeft size={15} />
        </button>
        <span className="brand">Orca</span>
        {activeProject && (
          <span className="topbar-crumb">
            <span className="muted-text">/</span>
            <span>{activeProject.name}</span>
          </span>
        )}
        {activeWorktree && (
          <span className="topbar-crumb mono" title={activeWorktree.path}>
            <span className="muted-text">/</span>
            <span className="topbar-branch">
              {activeWorktree.branch || activeWorktree.path.split(/[\\/]/).pop()}
            </span>
          </span>
        )}
      </div>

      <div className="topbar-center">
        <button
          className="palette-trigger"
          onClick={() => setCommandPaletteOpen(true)}
          title="Open Command Palette (Ctrl+K)"
        >
          <Command size={13} />
          <span>Commands...</span>
          <kbd className="kbd">Ctrl+K</kbd>
        </button>
      </div>

      <div className="topbar-right">
        <div className="pane-toggle-group">
          <button
            className={`topbar-toggle ${bottomPaneOpen ? 'active' : ''}`}
            onClick={toggleBottomPane}
            title="Toggle Terminal (Ctrl+`)"
          >
            <TerminalSquare size={14} />
            <span>Terminal</span>
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'diff' ? 'active' : ''}`}
            onClick={() => toggleRightPane('diff')}
            title="Toggle Diff Viewer (Ctrl+Shift+D)"
          >
            <GitCompare size={14} />
            <span>Diff</span>
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'vault' ? 'active' : ''}`}
            onClick={() => toggleRightPane('vault')}
            title="Toggle Vault & Insights (Ctrl+Shift+V)"
          >
            <Database size={14} />
            <span>Vault</span>
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'review' ? 'active' : ''}`}
            onClick={() => toggleRightPane('review')}
            title={
              pausedReason
                ? `Review Queue (${reviewWip} waiting · paused: ${pausedReason})`
                : `Toggle Review Queue (${reviewWip} waiting)`
            }
          >
            <ListChecks size={14} />
            <span>Review{reviewWip > 0 ? ` (${reviewWip})` : ''}</span>
          </button>
        </div>

        <button
          className="icon-btn"
          onClick={() => openSettings()}
          title="Settings (Ctrl+,)"
        >
          <Settings size={15} />
        </button>

        <div
          className={`bridge-pill bridge-${statusTone}`}
          title={
            health
              ? `Daemon v${health.version} (PID ${health.pid}) · ${health.endpoint}`
              : `Bridge: ${bridgeStatus}`
          }
        >
          <span className="bridge-dot" />
          <span className="mono">
            {health ? `PID ${health.pid}` : bridgeStatus}
          </span>
        </div>
      </div>
    </header>
  )
}
