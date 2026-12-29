import { useEffect, useMemo, useState } from 'react'
import {
  Check,
  Copy,
  Eye,
  EyeOff,
  FolderOpen,
  Loader2,
  MessagesSquare,
  Pencil,
  RefreshCw,
  Search,
  Tag,
  TerminalSquare,
  Trash2,
  X,
} from 'lucide-react'
import { copyToClipboard, daemonRpc, pathBasename, type ProjectRecord } from '../../rpc'
import { useLayoutStore } from '../../stores/layoutStore'
import {
  isNoiseCopilotSession,
  useSessionStore,
  type CopilotSessionCatalogItem,
} from '../../stores/sessionStore'
import { useTerminalStore } from '../../stores/terminalStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'

type ScopeFilter = 'all' | 'workspace' | 'cli' | 'live'

function formatRelativeTime(ms: number): string {
  if (!ms) return 'unknown'
  const diff = Math.max(0, Date.now() - ms)
  const mins = Math.floor(diff / 60_000)
  if (mins < 1) return 'just now'
  if (mins < 60) return `${mins}m ago`
  const hrs = Math.floor(mins / 60)
  if (hrs < 48) return `${hrs}h ago`
  const days = Math.floor(hrs / 24)
  return `${days}d ago`
}

function formatSize(bytes: number): string | null {
  if (!bytes || bytes <= 0) return null
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

function parseLabelsInput(raw: string): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  for (const part of raw.split(/[,，]/)) {
    const clean = part.trim().replace(/^#+/, '')
    if (!clean) continue
    const key = clean.toLowerCase()
    if (seen.has(key)) continue
    seen.add(key)
    out.push(clean)
  }
  return out
}

export function CopilotSessionsCatalog({
  onOpened,
  autoFocusSearch = false,
}: {
  onOpened?: () => void
  autoFocusSearch?: boolean
}) {
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)
  const requestConfirm = useLayoutStore((s) => s.requestConfirm)

  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const activeWorktreeId = useWorkspaceStore((s) => s.activeWorktreeId)
  const selectProject = useWorkspaceStore((s) => s.selectProject)
  const selectWorktree = useWorkspaceStore((s) => s.selectWorktree)
  const refreshWorkspace = useWorkspaceStore((s) => s.refresh)

  const allCopilotSessions = useSessionStore((s) => s.allCopilotSessions)
  const loadingAllCopilot = useSessionStore((s) => s.loadingAllCopilot)
  const activeSessionId = useSessionStore((s) => s.activeSessionId)
  const loadAllCopilotSessions = useSessionStore((s) => s.loadAllCopilotSessions)
  const selectSession = useSessionStore((s) => s.selectSession)
  const attachNativeCliSession = useSessionStore((s) => s.attachNativeCliSession)
  const openInCli = useSessionStore((s) => s.openInCli)
  const updateSessionMeta = useSessionStore((s) => s.updateSessionMeta)
  const setSessionHidden = useSessionStore((s) => s.setSessionHidden)
  const deleteSession = useSessionStore((s) => s.deleteSession)

  const [query, setQuery] = useState('')
  const [scope, setScope] = useState<ScopeFilter>('all')
  const [showNoise, setShowNoise] = useState(false)
  const [showHidden, setShowHidden] = useState(false)
  const [selectedLabel, setSelectedLabel] = useState<string | null>(null)
  const [editingKey, setEditingKey] = useState<string | null>(null)
  const [titleDraft, setTitleDraft] = useState('')
  const [labelsDraft, setLabelsDraft] = useState('')
  const [savingKey, setSavingKey] = useState<string | null>(null)
  const [copiedKey, setCopiedKey] = useState<string | null>(null)

  useEffect(() => {
    void loadAllCopilotSessions()
  }, [loadAllCopilotSessions])

  const allLabels = useMemo(() => {
    const counts = new Map<string, number>()
    for (const item of allCopilotSessions) {
      for (const lbl of item.labels ?? []) {
        counts.set(lbl, (counts.get(lbl) ?? 0) + 1)
      }
    }
    return Array.from(counts.entries()).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
  }, [allCopilotSessions])

  const { filtered, hiddenNoiseCount, hiddenUserCount } = useMemo(() => {
    const q = query.trim().toLowerCase()
    const includeNoise = showNoise || q.length > 0
    const includeHidden = showHidden || q.length > 0
    let hiddenNoise = 0
    let hiddenUser = 0
    const kept: CopilotSessionCatalogItem[] = []
    for (const item of allCopilotSessions) {
      if (scope === 'workspace' && activeWorktreeId && item.worktree_id !== activeWorktreeId) {
        continue
      }
      if (scope === 'cli' && item.source !== 'cli' && item.last_client_name !== 'github/cli') {
        continue
      }
      if (scope === 'live' && item.status !== 'live' && item.status !== 'detached') {
        continue
      }
      if (selectedLabel && !(item.labels ?? []).some((l) => l.toLowerCase() === selectedLabel.toLowerCase())) {
        continue
      }
      if (!includeHidden && item.hidden) {
        hiddenUser += 1
        continue
      }
      if (!includeNoise && isNoiseCopilotSession(item)) {
        hiddenNoise += 1
        continue
      }
      if (q) {
        const haystack = [
          item.title ?? '',
          item.auto_name ?? '',
          ...(item.labels ?? []),
          item.project_name ?? '',
          item.cwd ?? '',
          item.branch ?? '',
          item.model ?? '',
          item.native_session_id ?? '',
          item.session_id ?? '',
        ]
          .join(' ')
          .toLowerCase()
        if (!haystack.includes(q)) continue
      }
      kept.push(item)
    }
    return { filtered: kept, hiddenNoiseCount: hiddenNoise, hiddenUserCount: hiddenUser }
  }, [allCopilotSessions, scope, activeWorktreeId, selectedLabel, query, showNoise, showHidden])

  const startEdit = (item: CopilotSessionCatalogItem) => {
    setEditingKey(item.key)
    setTitleDraft(item.title ?? item.auto_name ?? '')
    setLabelsDraft((item.labels ?? []).join(', '))
  }

  const saveEdit = async (item: CopilotSessionCatalogItem) => {
    setSavingKey(item.key)
    const parsedLabels = parseLabelsInput(labelsDraft)
    await updateSessionMeta({
      sessionId: item.session_id,
      nativeSessionId: item.native_session_id,
      title: titleDraft.trim() || null,
      labels: parsedLabels,
    })
    setSavingKey(null)
    setEditingKey(null)
  }

  const handleOpenInChat = async (item: CopilotSessionCatalogItem) => {
    setActiveWorkspace('build')
    if (item.session_id && item.project_id && item.worktree_id) {
      if (item.project_id !== activeProjectId) {
        await selectProject(item.project_id)
      }
      if (item.worktree_id !== activeWorktreeId) {
        selectWorktree(item.worktree_id)
      }
      await useSessionStore.getState().loadForWorktree(item.worktree_id)
      await selectSession(item.session_id)
      onOpened?.()
      return
    }
    if (item.native_session_id && item.project_id && item.worktree_id) {
      if (item.project_id !== activeProjectId) {
        await selectProject(item.project_id)
      }
      if (item.worktree_id !== activeWorktreeId) {
        selectWorktree(item.worktree_id)
      }
      await attachNativeCliSession(item.project_id, item.worktree_id, item.native_session_id)
      onOpened?.()
      return
    }
    if (item.native_session_id && item.cwd) {
      // Never attach a CLI session to the wrong active worktree: register its actual folder first!
      const folderName = pathBasename(item.cwd) || 'workspace'
      const proj = await daemonRpc<ProjectRecord>('project.register', {
        name: folderName,
        root_path: item.cwd,
      }).catch(() => null)
      if (proj) {
        await refreshWorkspace()
        await selectProject(proj.id)
        const targetWt =
          useWorkspaceStore.getState().worktrees.find((w) => w.project_id === proj.id) ?? null
        if (targetWt) {
          selectWorktree(targetWt.id)
          await attachNativeCliSession(proj.id, targetWt.id, item.native_session_id)
          onOpened?.()
        }
      }
    }
  }

  const handleOpenInTerminal = async (item: CopilotSessionCatalogItem) => {
    if (!item.native_session_id) return
    const cwd =
      item.cwd ||
      useWorkspaceStore.getState().worktrees.find((w) => w.id === activeWorktreeId)?.path ||
      null
    const res = await openInCli({
      sessionId: item.session_id,
      nativeSessionId: item.native_session_id,
      cwd,
      worktreeId: item.worktree_id,
      permissionMode: item.permission_mode,
    })
    if (!res) return
    setActiveWorkspace('build')
    setTerminalDockOpen(true)
    await useTerminalStore.getState().refresh()
    if (res.ptyId) {
      useTerminalStore.getState().selectPty(res.ptyId)
    }
    onOpened?.()
  }

  const handleCopyResume = (item: CopilotSessionCatalogItem) => {
    if (!item.native_session_id) return
    void copyToClipboard(`copilot --resume=${item.native_session_id}`)
    setCopiedKey(item.key)
    window.setTimeout(() => setCopiedKey((c) => (c === item.key ? null : c)), 1400)
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', flex: 1, minHeight: 0, minWidth: 0 }} data-testid="copilot-sessions-catalog">
      <div className="acp-modal-header">
        <div className="acp-modal-title">
          <MessagesSquare size={15} />
          <span>All Copilot Sessions</span>
          <span className="acp-pill mono">
            {filtered.length === allCopilotSessions.length
              ? allCopilotSessions.length
              : `${filtered.length} / ${allCopilotSessions.length}`}
          </span>
        </div>
        <button
          type="button"
          className="acp-btn acp-btn-ghost acp-btn-xs"
          disabled={loadingAllCopilot}
          onClick={() => void loadAllCopilotSessions()}
          title="Refresh sessions from Orca DB and ~/.copilot/session-state"
        >
          <RefreshCw size={12} className={loadingAllCopilot ? 'acp-spin' : undefined} />
          <span>Refresh</span>
        </button>
      </div>

      <div className="acp-sessions-modal-toolbar">
        <div className="acp-sessions-search-wrap">
          <Search size={13} className="muted-icon" />
          <input
            className="acp-sessions-search-input"
            placeholder="Search by name, label, project, folder, model, or session ID…"
            value={query}
            autoFocus={autoFocusSearch}
            onChange={(e) => setQuery(e.target.value)}
          />
            {query && (
              <button
                type="button"
                className="icon-btn"
                onClick={() => setQuery('')}
                aria-label="Clear search"
              >
                <X size={12} />
              </button>
            )}
          </div>

          <div className="acp-sessions-scope-tabs" role="tablist" aria-label="Session filter">
            {(
              [
                ['all', 'All'],
                ['workspace', 'Current Workspace'],
                ['cli', 'CLI / Dual-Mode'],
                ['live', 'Active'],
              ] as Array<[ScopeFilter, string]>
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={scope === id}
                className={`acp-tab ${scope === id ? 'active' : ''}`}
                onClick={() => setScope(id)}
              >
                {label}
              </button>
            ))}
            {(hiddenUserCount > 0 || showHidden) && (
              <button
                type="button"
                className={`acp-tab acp-sessions-noise-toggle ${showHidden ? 'active' : ''}`}
                aria-pressed={showHidden}
                onClick={() => setShowHidden((v) => !v)}
                title="Toggle user-hidden sessions"
                data-testid="catalog-hidden-toggle"
              >
                {showHidden ? 'Hide hidden' : `Hidden (${hiddenUserCount})`}
              </button>
            )}
            {(hiddenNoiseCount > 0 || showNoise) && (
              <button
                type="button"
                className={`acp-tab acp-sessions-noise-toggle ${showNoise ? 'active' : ''}`}
                aria-pressed={showNoise}
                onClick={() => setShowNoise((v) => !v)}
                title="Toggle empty (<4 KB) and temporary/scratchpad CLI sessions"
              >
                {showNoise ? 'Hide empty & temp' : `Show empty & temp (${hiddenNoiseCount})`}
              </button>
            )}
          </div>

          {allLabels.length > 0 && (
            <div className="acp-sessions-label-bar">
              <Tag size={11} className="muted-icon" />
              <button
                type="button"
                className={`acp-pill ${selectedLabel === null ? 'cyan' : ''}`}
                onClick={() => setSelectedLabel(null)}
              >
                All labels
              </button>
              {allLabels.map(([lbl, count]) => (
                <button
                  key={lbl}
                  type="button"
                  className={`acp-pill ${selectedLabel === lbl ? 'cyan' : ''}`}
                  onClick={() => setSelectedLabel((cur) => (cur === lbl ? null : lbl))}
                >
                  <span>{lbl}</span>
                  <span className="mono">{count}</span>
                </button>
              ))}
            </div>
          )}
        </div>

        <div className="acp-modal-body acp-sessions-catalog-list">
          {loadingAllCopilot && allCopilotSessions.length === 0 ? (
            <div className="acp-sessions-empty">
              <Loader2 size={16} className="acp-spin" />
              <span>Scanning Orca & Copilot CLI sessions…</span>
            </div>
          ) : filtered.length === 0 ? (
            <div className="acp-sessions-empty">
              <span>No Copilot sessions match your filter.</span>
              {hiddenNoiseCount > 0 && !showNoise && (
                <button
                  type="button"
                  className="acp-btn acp-btn-ghost acp-btn-xs"
                  onClick={() => setShowNoise(true)}
                >
                  Show {hiddenNoiseCount} hidden empty &amp; temp
                </button>
              )}
            </div>
          ) : (
            filtered.map((item) => {
              const isEditing = editingKey === item.key
              const isSaving = savingKey === item.key
              const isCurrent = Boolean(item.session_id && item.session_id === activeSessionId)
              const displayTitle =
                item.title ||
                item.auto_name ||
                (item.native_session_id ? `Session ${item.native_session_id.slice(0, 8)}` : 'Copilot session')
              const folderName =
                item.project_name || (item.cwd ? pathBasename(item.cwd) : 'Unlinked folder')
              const sizeStr = formatSize(item.events_size_bytes)

              return (
                <div
                  key={item.key}
                  className={`acp-session-catalog-row ${isCurrent ? 'current' : ''}`}
                  data-testid="copilot-session-catalog-row"
                >
                  {isEditing ? (
                    <div className="acp-session-edit-form">
                      <div className="acp-field">
                        <label className="acp-field-label">Session Name (syncs to Copilot CLI)</label>
                        <input
                          className="acp-input"
                          value={titleDraft}
                          autoFocus
                          placeholder="e.g. Novel World Model · Ch 34–36"
                          onChange={(e) => setTitleDraft(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') {
                              e.preventDefault()
                              void saveEdit(item)
                            } else if (e.key === 'Escape') {
                              setEditingKey(null)
                            }
                          }}
                        />
                      </div>
                      <div className="acp-field">
                        <label className="acp-field-label">Labels (comma-separated)</label>
                        <input
                          className="acp-input"
                          value={labelsDraft}
                          placeholder="e.g. world-model, cli, priority"
                          onChange={(e) => setLabelsDraft(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') {
                              e.preventDefault()
                              void saveEdit(item)
                            } else if (e.key === 'Escape') {
                              setEditingKey(null)
                            }
                          }}
                        />
                      </div>
                      <div className="acp-session-edit-actions">
                        <button
                          type="button"
                          className="acp-btn acp-btn-ghost acp-btn-xs"
                          disabled={isSaving}
                          onClick={() => setEditingKey(null)}
                        >
                          Cancel
                        </button>
                        <button
                          type="button"
                          className="acp-btn acp-btn-primary acp-btn-xs"
                          disabled={isSaving}
                          onClick={() => void saveEdit(item)}
                        >
                          {isSaving ? <Loader2 size={11} className="acp-spin" /> : <Check size={11} />}
                          <span>Save</span>
                        </button>
                      </div>
                    </div>
                  ) : (
                    <>
                      <div className="acp-session-catalog-main">
                        <div className="acp-session-catalog-title-row">
                          <span className="acp-session-catalog-title truncate" title={displayTitle}>
                            {displayTitle}
                          </span>
                          {item.is_project_main && <span className="acp-pill cyan mono">MAIN</span>}
                          {item.hidden && <span className="acp-pill">Hidden</span>}
                          {isCurrent && <span className="acp-pill green">Open</span>}
                          {item.source === 'cli' && <span className="acp-pill purple">CLI Only</span>}
                          {item.source === 'orca' && item.last_client_name === 'github/cli' && (
                            <span className="acp-pill cyan">Dual-Mode</span>
                          )}
                          {(item.labels ?? []).map((lbl) => (
                            <span key={lbl} className="acp-pill">
                              <Tag size={9} />
                              <span>{lbl}</span>
                            </span>
                          ))}
                        </div>

                        <div className="acp-session-catalog-meta">
                          <span className="acp-session-catalog-meta-item" title={item.cwd ?? undefined}>
                            <FolderOpen size={11} />
                            <span>
                              {folderName}
                              {item.branch ? ` / ${item.branch}` : ''}
                            </span>
                          </span>
                          {item.native_session_id && (
                            <span className="mono">{item.native_session_id.slice(0, 8)}</span>
                          )}
                          {item.model && <span className="truncate">{item.model}</span>}
                          {sizeStr && <span className="mono">{sizeStr}</span>}
                          <span>{formatRelativeTime(item.updated_at)}</span>
                        </div>
                      </div>

                      <div className="acp-session-catalog-actions">
                        <button
                          type="button"
                          className="acp-btn acp-btn-ghost acp-btn-xs"
                          onClick={() => startEdit(item)}
                          title="Rename or add labels"
                        >
                          <Pencil size={11} />
                          <span>Label</span>
                        </button>
                        <button
                          type="button"
                          className="acp-btn acp-btn-ghost acp-btn-xs"
                          onClick={() =>
                            void setSessionHidden({
                              sessionId: item.session_id,
                              nativeSessionId: item.native_session_id,
                              hidden: !item.hidden,
                            })
                          }
                          title={item.hidden ? 'Unhide session' : 'Hide session from default lists'}
                        >
                          {item.hidden ? <Eye size={11} /> : <EyeOff size={11} />}
                          <span>{item.hidden ? 'Unhide' : 'Hide'}</span>
                        </button>
                        <button
                          type="button"
                          className="acp-btn acp-btn-ghost acp-btn-xs"
                          onClick={() => {
                            const diskNote = item.native_session_id
                              ? ` This also permanently deletes ~/.copilot/session-state/${item.native_session_id} from disk.`
                              : ''
                            requestConfirm({
                              title: `Delete session "${displayTitle}"?`,
                              description: `Removes this session record from Orca Slim.${diskNote}`,
                              confirmLabel: 'Delete permanently',
                              destructive: true,
                              onConfirm: () =>
                                void deleteSession({
                                  sessionId: item.session_id,
                                  nativeSessionId: item.native_session_id,
                                  deleteNativeFolder: true,
                                }),
                            })
                          }}
                          title="Permanently delete session and Copilot folder on disk"
                        >
                          <Trash2 size={11} />
                          <span>Delete</span>
                        </button>
                        {item.native_session_id && (
                          <button
                            type="button"
                            className="acp-btn acp-btn-ghost acp-btn-xs"
                            onClick={() => handleCopyResume(item)}
                            title={`Copy: copilot --resume=${item.native_session_id}`}
                          >
                            {copiedKey === item.key ? <Check size={11} /> : <Copy size={11} />}
                          </button>
                        )}
                        {item.native_session_id && (
                          <button
                            type="button"
                            className="acp-btn acp-btn-ghost acp-btn-xs"
                            onClick={() => void handleOpenInTerminal(item)}
                            title="Resume in Terminal CLI"
                          >
                            <TerminalSquare size={11} />
                            <span>CLI</span>
                          </button>
                        )}
                        {(item.session_id || item.project_id || item.cwd) && (
                          <button
                            type="button"
                            className="acp-btn acp-btn-primary acp-btn-xs"
                            onClick={() => void handleOpenInChat(item)}
                            title={
                              item.session_id
                                ? 'Open this session in Chat'
                                : item.project_id
                                  ? 'Attach this CLI session and open in Chat'
                                  : `Register ${item.cwd} and open this CLI session in Chat`
                            }
                          >
                            <span>
                              {item.session_id
                                ? 'Open'
                                : item.project_id
                                  ? 'Attach'
                                  : 'Register & Open'}
                            </span>
                          </button>
                        )}
                      </div>
                    </>
                  )}
                </div>
              )
            })
          )}
        </div>
      </div>
  )
}

export function CopilotSessionsModal() {
  const open = useLayoutStore((s) => s.sessionsModalOpen)
  const setOpen = useLayoutStore((s) => s.setSessionsModalOpen)

  useEffect(() => {
    if (!open) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        setOpen(false)
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [open, setOpen])

  if (!open) return null

  return (
    <div
      className="acp-modal-backdrop"
      data-testid="copilot-sessions-modal"
      onClick={() => setOpen(false)}
    >
      <div className="acp-modal wide lg-glass-overlay" onClick={(e) => e.stopPropagation()}>
        <div style={{ display: 'flex', justifyContent: 'flex-end', padding: 'var(--space-1) var(--space-2) 0' }}>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setOpen(false)}
            aria-label="Close Copilot sessions"
          >
            <X size={14} />
          </button>
        </div>
        <CopilotSessionsCatalog onOpened={() => setOpen(false)} autoFocusSearch />
      </div>
    </div>
  )
}
