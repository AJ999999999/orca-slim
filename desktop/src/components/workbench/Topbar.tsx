import {
  Bot,
  Database,
  FileCode2,
  GitCompare,
  Inbox,
  ListChecks,
  Moon,
  PanelLeft,
  Search,
  Settings,
  Sun,
  TerminalSquare,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useReviewInboxStore } from '../../stores/reviewInboxStore'
import { useSchedulerStore } from '../../stores/schedulerStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'

const isMac = typeof navigator !== 'undefined' && navigator.userAgent.includes('Mac')
const modKey = isMac ? '⌘' : 'Ctrl+'
const shiftKey = isMac ? '⇧' : 'Shift+'

export function Topbar() {
  const {
    sidebarOpen,
    rightPaneOpen,
    rightPaneTab,
    bottomPaneOpen,
    bridgeStatus,
    theme,
    toggleSidebar,
    toggleRightPane,
    toggleBottomPane,
    toggleTheme,
    setCommandPaletteOpen,
    openSettings,
  } = useLayoutStore()

  const { health, projects, worktrees, activeProjectId, activeWorktreeId } = useWorkspaceStore()
  const pendingGatesCount = useReviewInboxStore((s) => s.gates.length)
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
          title={`Toggle Sidebar (${modKey}B)`}
          aria-label="Toggle sidebar"
        >
          <PanelLeft size={15} />
        </button>
        <span className="brand-mark">
          <span className="brand-dot" aria-hidden="true" />
          <span>Orca</span>
        </span>
        {activeProject && (
          <span className="topbar-crumb">
            <span className="topbar-crumb-sep">/</span>
            <span className="topbar-project">{activeProject.name}</span>
          </span>
        )}
        {activeWorktree && (
          <span className="topbar-crumb mono" title={activeWorktree.path}>
            <span className="topbar-crumb-sep">/</span>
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
          title={`Command Palette (${modKey}K)`}
        >
          <Search size={12} />
          <span>Search or run command…</span>
          <kbd className="kbd">{isMac ? '⌘K' : 'Ctrl+K'}</kbd>
        </button>
      </div>

      <div className="topbar-right">
        <div className="pane-toggle-group">
          <button
            className={`topbar-toggle ${bottomPaneOpen ? 'active' : ''}`}
            onClick={toggleBottomPane}
            title={`Toggle Terminal (${modKey}\`)`}
          >
            <TerminalSquare size={13} />
            <span>Terminal</span>
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'editor' ? 'active' : ''}`}
            onClick={() => toggleRightPane('editor')}
            title={`Toggle Editor (${modKey}${shiftKey}E)`}
          >
            <FileCode2 size={13} />
            <span>Editor</span>
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'diff' ? 'active' : ''}`}
            onClick={() => toggleRightPane('diff')}
            title={`Toggle Diff (${modKey}${shiftKey}D)`}
          >
            <GitCompare size={13} />
            <span>Diff</span>
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'vault' ? 'active' : ''}`}
            onClick={() => toggleRightPane('vault')}
            title={`Toggle Vault (${modKey}${shiftKey}V)`}
          >
            <Database size={13} />
            <span>Vault</span>
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'inbox' ? 'active' : ''}`}
            onClick={() => toggleRightPane('inbox')}
            title={`Toggle Decision Inbox (${modKey}${shiftKey}I)`}
          >
            <Inbox size={13} />
            <span>Inbox</span>
            {pendingGatesCount > 0 && <span className="badge badge-amber mono">{pendingGatesCount}</span>}
          </button>
          <button
            className={`topbar-toggle ${rightPaneOpen && rightPaneTab === 'scorecard' ? 'active' : ''}`}
            onClick={() => toggleRightPane('scorecard')}
            title={`Toggle Bot Scorecard (${modKey}${shiftKey}B)`}
          >
            <Bot size={13} />
            <span>Bots</span>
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
            <ListChecks size={13} />
            <span>Review{reviewWip > 0 ? ` (${reviewWip})` : ''}</span>
          </button>
        </div>

        <span className="topbar-divider" aria-hidden="true" />

        <button
          className="icon-btn"
          onClick={toggleTheme}
          title={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
          aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
        >
          {theme === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
        </button>

        <button
          className="icon-btn"
          onClick={() => openSettings()}
          title={`Settings (${modKey},)`}
          aria-label="Open settings"
        >
          <Settings size={14} />
        </button>

        <div
          className={`bridge-pill bridge-${statusTone}`}
          title={
            health
              ? `Daemon v${health.version} · PID ${health.pid} · ${health.endpoint}`
              : `Daemon: ${bridgeStatus}`
          }
        >
          <span className="bridge-dot" />
          <span className="mono">{health ? `${health.pid}` : bridgeStatus}</span>
        </div>
      </div>
    </header>
  )
}
