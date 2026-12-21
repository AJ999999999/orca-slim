import { useState } from 'react'
import {
  Archive,
  Bot,
  ChevronDown,
  ChevronRight,
  Copy,
  FolderGit2,
  FolderKanban,
  FolderOpen,
  FolderPlus,
  GitBranch,
  Plus,
  RefreshCw,
  Trash2,
} from 'lucide-react'
import { copyToClipboard, pathBasename, revealInExplorer } from '../../rpc'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'

export function Sidebar() {
  const {
    projects,
    worktrees,
    activeProjectId,
    activeWorktreeId,
    gitSummaries,
    loading,
    refresh,
    selectProject,
    selectWorktree,
    pickAndRegisterProject,
    deleteProject,
    archiveWorktree,
    removeWorktree,
  } = useWorkspaceStore()

  const setWorktreeDialogMode = useLayoutStore((s) => s.setWorktreeDialogMode)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const openFleet = useLayoutStore((s) => s.openFleet)
  const requestConfirm = useLayoutStore((s) => s.requestConfirm)

  const activeBotsCount = useAmbientStore((s) => s.activeBotsCount)
  const readyBotGatesCount = useAmbientStore((s) => s.readyBotGatesCount)

  const [projectsOpen, setProjectsOpen] = useState(true)
  const [worktreesOpen, setWorktreesOpen] = useState(true)

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null

  return (
    <aside className="wb-sidebar" data-testid="workbench-sidebar">
      <div className="sidebar-section">
        <div className="section-title">
          <button
            type="button"
            className="section-toggle"
            onClick={() => setProjectsOpen((v) => !v)}
            aria-expanded={projectsOpen}
          >
            {projectsOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
            <span>Projects</span>
            <span className="sidebar-count">{projects.length}</span>
          </button>
          <div className="row-tight">
            <button
              type="button"
              className="icon-btn"
              style={{ width: 20, height: 20 }}
              title="Refresh workspace"
              aria-label="Refresh workspace"
              onClick={() => void refresh()}
              disabled={loading}
            >
              <RefreshCw size={12} className={loading ? 'spin' : ''} />
            </button>
            <button
              type="button"
              className="icon-btn"
              style={{ width: 20, height: 20 }}
              title="Open Project Folder"
              aria-label="Open project folder"
              onClick={() => void pickAndRegisterProject()}
            >
              <Plus size={13} />
            </button>
          </div>
        </div>

        {projectsOpen && (
          <div className="sidebar-list">
            {projects.map((p) => (
              <div
                key={p.id}
                className={`worktree-row ${p.id === activeProjectId ? 'active' : ''}`}
                data-current={p.id === activeProjectId ? 'true' : undefined}
              >
                <button
                  type="button"
                  className="worktree-select-btn"
                  onClick={() => void selectProject(p.id)}
                  title={p.root_path}
                >
                  <span className="list-item-main">
                    <FolderGit2 size={13} className="muted-icon" />
                    <span className="truncate">{p.name}</span>
                  </span>
                </button>
                <div className="worktree-actions">
                  <button
                    type="button"
                    className="icon-btn"
                    title="Reveal in Explorer"
                    aria-label="Reveal in explorer"
                    onClick={() => void revealInExplorer(p.root_path)}
                  >
                    <FolderOpen size={12} />
                  </button>
                  <button
                    type="button"
                    className="icon-btn danger"
                    title="Remove project"
                    aria-label="Remove project"
                    onClick={() =>
                      requestConfirm({
                        title: `Remove project "${p.name}"?`,
                        description:
                          'This unregisters the project from Orca Slim. Files on disk will not be deleted.',
                        confirmLabel: 'Remove',
                        destructive: true,
                        onConfirm: () => deleteProject(p.id),
                      })
                    }
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
              </div>
            ))}
            {projects.length === 0 && (
              <div className="sidebar-empty-card">
                <span>No projects registered yet.</span>
                <button type="button" className="primary" onClick={() => void pickAndRegisterProject()}>
                  <FolderOpen size={13} /> Open Project Folder
                </button>
              </div>
            )}
          </div>
        )}
      </div>

      <div className="sidebar-section sidebar-section-grow">
        <div className="section-title">
          <button
            type="button"
            className="section-toggle"
            onClick={() => setWorktreesOpen((v) => !v)}
            aria-expanded={worktreesOpen}
          >
            {worktreesOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
            <span>Worktrees</span>
            <span className="sidebar-count">{worktrees.length}</span>
          </button>
          {activeProjectId && (
            <div className="row-tight">
              <button
                type="button"
                className="icon-btn"
                style={{ width: 20, height: 20 }}
                title="New Git Worktree"
                aria-label="New git worktree"
                onClick={() => setWorktreeDialogMode('worktree')}
              >
                <GitBranch size={12} />
              </button>
              <button
                type="button"
                className="icon-btn"
                style={{ width: 20, height: 20 }}
                title="New TaskFolder"
                aria-label="New task folder"
                onClick={() => setWorktreeDialogMode('task_folder')}
              >
                <FolderPlus size={12} />
              </button>
            </div>
          )}
        </div>

        {worktreesOpen && (
          <div className="sidebar-list">
            {worktrees.map((w) => {
              const summary = gitSummaries[w.id]
              const label = w.branch || pathBasename(w.path) || w.id
              const isActive = w.id === activeWorktreeId
              const isTaskFolder = w.kind === 'task_folder'
              const isRootCheckout = activeProject?.root_path === w.path
              return (
                <div
                  key={w.id}
                  className={`worktree-row ${isActive ? 'active' : ''}`}
                  data-current={isActive ? 'true' : undefined}
                >
                  <button
                    type="button"
                    className="worktree-select-btn"
                    onClick={() => selectWorktree(w.id)}
                    title={w.path}
                  >
                    <span className="list-item-main">
                      {isTaskFolder ? (
                        <FolderKanban size={13} className="accent-icon" />
                      ) : (
                        <GitBranch size={13} className="muted-icon" />
                      )}
                      <span className={`truncate ${w.archived_at ? 'archived-text' : ''}`}>
                        {label}
                      </span>
                    </span>
                    <span className="worktree-badges">
                      {summary && summary.dirtyCount > 0 && (
                        <span
                          className="badge badge-amber mono"
                          title={`${summary.dirtyCount} uncommitted changes — click to view Diff`}
                          onClick={(e) => {
                            e.stopPropagation()
                            selectWorktree(w.id)
                            openBuildInspector('diff')
                          }}
                        >
                          {summary.dirtyCount}
                        </span>
                      )}
                      {summary && (summary.ahead > 0 || summary.behind > 0) && (
                        <span className="badge badge-muted mono">
                          {summary.ahead > 0 ? `+${summary.ahead}` : ''}
                          {summary.behind > 0 ? `-${summary.behind}` : ''}
                        </span>
                      )}
                      {w.archived_at && <span className="badge badge-muted">arc</span>}
                    </span>
                  </button>
                  <div className="worktree-actions">
                    <button
                      type="button"
                      className="icon-btn"
                      title="Reveal in Explorer"
                      onClick={() => void revealInExplorer(w.path)}
                    >
                      <FolderOpen size={12} />
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      title="Copy path"
                      onClick={() => void copyToClipboard(w.path)}
                    >
                      <Copy size={12} />
                    </button>
                    {!w.archived_at && !isRootCheckout && (
                      <button
                        type="button"
                        className="icon-btn"
                        title="Archive worktree"
                        onClick={() =>
                          requestConfirm({
                            title: `Archive worktree "${label}"?`,
                            description: 'Archived worktrees stay on disk and are tucked out of active defaults.',
                            confirmLabel: 'Archive',
                            onConfirm: () => archiveWorktree(w.id),
                          })
                        }
                      >
                        <Archive size={12} />
                      </button>
                    )}
                    {!isRootCheckout && (
                      <button
                        type="button"
                        className="icon-btn danger"
                        title="Remove worktree"
                        onClick={() =>
                          requestConfirm({
                            title: `Remove worktree "${label}"?`,
                            description:
                              'Removes the git worktree registration and checkout. Uncommitted changes will block removal.',
                            confirmLabel: 'Remove',
                            destructive: true,
                            onConfirm: () => removeWorktree(w.id, false),
                          })
                        }
                      >
                        <Trash2 size={12} />
                      </button>
                    )}
                  </div>
                </div>
              )
            })}
            {activeProjectId && worktrees.length === 0 && (
              <div className="empty-hint">No worktrees in this project.</div>
            )}
          </div>
        )}
      </div>

      {/* Minimal quiet Fleet Pulse footer (zero eager 5-RPC storm) */}
      {(activeBotsCount > 0 || readyBotGatesCount > 0) && (
        <div className="sidebar-fleet-pulse">
          <button
            type="button"
            className="sidebar-pulse-btn"
            onClick={() => openFleet('overview', 'bots')}
            title="Open Fleet Workspace (Ctrl+3)"
          >
            <span className="bot-status-dot busy" />
            <Bot size={12} className="muted-icon" />
            <span className="truncate" style={{ flex: 1 }}>
              {activeBotsCount > 0
                ? `${activeBotsCount} bot${activeBotsCount === 1 ? '' : 's'} active`
                : 'Standing Fleet'}
            </span>
            {readyBotGatesCount > 0 && (
              <span className="badge badge-amber mono">{readyBotGatesCount} ready</span>
            )}
          </button>
        </div>
      )}
    </aside>
  )
}
