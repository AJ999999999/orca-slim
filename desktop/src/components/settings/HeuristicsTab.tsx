import { useCallback, useEffect, useState } from 'react'
import { CheckCircle2, Loader2, Play, Plus, RefreshCw, ShieldAlert, Trash2, Zap } from 'lucide-react'
import {
  v2HeuristicsApprove,
  v2HeuristicsCompile,
  v2HeuristicsDeprecate,
  v2HeuristicsList,
  v2HeuristicsPropose,
  v2HeuristicsRun,
  type HeuristicSummary,
  type ProjectRecord,
} from '../../rpc'

interface Props {
  project: ProjectRecord | null
}

function hasElectronBridge(): boolean {
  return typeof window !== 'undefined' && Boolean((window as unknown as { orca?: unknown }).orca)
}

const PREVIEW_HEURISTICS: HeuristicSummary[] = [
  {
    id: 'jira-field-extract',
    version: 1,
    scope: 'global',
    runtime: 'node',
    entry: 'solve.mjs',
    description: 'Extracts Jira key, priority, and target app from support intake prompts (0 tokens).',
    triggers: ['triage jira', 'extract jira'],
    timeout_ms: 5000,
    max_memory_mb: 256,
    sha256: '8d969eef6ecad3c29a3a629280e686cf',
    live_sha256: '8d969eef6ecad3c29a3a629280e686cf',
    sha256_valid: true,
    status: 'active',
    approved_at: new Date().toISOString(),
    approved_by: 'owner',
    fixture_count: 4,
    failing_fixture_count: 1,
    eval_report: {
      version: 1,
      tested_sha256: '8d969eef6ecad3c29a3a629280e686cf',
      passed: 3,
      total: 4,
      pass_rate: 0.75,
      median_ms: 19,
      failures: [{ fixture_id: 'case-004', reason: 'escalated on multi-ticket string' }],
      evaluated_at: new Date().toISOString(),
    },
    dir_path: '~/.orca-slim/heuristics/jira-field-extract',
    source_layer: 'global',
    script_preview: '',
  },
]

