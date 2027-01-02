import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  Archive,
  ArrowUpRight,
  BookMarked,
  RefreshCw,
  Shield,
  Sparkles,
  Wrench,
} from 'lucide-react'
import {
  knowledgeRetire,
  memoryApproveSoulRule,
  memoryConsolidate,
  memoryGraduate,
  memoryHarvest,
  memoryPromoteEnv,
  memoryPromoteToRepo,
  memoryWeeklyDigest,
  type WeeklyDigestCandidate,
  type WeeklyDigestCardItem,
  type WeeklyDigestResponse,
} from '../../rpc'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'

type OutcomeFilter = 'all' | 'merged' | 'briefing' | 'outbox' | 'discarded' | 'open'
type AxisFilter = 'all' | 'personal' | 'env' | 'project'

function getCandidateAxis(cand: WeeklyDigestCandidate): 'personal' | 'env' | 'project' {
  if (cand.axis === 'personal' || cand.axis === 'env' || cand.axis === 'project') {
    return cand.axis
  }
  if (cand.scope === 'global') {
    if (cand.scope_id && cand.scope_id.trim().toLowerCase().startsWith('env:')) {
      return 'env'
    }
    return 'personal'
  }
  return 'project'
}

function getCandidateDomain(cand: WeeklyDigestCandidate): string | null {
  if (cand.domain) return cand.domain
  if (cand.scope === 'global' && cand.scope_id?.trim().toLowerCase().startsWith('env:')) {
    return cand.scope_id.trim().slice(4).toLowerCase() || null
  }
  return null
}

interface Props {
  onOpenCard: (cardId: string) => void
}

const JIRA_RE = /\b([A-Z][A-Z0-9]{1,9}-\d+)\b/g

function hasElectronBridge(): boolean {
  return typeof window !== 'undefined' && Boolean((window as unknown as { orca?: unknown }).orca)
}

function buildPreviewDigest(days: number): WeeklyDigestResponse {
  const cards = useV2Store.getState().cards
  const projMap = new Map<string, string>()
  const items: WeeklyDigestCardItem[] = cards.map((c) => {
    const pName = c.project_name ?? c.project_id
    projMap.set(c.project_id, pName)
    const kind = c.flow_card?.kind ?? (c.archetype === 'note' ? 'briefing' : 'merge_lite')
    const sum = c.resolution?.summary || c.summary.ten_second_box.done || ''
    const jiraSet = new Set<string>()
    for (const m of `${c.title} ${sum}`.matchAll(JIRA_RE)) jiraSet.add(m[1])
    return {
      id: c.id,
      task_key: c.flow_card?.taskKey ?? c.id.slice(0, 6).toUpperCase(),
      project_id: c.project_id,
      project_name: pName,
      title: c.title,
      kind,
      status: c.status,
      resolution_action: c.resolution?.action ?? null,
      resolution_summary: sum,
      changed_files_count: c.changed_file_stats?.length ?? 0,
      jira_keys: Array.from(jiraSet),
      updated_at: c.updated_at,
    }
  })

  const merged = items.filter((i) => i.status === 'approved' && i.kind !== 'briefing' && i.kind !== 'outbox_action').length
  const briefings = items.filter((i) => i.kind === 'briefing').length
  const outbox = items.filter((i) => i.kind === 'outbox_action').length
  const discarded = items.filter((i) => i.status === 'rejected' || i.status === 'archived').length
  const open = Math.max(0, items.length - merged - briefings - outbox - discarded)

  const candidates: WeeklyDigestCandidate[] = [
    {
      id: 'cand-preview-1',
      axis: 'project',
      domain: null,
      scope: 'app',
      scope_id: items[0]?.project_id ?? 'orca-slim',
      status: 'candidate',
      title: 'Skip git worktree creation on read-only status inquiries',
      quote: 'Read-only /ask and /jira dispatches stay in the main project session and emit a Briefing card.',
      helped_count: 3,
      distinct_projects: ['orca-slim'],
      is_soul_candidate: false,
      is_graduation_ready: false,
    },
    {
      id: 'cand-preview-env',
      axis: 'env',
      domain: 'corp',
      scope: 'global',
      scope_id: 'env:corp',
      status: 'candidate',
      title: 'Route Jira and GitLab CLI calls through the corporate TLS proxy',
      quote: 'All Jira tickets must go through the corporate TLS proxy first.',
      helped_count: 4,
      distinct_projects: ['billing-api'],
      is_soul_candidate: false,
      is_graduation_ready: false,
    },
    {
      id: 'cand-preview-2',
      axis: 'personal',
      domain: null,
      scope: 'global',
      scope_id: null,
      status: 'candidate',
      title: 'Keep UI minimalist Duoasa Liquid Glass with zero glass-on-glass',
      quote: 'Always keep reading containers matte single-layer and quote hyphenated FTS5 terms.',
      helped_count: 5,
      distinct_projects: ['orca-slim', 'Trademind2.0', 'SideJob'],
      is_soul_candidate: true,
      is_graduation_ready: true,
    },
  ]

  return {
    days,
    generated_at: new Date().toISOString(),
    counts: {
      total_cards: items.length,
      merged,
      briefings,
      outbox,
      discarded,
      open,
      candidates: candidates.length,
      soul_candidates: 1,
      personal_candidates: 1,
      env_candidates: 1,
      project_candidates: 1,
      graduation_ready: 1,
    },
    projects: Array.from(projMap.entries()).map(([id, name]) => ({ id, name })),
    cards: items,
    candidates,
  }
}

