import { useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import {
  Archive,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Eye,
  EyeOff,
  FolderGit2,
  FolderKanban,
  FolderOpen,
  FolderPlus,
  GitBranch,
  MessagesSquare,
  Pencil,
  Plus,
  RefreshCw,
  Repeat,
  Trash2,
  X,
} from 'lucide-react'
import { copyToClipboard, pathBasename, revealInExplorer } from '../../rpc'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useSessionStore } from '../../stores/sessionStore'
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
  } = useWorkspaceStore(
    useShallow((s) => ({
      projects: s.projects,
      worktrees: s.worktrees,
      activeProjectId: s.activeProjectId,
      activeWorktreeId: s.activeWorktreeId,
      gitSummaries: s.gitSummaries,
      loading: s.loading,
      refresh: s.refresh,
      selectProject: s.selectProject,
      selectWorktree: s.selectWorktree,
      pickAndRegisterProject: s.pickAndRegisterProject,
      deleteProject: s.deleteProject,
      archiveWorktree: s.archiveWorktree,
      removeWorktree: s.removeWorktree,
    })),
  )

  const setWorktreeDialogMode = useLayoutStore((s) => s.setWorktreeDialogMode)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const setSessionsModalOpen = useLayoutStore((s) => s.setSessionsModalOpen)
  const requestConfirm = useLayoutStore((s) => s.requestConfirm)

  const sessions = useSessionStore((s) => s.sessions)
  const activeSessionId = useSessionStore((s) => s.activeSessionId)
  const selectSession = useSessionStore((s) => s.selectSession)
  const updateSessionMeta = useSessionStore((s) => s.updateSessionMeta)
  const setSessionHidden = useSessionStore((s) => s.setSessionHidden)
  const deleteSession = useSessionStore((s) => s.deleteSession)
  const openProjectMainSession = useSessionStore((s) => s.openProjectMainSession)

  const activeBotsCount = useAmbientStore((s) => s.activeBotsCount)
  const readyBotGatesCount = useAmbientStore((s) => s.readyBotGatesCount)

  const [projectsOpen, setProjectsOpen] = useState(true)
  const [worktreesOpen, setWorktreesOpen] = useState(true)
  const [showArchivedWorktrees, setShowArchivedWorktrees] = useState(false)
  const [sessionsOpen, setSessionsOpen] = useState(true)
  const [showHiddenSessions, setShowHiddenSessions] = useState(false)
  const [renamingSessionId, setRenamingSessionId] = useState<string | null>(null)
  const [renameDraft, setRenameDraft] = useState('')

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null
  const activeWorktrees = worktrees.filter((w) => !w.archived_at)
  const archivedWorktrees = worktrees.filter((w) => Boolean(w.archived_at))
  const orderedSessions = [...sessions].sort((a, b) => {
    if (Boolean(a.is_project_main) !== Boolean(b.is_project_main)) {
      return a.is_project_main ? -1 : 1
    }
    return 0
  })
  const isTuckedSession = (s: (typeof sessions)[number]) =>
    Boolean(s.hidden) || (s.status === 'closed' && !s.is_project_main)
  const visibleSessions = orderedSessions.filter((s) => !isTuckedSession(s))
  const tuckedSessions = orderedSessions.filter(isTuckedSession)
  const hasVisibleMainSession = visibleSessions.some((s) => Boolean(s.is_project_main))

  const confirmDeleteSession = (s: (typeof sessions)[number]) => {
    const label = s.title || s.native_session_id?.slice(0, 8) || s.agent_kind
    const diskNote = s.native_session_id
      ? ` This also permanently deletes ~/.copilot/session-state/${s.native_session_id} from disk.`
      : ''
    requestConfirm({
      title: `Delete session "${label}"?`,
      description: `Removes the session record and its history from Orca Slim.${diskNote}`,
      confirmLabel: 'Delete permanently',
      destructive: true,
      onConfirm: () =>
        void deleteSession({
          sessionId: s.id,
          nativeSessionId: s.native_session_id,
          deleteNativeFolder: true,
        }),
    })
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

      <div className="sidebar-section">
        <div className="section-title">
          <button
            type="button"
            className="section-toggle"
            onClick={() => setWorktreesOpen((v) => !v)}
            aria-expanded={worktreesOpen}
          >
            {worktreesOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
            <span>Worktrees</span>
            <span className="sidebar-count">{activeWorktrees.length}</span>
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
            {(showArchivedWorktrees ? worktrees : activeWorktrees).map((w) => {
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
            {activeProjectId && activeWorktrees.length === 0 && archivedWorktrees.length === 0 && (
              <div className="empty-hint">No worktrees in this project.</div>
            )}
            {archivedWorktrees.length > 0 && (
              <button
                type="button"
                className="sidebar-pulse-btn"
                onClick={() => setShowArchivedWorktrees((v) => !v)}
                data-testid="sidebar-archived-worktrees-toggle"
              >
                <Archive size={11} className="muted-icon" />
                <span className="muted-xs">
                  {showArchivedWorktrees
                    ? `Hide archived (${archivedWorktrees.length})`
                    : `Archived (${archivedWorktrees.length})`}
                </span>
              </button>
            )}
          </div>
        )}
      </div>

      {/* Copilot Sessions for current worktree + quick jump to All Copilot Sessions catalog */}
      <div className="sidebar-section sidebar-section-grow">
        <div className="section-title">
          <button
            type="button"
            className="section-toggle"
            onClick={() => setSessionsOpen((v) => !v)}
            aria-expanded={sessionsOpen}
          >
            {sessionsOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
            <span>Sessions</span>
            <span className="sidebar-count">{visibleSessions.length}</span>
          </button>
          <div className="row-tight">
            {activeProjectId && !hasVisibleMainSession && (
              <button
                type="button"
                className="acp-btn acp-btn-ghost acp-btn-xs"
                title="Open or start this project's persistent Main Loop session"
                data-testid="sidebar-main-loop-btn"
                onClick={() =>
                  void openProjectMainSession(activeProjectId).then((res) => {
                    if (res && res.worktreeId !== activeWorktreeId) {
                      selectWorktree(res.worktreeId)
                    }
                  })
                }
              >
                <Repeat size={11} />
                <span>Main</span>
              </button>
            )}
            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
              title="View, search, rename, hide & delete all Copilot sessions across workspaces and CLI"
              data-testid="sidebar-all-sessions-btn"
              onClick={() => setSessionsModalOpen(true)}
            >
              <MessagesSquare size={11} />
              <span>All</span>
            </button>
          </div>
        </div>

        {sessionsOpen && (
          <div className="sidebar-list">
            {(showHiddenSessions ? orderedSessions : visibleSessions).map((s) => {
              const isActive = s.id === activeSessionId
              const isRenaming = renamingSessionId === s.id
              const displayName =
                s.title || s.native_session_id?.slice(0, 8) || s.agent_kind
              const labels = s.labels ?? []
              return (
                <div
                  key={s.id}
                  className={`worktree-row ${isActive ? 'active' : ''}`}
                  data-current={isActive ? 'true' : undefined}
                >
                  {isRenaming ? (
                    <div className="row-tight" style={{ flex: 1, padding: 'var(--space-0-5) var(--space-1)', gap: 'var(--space-1)' }}>
                      <input
                        className="acp-select"
                        style={{ flex: 1, minWidth: 0 }}
                        value={renameDraft}
                        autoFocus
                        placeholder="Session name…"
                        onChange={(e) => setRenameDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter') {
                            e.preventDefault()
                            void updateSessionMeta({
                              sessionId: s.id,
                              nativeSessionId: s.native_session_id,
                              title: renameDraft,
                            }).then(() => setRenamingSessionId(null))
                          } else if (e.key === 'Escape') {
                            setRenamingSessionId(null)
                          }
                        }}
                      />
                      <button
                        type="button"
                        className="icon-btn"
                        title="Save name"
                        onClick={() =>
                          void updateSessionMeta({
                            sessionId: s.id,
                            nativeSessionId: s.native_session_id,
                            title: renameDraft,
                          }).then(() => setRenamingSessionId(null))
                        }
                      >
                        <Check size={12} />
                      </button>
                    </div>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="worktree-select-btn"
                        onClick={() => void selectSession(s.id)}
                        onDoubleClick={() => {
                          setRenamingSessionId(s.id)
                          setRenameDraft(s.title ?? '')
                        }}
                        title={`${displayName}${s.native_session_id ? ` · ${s.native_session_id}` : ''}${labels.length ? ` · [${labels.join(', ')}]` : ''}`}
                      >
                        <span className="list-item-main">
                          <span className={`acp-agent-dot ${s.agent_kind}`} />
                          <span className={`truncate ${isTuckedSession(s) ? 'archived-text' : ''}`}>
                            {displayName}
                          </span>
                        </span>
                        {(s.is_project_main || labels.length > 0) && (
                          <span className="worktree-badges">
                            {s.is_project_main && (
                              <span className="badge badge-muted mono">MAIN</span>
                            )}
                            {labels.length > 0 && (
                              <span className="badge badge-muted">{labels[0]}</span>
                            )}
                            {labels.length > 1 && (
                              <span className="badge badge-muted mono">+{labels.length - 1}</span>
                            )}
                          </span>
                        )}
                      </button>
                      <div className="worktree-actions">
                        <button
                          type="button"
                          className="icon-btn"
                          title="Rename session"
                          aria-label="Rename session"
                          onClick={() => {
                            setRenamingSessionId(s.id)
                            setRenameDraft(s.title ?? '')
                          }}
                        >
                          <Pencil size={11} />
                        </button>
                        {s.status !== 'closed' && (
                          <button
                            type="button"
                            className="icon-btn"
                            title={s.hidden ? 'Unhide session' : 'Hide session'}
                            aria-label={s.hidden ? 'Unhide session' : 'Hide session'}
                            onClick={() =>
                              void setSessionHidden({
                                sessionId: s.id,
                                nativeSessionId: s.native_session_id,
                                hidden: !s.hidden,
                              })
                            }
                          >
                            {s.hidden ? <Eye size={11} /> : <EyeOff size={11} />}
                          </button>
                        )}
                        <button
                          type="button"
                          className="icon-btn danger"
                          title="Delete session and Copilot folder"
                          aria-label="Delete session and Copilot folder"
                          onClick={() => confirmDeleteSession(s)}
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                    </>
                  )}
                </div>
              )
            })}
            {tuckedSessions.length > 0 && (
              <button
                type="button"
                className="sidebar-pulse-btn"
                onClick={() => setShowHiddenSessions((v) => !v)}
                data-testid="sidebar-hidden-sessions-toggle"
              >
                {showHiddenSessions ? (
                  <EyeOff size={11} className="muted-icon" />
                ) : (
                  <Eye size={11} className="muted-icon" />
                )}
                <span className="muted-xs">
                  {showHiddenSessions
                    ? `Hide closed & hidden (${tuckedSessions.length})`
                    : `Show closed & hidden (${tuckedSessions.length})`}
                </span>
              </button>
            )}
            {visibleSessions.length === 0 && tuckedSessions.length === 0 && (
              <button
                type="button"
                className="sidebar-pulse-btn"
                onClick={() => setSessionsModalOpen(true)}
                title="Browse all Copilot sessions"
              >
                <MessagesSquare size={12} className="muted-icon" />
                <span className="muted-xs">Browse all Copilot sessions…</span>
              </button>
            )}
          </div>
        )}
      </div>

      {/* Minimal quiet Fleet Pulse footer routing directly to Flow Deck */}
      {(activeBotsCount > 0 || readyBotGatesCount > 0) && (
        <div className="sidebar-fleet-pulse">
          <button
            type="button"
            className="sidebar-pulse-btn"
            style={{ width: '100%' }}
            onClick={() => setActiveWorkspace('flow')}
            title="Review active bot outcomes in Flow Deck"
          >
            <span className="bot-status-dot busy" />
            <Bot size={12} className="muted-icon" />
            <span className="truncate" style={{ flex: 1 }}>
              {activeBotsCount > 0
                ? `${activeBotsCount} bot${activeBotsCount === 1 ? '' : 's'} active`
                : 'Flow Deck'}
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
