import { useState } from 'react'
import {
  Archive,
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
import { useWorkspaceStore } from '../../stores/workspaceStore'
import { BotStatusStrip } from '../bots/BotStatusStrip'
import {
  copyToClipboard,
  joinPath,
  pathBasename,
  pathParent,
  pickDirectory,
  revealInExplorer,
  type TaskFolderMemberInput,
} from '../../rpc'

type FormMode = 'none' | 'worktree' | 'task_folder'

function sanitizeBranchDir(branch: string): string {
  return branch
    .trim()
    .replace(/[^a-zA-Z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '')
}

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
    createWorktree,
    createTaskFolder,
    archiveWorktree,
    removeWorktree,
  } = useWorkspaceStore()

  const [formMode, setFormMode] = useState<FormMode>('none')
  const [projectsOpen, setProjectsOpen] = useState(true)
  const [worktreesOpen, setWorktreesOpen] = useState(true)

  // Worktree form (auto-computes checkout path from branch name; browse button overrides)
  const [wtBranch, setWtBranch] = useState('')
  const [wtPath, setWtPath] = useState('')
  const [wtPathManual, setWtPathManual] = useState(false)
  const [wtBaseRef, setWtBaseRef] = useState('')

  // TaskFolder form
  const [tfName, setTfName] = useState('')
  const [tfRoot, setTfRoot] = useState('')
  const [tfRootManual, setTfRootManual] = useState(false)
  const [tfMemberName, setTfMemberName] = useState('')
  const [tfMemberSource, setTfMemberSource] = useState('')
  const [tfMemberRel, setTfMemberRel] = useState('')
  const [tfMemberBranch, setTfMemberBranch] = useState('')
  const [tfMemberIsGit, setTfMemberIsGit] = useState(true)

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null

  const defaultWorktreePath = (branch: string): string => {
    if (!activeProject || !branch.trim()) return ''
    const slug = sanitizeBranchDir(branch)
    if (!slug) return ''
    const parent = pathParent(activeProject.root_path)
    const repoDir = pathBasename(activeProject.root_path)
    return joinPath(parent, `${repoDir}-worktrees`, slug)
  }

  const defaultTaskFolderRoot = (name: string): string => {
    if (!activeProject || !name.trim()) return ''
    const slug = sanitizeBranchDir(name)
    if (!slug) return ''
    const parent = pathParent(activeProject.root_path)
    return joinPath(parent, 'orca-tasks', slug)
  }

  const handleBranchChange = (next: string) => {
    setWtBranch(next)
    if (!wtPathManual) {
      setWtPath(defaultWorktreePath(next))
    }
  }

  const handleTaskNameChange = (next: string) => {
    setTfName(next)
    if (!tfRootManual) {
      setTfRoot(defaultTaskFolderRoot(next))
    }
  }

  const handleBrowseWorktreePath = async () => {
    const base = activeProject ? pathParent(activeProject.root_path) : undefined
    const picked = await pickDirectory({ title: 'Select Worktree Checkout Directory', defaultPath: base })
    if (!picked) return
    const slug = sanitizeBranchDir(wtBranch)
    setWtPath(slug ? joinPath(picked, slug) : picked)
    setWtPathManual(true)
  }

  const handleBrowseTaskRoot = async () => {
    const base = activeProject ? pathParent(activeProject.root_path) : undefined
    const picked = await pickDirectory({ title: 'Select TaskFolder Root Directory', defaultPath: base })
    if (!picked) return
    setTfRoot(picked)
    setTfRootManual(true)
  }

  const handleBrowseMemberSource = async () => {
    const base = activeProject ? pathParent(activeProject.root_path) : undefined
    const picked = await pickDirectory({ title: 'Select Member Repository Folder', defaultPath: base })
    if (!picked) return
    setTfMemberSource(picked)
    if (!tfMemberName.trim()) setTfMemberName(pathBasename(picked))
    if (!tfMemberRel.trim()) setTfMemberRel(pathBasename(picked))
  }

  const handleCreateWorktree = async () => {
    const resolvedPath = wtPath.trim() || defaultWorktreePath(wtBranch)
    if (!activeProjectId || !wtBranch.trim() || !resolvedPath) return
    try {
      await createWorktree(activeProjectId, wtBranch.trim(), resolvedPath, wtBaseRef.trim() || undefined)
      setWtBranch('')
      setWtPath('')
      setWtPathManual(false)
      setWtBaseRef('')
      setFormMode('none')
    } catch {
      // Error surfaced in store banner.
    }
  }

  const handleCreateTaskFolder = async () => {
    const resolvedRoot = tfRoot.trim() || defaultTaskFolderRoot(tfName)
    if (!activeProjectId || !tfName.trim() || !resolvedRoot) return
    const sourcePath = tfMemberSource.trim() || activeProject?.root_path || ''
    if (!sourcePath) return
    const member: TaskFolderMemberInput = {
      name: tfMemberName.trim() || pathBasename(sourcePath) || activeProject?.name || 'primary',
      source_path: sourcePath,
      relative_path: tfMemberRel.trim() || tfMemberName.trim() || pathBasename(sourcePath) || 'repo',
      is_git: tfMemberIsGit,
      branch: tfMemberIsGit ? tfMemberBranch.trim() || `task/${sanitizeBranchDir(tfName)}` : null,
    }
    try {
      await createTaskFolder(activeProjectId, tfName.trim(), resolvedRoot, [member])
      setTfName('')
      setTfRoot('')
      setTfRootManual(false)
      setTfMemberName('')
      setTfMemberSource('')
      setTfMemberRel('')
      setTfMemberBranch('')
      setFormMode('none')
    } catch {
      // Error surfaced in store banner.
    }
  }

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
                    className="icon-btn"
                    title="Reveal in Explorer"
                    aria-label="Reveal in explorer"
                    onClick={() => void revealInExplorer(p.root_path)}
                  >
                    <FolderOpen size={12} />
                  </button>
                  <button
                    className="icon-btn danger"
                    title="Remove project"
                    aria-label="Remove project"
                    onClick={() => {
                      if (window.confirm(`Remove project "${p.name}" from Orca? (Files on disk will not be deleted.)`)) {
                        void deleteProject(p.id)
                      }
                    }}
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
              </div>
            ))}
            {projects.length === 0 && (
              <div className="sidebar-empty-card">
                <span>No projects registered yet.</span>
                <button className="primary" onClick={() => void pickAndRegisterProject()}>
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
                className={`icon-btn ${formMode === 'worktree' ? 'active' : ''}`}
                style={{ width: 20, height: 20 }}
                title="New Git Worktree"
                aria-label="New git worktree"
                onClick={() => {
                  setWorktreesOpen(true)
                  setFormMode(formMode === 'worktree' ? 'none' : 'worktree')
                }}
              >
                <GitBranch size={12} />
              </button>
              <button
                className={`icon-btn ${formMode === 'task_folder' ? 'active' : ''}`}
                style={{ width: 20, height: 20 }}
                title="New TaskFolder"
                aria-label="New task folder"
                onClick={() => {
                  setWorktreesOpen(true)
                  setFormMode(formMode === 'task_folder' ? 'none' : 'task_folder')
                }}
              >
                <FolderPlus size={12} />
              </button>
            </div>
          )}
        </div>

        {worktreesOpen && (
          <>

        {formMode === 'worktree' && activeProjectId && (
          <div className="inline-form">
            <input
              placeholder="Branch name (e.g. feat/auth)"
              value={wtBranch}
              onChange={(e) => handleBranchChange(e.target.value)}
            />
            <div className="row-tight">
              <input
                style={{ flex: 1, minWidth: 0 }}
                placeholder="Checkout folder (auto-filled)"
                value={wtPath}
                onChange={(e) => {
                  setWtPath(e.target.value)
                  setWtPathManual(true)
                }}
              />
              <button
                className="secondary"
                type="button"
                title="Browse folder..."
                onClick={() => void handleBrowseWorktreePath()}
              >
                <FolderOpen size={12} />
              </button>
            </div>
            <input
              placeholder="Base ref (optional, e.g. main)"
              value={wtBaseRef}
              onChange={(e) => setWtBaseRef(e.target.value)}
            />
            <div className="row-end">
              <button className="secondary" onClick={() => setFormMode('none')}>
                Cancel
              </button>
              <button
                className="primary"
                disabled={!wtBranch.trim() || !(wtPath.trim() || defaultWorktreePath(wtBranch))}
                onClick={() => void handleCreateWorktree()}
              >
                + Worktree
              </button>
            </div>
          </div>
        )}

        {formMode === 'task_folder' && activeProjectId && (
          <div className="inline-form">
            <input
              placeholder="TaskFolder name"
              value={tfName}
              onChange={(e) => handleTaskNameChange(e.target.value)}
            />
            <div className="row-tight">
              <input
                style={{ flex: 1, minWidth: 0 }}
                placeholder="Task root folder (auto-filled)"
                value={tfRoot}
                onChange={(e) => {
                  setTfRoot(e.target.value)
                  setTfRootManual(true)
                }}
              />
              <button
                className="secondary"
                type="button"
                title="Browse task root..."
                onClick={() => void handleBrowseTaskRoot()}
              >
                <FolderOpen size={12} />
              </button>
            </div>
            <div className="row-tight">
              <input
                style={{ flex: 1, minWidth: 0 }}
                placeholder={`Member repo (default: ${activeProject?.name ?? 'active'})`}
                value={tfMemberSource}
                onChange={(e) => setTfMemberSource(e.target.value)}
              />
              <button
                className="secondary"
                type="button"
                title="Browse member repo..."
                onClick={() => void handleBrowseMemberSource()}
              >
                <FolderOpen size={12} />
              </button>
            </div>
            <input
              placeholder={`Relative subdir (default: ${tfMemberName || activeProject?.name || 'repo'})`}
              value={tfMemberRel}
              onChange={(e) => setTfMemberRel(e.target.value)}
            />
            <label className="checkbox-label">
              <input
                type="checkbox"
                checked={tfMemberIsGit}
                onChange={(e) => setTfMemberIsGit(e.target.checked)}
              />
              Materialize as Git worktree
            </label>
            {tfMemberIsGit && (
              <input
                placeholder="Member branch (optional)"
                value={tfMemberBranch}
                onChange={(e) => setTfMemberBranch(e.target.value)}
              />
            )}
            <div className="row-end">
              <button className="secondary" onClick={() => setFormMode('none')}>
                Cancel
              </button>
              <button
                className="primary"
                disabled={!tfName.trim() || !(tfRoot.trim() || defaultTaskFolderRoot(tfName))}
                onClick={() => void handleCreateTaskFolder()}
              >
                + TaskFolder
              </button>
            </div>
          </div>
        )}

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
                    <span className={`truncate ${w.archived_at ? 'archived-text' : ''}`}>{label}</span>
                  </span>
                  <span className="worktree-badges">
                    {summary && summary.dirtyCount > 0 && (
                      <span className="badge badge-amber" title={`${summary.dirtyCount} uncommitted changes`}>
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
                    className="icon-btn"
                    title="Reveal in Explorer"
                    onClick={() => void revealInExplorer(w.path)}
                  >
                    <FolderOpen size={12} />
                  </button>
                  <button
                    className="icon-btn"
                    title="Copy path"
                    onClick={() => void copyToClipboard(w.path)}
                  >
                    <Copy size={12} />
                  </button>
                  {!w.archived_at && !isRootCheckout && (
                    <button
                      className="icon-btn"
                      title="Archive worktree"
                      onClick={() => {
                        if (window.confirm(`Archive worktree "${label}"?`)) {
                          void archiveWorktree(w.id)
                        }
                      }}
                    >
                      <Archive size={12} />
                    </button>
                  )}
                  {!isRootCheckout && (
                    <button
                      className="icon-btn danger"
                      title="Remove worktree"
                      onClick={() => {
                        if (window.confirm(`Remove worktree "${label}"? Uncommitted changes may block removal.`)) {
                          void removeWorktree(w.id, false)
                        }
                      }}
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
          </>
        )}
      </div>

      <BotStatusStrip />
    </aside>
  )
}
