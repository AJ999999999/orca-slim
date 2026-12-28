import { useRef, useState, type ClipboardEvent, type ChangeEvent } from 'react'
import {
  ArrowRight,
  Compass,
  FolderPlus,
  Loader2,
  Mic,
  Paperclip,
  Play,
  RefreshCw,
  Sparkles,
  TerminalSquare,
  X,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { V2Difficulty, V2DispatchMode } from '../../types/v2'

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

const DISPATCH_MODES: Array<{ id: V2DispatchMode; label: string }> = [
  { id: 'direct', label: 'Direct Task' },
  { id: 'campaign_pilot', label: 'Campaign Pilot #1' },
  { id: 'tournament', label: '3-Way Tournament' },
  { id: 'terminal', label: 'Live Terminal' },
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
  const fileInputRef = useRef<HTMLInputElement | null>(null)

  const cards = useV2Store((s) => s.cards)
  const runs = useV2Store((s) => s.runs)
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
  const dispatchFirstMate = useV2Store((s) => s.dispatchFirstMate)
  const openSessionInLiveChat = useV2Store((s) => s.openSessionInLiveChat)
  const selectCard = useV2Store((s) => s.selectCard)
  const setSelectedFolder = useV2Store((s) => s.setSelectedFolder)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)

  const projects = useWorkspaceStore((s) => s.projects)
  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const activeWorktreeId = useWorkspaceStore((s) => s.activeWorktreeId)
  const selectProject = useWorkspaceStore((s) => s.selectProject)
  const pickAndRegisterProject = useWorkspaceStore((s) => s.pickAndRegisterProject)

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? projects[0] ?? null

  const tierLabel = (tier: V2Difficulty, fallback: string) => {
    const r = modelCatalog?.routes?.[tier]
    const cap = tier === 'easy' ? 'Easy' : tier === 'difficult' ? 'Difficult' : 'Medium'
    if (r) return `${cap}: ${r.executor_name} → ${r.reviewer_name} Review`
    return fallback
  }

  const urgentCards = cards
    .filter((c) => c.status === 'inbox' && (c.severity === 'red' || c.severity === 'yellow' || c.severity === 'blue' || c.severity === 'purple' || c.severity === 'green'))
    .slice(0, 4)

  const inboxCount = cards.filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox').length
  const sleepCount = cards.filter((c) => c.mailbox_folder === 'ea_maintenance' && c.card_type === 'sleep_proposal' && c.status === 'inbox').length
  const recentRuns = runs.slice(0, 4)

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
    const items = Array.from(e.clipboardData?.items ?? [])
    const imgFiles: File[] = []
    for (const item of items) {
      if (item.type.startsWith('image/')) {
        const f = item.getAsFile()
        if (f) imgFiles.push(f)
      }
    }
    if (imgFiles.length > 0) {
      e.preventDefault()
      void addFiles(imgFiles)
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
      const blocks = textFiles.map((f) => `\n\n--- Attached file: ${f.name} ---\n${f.content}`).join('')
      fullPrompt = `${fullPrompt}${blocks}`.trim()
    }
    if (!fullPrompt && images.length === 0) return

    const res = await dispatchFirstMate(fullPrompt, {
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

  return (
    <div className="v2-root" data-testid="v2-launch-home">
      <div className="v2-home">
        {/* Top verify.ps1 --morning health strip */}
        <div className="v2-morning-bar">
          <div className="v2-morning-metrics">
            <span className={`v2-pill ${health.daemon_ok ? 'v2-pill-ok' : 'v2-pill-danger'}`}>
              {health.daemon_ok ? 'Daemon OK' : 'Daemon Offline'}
            </span>
            <span>Expired waivers: {health.expired_waivers}</span>
            <span>Sleep proposals: {sleepCount}</span>
            <span>Orphan worktrees: {health.orphan_worktrees}</span>
          </div>
          <button
            type="button"
            className="v2-btn v2-btn-sm"
            onClick={() => {
              setSelectedFolder('inbox')
              setActiveWorkspace('mailbox')
            }}
          >
            <span>Open Mailbox ({inboxCount})</span>
            <ArrowRight size={12} />
          </button>
        </div>

        {/* Center Ask First Mate Command Deck */}
        <section className="v2-command-deck" aria-label="Ask First Mate">
          <div>
            <h1 className="v2-command-title">Ask First Mate</h1>
            <p className="v2-command-subtitle">
              Dispatches a live Copilot worker on the mapped model. A Proof Card lands in Mailbox when the worker completes.
            </p>
          </div>

          <div className="v2-segmented" role="tablist" aria-label="Dispatch mode">
            {DISPATCH_MODES.map((m) => (
              <button
                key={m.id}
                type="button"
                role="tab"
                aria-selected={dispatchMode === m.id}
                className={`v2-seg-btn ${dispatchMode === m.id ? 'active' : ''}`}
                onClick={() => setDispatchMode(m.id)}
              >
                {m.id === 'terminal' ? <TerminalSquare size={12} /> : <Compass size={12} />}
                <span>{m.label}</span>
              </button>
            ))}
          </div>

          <textarea
            className="v2-textarea"
            autoFocus
            placeholder="Describe the goal, paste a screenshot (Ctrl+V), or attach files…"
            value={prompt}
            onPaste={handlePaste}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') void handleDispatch()
            }}
          />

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
              <button type="button" className="v2-attach-rm" onClick={clearDispatchError} aria-label="Dismiss error">
                <X size={12} />
              </button>
            </div>
          )}

          <div className="v2-command-controls">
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
                  <option value="">No project registered…</option>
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
                onClick={() => void pickAndRegisterProject()}
              >
                <FolderPlus size={14} />
                <span>Add Project</span>
              </button>

              <select
                aria-label="Difficulty and cross-family review"
                className="v2-select"
                value={dispatchDifficulty}
                onChange={(e) => setDispatchDifficulty(e.target.value as V2Difficulty)}
              >
                <option value="easy">{tierLabel('easy', 'Easy: Auto (Fast → Cross-Family Review)')}</option>
                <option value="medium">{tierLabel('medium', 'Medium: Auto (Balanced → Cross-Family Review)')}</option>
                <option value="difficult">{tierLabel('difficult', 'Difficult: Auto (Flagship → Cross-Family Review)')}</option>
              </select>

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
                className="v2-btn"
                title="Attach image or file"
                aria-label="Attach image or file"
                onClick={() => fileInputRef.current?.click()}
              >
                <Paperclip size={14} />
              </button>

              <button type="button" className="v2-btn" title="Voice dictation" aria-label="Voice dictation">
                <Mic size={14} />
              </button>
            </div>

            <button
              type="button"
              className="v2-btn v2-btn-primary"
              onClick={() => void handleDispatch()}
              disabled={dispatching || (dispatchMode !== 'terminal' && !prompt.trim() && images.length === 0 && textFiles.length === 0)}
            >
              {dispatching ? <Loader2 size={12} /> : <Play size={12} />}
              <span>{dispatchMode === 'terminal' ? 'Open Terminal' : dispatching ? 'Dispatching…' : 'Dispatch Worker'}</span>
            </button>
          </div>
        </section>

        {/* Bottom 2-column grid */}
        <div className="v2-home-grid">
          <section className="v2-panel-card" aria-label="Priority Inbox">
            <div className="v2-panel-heading">
              <span>Priority Inbox</span>
              <span className="v2-count-pill">{urgentCards.length}</span>
            </div>
            {urgentCards.length === 0 ? (
              <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)' }}>
                No completed Proof Cards yet. Dispatch a worker above — its card appears here when finished.
              </div>
            ) : (
              urgentCards.map((c) => (
                <button
                  key={c.id}
                  type="button"
                  className="v2-urgent-row"
                  onClick={() => {
                    selectCard(c.id)
                    setSelectedFolder('inbox')
                    setActiveWorkspace('mailbox')
                  }}
                >
                  <span className={`v2-sev-dot v2-sev-${c.severity}`} aria-hidden="true" />
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ fontSize: 'var(--text-sm)', fontWeight: c.is_read ? 400 : 600 }}>
                      {c.title}
                    </div>
                    <div style={{ fontSize: 'var(--text-2xs)', color: 'var(--muted-foreground)' }}>
                      {c.summary.header.breadcrumb} · {c.summary.header.executor_model}
                    </div>
                  </div>
                </button>
              ))
            )}
          </section>

          <section className="v2-panel-card" aria-label="Active and Recent Worker Runs">
            <div className="v2-panel-heading">
              <span>Active & Recent Workers</span>
              <span className="v2-count-pill">{recentRuns.length}</span>
            </div>
            {recentRuns.length === 0 ? (
              <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)' }}>
                No worker runs yet. When you dispatch a task, you can watch its live Copilot session right from here.
              </div>
            ) : (
              recentRuns.map((run) => (
                <div key={run.id} className="v2-urgent-row" style={{ cursor: 'default', alignItems: 'center' }}>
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
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div className="truncate" style={{ fontSize: 'var(--text-sm)', fontWeight: 500 }}>
                      {run.goal}
                    </div>
                    <div className="truncate" style={{ fontSize: 'var(--text-2xs)', color: 'var(--muted-foreground)' }}>
                      {run.project_name} · {run.model}
                    </div>
                  </div>
                  <button
                    type="button"
                    className="v2-btn v2-btn-sm"
                    onClick={() => void openSessionInLiveChat(run.project_id, run.worktree_id, run.session_id)}
                  >
                    <span>Watch Live →</span>
                  </button>
                </div>
              ))
            )}
            <div className="v2-control-row">
              <button
                type="button"
                className="v2-btn v2-btn-sm"
                onClick={() => {
                  setSelectedFolder('ea_maintenance')
                  setActiveWorkspace('mailbox')
                }}
              >
                <Sparkles size={12} />
                <span>Sleep Proposals ({sleepCount})</span>
              </button>
              <button
                type="button"
                className="v2-btn v2-btn-sm"
                onClick={() => setActiveWorkspace('build')}
              >
                <TerminalSquare size={12} />
                <span>Live Chat / Terminal</span>
              </button>
            </div>
          </section>
        </div>
      </div>
    </div>
  )
}