export function WeeklyReviewPanel({ onOpenCard }: Props) {
  const registeredProjects = useWorkspaceStore((s) => s.projects)
  const [days, setDays] = useState<number>(7)
  const [projectFilter, setProjectFilter] = useState<string>('all')
  const [outcomeFilter, setOutcomeFilter] = useState<OutcomeFilter>('all')
  const [axisFilter, setAxisFilter] = useState<AxisFilter>('all')
  const [jiraOnly, setJiraOnly] = useState(false)
  const [digest, setDigest] = useState<WeeklyDigestResponse | null>(null)
  const [loading, setLoading] = useState(false)
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)

  const [ruleDraft, setRuleDraft] = useState('')
  const [ruleProjectId, setRuleProjectId] = useState<string>('')

  const flash = (msg: string) => {
    setNotice(msg)
    window.setTimeout(() => setNotice((cur) => (cur === msg ? null : cur)), 3600)
  }

  const loadDigest = useCallback(async () => {
    setLoading(true)
    try {
      if (hasElectronBridge()) {
        const res = await memoryWeeklyDigest({
          days,
          ...(projectFilter !== 'all' ? { project_id: projectFilter } : {}),
        })
        setDigest(res)
        if (!ruleProjectId && res.projects[0]?.id) {
          setRuleProjectId(res.projects[0].id)
        }
      } else {
        const mock = buildPreviewDigest(days)
        setDigest(mock)
        if (!ruleProjectId && mock.projects[0]?.id) {
          setRuleProjectId(mock.projects[0].id)
        }
      }
    } catch (err) {
      flash(err instanceof Error ? err.message : 'Could not load weekly digest')
    } finally {
      setLoading(false)
    }
  }, [days, projectFilter, ruleProjectId])

  useEffect(() => {
    void loadDigest()
  }, [loadDigest])

  const projectOptions = useMemo(() => {
    const map = new Map<string, string>()
    for (const p of registeredProjects) map.set(p.id, p.name)
    for (const p of digest?.projects ?? []) map.set(p.id, p.name)
    return Array.from(map.entries()).map(([id, name]) => ({ id, name }))
  }, [registeredProjects, digest])

  const filteredCards = useMemo(() => {
    if (!digest) return []
    return digest.cards.filter((c) => {
      if (projectFilter !== 'all' && c.project_id !== projectFilter) return false
      if (jiraOnly && c.jira_keys.length === 0) return false
      if (outcomeFilter === 'merged') {
        return c.status === 'approved' && c.kind !== 'briefing' && c.kind !== 'outbox_action'
      }
      if (outcomeFilter === 'briefing') return c.kind === 'briefing' || c.kind === 'note'
      if (outcomeFilter === 'outbox') return c.kind === 'outbox_action'
      if (outcomeFilter === 'discarded') return c.status === 'rejected' || c.status === 'archived'
      if (outcomeFilter === 'open') {
        return c.status !== 'approved' && c.status !== 'rejected' && c.status !== 'archived'
      }
      return true
    })
  }, [digest, projectFilter, outcomeFilter, jiraOnly])

  const runHarvest = async () => {
    setBusy(true)
    try {
      if (hasElectronBridge()) {
        await memoryHarvest()
        await memoryConsolidate(projectFilter !== 'all' ? projectFilter : null)
        await loadDigest()
        flash('Harvested latest sessions and refreshed weekly promotion candidates.')
      } else {
        flash('Preview mode: connect daemon to harvest live Copilot sessions.')
      }
    } catch (err) {
      flash(err instanceof Error ? err.message : 'Harvest failed')
    } finally {
      setBusy(false)
    }
  }

  const promoteCustomRule = async (tier: 'agents_md' | 'skill' | 'soul') => {
    const clean = ruleDraft.trim()
    if (!clean) return
    setBusy(true)
    try {
      if (!hasElectronBridge()) {
        flash(`Preview: would promote "${clean}" -> ${tier}`)
        setRuleDraft('')
        return
      }
      if (tier === 'soul') {
        const res = await memoryApproveSoulRule({ rule_text: clean })
        flash(`Promoted to Global Soul (${res.total_rules}/12 rules)`)
      } else {
        const targetPid = ruleProjectId || projectOptions[0]?.id
        if (!targetPid) {
          flash('Select a target project first.')
          return
        }
        const res = await memoryPromoteToRepo({
          project_id: targetPid,
          rule_text: clean,
          target_kind: tier,
        })
        flash(res.added ? `Saved to ${res.target_path}` : `Already present in ${res.target_path}`)
      }
      setRuleDraft('')
      await loadDigest()
    } catch (err) {
      flash(err instanceof Error ? err.message : 'Promotion failed')
    } finally {
      setBusy(false)
    }
  }

  const filteredCandidates = useMemo(() => {
    const list = digest?.candidates ?? []
    if (axisFilter === 'all') return list
    return list.filter((cand) => getCandidateAxis(cand) === axisFilter)
  }, [digest, axisFilter])

  const axisCounts = useMemo(() => {
    const list = digest?.candidates ?? []
    let personal = 0
    let env = 0
    let project = 0
    for (const c of list) {
      const a = getCandidateAxis(c)
      if (a === 'personal') personal += 1
      else if (a === 'env') env += 1
      else project += 1
    }
    return { all: list.length, personal, env, project }
  }, [digest])

  const promoteCandidate = async (
    cand: WeeklyDigestCandidate,
    tier: 'archive' | 'repo' | 'env' | 'soul' | 'guardrail',
  ) => {
    setBusy(true)
    try {
      if (!hasElectronBridge()) {
        setDigest((prev) =>
          prev
            ? { ...prev, candidates: prev.candidates.filter((c) => c.id !== cand.id) }
            : prev,
        )
        flash(`Preview: ${cand.title} → ${tier}`)
        return
      }
      if (tier === 'archive') {
        await knowledgeRetire({ id: cand.id, is_human: true })
        flash('Archived (Vault FTS5 only · 0 prompt tokens).')
      } else if (tier === 'env') {
        const domain = getCandidateDomain(cand) || 'corp'
        const res = await memoryPromoteEnv({
          knowledge_id: cand.id,
          domain,
          title: cand.title,
          rule_text: cand.quote || cand.title,
        })
        flash(`Promoted to Work Env (${res.target_path}).`)
      } else if (tier === 'repo') {
        const targetPid = cand.scope_id || ruleProjectId || projectOptions[0]?.id
        if (!targetPid) {
          flash('Select a target project in the composer first.')
          return
        }
        const res = await memoryPromoteToRepo({
          project_id: targetPid,
          rule_text: cand.title,
          target_kind: 'agents_md',
          knowledge_id: cand.id,
        })
        flash(`Promoted to Repo Memory (${res.target_path}).`)
      } else if (tier === 'soul') {
        const res = await memoryApproveSoulRule({ knowledge_id: cand.id })
        flash(`Promoted to Global Soul (${res.total_rules}/12).`)
      } else {
        const res = await memoryGraduate(cand.id)
        flash(`Graduated to Guardrail (${res.rule_path}).`)
      }
      await loadDigest()
    } catch (err) {
      flash(err instanceof Error ? err.message : 'Action failed')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="wr-shell" data-testid="weekly-review-panel">
      {/* Header & Filter Strip */}
      <div className="lg-inset-pane wr-header">
        <div className="wr-header-top">
          <div className="wr-title-group">
            <h2 className="wr-title">Weekly Review &amp; 4-Tier Memory</h2>
            <span className="fd-card-subtitle">
              Inspect tasks, decisions, and outcomes — then promote learnings to the exact right tier.
            </span>
          </div>
          <div className="wr-header-actions">
            <div className="fd-view-seg" role="tablist" aria-label="Review window">
              {[7, 14, 30].map((d) => (
                <button
                  key={d}
                  type="button"
                  role="tab"
                  aria-selected={days === d}
                  className={`fd-view-seg-btn lg-tabular ${days === d ? 'active' : ''}`}
                  onClick={() => setDays(d)}
                >
                  {d}d
                </button>
              ))}
            </div>
            <button
              type="button"
              className="fd-btn-ghost"
              disabled={busy || loading}
              onClick={() => void runHarvest()}
            >
              <RefreshCw size={12} className={busy || loading ? 'acp-spin' : undefined} />
              <span>Harvest &amp; Consolidate</span>
            </button>
          </div>
        </div>

        <div className="wr-kpi-strip">
          <span className="fd-proof-pill lg-tabular">Total {digest?.counts.total_cards ?? 0}</span>
          <span className="fd-proof-pill passed lg-tabular">Merged {digest?.counts.merged ?? 0}</span>
          <span className="fd-proof-pill lg-tabular">Briefings {digest?.counts.briefings ?? 0}</span>
          <span className="fd-proof-pill lg-tabular">Outbox {digest?.counts.outbox ?? 0}</span>
          <span className="fd-proof-pill lg-tabular">Candidates {digest?.counts.candidates ?? 0}</span>
        </div>

        <div className="wr-filter-row">
          <div className="wr-chip-group">
            <button
              type="button"
              className={`fd-filter-chip ${projectFilter === 'all' ? 'active' : ''}`}
              onClick={() => setProjectFilter('all')}
            >
              All Projects
            </button>
            {projectOptions.map((p) => (
              <button
                key={p.id}
                type="button"
                className={`fd-filter-chip ${projectFilter === p.id ? 'active' : ''}`}
                onClick={() => setProjectFilter(p.id)}
              >
                {p.name}
              </button>
            ))}
          </div>

          <div className="wr-chip-group">
            {(['all', 'merged', 'briefing', 'outbox', 'discarded', 'open'] as OutcomeFilter[]).map((o) => (
              <button
                key={o}
                type="button"
                className={`fd-filter-chip ${outcomeFilter === o ? 'active' : ''}`}
                onClick={() => setOutcomeFilter(o)}
              >
                {o[0].toUpperCase() + o.slice(1)}
              </button>
            ))}
            <button
              type="button"
              className={`fd-filter-chip ${jiraOnly ? 'active' : ''}`}
              onClick={() => setJiraOnly((v) => !v)}
            >
              JIRA Only
            </button>
          </div>
        </div>
      </div>

      {notice && <div className="hc-inline-hint">{notice}</div>}

      {/* Main 2-Column Ledger */}
      <div className="wr-grid">
        {/* Left: Tasks, Decisions & Outcomes */}
        <section className="lg-inset-pane wr-col">
          <div className="fd-eyebrow lg-tabular">
            Outcomes &amp; Decisions ({filteredCards.length})
          </div>
          <div className="wr-scroll">
            {filteredCards.length === 0 ? (
              <div className="lg-inset-card fd-card-subtitle">
                No cards match this filter in the last {days} days.
              </div>
            ) : (
              filteredCards.map((c) => (
                <article key={c.id} className="lg-inset-card wr-item">
                  <div className="fd-card-head-row">
                    <div className="wr-item-badges">
                      <span className={`fd-kind-pill fd-kind-${c.kind}`}>
                        {c.kind.replace('_', ' ')}
                      </span>
                      <span className="fd-proof-pill">{c.project_name}</span>
                      {c.jira_keys.map((jk) => (
                        <span key={jk} className="fd-proof-pill mono">
                          {jk}
                        </span>
                      ))}
                    </div>
                    <span className="fd-card-subtitle lg-tabular">{c.task_key}</span>
                  </div>
                  <div className="wr-item-title">{c.title}</div>
                  {c.resolution_summary && (
                    <div className="wr-item-sub">{c.resolution_summary}</div>
                  )}
                  <div className="wr-item-actions">
                    <button
                      type="button"
                      className="fd-chip-action"
                      onClick={() => onOpenCard(c.id)}
                    >
                      <span>Open Card</span>
                      <ArrowUpRight size={10} />
                    </button>
                    <button
                      type="button"
                      className="fd-chip-action"
                      onClick={() => {
                        setRuleProjectId(c.project_id)
                        setRuleDraft(c.title)
                      }}
                    >
                      <BookMarked size={10} />
                      <span>Draft Rule</span>
                    </button>
                  </div>
                </article>
              ))
            )}
          </div>
        </section>

        {/* Right: 4-Tier Memory Promotion */}
        <section className="lg-inset-pane wr-col">
          <div className="fd-eyebrow">4-Tier Memory Promotion</div>

          <div className="lg-inset-card wr-placement-guide">
            One-off → <strong>Archive</strong> · Single repo → <strong>Repo Memory</strong> · Cross-project habit →{' '}
            <strong>Global Soul (≤12)</strong> · Prevents real loss → <strong>Guardrail</strong>
          </div>

          <div className="lg-inset-card wr-composer">
            <div className="fd-eyebrow">Promote Custom Lesson</div>
            <textarea
              className="fd-textarea wr-rule-input"
              rows={2}
              placeholder="Write a crisp falsifiable rule (e.g. 'Always guard non-git worktrees before running git RPCs')…"
              value={ruleDraft}
              onChange={(e) => setRuleDraft(e.target.value)}
            />
            <div className="wr-composer-actions">
              <select
                className="acp-select wr-proj-select"
                value={ruleProjectId}
                onChange={(e) => setRuleProjectId(e.target.value)}
                aria-label="Target project for repo memory"
              >
                {projectOptions.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="fd-chip-action"
                disabled={busy || !ruleDraft.trim()}
                onClick={() => void promoteCustomRule('agents_md')}
              >
                <BookMarked size={11} />
                <span>Repo AGENTS.md</span>
              </button>
              <button
                type="button"
                className="fd-chip-action"
                disabled={busy || !ruleDraft.trim()}
                onClick={() => void promoteCustomRule('skill')}
              >
                <Wrench size={11} />
                <span>Repo Skill</span>
              </button>
              <button
                type="button"
                className="fd-chip-action"
                disabled={busy || !ruleDraft.trim()}
                onClick={() => void promoteCustomRule('soul')}
              >
                <Sparkles size={11} />
                <span>Global Soul</span>
              </button>
            </div>
          </div>

          <div className="fd-card-head-row">
            <div className="fd-eyebrow lg-tabular">
              Harvested Candidates ({filteredCandidates.length})
            </div>
            <div className="wr-chip-group" role="tablist" aria-label="Memory axis filter">
              {(
                [
                  ['all', `All ${axisCounts.all}`],
                  ['personal', `Personal ${axisCounts.personal}`],
                  ['env', `Work Env ${axisCounts.env}`],
                  ['project', `Project ${axisCounts.project}`],
                ] as const
              ).map(([axis, label]) => (
                <button
                  key={axis}
                  type="button"
                  role="tab"
                  aria-selected={axisFilter === axis}
                  className={`fd-filter-chip lg-tabular ${axisFilter === axis ? 'active' : ''}`}
                  onClick={() => setAxisFilter(axis)}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
          <div className="wr-scroll">
            {filteredCandidates.length === 0 ? (
              <div className="lg-inset-card fd-card-subtitle">
                No pending {axisFilter === 'all' ? '' : `${axisFilter} `}candidates. Click Harvest &amp; Consolidate after a workday.
              </div>
            ) : (
              filteredCandidates.map((cand) => {
                const axis = getCandidateAxis(cand)
                const envDomain = getCandidateDomain(cand)
                return (
                  <article key={cand.id} className="lg-inset-card wr-item">
                    <div className="fd-card-head-row">
                      <div className="wr-item-badges">
                        <span
                          className={`fd-kind-pill ${
                            axis === 'personal'
                              ? 'fd-kind-briefing'
                              : axis === 'env'
                                ? 'fd-kind-outbox_action'
                                : 'fd-kind-merge_lite'
                          }`}
                        >
                          {axis === 'personal'
                            ? 'Personal'
                            : axis === 'env'
                              ? `Env: ${envDomain || 'corp'}`
                              : `Project`}
                        </span>
                        {axis === 'project' && cand.scope_id && (
                          <span className="fd-proof-pill">{cand.scope_id}</span>
                        )}
                        {axis !== 'env' && cand.is_soul_candidate && (
                          <span className="fd-proof-pill">Soul Eligible</span>
                        )}
                        {cand.is_graduation_ready && (
                          <span className="fd-proof-pill passed">Guardrail Ready</span>
                        )}
                      </div>
                      <span className="fd-card-subtitle lg-tabular">helped {cand.helped_count}</span>
                    </div>
                    <div className="wr-item-title">{cand.title}</div>
                    {cand.quote && <div className="wr-item-sub">“{cand.quote}”</div>}
                    <div className="wr-tier-row">
                      <button
                        type="button"
                        className="fd-filter-chip"
                        disabled={busy}
                        onClick={() => void promoteCandidate(cand, 'archive')}
                      >
                        <Archive size={11} />
                        <span>Archive</span>
                      </button>
                      {axis === 'env' ? (
                        <button
                          type="button"
                          className="fd-filter-chip active"
                          disabled={busy}
                          onClick={() => void promoteCandidate(cand, 'env')}
                        >
                          <Shield size={11} />
                          <span>Env Memory</span>
                        </button>
                      ) : axis === 'personal' ? (
                        <>
                          <button
                            type="button"
                            className="fd-filter-chip active"
                            disabled={busy}
                            onClick={() => void promoteCandidate(cand, 'soul')}
                          >
                            <Sparkles size={11} />
                            <span>Global Soul</span>
                          </button>
                          {cand.is_graduation_ready && (
                            <button
                              type="button"
                              className="fd-filter-chip"
                              disabled={busy}
                              onClick={() => void promoteCandidate(cand, 'guardrail')}
                            >
                              <Shield size={11} />
                              <span>Guardrail</span>
                            </button>
                          )}
                        </>
                      ) : (
                        <>
                          <button
                            type="button"
                            className="fd-filter-chip"
                            disabled={busy}
                            onClick={() => void promoteCandidate(cand, 'repo')}
                          >
                            <BookMarked size={11} />
                            <span>Repo Memory</span>
                          </button>
                          {cand.is_soul_candidate && (
                            <button
                              type="button"
                              className="fd-filter-chip"
                              disabled={busy}
                              onClick={() => void promoteCandidate(cand, 'soul')}
                            >
                              <Sparkles size={11} />
                              <span>Global Soul</span>
                            </button>
                          )}
                          {cand.is_graduation_ready && (
                            <button
                              type="button"
                              className="fd-filter-chip"
                              disabled={busy}
                              onClick={() => void promoteCandidate(cand, 'guardrail')}
                            >
                              <Shield size={11} />
                              <span>Guardrail</span>
                            </button>
                          )}
                        </>
                      )}
                    </div>
                  </article>
                )
              })
            )}
          </div>
        </section>
      </div>
    </div>
  )
}
