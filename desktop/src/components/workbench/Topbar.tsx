import { useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import {
  ChevronDown,
  Compass,
  FileCode2,
  FolderGit2,
  FolderOpen,
  FolderPlus,
  GitBranch,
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
import { Popover } from '../ui/Popover'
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

  const {
    health,
    projects,
    worktrees,
    activeProjectId,
    activeWorktreeId,
    gitSummaries,
    selectProject,
    selectWorktree,
    pickAndRegisterProject,
  } = useWorkspaceStore(
    useShallow((s) => ({
      health: s.health,
      projects: s.projects,
      worktrees: s.worktrees,
      activeProjectId: s.activeProjectId,
      activeWorktreeId: s.activeWorktreeId,
      gitSummaries: s.gitSummaries,
      selectProject: s.selectProject,
      selectWorktree: s.selectWorktree,
      pickAndRegisterProject: s.pickAndRegisterProject,
    })),
  )

  const [switcherOpen, setSwitcherOpen] = useState(false)

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null
  const activeWorktree = worktrees.find((w) => w.id === activeWorktreeId) ?? null
  const activeGitSummary = activeWorktreeId ? gitSummaries[activeWorktreeId] : undefined
  const dirtyCount = activeGitSummary?.dirtyCount ?? 0

  const statusTone =
    bridgeStatus === 'connected'
      ? 'connected'
      : bridgeStatus === 'reconnecting'
        ? 'reconnecting'
        : 'disconnected'

  const branchLabel = activeWorktree
    ? activeWorktree.branch || activeWorktree.path.split(/[\\/]/).pop() || activeWorktree.id
    : null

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

        <div className="topbar-switcher-wrap">
          <button
            type="button"
            className={`topbar-context-pill ${switcherOpen ? 'active' : ''}`}
            onClick={() => setSwitcherOpen((v) => !v)}
            title={activeWorktree?.path || activeProject?.root_path || 'Switch project or worktree'}
          >
            {activeProject ? (
              <>
                <span className="topbar-project">{activeProject.name}</span>
                {activeWorkspace === 'build' && branchLabel && (
                  <>
                    <span className="topbar-crumb-sep">/</span>
                    <span className="topbar-branch mono">{branchLabel}</span>
                  </>
                )}
              </>
            ) : (
              <span className="muted-text">Projects…</span>
            )}
            <ChevronDown size={11} className="muted-icon" />
          </button>

          <button
            type="button"
            className="topbar-toggle topbar-add-project-btn"
            onClick={() => void pickAndRegisterProject()}
            title={`Add Project Folder (${modKey}O)`}
            aria-label="Add project folder"
            data-testid="topbar-add-project"
          >
            <FolderPlus size={13} />
            <span className="topbar-add-project-label">Add Project</span>
          </button>

          <Popover
            open={switcherOpen}
            onClose={() => setSwitcherOpen(false)}
            align="left"
            side="bottom"
            width={290}
          >
            <div className="switcher-section">
              <div className="switcher-label">Projects</div>
              {projects.length === 0 ? (
                <div className="muted-xs" style={{ padding: 'var(--space-1) var(--space-1-5)' }}>
                  No projects yet.
                </div>
              ) : (
                projects.map((p) => (
                  <button
                    key={p.id}
                    type="button"
                    className={`switcher-row ${p.id === activeProjectId ? 'active' : ''}`}
                    onClick={() => {
                      void selectProject(p.id)
                      setSwitcherOpen(false)
                    }}
                  >
                    <FolderGit2 size={12} className="muted-icon" />
                    <span className="truncate">{p.name}</span>
                  </button>
                ))
              )}
            </div>

            {worktrees.length > 0 && (
              <div className="switcher-section">
                <div className="switcher-label">Worktrees</div>
                {worktrees.map((w) => {
                  const label = w.branch || w.path.split(/[\\/]/).pop() || w.id
                  const sum = gitSummaries[w.id]
                  return (
                    <button
                      key={w.id}
                      type="button"
                      className={`switcher-row ${w.id === activeWorktreeId ? 'active' : ''}`}
                      onClick={() => {
                        selectWorktree(w.id)
                        setSwitcherOpen(false)
                      }}
                    >
                      <GitBranch size={12} className="muted-icon" />
                      <span className="truncate mono" style={{ flex: 1 }}>
                        {label}
                      </span>
                      {sum && sum.dirtyCount > 0 && (
                        <span className="badge badge-amber mono">{sum.dirtyCount}</span>
                      )}
                    </button>
                  )
                })}
              </div>
            )}

            <div className="switcher-footer">
              <button
                type="button"
                className="switcher-row"
                onClick={() => {
                  setSwitcherOpen(false)
                  void pickAndRegisterProject()
                }}
              >
                <FolderOpen size={12} className="muted-icon" />
                <span>Open Project Folder…</span>
              </button>
            </div>
          </Popover>
        </div>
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
