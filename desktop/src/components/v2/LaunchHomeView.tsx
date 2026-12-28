import { useState } from 'react'
import { ArrowRight, Compass, FolderPlus, Mic, Play, RefreshCw, Sparkles, TerminalSquare } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { V2Difficulty, V2DispatchMode } from '../../types/v2'

const DISPATCH_MODES: Array<{ id: V2DispatchMode; label: string }> = [
  { id: 'direct', label: 'Direct Task' },
  { id: 'campaign_pilot', label: 'Campaign Pilot #1' },
  { id: 'tournament', label: '3-Way Tournament' },
  { id: 'terminal', label: 'Live Terminal' },
]

export function LaunchHomeView() {
  const [prompt, setPrompt] = useState('')
  const cards = useV2Store((s) => s.cards)
  const health = useV2Store((s) => s.health)
  const dispatchMode = useV2Store((s) => s.dispatchMode)
  const dispatchDifficulty = useV2Store((s) => s.dispatchDifficulty)
  const modelCatalog = useV2Store((s) => s.modelCatalog)
  const modelsLoading = useV2Store((s) => s.modelsLoading)
  const setDispatchMode = useV2Store((s) => s.setDispatchMode)
  const setDispatchDifficulty = useV2Store((s) => s.setDispatchDifficulty)
  const setDispatchProject = useV2Store((s) => s.setDispatchProject)
  const refreshModelCatalog = useV2Store((s) => s.refreshModelCatalog)
  const dispatchFirstMate = useV2Store((s) => s.dispatchFirstMate)
  const selectCard = useV2Store((s) => s.selectCard)
  const setSelectedFolder = useV2Store((s) => s.setSelectedFolder)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)

  const projects = useWorkspaceStore((s) => s.projects)
  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const selectProject = useWorkspaceStore((s) => s.selectProject)
  const pickAndRegisterProject = useWorkspaceStore((s) => s.pickAndRegisterProject)

  const tierLabel = (tier: V2Difficulty, fallback: string) => {
    const r = modelCatalog?.routes?.[tier]
    const cap = tier === 'easy' ? 'Easy' : tier === 'difficult' ? 'Difficult' : 'Medium'
    if (r) return `${cap}: ${r.executor_name} → ${r.reviewer_name} Review`
    return fallback
  }

  const urgentCards = cards
    .filter((c) => c.status === 'inbox' && (c.severity === 'red' || c.severity === 'yellow' || c.severity === 'blue' || c.severity === 'purple'))
    .slice(0, 4)

  const latestHandoff = cards[0]?.living_handoff
  const inboxCount = cards.filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox').length
  const sleepCount = cards.filter((c) => c.mailbox_folder === 'ea_maintenance' && c.card_type === 'sleep_proposal' && c.status === 'inbox').length

  const handleDispatch = () => {
    if (dispatchMode === 'terminal') {
      setTerminalDockOpen(true)
      setActiveWorkspace('build')
      return
    }
    if (activeProjectId) setDispatchProject(activeProjectId)
    const created = dispatchFirstMate(prompt)
    if (created) {
      setPrompt('')
      setActiveWorkspace('mailbox')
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
              One front door. Deterministic Pilot-to-Batch, orthogonal cross-family review, and 10-second Mailbox proof cards.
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
            placeholder="Describe the goal, campaign pilot, or investigation…"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') handleDispatch()
            }}
          />

          <div className="v2-command-controls">
            <div className="v2-control-row">
              <select
                aria-label="Project"
                className="v2-select"
                value={activeProjectId ?? projects[0]?.id ?? ''}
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

              <button type="button" className="v2-btn" title="Voice dictation" aria-label="Voice dictation">
                <Mic size={14} />
              </button>
            </div>

            <button
              type="button"
              className="v2-btn v2-btn-primary"
              onClick={handleDispatch}
              disabled={dispatchMode !== 'terminal' && !prompt.trim()}
            >
              <Play size={12} />
              <span>{dispatchMode === 'terminal' ? 'Open Terminal' : 'Dispatch to First Mate'}</span>
            </button>
          </div>
        </section>

        {/* Bottom 2-column priority & resume grid */}
        <div className="v2-home-grid">
          <section className="v2-panel-card" aria-label="Priority Inbox">
            <div className="v2-panel-heading">
              <span>Priority Inbox</span>
              <span className="v2-count-pill">{urgentCards.length}</span>
            </div>
            {urgentCards.map((c) => (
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
            ))}
          </section>

          <section className="v2-panel-card" aria-label="Resume Where You Left Off">
            <div className="v2-panel-heading">
              <span>Resume Where You Left Off</span>
              <span className="v2-pill">0x Handoff v{latestHandoff?.version ?? 1}</span>
            </div>
            {latestHandoff && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)', fontSize: 'var(--text-xs)' }}>
                <div><strong>Goal:</strong> {latestHandoff.goal}</div>
                <div style={{ color: 'var(--muted-foreground)' }}>
                  Completed: {latestHandoff.completed.join(' · ') || 'none'}
                </div>
                <div><strong>Next:</strong> {latestHandoff.next_step}</div>
              </div>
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
                <span>Review Sleep Proposals ({sleepCount})</span>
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
