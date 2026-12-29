import { useRef, useState, type ChangeEvent, type ClipboardEvent } from 'react'
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  FolderGit2,
  FolderPlus,
  Loader2,
  Menu,
  Mic,
  Moon,
  Paperclip,
  RefreshCw,
  Send,
  SlidersHorizontal,
  Swords,
  TerminalSquare,
  X,
  Zap,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { V2Difficulty, V2DispatchMode } from '../../types/v2'
import { filesFromDataTransfer } from '../../utils/attachments'
import { V2Sidebar } from './V2Sidebar'
import { compactModelName, formatRelativeTime, getTimeGreeting } from './v2Utils'

interface PendingImage {
  id: string
  name: string
  mime_type: string
  data: string
  previewUrl: string
}

interface PendingTextFile {
  id: string
  name: string
  content: string
}

const MODE_ITEMS: Array<{ id: V2DispatchMode; label: string; icon: typeof Zap }> = [
  { id: 'direct', label: 'Direct Task', icon: Zap },
  { id: 'campaign_pilot', label: 'Campaign Pilot #1', icon: FolderGit2 },
  { id: 'tournament', label: '3-Way Tournament', icon: Swords },
  { id: 'terminal', label: 'Live Terminal', icon: TerminalSquare },
]

function readDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result ?? ''))
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(file)
  })
}

