import { useEffect, useState } from 'react'
import { FolderOpen, FolderPlus, GitBranch, X } from 'lucide-react'
import {
  joinPath,
  pathBasename,
  pathParent,
  pickDirectory,
  type TaskFolderMemberInput,
} from '../../rpc'
import { useLayoutStore } from '../../stores/layoutStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'

function sanitizeBranchDir(branch: string): string {
  return branch
    .trim()
    .replace(/[^a-zA-Z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '')
}

export function WorktreeCreateDialog() {
  const mode = useLayoutStore((s) => s.worktreeDialogMode)
  const setMode = useLayoutStore((s) => s.setWorktreeDialogMode)

  const { projects, activeProjectId, createWorktree, createTaskFolder } = useWorkspaceStore()
  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null

  const [wtBranch, setWtBranch] = useState('')
  const [wtPath, setWtPath] = useState('')
  const [wtPathManual, setWtPathManual] = useState(false)
  const [wtBaseRef, setWtBaseRef] = useState('')

  const [tfName, setTfName] = useState('')
  const [tfRoot, setTfRoot] = useState('')
  const [tfRootManual, setTfRootManual] = useState(false)
  const [tfMemberName, setTfMemberName] = useState('')
  const [tfMemberSource, setTfMemberSource] = useState('')
  const [tfMemberRel, setTfMemberRel] = useState('')
  const [tfMemberBranch, setTfMemberBranch] = useState('')
  const [tfMemberIsGit, setTfMemberIsGit] = useState(true)
  const [submitting, setSubmitting] = useState(false)

  useEffect(() => {
    if (mode === 'none') return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        setMode('none')
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [mode, setMode])

  if (mode === 'none' || !activeProjectId) return null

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
    if (!wtPathManual) setWtPath(defaultWorktreePath(next))
  }

  const handleTaskNameChange = (next: string) => {
    setTfName(next)
    if (!tfRootManual) setTfRoot(defaultTaskFolderRoot(next))
  }

  const handleCreateWorktree = async () => {
    const resolvedPath = wtPath.trim() || defaultWorktreePath(wtBranch)
    if (!wtBranch.trim() || !resolvedPath) return
    setSubmitting(true)
    try {
      await createWorktree(activeProjectId, wtBranch.trim(), resolvedPath, wtBaseRef.trim() || undefined)
      setWtBranch('')
      setWtPath('')
      setWtPathManual(false)
      setWtBaseRef('')
      setMode('none')
    } catch {
      // Error surfaced in workspace banner.
    } finally {
      setSubmitting(false)
    }
  }

  const handleCreateTaskFolder = async () => {
    const resolvedRoot = tfRoot.trim() || defaultTaskFolderRoot(tfName)
    if (!tfName.trim() || !resolvedRoot) return
    const sourcePath = tfMemberSource.trim() || activeProject?.root_path || ''
    if (!sourcePath) return
    const member: TaskFolderMemberInput = {
      name: tfMemberName.trim() || pathBasename(sourcePath) || activeProject?.name || 'primary',
      source_path: sourcePath,
      relative_path: tfMemberRel.trim() || tfMemberName.trim() || pathBasename(sourcePath) || 'repo',
      is_git: tfMemberIsGit,
      branch: tfMemberIsGit ? tfMemberBranch.trim() || `task/${sanitizeBranchDir(tfName)}` : null,
    }
    setSubmitting(true)
    try {
      await createTaskFolder(activeProjectId, tfName.trim(), resolvedRoot, [member])
      setTfName('')
      setTfRoot('')
      setTfRootManual(false)
      setTfMemberName('')
      setTfMemberSource('')
      setTfMemberRel('')
      setTfMemberBranch('')
      setMode('none')
    } catch {
      // Error surfaced in workspace banner.
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Create Worktree or TaskFolder"
      data-testid="worktree-create-dialog"
      onClick={() => setMode('none')}
    >
      <div className="acp-modal" onClick={(e) => e.stopPropagation()}>
        <div className="acp-modal-header">
          <div className="acp-modal-title">
            {mode === 'worktree' ? <GitBranch size={15} /> : <FolderPlus size={15} />}
            <span>{mode === 'worktree' ? 'New Git Worktree' : 'New TaskFolder'}</span>
            {activeProject && <span className="badge badge-muted">{activeProject.name}</span>}
          </div>
          <button type="button" className="icon-btn" onClick={() => setMode('none')} aria-label="Close">
            <X size={15} />
          </button>
        </div>

        <div className="acp-tabs">
          <button
            type="button"
            className={`acp-tab ${mode === 'worktree' ? 'active' : ''}`}
            onClick={() => setMode('worktree')}
          >
            Git Worktree
          </button>
          <button
            type="button"
            className={`acp-tab ${mode === 'task_folder' ? 'active' : ''}`}
            onClick={() => setMode('task_folder')}
          >
            Multi-Repo TaskFolder
          </button>
        </div>

        <div className="acp-modal-body">
          {mode === 'worktree' ? (
            <>
              <div className="acp-field">
                <label className="acp-field-label">Branch name</label>
                <input
                  className="acp-input"
                  autoFocus
                  placeholder="e.g. feat/auth-refresh"
                  value={wtBranch}
                  onChange={(e) => handleBranchChange(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') void handleCreateWorktree()
                  }}
                />
              </div>

              <div className="acp-field">
                <label className="acp-field-label">Checkout folder</label>
                <div className="row-tight">
                  <input
                    className="acp-input mono"
                    style={{ flex: 1, minWidth: 0 }}
                    placeholder="Auto-computed from branch"
                    value={wtPath}
                    onChange={(e) => {
                      setWtPath(e.target.value)
                      setWtPathManual(true)
                    }}
                  />
                  <button
                    type="button"
                    className="secondary"
                    title="Browse folder..."
                    onClick={async () => {
                      const base = activeProject ? pathParent(activeProject.root_path) : undefined
                      const picked = await pickDirectory({
                        title: 'Select Worktree Checkout Directory',
                        defaultPath: base,
                      })
                      if (!picked) return
                      const slug = sanitizeBranchDir(wtBranch)
                      setWtPath(slug ? joinPath(picked, slug) : picked)
                      setWtPathManual(true)
                    }}
                  >
                    <FolderOpen size={13} />
                  </button>
                </div>
              </div>

              <div className="acp-field">
                <label className="acp-field-label">Base ref (optional)</label>
                <input
                  className="acp-input mono"
                  placeholder="e.g. main"
                  value={wtBaseRef}
                  onChange={(e) => setWtBaseRef(e.target.value)}
                />
              </div>
            </>
          ) : (
            <>
              <div className="acp-field">
                <label className="acp-field-label">TaskFolder name</label>
                <input
                  className="acp-input"
                  autoFocus
                  placeholder="e.g. checkout-migration"
                  value={tfName}
                  onChange={(e) => handleTaskNameChange(e.target.value)}
                />
              </div>

              <div className="acp-field">
                <label className="acp-field-label">Task root folder</label>
                <div className="row-tight">
                  <input
                    className="acp-input mono"
                    style={{ flex: 1, minWidth: 0 }}
                    placeholder="Auto-computed"
                    value={tfRoot}
                    onChange={(e) => {
                      setTfRoot(e.target.value)
                      setTfRootManual(true)
                    }}
                  />
                  <button
                    type="button"
                    className="secondary"
                    onClick={async () => {
                      const base = activeProject ? pathParent(activeProject.root_path) : undefined
                      const picked = await pickDirectory({
                        title: 'Select TaskFolder Root Directory',
                        defaultPath: base,
                      })
                      if (!picked) return
                      setTfRoot(picked)
                      setTfRootManual(true)
                    }}
                  >
                    <FolderOpen size={13} />
                  </button>
                </div>
              </div>

              <div className="acp-field">
                <label className="acp-field-label">Primary member repository</label>
                <div className="row-tight">
                  <input
                    className="acp-input mono"
                    style={{ flex: 1, minWidth: 0 }}
                    placeholder={activeProject?.root_path ?? 'Select repository'}
                    value={tfMemberSource}
                    onChange={(e) => setTfMemberSource(e.target.value)}
                  />
                  <button
                    type="button"
                    className="secondary"
                    onClick={async () => {
                      const base = activeProject ? pathParent(activeProject.root_path) : undefined
                      const picked = await pickDirectory({
                        title: 'Select Member Repository Folder',
                        defaultPath: base,
                      })
                      if (!picked) return
                      setTfMemberSource(picked)
                      if (!tfMemberName.trim()) setTfMemberName(pathBasename(picked))
                      if (!tfMemberRel.trim()) setTfMemberRel(pathBasename(picked))
                    }}
                  >
                    <FolderOpen size={13} />
                  </button>
                </div>
              </div>

              <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 'var(--space-2)' }}>
                <div className="acp-field">
                  <label className="acp-field-label">Relative subdir</label>
                  <input
                    className="acp-input mono"
                    placeholder={tfMemberName || activeProject?.name || 'repo'}
                    value={tfMemberRel}
                    onChange={(e) => setTfMemberRel(e.target.value)}
                  />
                </div>
                {tfMemberIsGit && (
                  <div className="acp-field">
                    <label className="acp-field-label">Member branch</label>
                    <input
                      className="acp-input mono"
                      placeholder="Auto task/<name>"
                      value={tfMemberBranch}
                      onChange={(e) => setTfMemberBranch(e.target.value)}
                    />
                  </div>
                )}
              </div>

              <label className="checkbox-label">
                <input
                  type="checkbox"
                  checked={tfMemberIsGit}
                  onChange={(e) => setTfMemberIsGit(e.target.checked)}
                />
                Materialize as Git worktree
              </label>
            </>
          )}
        </div>

        <div className="acp-modal-footer">
          <button type="button" className="acp-btn acp-btn-ghost" onClick={() => setMode('none')}>
            Cancel
          </button>
          {mode === 'worktree' ? (
            <button
              type="button"
              className="acp-btn acp-btn-primary"
              disabled={submitting || !wtBranch.trim() || !(wtPath.trim() || defaultWorktreePath(wtBranch))}
              onClick={() => void handleCreateWorktree()}
            >
              {submitting ? 'Creating…' : 'Create Worktree'}
            </button>
          ) : (
            <button
              type="button"
              className="acp-btn acp-btn-primary"
              disabled={submitting || !tfName.trim() || !(tfRoot.trim() || defaultTaskFolderRoot(tfName))}
              onClick={() => void handleCreateTaskFolder()}
            >
              {submitting ? 'Creating…' : 'Create TaskFolder'}
            </button>
          )}
        </div>
      </div>
    </div>
  )
}