export function HeuristicsTab({ project }: Props) {
  const [items, setItems] = useState<HeuristicSummary[]>([])
  const [runtimes, setRuntimes] = useState<{ python?: string | null; node?: string | null }>({})
  const [loading, setLoading] = useState(true)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [runOutputs, setRunOutputs] = useState<Record<string, string>>({})

  const [showNew, setShowNew] = useState(false)
  const [newSlug, setNewSlug] = useState('')
  const [newRuntime, setNewRuntime] = useState<'node' | 'python'>('node')
  const [newTriggers, setNewTriggers] = useState('')
  const [newDesc, setNewDesc] = useState('')

  const load = useCallback(async () => {
    setLoading(true)
    setError(null)
    try {
      if (hasElectronBridge()) {
        const res = await v2HeuristicsList(project?.id)
        setItems(Array.isArray(res.heuristics) ? res.heuristics : [])
        setRuntimes(res.runtimes ?? {})
      } else {
        setItems(PREVIEW_HEURISTICS)
        setRuntimes({ node: 'node.exe', python: 'python.exe' })
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }, [project?.id])

  useEffect(() => {
    void load()
  }, [load])

  const handlePropose = async () => {
    const slug = newSlug.trim()
    if (!slug) return
    setBusyId('__new__')
    setError(null)
    setNotice(null)
    try {
      const triggers = newTriggers
        .split(',')
        .map((t) => t.trim())
        .filter(Boolean)
      if (hasElectronBridge()) {
        await v2HeuristicsPropose({
          slug,
          runtime: newRuntime,
          description: newDesc.trim(),
          triggers,
          scope: project ? `project:${project.name}` : 'global',
          project_id: project?.id,
        })
        await load()
      }
      setNotice(`Draft heuristic '${slug}' created.`)
      setNewSlug('')
      setNewTriggers('')
      setNewDesc('')
      setShowNew(false)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusyId(null)
    }
  }

  const handleCompile = async (h: HeuristicSummary, bumpVersion: boolean) => {
    setBusyId(h.id)
    setError(null)
    setNotice(null)
    try {
      if (!hasElectronBridge()) {
        setNotice(`Preview: would ${bumpVersion ? `recompile v${h.version + 1}` : 'evaluate'} ${h.id}.`)
        return
      }
      const res = await v2HeuristicsCompile({
        slug: h.id,
        bump_version: bumpVersion,
        project_id: project?.id,
      })
      await load()
      const rep = res.eval_report
      setNotice(
        `${h.id} v${res.heuristic.version}: ${rep.passed}/${rep.total} fixtures passed (median ${rep.median_ms}ms).`,
      )
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusyId(null)
    }
  }

  const handleApprove = async (h: HeuristicSummary) => {
    setBusyId(h.id)
    setError(null)
    setNotice(null)
    try {
      if (!hasElectronBridge()) {
        setNotice(`Preview: would activate ${h.id} v${h.version}.`)
        return
      }
      await v2HeuristicsApprove({ slug: h.id, project_id: project?.id })
      await load()
      setNotice(`Activated ${h.id} v${h.version} (System-1 fast path live).`)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusyId(null)
    }
  }

  const handleDeprecate = async (h: HeuristicSummary) => {
    setBusyId(h.id)
    setError(null)
    setNotice(null)
    try {
      if (!hasElectronBridge()) {
        setNotice(`Preview: would deprecate ${h.id}.`)
        return
      }
      await v2HeuristicsDeprecate({ slug: h.id, project_id: project?.id })
      await load()
      setNotice(`Deprecated ${h.id}.`)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusyId(null)
    }
  }

  const handleTestRun = async (h: HeuristicSummary) => {
    setBusyId(h.id)
    setError(null)
    try {
      if (!hasElectronBridge()) {
        setRunOutputs((prev) => ({ ...prev, [h.id]: 'Preview: 19ms · ok: true (0 tokens)' }))
        return
      }
      const res = await v2HeuristicsRun({
        slug: h.id,
        prompt: h.triggers[0] || h.id,
        project_id: project?.id,
        allow_draft: true,
      })
      setRunOutputs((prev) => ({
        ...prev,
        [h.id]: `${res.result.latency_ms}ms · ${res.result.summary}`,
      }))
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusyId(null)
    }
  }

  return (
    <div className="dc-settings-stack" data-testid="heuristics-tab">
      <div className="dc-skills-toolbar" style={{ flexWrap: 'wrap', gap: 'var(--space-2)' }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
          <span className={`fd-proof-pill ${runtimes.node ? 'passed' : ''}`}>
            Node {runtimes.node ? 'ready' : 'missing'}
          </span>
          <span className={`fd-proof-pill ${runtimes.python ? 'passed' : ''}`}>
            Python {runtimes.python ? 'ready' : 'missing'}
          </span>
        </div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)' }}>
          <button
            type="button"
            className="v2-btn v2-btn-sm"
            onClick={() => setShowNew((v) => !v)}
          >
            <Plus size={12} />
            <span>New Draft</span>
          </button>
          <button type="button" className="v2-btn v2-btn-sm" onClick={() => void load()}>
            <RefreshCw size={12} />
            <span>Sync</span>
          </button>
        </div>
      </div>

      {showNew && (
        <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
          <div style={{ display: 'flex', gap: 'var(--space-2)' }}>
            <input
              className="v2-input mono"
              style={{ flex: 1 }}
              placeholder="slug (e.g. jira-triage)"
              value={newSlug}
              onChange={(e) => setNewSlug(e.target.value)}
            />
            <select
              className="acp-select"
              value={newRuntime}
              onChange={(e) => setNewRuntime(e.target.value === 'python' ? 'python' : 'node')}
              aria-label="Heuristic runtime"
            >
              <option value="node">Node (solve.mjs)</option>
              <option value="python">Python (solve.py)</option>
            </select>
          </div>
          <input
            className="v2-input"
            placeholder="Triggers (comma-separated, e.g. triage jira, audit logs)"
            value={newTriggers}
            onChange={(e) => setNewTriggers(e.target.value)}
          />
          <input
            className="v2-input"
            placeholder="Short description"
            value={newDesc}
            onChange={(e) => setNewDesc(e.target.value)}
          />
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 'var(--space-2)' }}>
            <button type="button" className="v2-btn v2-btn-xs" onClick={() => setShowNew(false)}>
              Cancel
            </button>
            <button
              type="button"
              className="v2-btn v2-btn-xs"
              disabled={!newSlug.trim() || busyId === '__new__'}
              onClick={() => void handlePropose()}
            >
              Create Draft
            </button>
          </div>
        </div>
      )}

      {error && <div className="dc-settings-error">{error}</div>}
      {notice && <div className="dc-settings-notice">{notice}</div>}

      {loading ? (
        <div className="dc-settings-empty">
          <Loader2 size={14} />
          <span>Loading compiled heuristics…</span>
        </div>
      ) : items.length === 0 ? (
        <div className="dc-settings-empty">
          No compiled heuristics yet. Recurring workflows (seen ≥ 2) stage draft fixtures here automatically, or click New Draft.
        </div>
      ) : (
        <div className="dc-skills-list">
          {items.map((h) => {
            const busy = busyId === h.id
            const rep = h.eval_report
            const canApprove =
              h.status !== 'active' &&
              h.sha256_valid &&
              Boolean(rep && rep.total > 0 && rep.passed === rep.total)
            return (
              <div key={h.id} className="dc-skill-card">
                <div className="dc-skill-head">
                  <div className="dc-skill-title-col">
                    <div className="dc-skill-name-row" style={{ flexWrap: 'wrap' }}>
                      <span className="dc-skill-name mono">{h.id}</span>
                      <span className="v2-pill lg-tabular">v{h.version}</span>
                      <span
                        className={`v2-pill ${
                          h.status === 'active'
                            ? 'v2-pill-ok'
                            : h.status === 'deprecated'
                              ? 'v2-pill-danger'
                              : 'v2-pill-warn'
                        }`}
                      >
                        {h.status}
                      </span>
                      <span className="fd-proof-pill">{h.runtime}</span>
                      <span className="fd-proof-pill">{h.source_layer}</span>
                      {!h.sha256_valid && (
                        <span className="v2-pill v2-pill-danger">
                          <ShieldAlert size={11} /> SHA-256 mismatch
                        </span>
                      )}
                    </div>
                    <div className="dc-skill-desc">{h.description || h.entry}</div>
                  </div>
                </div>

                <div className="dc-skill-vis-row" style={{ flexWrap: 'wrap', gap: 'var(--space-2)' }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
                    {h.triggers.map((t) => (
                      <span key={t} className="fd-proof-pill mono">
                        {t}
                      </span>
                    ))}
                  </div>
                  <span className="dc-settings-hint lg-tabular">
                    {rep
                      ? `${rep.passed}/${rep.total} fixtures · median ${rep.median_ms}ms`
                      : `${h.fixture_count} fixture(s) · not evaluated`}
                  </span>
                </div>

                {runOutputs[h.id] && (
                  <div className="dc-settings-hint mono">{runOutputs[h.id]}</div>
                )}

                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 'var(--space-1-5)', paddingTop: 'var(--space-1)' }}>
                  {h.failing_fixture_count > 0 && (
                    <button
                      type="button"
                      className="fd-filter-chip active lg-tabular"
                      disabled={busy}
                      onClick={() => void handleCompile(h, true)}
                    >
                      <Zap size={11} />
                      <span>
                        Recompile v{h.version + 1} ({h.failing_fixture_count} failing)
                      </span>
                    </button>
                  )}
                  {canApprove && (
                    <button
                      type="button"
                      className="fd-filter-chip active"
                      disabled={busy}
                      onClick={() => void handleApprove(h)}
                    >
                      <CheckCircle2 size={11} />
                      <span>Approve Active</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="v2-btn v2-btn-xs"
                    disabled={busy}
                    onClick={() => void handleCompile(h, false)}
                  >
                    <RefreshCw size={11} />
                    <span>Run Eval</span>
                  </button>
                  <button
                    type="button"
                    className="v2-btn v2-btn-xs"
                    disabled={busy}
                    onClick={() => void handleTestRun(h)}
                  >
                    <Play size={11} />
                    <span>Test Run</span>
                  </button>
                  {h.status !== 'deprecated' && (
                    <button
                      type="button"
                      className="v2-btn v2-btn-xs"
                      disabled={busy}
                      onClick={() => void handleDeprecate(h)}
                    >
                      <Trash2 size={11} />
                      <span>Deprecate</span>
                    </button>
                  )}
                </div>
              </div>
            )
          })}
        </div>
      )}
    </div>
  )
}
