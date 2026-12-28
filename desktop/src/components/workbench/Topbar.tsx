import { useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import {
  ChevronDown,
  FileCode2,
  FolderGit2,
  FolderOpen,
  FolderPlus,
  GitBranch,
  GitCompare,
  PanelLeft,
  Search,
  TerminalSquare,
  Users,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import { Popover } from '../ui/Popover'
import { SANGUO_ASSETS } from './sanguoAssets'
import {
  loadBotHomeChatPanel,
  loadCommandPalette,
  loadDiffPanel,
  loadFileEditorPanel,
  loadVisibleTerminalPanel,
  prefetchChunk,
} from './lazyChunks'

const isMac = typeof navigator !== 'undefined' && navigator.userAgent.includes('Mac')
const modKey = isMac ? '⌘' : 'Ctrl+'
const shiftKey = isMac ? '⇧' : 'Shift+'

const WORKSPACE_LABELS: Record<string, string> = {
  home: 'Launch Home',
  mailbox: 'Email Mailbox',
  bots: 'Bot Studio',
  build: 'Live Chat',
  triage: 'Triage',
  fleet: 'Fleet',
  memory: 'Memory',
}

export function Topbar() {
  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const theme = useLayoutStore((s) => s.theme)
  const sidebarOpen = useLayoutStore((s) => s.sidebarOpen)
  const buildInspectorOpen = useLayoutStore((s) => s.buildInspectorOpen)
  const buildInspectorTab = useLayoutStore((s) => s.buildInspectorTab)
  const terminalDockOpen = useLayoutStore((s) => s.terminalDockOpen)
  const bridgeStatus = useLayoutStore((s) => s.bridgeStatus)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const toggleSanguoTheme = useLayoutStore((s) => s.toggleSanguoTheme)
  const toggleSidebar = useLayoutStore((s) => s.toggleSidebar)
  const toggleBuildInspector = useLayoutStore((s) => s.toggleBuildInspector)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const toggleTerminalDock = useLayoutStore((s) => s.toggleTerminalDock)
  const setCommandPaletteOpen = useLayoutStore((s) => s.setCommandPaletteOpen)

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

        <div className="brand-mark-group">
          <button
            type="button"
            className={`brand-icon-btn ${theme === 'sanguo' ? 'sanguo-active' : ''}`}
            onClick={toggleSanguoTheme}
            title={theme === 'sanguo' ? 'Orca Slim · 三国军机处' : 'Orca Slim'}
            aria-label="Orca Slim app icon"
            data-testid="brand-app-icon"
          >
            <img src={SANGUO_ASSETS.appIcon} alt="" className="brand-app-icon" />
          </button>
          <button
            type="button"
            className="brand-mark-btn"
            onClick={() => setActiveWorkspace('build')}
            title="Orca Slim — Build Workspace"
          >
            <span>Orca</span>
            {theme === 'sanguo' && <span className="sanguo-crest-pill">军机处</span>}
          </button>
        </div>

        {activeWorkspace !== 'build' && (
          <span className="topbar-crumb">
            <span className="topbar-crumb-sep">/</span>
            <span className="topbar-project">{WORKSPACE_LABELS[activeWorkspace]}</span>
          </span>
        )}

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
              <span className="muted-text">Open project…</span>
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

          {activeWorkspace === 'build' && dirtyCount > 0 && (
            <button
              type="button"
              className="badge badge-amber mono topbar-dirty-btn"
              title={`${dirtyCount} uncommitted changes — open Diff`}
              onClick={() => openBuildInspector('diff')}
            >
              {dirtyCount}
            </button>
          )}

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

      <div className="topbar-center">
        <button
          type="button"
          className="palette-trigger"
          onMouseEnter={() => prefetchChunk('palette', loadCommandPalette)}
          onClick={() => setCommandPaletteOpen(true)}
          title={`Command Palette (${modKey}K)`}
        >
          <Search size={12} />
          <span>Search or run command…</span>
          <kbd className="kbd">{isMac ? '⌘K' : 'Ctrl+K'}</kbd>
        </button>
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
              ? `Daemon connected · v${health.version} · PID ${health.pid} · ${health.endpoint}`
              : `Daemon: ${bridgeStatus}`
          }
          aria-label={`Daemon ${bridgeStatus}`}
        >
          <span className="bridge-dot" />
          {statusTone !== 'connected' && <span className="mono">{bridgeStatus}</span>}
        </div>
      </div>
    </header>
  )
}
