import { useShallow } from 'zustand/react/shallow'
import {
  Compass,
  FileCode2,
  GitCompare,
  Layers,
  Moon,
  Network,
  PanelLeft,
  Settings,
  Sun,
  TerminalSquare,
  Users,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import {
  loadBotHomeChatPanel,
  loadDiffPanel,
  loadFileEditorPanel,
  loadVisibleTerminalPanel,
  prefetchChunk,
} from './lazyChunks'

const isMac = typeof navigator !== 'undefined' && navigator.userAgent.includes('Mac')
const modKey = isMac ? '⌘' : 'Ctrl+'
const shiftKey = isMac ? '⇧' : 'Shift+'

export function Topbar() {
  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const theme = useLayoutStore((s) => s.theme)
  const sidebarOpen = useLayoutStore((s) => s.sidebarOpen)
  const buildInspectorOpen = useLayoutStore((s) => s.buildInspectorOpen)
  const buildInspectorTab = useLayoutStore((s) => s.buildInspectorTab)
  const terminalDockOpen = useLayoutStore((s) => s.terminalDockOpen)
  const dagDrawerOpen = useLayoutStore((s) => s.dagDrawerOpen)
  const bridgeStatus = useLayoutStore((s) => s.bridgeStatus)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const toggleTheme = useLayoutStore((s) => s.toggleTheme)
  const toggleSidebar = useLayoutStore((s) => s.toggleSidebar)
  const toggleBuildInspector = useLayoutStore((s) => s.toggleBuildInspector)
  const toggleTerminalDock = useLayoutStore((s) => s.toggleTerminalDock)
  const toggleDagDrawer = useLayoutStore((s) => s.toggleDagDrawer)
  const stageRibbonOpen = useLayoutStore((s) => s.stageRibbonOpen)
  const toggleStageRibbon = useLayoutStore((s) => s.toggleStageRibbon)
  const openSettings = useLayoutStore((s) => s.openSettings)

  const cards = useV2Store((s) => s.cards)
  const activeRunsCount = useV2Store((s) => s.runs.filter((r) => r.lifecycle === 'staged').length)
  const needsYouCount = cards.filter((c) => {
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
  }).length

  const { health, activeWorktreeId, gitSummaries } = useWorkspaceStore(
    useShallow((s) => ({
      health: s.health,
      activeWorktreeId: s.activeWorktreeId,
      gitSummaries: s.gitSummaries,
    })),
  )

  const activeGitSummary = activeWorktreeId ? gitSummaries[activeWorktreeId] : undefined
  const dirtyCount = activeGitSummary?.dirtyCount ?? 0

  const statusTone =
    bridgeStatus === 'connected'
      ? 'connected'
      : bridgeStatus === 'reconnecting'
        ? 'reconnecting'
        : 'disconnected'

  return (
    <header className="wb-topbar" data-testid="workbench-topbar">
      <div className="topbar-left">
        {activeWorkspace === 'build' && (
          <button
            type="button"
            className={`icon-btn ${sidebarOpen ? 'active' : ''}`}
            onClick={toggleSidebar}
            title={`Toggle Sidebar (${modKey}B)`}
            aria-label="Toggle sidebar"
          >
            <PanelLeft size={15} />
          </button>
        )}

        <button
          type="button"
          className="brand-mark-btn"
          onClick={() => setActiveWorkspace(needsYouCount > 0 ? 'flow' : 'helm')}
          title="Orca Slim"
          aria-label="Orca Slim Home"
        >
          <Compass size={16} style={{ color: 'var(--lg-accent-blue)' }} />
          <span>Orca</span>
        </button>
      </div>

      <div className="topbar-center topbar-center-switcher">
        <div className="lg-glass-capsule" role="tablist" aria-label="Workspace mode">
          <button
            type="button"
            role="tab"
            aria-selected={activeWorkspace === 'helm'}
            className={`lg-switch-btn ${activeWorkspace === 'helm' ? 'active' : ''}`}
            onClick={() => setActiveWorkspace('helm')}
            title={`Helm Command (${modKey}1 / ${modKey}K)`}
          >
            <Compass size={12} />
            <span>Helm</span>
            {activeRunsCount > 0 && <span className="fd-pulse-dot" aria-label={`${activeRunsCount} running`} />}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeWorkspace === 'flow'}
            className={`lg-switch-btn ${activeWorkspace === 'flow' ? 'active' : ''}`}
            onClick={() => setActiveWorkspace('flow')}
            title={`Flow Deck (${modKey}2)`}
          >
            <Layers size={12} />
            <span>Flow Deck</span>
            {needsYouCount > 0 && <span className="lg-switch-count lg-tabular">{needsYouCount}</span>}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeWorkspace === 'build'}
            className={`lg-switch-btn ${activeWorkspace === 'build' ? 'active' : ''}`}
            onClick={() => setActiveWorkspace('build')}
            title={`Focus Workbench (${modKey}3)`}
          >
            <TerminalSquare size={12} />
            <span>Workbench</span>
          </button>
        </div>

        <div className="lg-glass-capsule">
          <button
            type="button"
            className={`lg-switch-btn ${stageRibbonOpen ? 'active' : ''}`}
            onClick={toggleStageRibbon}
            title={`Switch Stage Ribbon (${modKey}Tab)`}
            data-testid="topbar-stage-ribbon-btn"
          >
            <span className="topbar-status-label">Stages</span>
          </button>
          <button
            type="button"
            className={`lg-switch-btn ${dagDrawerOpen ? 'active' : ''}`}
            onClick={toggleDagDrawer}
            title="Inspect Campaign Live DAG Drawer"
            data-testid="topbar-dag-btn"
          >
            <Network size={12} />
            <span className="topbar-status-label">Inspect DAG</span>
          </button>
        </div>
      </div>

      <div className="topbar-right">
        {activeWorkspace === 'build' && (
          <div className="pane-toggle-group" role="group" aria-label="Build split views">
            <button
              type="button"
              className={`topbar-toggle ${buildInspectorOpen && buildInspectorTab === 'diff' ? 'active' : ''}`}
              onMouseEnter={() => prefetchChunk('diff', loadDiffPanel)}
              onClick={() => toggleBuildInspector('diff')}
              title={`Toggle Diff Inspector (${modKey}${shiftKey}D)`}
            >
              <GitCompare size={13} />
              <span>Diff</span>
              {dirtyCount > 0 && <span className="topbar-dot-amber" aria-hidden="true" />}
            </button>
            <button
              type="button"
              className={`topbar-toggle ${buildInspectorOpen && buildInspectorTab === 'editor' ? 'active' : ''}`}
              onMouseEnter={() => prefetchChunk('editor', loadFileEditorPanel)}
              onClick={() => toggleBuildInspector('editor')}
              title={`Toggle File Editor (${modKey}${shiftKey}E)`}
            >
              <FileCode2 size={13} />
              <span>Editor</span>
            </button>
            <button
              type="button"
              className={`topbar-toggle ${buildInspectorOpen && buildInspectorTab === 'war-room' ? 'active' : ''}`}
              onMouseEnter={() => prefetchChunk('war-room', loadBotHomeChatPanel)}
              onClick={() => toggleBuildInspector('war-room')}
              title="Toggle Build + War Room Split Pane"
            >
              <Users size={13} />
              <span>War Room</span>
            </button>
            <button
              type="button"
              className={`topbar-toggle ${terminalDockOpen ? 'active' : ''}`}
              onMouseEnter={() => prefetchChunk('terminal', loadVisibleTerminalPanel)}
              onClick={toggleTerminalDock}
              title={`Toggle Terminal Dock (${modKey}\`)`}
            >
              <TerminalSquare size={13} />
              <span>Terminal</span>
            </button>
          </div>
        )}

        <div
          className={`bridge-pill bridge-${statusTone}`}
          title={
            health
              ? `Copilot 1.0.129 · Daemon v${health.version} · PID ${health.pid} · ${health.endpoint}`
              : `Copilot 1.0.129 · Daemon: ${bridgeStatus}`
          }
          aria-label={`Daemon ${bridgeStatus}`}
        >
          <span className="bridge-dot" />
          <span className="mono topbar-status-label lg-tabular">
            {statusTone === 'connected' ? 'Copilot 1.0.129' : bridgeStatus}
          </span>
        </div>

        <button
          type="button"
          className="icon-btn"
          onClick={toggleTheme}
          title={theme === 'dark' ? 'Switch to Light theme' : 'Switch to Dark theme'}
          aria-label="Toggle theme"
          data-testid="topbar-theme-btn"
        >
          {theme === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
        </button>

        <button
          type="button"
          className="icon-btn"
          onClick={() => openSettings('project')}
          title={`Settings & Copilot Sessions (${modKey},)`}
          aria-label="Open settings"
          data-testid="topbar-settings-btn"
        >
          <Settings size={14} />
        </button>
      </div>
    </header>
  )
}
