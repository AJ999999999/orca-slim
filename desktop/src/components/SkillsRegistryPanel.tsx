import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  AlertTriangle,
  Archive,
  CheckCircle2,
  Eye,
  Lock,
  RefreshCw,
  Search,
  Sparkles,
  Trash2,
  Unlock,
  X,
} from 'lucide-react'
import {
  cleanupBotWorktrees,
  skillHealth,
  skillList,
  skillLoad,
  skillSetStatus,
  skillSync,
} from '../rpc'
import { useLayoutStore } from '../stores/layoutStore'
import { useWorkspaceStore } from '../stores/workspaceStore'
import type {
  BotWorktreeCleanupResult,
  SkillHealthAlert,
  SkillRecord,
} from '../types/workbench'

export function SkillsRegistryPanel() {
  const [skills, setSkills] = useState<SkillRecord[]>([])
  const [alerts, setAlerts] = useState<SkillHealthAlert[]>([])
  const [cleanupPreview, setCleanupPreview] = useState<BotWorktreeCleanupResult | null>(null)
  const [filterStatus, setFilterStatus] = useState<'all' | 'active' | 'candidate' | 'retired'>('all')
  const [query, setQuery] = useState('')
  const [loading, setLoading] = useState(false)
  const [cleaning, setCleaning] = useState(false)
  const [previewSkill, setPreviewSkill] = useState<{ skill: SkillRecord; body: string } | null>(null)
  const [error, setError] = useState<string | null>(null)

  const requestConfirm = useLayoutStore((s) => s.requestConfirm)
  const refreshWorkspace = useWorkspaceStore((s) => s.refresh)

  const loadAll = useCallback(async (forceSync = false) => {
    setLoading(true)
    setError(null)
    try {
      if (forceSync) await skillSync()
      const [list, health, preview] = await Promise.all([
        skillList({ limit: 300 }),
        skillHealth(60).catch(() => ({ alerts: [], stale_days: 60 })),
        cleanupBotWorktrees({ dry_run: true, min_age_hours: 24 }).catch(() => null),
      ])
      setSkills(list)
      setAlerts(health.alerts)
      setCleanupPreview(preview)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void loadAll(false)
  }, [loadAll])

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase()
    return skills.filter((s) => {
      if (filterStatus !== 'all' && s.status !== filterStatus) return false
      if (!q) return true
      return (
        s.id.toLowerCase().includes(q) ||
        s.name.toLowerCase().includes(q) ||
        s.description.toLowerCase().includes(q) ||
        s.traits.some((t) => t.toLowerCase().includes(q)) ||
        s.bot_roles.some((r) => r.toLowerCase().includes(q))
      )
    })
  }, [skills, filterStatus, query])

  const alertBySkill = useMemo(() => {
    const map = new Map<string, SkillHealthAlert>()
    for (const a of alerts) map.set(a.skill_id, a)
    return map
  }, [alerts])

  const handleSetStatus = async (
    s: SkillRecord,
    nextStatus: 'active' | 'candidate' | 'retired',
    manualOverride?: boolean,
  ) => {
    try {
      const updated = await skillSetStatus(s.id, nextStatus, manualOverride)
      setSkills((prev) => prev.map((x) => (x.id === updated.id ? updated : x)))
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  const handleInspect = async (s: SkillRecord) => {
    try {
      const res = await skillLoad(s.id, true)
      setPreviewSkill({ skill: res.skill, body: res.body_raw })
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  const handleCleanWorktrees = () => {
    const count = cleanupPreview?.candidates.length ?? 0
    if (count === 0) return
    const previewList = (cleanupPreview?.candidates ?? [])
      .slice(0, 6)
      .map((c) => `• ${c.branch} (${c.worktree_id})`)
      .join('\n')
    requestConfirm({
      title: `Clean ${count} finished bot worktree${count === 1 ? '' : 's'}?`,
      description: `${previewList}\n\nDirty or active worktrees are strictly skipped (never force-deleted).`,
      confirmLabel: `Clean ${count} worktree${count === 1 ? '' : 's'}`,
      onConfirm: async () => {
        setCleaning(true)
        try {
          await cleanupBotWorktrees({ dry_run: false, min_age_hours: 24 })
          await refreshWorkspace()
          await loadAll(false)
        } finally {
          setCleaning(false)
        }
      },
    })
  }

  const cleanCandidates = cleanupPreview?.candidates.length ?? 0
  const skippedWorktrees = cleanupPreview?.skipped.length ?? 0

  return (
    <div
      data-testid="skills-registry-panel"
      style={{
        display: 'flex',
        flexDirection: 'column',
        height: '100%',
        overflow: 'hidden',
        padding: 'var(--space-3)',
        gap: 'var(--space-2-5)',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)', flexWrap: 'wrap' }}>
        <div className="row-tight" style={{ flex: 1, minWidth: 200 }}>
          <Search size={13} className="muted-icon" />
          <input
            className="acp-select"
            style={{ flex: 1 }}
            placeholder="Filter skills by name, trait (vue, openshift), or role…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <div className="segmented-control" role="group" aria-label="Skill status filter">
          {(['all', 'active', 'candidate', 'retired'] as const).map((st) => (
            <button
              key={st}
              type="button"
              className={`seg-btn ${filterStatus === st ? 'active' : ''}`}
              onClick={() => setFilterStatus(st)}
            >
              {st}
            </button>
          ))}
        </div>
        <button
          type="button"
          className="pill-btn"
          disabled={loading}
          onClick={() => void loadAll(true)}
          title="Re-scan skills/ and repo .agents/skills"
        >
          <RefreshCw size={12} className={loading ? 'spin' : ''} />
          <span>Sync Skills</span>
        </button>
      </div>

      {/* Executive Assistant (0-LLM) Stale Bot-Worktree Hygiene Bar */}
      {(cleanCandidates > 0 || skippedWorktrees > 0) && (
        <div
          className="scorecard-card"
          data-testid="ea-worktree-hygiene-bar"
          style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 'var(--space-2-5)' }}
        >
          <div className="row-tight" style={{ gap: 'var(--space-2)', flexWrap: 'wrap' }}>
            <Archive size={13} className="muted-icon" />
            <span style={{ fontSize: 'var(--text-xs)', fontWeight: 600 }}>EA Workspace Hygiene:</span>
            <span className="muted-xs">
              {cleanCandidates} clean finished <code>bot/*</code> worktree{cleanCandidates === 1 ? '' : 's'} ready to remove
              {skippedWorktrees > 0 ? ` · ${skippedWorktrees} active/dirty skipped` : ''}
            </span>
          </div>
          {cleanCandidates > 0 && (
            <button
              type="button"
              className="acp-btn acp-btn-primary acp-btn-xs"
              disabled={cleaning}
              onClick={handleCleanWorktrees}
            >
              <Trash2 size={11} />
              <span>{cleaning ? 'Cleaning…' : `Clean ${cleanCandidates}`}</span>
            </button>
          )}
        </div>
      )}

      {alerts.length > 0 && (
        <div className="warn-banner compact">
          <AlertTriangle size={13} />
          <span>
            {alerts.length} skill health alert{alerts.length === 1 ? '' : 's'} (dead or net-negative ROI) flagged for CEO review.
          </span>
        </div>
      )}

      {error && (
        <div className="error-banner compact">
          <span>{error}</span>
          <button type="button" className="icon-btn" onClick={() => setError(null)}>
            <X size={12} />
          </button>
        </div>
      )}

      <div className="skills-split" style={{ flex: 1, display: 'flex', gap: 'var(--space-3)', overflow: 'hidden' }}>
        <div style={{ flex: 1, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
          {filtered.length === 0 ? (
            <div className="empty-hint" style={{ display: 'block', lineHeight: 'var(--leading-normal)' }}>
              No skills indexed yet. Add <code>SKILL.md</code> files under <code>skills/</code> or click Sync Skills.
            </div>
          ) : (
            filtered.map((s) => {
              const alert = alertBySkill.get(s.id)
              return (
                <div key={s.id} className="scorecard-card" style={{ gap: 'var(--space-1-5)' }}>
                  <div className="scorecard-card-header" style={{ flexWrap: 'wrap', gap: 'var(--space-1-5)' }}>
                    <div className="row-tight" style={{ gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
                      <Sparkles size={12} className="muted-icon" />
                      <span className="scorecard-card-title">{s.name}</span>
                      <span className="badge badge-muted mono">{s.id}</span>
                      <span
                        className={`badge ${
                          s.status === 'active'
                            ? 'badge-green'
                            : s.status === 'candidate'
                              ? 'badge-amber'
                              : 'badge-muted'
                        }`}
                      >
                        {s.status}
                      </span>
                      <span className="badge badge-muted">{s.source}</span>
                      {s.manual_override && (
                        <span className="badge badge-accent" title="Locked by human CEO">
                          <Lock size={10} /> locked
                        </span>
                      )}
                    </div>

                    <div className="row-tight" style={{ gap: 'var(--space-1)' }}>
                      {s.dir_path && (
                        <button
                          type="button"
                          className="pill-btn"
                          onClick={() => void handleInspect(s)}
                          title="Inspect SKILL.md"
                        >
                          <Eye size={11} /> View
                        </button>
                      )}
                      <button
                        type="button"
                        className="pill-btn"
                        onClick={() =>
                          void handleSetStatus(
                            s,
                            s.status as 'active' | 'candidate' | 'retired',
                            !s.manual_override,
                          )
                        }
                        title={s.manual_override ? 'Unlock manual override' : 'Lock status (manual override)'}
                      >
                        {s.manual_override ? <Unlock size={11} /> : <Lock size={11} />}
                      </button>
                      {s.status !== 'active' && (
                        <button
                          type="button"
                          className="pill-btn"
                          disabled={!s.dir_path}
                          title={
                            s.dir_path
                              ? 'Activate skill'
                              : 'Draft candidate requires SKILL.md on disk before activation'
                          }
                          onClick={() => void handleSetStatus(s, 'active', true)}
                        >
                          <CheckCircle2 size={11} /> Activate
                        </button>
                      )}
                      {s.status !== 'retired' && (
                        <button
                          type="button"
                          className="pill-btn"
                          onClick={() => void handleSetStatus(s, 'retired', true)}
                        >
                          Retire
                        </button>
                      )}
                    </div>
                  </div>

                  <div style={{ fontSize: 'var(--text-xs)' }}>{s.description}</div>

                  <div className="row-tight" style={{ gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
                    <span className="badge badge-muted mono" title="Assigned / Invoked / Helped / Harmed">
                      asgn:{s.assigned_count} · inv:{s.invoked_count} · +{s.helped_count} / -{s.harmed_count}
                    </span>
                    {s.bot_roles.map((r) => (
                      <span key={r} className="badge badge-accent mono">
                        @{r}
                      </span>
                    ))}
                    {s.traits.map((t) => (
                      <span key={t} className="badge badge-muted mono">
                        #{t}
                      </span>
                    ))}
                  </div>

                  {alert && (
                    <div className="muted-xs" style={{ color: 'var(--status-warning-text)' }}>
                      Watchdog: {alert.reason}
                    </div>
                  )}
                </div>
              )
            })
          )}
        </div>

        {previewSkill && (
          <div
            className="scorecard-card skills-preview"
            style={{ width: '42%', minWidth: 280, overflow: 'hidden', display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}
          >
            <div className="row-tight" style={{ justifyContent: 'space-between' }}>
              <span className="mono" style={{ fontWeight: 600, fontSize: 'var(--text-xs)' }}>
                {previewSkill.skill.id}/SKILL.md
              </span>
              <button type="button" className="icon-btn" onClick={() => setPreviewSkill(null)}>
                <X size={12} />
              </button>
            </div>
            <pre
              className="mono"
              style={{
                flex: 1,
                overflowY: 'auto',
                margin: 0,
                fontSize: 'var(--text-2xs)',
                lineHeight: 1.5,
                whiteSpace: 'pre-wrap',
                wordBreak: 'break-word',
              }}
            >
              {previewSkill.body}
            </pre>
          </div>
        )}
      </div>
    </div>
  )
}