export function LaunchHomeView() {
  const [prompt, setPrompt] = useState('')
  const [images, setImages] = useState<PendingImage[]>([])
  const [textFiles, setTextFiles] = useState<PendingTextFile[]>([])
  const [drawerOpen, setDrawerOpen] = useState(false)
  const [dragActive, setDragActive] = useState(false)
  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)

  const cards = useV2Store((s) => s.cards)
  const runs = useV2Store((s) => s.runs)
  const dagNodes = useV2Store((s) => s.dagNodes)
  const health = useV2Store((s) => s.health)
  const dispatchMode = useV2Store((s) => s.dispatchMode)
  const dispatchDifficulty = useV2Store((s) => s.dispatchDifficulty)
  const modelCatalog = useV2Store((s) => s.modelCatalog)
  const modelsLoading = useV2Store((s) => s.modelsLoading)
  const dispatching = useV2Store((s) => s.dispatching)
  const dispatchError = useV2Store((s) => s.dispatchError)
  const clearDispatchError = useV2Store((s) => s.clearDispatchError)
  const setDispatchMode = useV2Store((s) => s.setDispatchMode)
  const setDispatchDifficulty = useV2Store((s) => s.setDispatchDifficulty)
  const setDispatchProject = useV2Store((s) => s.setDispatchProject)
  const refreshModelCatalog = useV2Store((s) => s.refreshModelCatalog)
  const dispatchHelm = useV2Store((s) => s.dispatchHelm)
  const openSessionInLiveChat = useV2Store((s) => s.openSessionInLiveChat)
  const selectCard = useV2Store((s) => s.selectCard)
  const setSelectedFolder = useV2Store((s) => s.setSelectedFolder)
  const setSelectedCampaign = useV2Store((s) => s.setSelectedCampaign)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)
  const setSettingsOpen = useLayoutStore((s) => s.setSettingsOpen)
  const setSettingsTab = useLayoutStore((s) => s.setSettingsTab)

  const projects = useWorkspaceStore((s) => s.projects)
  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const activeWorktreeId = useWorkspaceStore((s) => s.activeWorktreeId)
  const selectProject = useWorkspaceStore((s) => s.selectProject)
  const pickAndRegisterProject = useWorkspaceStore((s) => s.pickAndRegisterProject)

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? projects[0] ?? null

  const tierPillInfo = (tier: V2Difficulty) => {
    const r = modelCatalog?.routes?.[tier]
    const cap = tier === 'easy' ? 'Easy' : tier === 'difficult' ? 'Difficult' : 'Medium'
    if (r) {
      const execShort = compactModelName(r.executor_name)
      const revShort = compactModelName(r.reviewer_name)
      return {
        label: tier === 'easy' ? `${cap}: ${execShort}` : `${cap}: ${execShort} → ${revShort}`,
        title: `${cap}: ${r.executor_name} → ${r.reviewer_name} Review`,
      }
    }
    return {
      label:
        tier === 'easy'
          ? 'Easy: Auto'
          : tier === 'medium'
            ? 'Medium: Auto → Review'
            : 'Difficult: Auto → Review',
      title: `${cap}: Auto-detected Copilot executor → cross-family reviewer`,
    }
  }

  const urgentCards = cards
    .filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox')
    .slice(0, 4)

  const inboxCount = cards.filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox').length
  const sleepCount = cards.filter(
    (c) => c.mailbox_folder === 'ea_maintenance' && c.status === 'inbox',
  ).length
  const recentRuns = runs.slice(0, 4)

  const sealedDag = dagNodes.filter((n) => n.status === 'sealed').length
  const dagTotal = dagNodes.length
  const dagPct = dagTotal > 0 ? Math.round((sealedDag / dagTotal) * 100) : 0

  const addFiles = async (fileList: File[]) => {
    for (const file of fileList) {
      if (file.type.startsWith('image/')) {
        if (file.size > 8 * 1024 * 1024) continue
        const dataUrl = await readDataUrl(file)
        const base64 = dataUrl.includes(',') ? dataUrl.split(',')[1] : dataUrl
        setImages((prev) =>
          prev.length >= 6
            ? prev
            : [
                ...prev,
                {
                  id: `${Date.now()}-${Math.random().toString(36).slice(2)}`,
                  name: file.name || 'pasted-image.png',
                  mime_type: file.type || 'image/png',
                  data: base64,
                  previewUrl: dataUrl,
                },
              ],
        )
      } else if (file.size <= 64 * 1024) {
        const content = await file.text()
        setTextFiles((prev) => [
          ...prev,
          {
            id: `${Date.now()}-${Math.random().toString(36).slice(2)}`,
            name: file.name,
            content,
          },
        ])
      }
    }
  }

  const handlePaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = filesFromDataTransfer(e.clipboardData)
    if (files.length > 0) {
      e.preventDefault()
      void addFiles(files)
    }
  }

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const picked = Array.from(e.target.files ?? [])
    if (picked.length > 0) void addFiles(picked)
    e.target.value = ''
  }

  const handleDispatch = async () => {
    if (dispatchMode === 'terminal') {
      setTerminalDockOpen(true)
      setActiveWorkspace('build')
      return
    }
    let fullPrompt = prompt.trim()
    if (textFiles.length > 0) {
      const blocks = textFiles
        .map((f) => `\n\n--- Attached file: ${f.name} ---\n${f.content}`)
        .join('')
      fullPrompt = `${fullPrompt}${blocks}`.trim()
    }
    if (!fullPrompt && images.length === 0) return

    const res = await dispatchHelm(fullPrompt, {
      projectId: activeProject?.id,
      projectName: activeProject?.name,
      worktreeId: activeWorktreeId,
      images: images.map((i) => ({ data: i.data, mime_type: i.mime_type })),
    })
    if (res) {
      setPrompt('')
      setImages([])
      setTextFiles([])
    }
  }

  const cardBadge = (c: (typeof urgentCards)[number]) => {
    if (c.summary.gates.danger_flags.length > 0) {
      const flag = c.summary.gates.danger_flags[0]
      if (flag.startsWith('assertion_count_dropped')) return { text: 'Blocked: Test Drop', tone: 'v2-pill-danger' }
      if (flag.startsWith('untested_files')) return { text: 'Blocked: Untested', tone: 'v2-pill-danger' }
      return { text: 'Blocked: Guard', tone: 'v2-pill-danger' }
    }
    if (c.card_type === 'pilot_review') return { text: 'Pilot #1', tone: 'v2-pill-info' }
    if (c.card_type === 'tournament') return { text: '3 Candidates', tone: 'v2-pill-purple' }
    if (c.summary.gates.kripke === 'true') return { text: 'Kripke: TRUE', tone: 'v2-pill-ok' }
    return { text: 'Pending', tone: 'v2-pill-warn' }
  }

  return (
    <div className="v2-root" data-testid="v2-launch-home">
      <div className="v2-shell-with-sidebar">
        <div className="v2-desktop-sidebar">
          <V2Sidebar
            onNewTask={() => textareaRef.current?.focus()}
          />
        </div>

        {drawerOpen && (
          <div
            className="v2-drawer-backdrop"
            onClick={() => setDrawerOpen(false)}
            role="presentation"
          >
            <div className="v2-drawer-panel" onClick={(e) => e.stopPropagation()}>
              <V2Sidebar
                onNewTask={() => {
                  setDrawerOpen(false)
                  textareaRef.current?.focus()
                }}
              />
            </div>
          </div>
        )}

        <div className="v2-home">
          <div className="v2-home-inner">
            {/* Top verify.ps1 --morning health bar */}
            <div className="v2-morning-bar">
              <div className="v2-morning-metrics">
                <button
                  type="button"
                  className="v2-btn v2-btn-sm v2-home-menu-btn"
                  aria-label="Open navigation"
                  onClick={() => setDrawerOpen(true)}
                >
                  <Menu size={13} />
                  <span>Views</span>
                </button>
                <span className={`v2-morning-chip ${health.daemon_ok ? 'tone-ok' : 'tone-danger'}`}>
                  {health.daemon_ok ? <CheckCircle2 size={13} /> : <AlertTriangle size={13} />}
                  <span>verify.ps1 --morning: {health.daemon_ok ? 'Healthy' : 'Daemon Offline'}</span>
                </span>
                <span className="v2-morning-sep" aria-hidden="true">·</span>
                <span className={`v2-morning-chip ${health.expired_waivers > 0 ? 'tone-warn' : ''}`}>
                  <AlertTriangle size={12} />
                  <span>{health.expired_waivers} Overdue Waiver{health.expired_waivers === 1 ? '' : 's'}</span>
                </span>
                <span className="v2-morning-sep" aria-hidden="true">·</span>
                <span className={`v2-morning-chip ${sleepCount > 0 ? 'tone-purple' : ''}`}>
                  <Moon size={12} />
                  <span>{sleepCount} Sleep Proposal{sleepCount === 1 ? '' : 's'}</span>
                </span>
              </div>
              <button
                type="button"
                className="v2-btn v2-btn-sm"
                onClick={() => {
                  setSelectedFolder('inbox')
                  setActiveWorkspace('flow')
                }}
              >
                <span>Open Mailbox ({inboxCount})</span>
                <ArrowRight size={12} />
              </button>
            </div>

            {/* 'ASK HELM' COMMAND COMPOSER */}
            <section className="v2-command-deck" aria-label="Ask Helm Command Composer">
              <div className="v2-composer-heading">
                <div className="v2-eyebrow">&apos;ASK HELM&apos; COMMAND COMPOSER</div>
                <h1 className="v2-command-title">
                  {getTimeGreeting()} — What should Helm orchestrate today?
                </h1>
              </div>

              <div
                className={`v2-composer-box ${dragActive ? 'drag-active' : ''}`}
                onDragOver={(e) => {
                  if (!Array.from(e.dataTransfer?.types ?? []).includes('Files')) return
                  e.preventDefault()
                  e.dataTransfer.dropEffect = 'copy'
                  if (!dragActive) setDragActive(true)
                }}
                onDragLeave={(e) => {
                  if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragActive(false)
                }}
                onDrop={(e) => {
                  const files = filesFromDataTransfer(e.dataTransfer)
                  setDragActive(false)
                  if (files.length === 0) return
                  e.preventDefault()
                  void addFiles(files)
                }}
              >
                <textarea
                  ref={textareaRef}
                  className="v2-textarea v2-composer-textarea"
                  autoFocus
                  placeholder="Describe a task, bug fix, or batch campaign… (paste or drop a screenshot with Ctrl+V)"
                  value={prompt}
                  onPaste={handlePaste}
                  onChange={(e) => setPrompt(e.target.value)}
                  onKeyDown={(e) => {
                    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') void handleDispatch()
                  }}
                />
                <div className="v2-composer-inline-tools">
                  <input
                    ref={fileInputRef}
                    type="file"
                    multiple
                    accept="image/*,.txt,.md,.json,.ts,.tsx,.js,.rs,.py,.cs,.log,.yaml,.yml,.toml,.ps1,.css,.html"
                    style={{ display: 'none' }}
                    onChange={handleFileChange}
                  />
                  <button
                    type="button"
                    className="v2-icon-ghost"
                    title="Attach image or file"
                    aria-label="Attach image or file"
                    onClick={() => fileInputRef.current?.click()}
                  >
                    <Paperclip size={14} />
                  </button>
                  <button
                    type="button"
                    className="v2-icon-ghost"
                    title="Voice dictation"
                    aria-label="Voice dictation"
                  >
                    <Mic size={14} />
                  </button>
                </div>
              </div>

              {(images.length > 0 || textFiles.length > 0) && (
                <div className="v2-attachment-strip">
                  {images.map((img) => (
                    <div key={img.id} className="v2-attach-chip">
                      <img src={img.previewUrl} alt={img.name} className="v2-attach-thumb" />
                      <span className="truncate">{img.name}</span>
                      <button
                        type="button"
                        className="v2-attach-rm"
                        aria-label={`Remove ${img.name}`}
                        onClick={() => setImages((prev) => prev.filter((x) => x.id !== img.id))}
                      >
                        <X size={11} />
                      </button>
                    </div>
                  ))}
                  {textFiles.map((f) => (
                    <div key={f.id} className="v2-attach-chip">
                      <Paperclip size={11} />
                      <span className="truncate">{f.name}</span>
                      <button
                        type="button"
                        className="v2-attach-rm"
                        aria-label={`Remove ${f.name}`}
                        onClick={() => setTextFiles((prev) => prev.filter((x) => x.id !== f.id))}
                      >
                        <X size={11} />
                      </button>
                    </div>
                  ))}
                </div>
              )}

              {dispatchError && (
                <div className="v2-inline-error" role="alert">
                  <span>{dispatchError}</span>
                  <button
                    type="button"
                    className="v2-attach-rm"
                    onClick={clearDispatchError}
                    aria-label="Dismiss error"
                  >
                    <X size={12} />
                  </button>
                </div>
              )}

              {/* Full-width 4-column dispatch mode bar */}
              <div className="v2-mode-grid" role="tablist" aria-label="Dispatch mode">
                {MODE_ITEMS.map((m) => {
                  const Icon = m.icon
                  return (
                    <button
                      key={m.id}
                      type="button"
                      role="tab"
                      aria-selected={dispatchMode === m.id}
                      className={`v2-mode-btn ${dispatchMode === m.id ? 'active' : ''}`}
                      onClick={() => setDispatchMode(m.id)}
                    >
                      <Icon size={13} />
                      <span className="truncate">{m.label}</span>
                    </button>
                  )
                })}
              </div>

              {/* Project + 3-pill difficulty selector + Dispatch CTA */}
              <div className="v2-composer-footer">
                <div className="v2-footer-left">
                  <div className="v2-labeled-group">
                    <span className="v2-group-label">Project:</span>
                    <div className="v2-control-row">
                      <select
                        aria-label="Project"
                        className="v2-select"
                        value={activeProject?.id ?? ''}
                        onChange={(e) => {
                          const id = e.target.value
                          if (!id) return
                          void selectProject(id)
                          setDispatchProject(id)
                        }}
                      >
                        {projects.length === 0 ? (
                          <option value="">No project…</option>
                        ) : (
                          projects.map((p) => (
                            <option key={p.id} value={p.id}>
                              {p.name}
                            </option>
                          ))
                        )}
                      </select>
                      <button
                        type="button"
                        className="v2-btn"
                        title="Add / register a local project folder"
                        aria-label="Add project folder"
                        onClick={() => void pickAndRegisterProject()}
                      >
                        <FolderPlus size={14} />
                      </button>
                    </div>
                  </div>

                  <div className="v2-labeled-group">
                    <span className="v2-group-label">Difficulty &amp; Auto Cross-Family Review:</span>
                    <div className="v2-tier-row">
                      <div className="v2-tier-pills" role="radiogroup" aria-label="Difficulty and model review tier">
                        {(['easy', 'medium', 'difficult'] as V2Difficulty[]).map((tier) => {
                          const info = tierPillInfo(tier)
                          const active = dispatchDifficulty === tier
                          return (
                            <button
                              key={tier}
                              type="button"
                              role="radio"
                              aria-checked={active}
                              title={info.title}
                              className={`v2-tier-pill ${active ? 'active' : ''}`}
                              onClick={() => setDispatchDifficulty(tier)}
                            >
                              <span className="truncate">{info.label}</span>
                            </button>
                          )
                        })}
                      </div>
                      <button
                        type="button"
                        className="v2-btn"
                        disabled={modelsLoading}
                        title="Re-detect live Copilot models & auto-update tier mapping"
                        aria-label="Refresh Copilot models"
                        onClick={() => void refreshModelCatalog(true)}
                      >
                        <RefreshCw size={13} />
                      </button>
                      <button
                        type="button"
                        className="v2-btn"
                        title="Configure Model Routing"
                        aria-label="Configure Model Routing"
                        onClick={() => {
                          setSettingsTab('routing')
                          setSettingsOpen(true)
                        }}
                      >
                        <SlidersHorizontal size={13} />
                      </button>
                    </div>
                  </div>
                </div>

                <button
                  type="button"
                  className="v2-btn v2-btn-primary v2-dispatch-btn"
                  onClick={() => void handleDispatch()}
                  disabled={
                    dispatching ||
                    (dispatchMode !== 'terminal' &&
                      !prompt.trim() &&
                      images.length === 0 &&
                      textFiles.length === 0)
                  }
                >
                  {dispatching ? <Loader2 size={13} /> : <Send size={13} />}
                  <span>
                    {dispatchMode === 'terminal'
                      ? 'Open Terminal'
                      : dispatching
                        ? 'Dispatching…'
                        : 'Dispatch Worker'}
                  </span>
                </button>
              </div>
            </section>

            {/* Bottom 2-column dashboard grid */}
            <div className="v2-home-grid">
              <section className="v2-panel-card" aria-label="Priority Inbox">
                <div className="v2-panel-heading">
                  <span>Priority Inbox (Needs You · {inboxCount})</span>
                </div>
                <div className="v2-priority-list">
                  {urgentCards.length === 0 ? (
                    <div className="v2-empty-hint">
                      No completed Proof Cards yet. Dispatch a worker above — its card appears here when finished.
                    </div>
                  ) : (
                    urgentCards.map((c) => {
                      const badge = cardBadge(c)
                      return (
                        <button
                          key={c.id}
                          type="button"
                          className="v2-priority-row"
                          onClick={() => {
                            selectCard(c.id)
                            setSelectedFolder('inbox')
                            setActiveWorkspace('flow')
                          }}
                        >
                          <span className={`v2-sev-dot v2-sev-${c.severity}`} aria-hidden="true" />
                          <span className={`v2-priority-title truncate ${c.is_read ? '' : 'unread'}`}>
                            {c.title}
                          </span>
                          <span className={`v2-pill ${badge.tone} v2-priority-badge`}>
                            {badge.text}
                          </span>
                          <span className="v2-priority-time">{formatRelativeTime(c.updated_at)}</span>
                        </button>
                      )
                    })
                  )}
                </div>
                <button
                  type="button"
                  className="v2-link-btn"
                  onClick={() => {
                    setSelectedFolder('inbox')
                    setActiveWorkspace('flow')
                  }}
                >
                  <span>Open Mailbox</span>
                  <ArrowRight size={12} />
                </button>
              </section>

              <section className="v2-panel-card" aria-label="Resume Where You Left Off">
                <div className="v2-panel-heading">
                  <span>Resume Where You Left Off</span>
                  {recentRuns.length > 0 && <span className="v2-count-pill">{recentRuns.length}</span>}
                </div>

                <div className="v2-resume-list">
                  {dagTotal > 0 && (
                    <button
                      type="button"
                      className="v2-resume-card"
                      onClick={() => {
                        setSelectedCampaign('camp-blazor', 'dag')
                        setActiveWorkspace('flow')
                      }}
                    >
                      <div className="v2-resume-top">
                        <span className="v2-sev-dot v2-sev-green" aria-hidden="true" />
                        <span className="v2-resume-title">
                          Blazor Migration ({sealedDag}/{dagTotal} sealed)
                        </span>
                      </div>
                      <div className="v2-resume-sub">
                        Live DAG pipeline active · {dagTotal - sealedDag} nodes remaining
                      </div>
                      <div className="v2-progress-row">
                        <div className="v2-progress-track">
                          <div className="v2-progress-fill" style={{ width: `${dagPct}%` }} />
                        </div>
                        <span className="v2-progress-pct">{dagPct}%</span>
                      </div>
                    </button>
                  )}

                  {recentRuns.length === 0 && dagTotal === 0 ? (
                    <div className="v2-empty-hint">
                      No worker runs yet. When you dispatch a task, you can watch its live Copilot session right from here.
                    </div>
                  ) : (
                    recentRuns.map((run) => (
                      <div key={run.id} className="v2-resume-run">
                        <span
                          className={`v2-pill ${
                            run.lifecycle === 'staged'
                              ? 'v2-pill-warn'
                              : run.kripke === 'true'
                                ? 'v2-pill-ok'
                                : 'v2-pill-danger'
                          }`}
                        >
                          {run.lifecycle === 'staged' ? 'Running…' : run.kripke === 'true' ? 'Done' : 'Check'}
                        </span>
                        <div className="v2-resume-run-meta">
                          <div className="truncate v2-resume-title">{run.goal}</div>
                          <div className="truncate v2-resume-sub">
                            {run.project_name} · {compactModelName(run.model)}
                          </div>
                        </div>
                        <button
                          type="button"
                          className="v2-btn v2-btn-sm"
                          onClick={() =>
                            void openSessionInLiveChat(run.project_id, run.worktree_id, run.session_id)
                          }
                        >
                          <span>Watch Live →</span>
                        </button>
                      </div>
                    ))
                  )}
                </div>

                <button
                  type="button"
                  className="v2-btn v2-sleep-cta"
                  onClick={() => {
                    setSelectedFolder('ea_maintenance')
                    setActiveWorkspace('flow')
                  }}
                >
                  <Moon size={13} />
                  <span>Review {sleepCount} Nightly lessons.md Proposal{sleepCount === 1 ? '' : 's'}</span>
                </button>
              </section>
            </div>
          </div>
        </div>
      </div>
    </div>
  )
}
