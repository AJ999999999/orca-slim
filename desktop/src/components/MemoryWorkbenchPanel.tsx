import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  Activity,
  BookOpen,
  CalendarClock,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Loader2,
  RefreshCw,
  Search,
  ShieldCheck,
} from 'lucide-react'
import {
  briefingList,
  governanceMetrics,
  knowledgeList,
  knowledgePromote,
  knowledgeRetire,
  ledgerExportPhase1,
  ledgerSync,
  memoryHarvest,
  watchdogListRuns,
} from '../rpc'
import { useAmbientStore } from '../stores/ambientStore'
import type {
  GovernanceMetrics,
  KnowledgeEntryRecord,
  WatchdogRunRecord,
  WorkdayBriefingRecord,
} from '../types/workbench'
import { EmptyState } from './ui/EmptyState'

type SectionMode = 'rules' | 'briefings' | 'health'
type RuleStatusFilter = 'all' | 'candidate' | 'active' | 'retired'

const PAGE_SIZE = 25

function errText(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function briefingBadge(status: WorkdayBriefingRecord['status']): string {
  if (status === 'quiet') return 'badge badge-green'
  return 'badge badge-amber'
}

function watchdogBadge(status: WatchdogRunRecord['overall_status']): string {
  if (status === 'quiet') return 'badge badge-green'
  if (status === 'warn') return 'badge badge-amber'
  return 'badge badge-red'
}

function knowledgeBadge(entry: KnowledgeEntryRecord): string {
  if (entry.status === 'candidate') return 'badge badge-amber'
  if (entry.status === 'retired') return 'badge badge-muted'
  return 'badge badge-green'
}

function formatPct(rate: number): string {
  if (!Number.isFinite(rate)) return '—'
  return `${(rate * 100).toFixed(1)}%`
}

interface Props {
  section?: SectionMode
}

export function MemoryWorkbenchPanel({ section = 'rules' }: Props) {
  const [entries, setEntries] = useState<KnowledgeEntryRecord[]>([])
  const [briefings, setBriefings] = useState<WorkdayBriefingRecord[]>([])
  const [runs, setRuns] = useState<WatchdogRunRecord[]>([])
  const [govMetrics, setGovMetrics] = useState<GovernanceMetrics | null>(null)
  const [loading, setLoading] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)

  // Progressive UI disclosure & pagination state
  const [statusFilter, setStatusFilter] = useState<RuleStatusFilter>('all')
  const [searchQuery, setSearchQuery] = useState('')
  const [expandedRuleId, setExpandedRuleId] = useState<string | null>(null)
  const [visibleCount, setVisibleCount] = useState(PAGE_SIZE)
  const [ruleRefs, setRuleRefs] = useState<Record<string, string>>({})
  const [hideQuietBriefings, setHideQuietBriefings] = useState(false)
  const [expandedRunId, setExpandedRunId] = useState<number | null>(null)

  // Wave 3 per-tab lazy data loading
  const refresh = useCallback(async () => {
    setLoading(true)
    setError(null)
    try {
      if (section === 'rules') {
        const nextEntries = await knowledgeList({ limit: 200 })
        setEntries(nextEntries)
      } else if (section === 'briefings') {
        const nextBriefings = await briefingList(30)
        setBriefings(nextBriefings)
      } else {
        const [nextRuns, nextGov] = await Promise.all([
          watchdogListRuns(25),
          governanceMetrics().catch(() => null),
        ])
        setRuns(nextRuns)
        setGovMetrics(nextGov)
      }
    } catch (err) {
      setError(errText(err))
    } finally {
      setLoading(false)
    }
  }, [section])

  useEffect(() => {
    setVisibleCount(PAGE_SIZE)
    void refresh()
  }, [refresh])

  const filteredEntries = useMemo(() => {
    const q = searchQuery.trim().toLowerCase()
    return entries.filter((e) => {
      if (statusFilter !== 'all' && e.status !== statusFilter) return false
      if (!q) return true
      return (
        e.title.toLowerCase().includes(q) ||
        e.body.toLowerCase().includes(q) ||
        (e.scope_id ?? '').toLowerCase().includes(q) ||
        e.authority_level.toLowerCase().includes(q)
      )
    })
  }, [entries, statusFilter, searchQuery])

  const visibleEntries = useMemo(
    () => filteredEntries.slice(0, visibleCount),
    [filteredEntries, visibleCount],
  )

  const filteredBriefings = useMemo(
    () => (hideQuietBriefings ? briefings.filter((b) => b.status !== 'quiet') : briefings),
    [briefings, hideQuietBriefings],
  )

  const promote = async (
    entry: KnowledgeEntryRecord,
    tier: 'advisory' | 'trusted_kernel',
  ) => {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      await knowledgePromote({
        id: entry.id,
        target_scope: 'global',
        target_trust_tier: tier,
        promoted_by: 'owner',
        is_human: true,
      })
      setNotice(tier === 'trusted_kernel' ? 'Pinned to trusted global' : 'Promoted to global advisory')
      await refresh()
      void useAmbientStore.getState().refreshLightCounts()
    } catch (err) {
      setError(errText(err))
    } finally {
      setBusy(false)
    }
  }

  const retire = async (entry: KnowledgeEntryRecord, supersededBy?: string) => {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      await knowledgeRetire({
        id: entry.id,
        is_human: true,
        superseded_by: supersededBy,
      })
      setNotice(
        supersededBy ? `Graduated to ${supersededBy} and retired prose` : 'Entry retired',
      )
      await refresh()
      void useAmbientStore.getState().refreshLightCounts()
    } catch (err) {
      setError(errText(err))
    } finally {
      setBusy(false)
    }
  }

  const syncLedger = async () => {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      const report = await ledgerSync()
      setNotice(
        `Ledger sync: ${report.files_scanned} files, ${report.entries_upserted} upserted, ${report.entries_deleted} deleted`,
      )
      await refresh()
      void useAmbientStore.getState().refreshLightCounts()
    } catch (err) {
      setError(errText(err))
    } finally {
      setBusy(false)
    }
  }

  const harvestSessions = async () => {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      const report = await memoryHarvest()
      setNotice(
        `Harvested ${report.sessions_scanned} sessions (+${report.vault_messages_indexed} Vault msgs, +${report.signals_extracted} signals, ${report.state_cards_updated} STATE.md updated; total ${report.vault_stats.messages} indexed)`,
      )
      await refresh()
      void useAmbientStore.getState().refreshLightCounts()
    } catch (err) {
      setError(errText(err))
    } finally {
      setBusy(false)
    }
  }

  const exportPhase1 = async () => {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      const result = await ledgerExportPhase1()
      setNotice(`Exported ${result.exported} Phase 1 entries to proposals.md`)
      await refresh()
    } catch (err) {
      setError(errText(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="gov-panel" data-testid="memory-workbench-panel">
      {/* Contextual section toolbar */}
      <div className="gov-toolbar">
        {section === 'rules' && (
          <>
            <div className="row-tight" style={{ flexWrap: 'wrap' }}>
              <div className="segmented-control" role="tablist" aria-label="Filter rule status">
                {(['all', 'candidate', 'active', 'retired'] as RuleStatusFilter[]).map((st) => (
                  <button
                    key={st}
                    type="button"
                    role="tab"
                    aria-selected={statusFilter === st}
                    className={`seg-btn ${statusFilter === st ? 'active' : ''}`}
                    onClick={() => {
                      setStatusFilter(st)
                      setVisibleCount(PAGE_SIZE)
                    }}
                  >
                    {st}
                  </button>
                ))}
              </div>
              <div className="search-input-wrap" style={{ width: 220 }}>
                <Search size={12} className="search-icon" />
                <input
                  placeholder="Filter rules…"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                />
              </div>
              <span className="badge badge-muted mono">{filteredEntries.length}</span>
            </div>
            <div className="row-tight">
              <button
                type="button"
                className="secondary"
                onClick={() => void harvestSessions()}
                disabled={busy}
                title="Incrementally index Copilot CLI & Orca sessions into Vault FTS5, signals, and STATE.md"
              >
                Harvest sessions
              </button>
              <button type="button" className="secondary" onClick={() => void syncLedger()} disabled={busy}>
                Sync ledger
              </button>
              <button
                type="button"
                className="icon-btn"
                onClick={() => void refresh()}
                disabled={loading || busy}
                title="Refresh ledger rules"
                aria-label="Refresh ledger rules"
              >
                <RefreshCw size={13} className={loading ? 'spin' : ''} />
              </button>
            </div>
          </>
        )}

        {section === 'briefings' && (
          <>
            <div className="row-tight">
              <CalendarClock size={14} className="muted-icon" />
              <span className="inbox-toolbar-title">9–5 Briefings</span>
              <span className="badge badge-muted mono">{filteredBriefings.length}</span>
            </div>
            <div className="row-tight">
              <label className="checkbox-label">
                <input
                  type="checkbox"
                  checked={hideQuietBriefings}
                  onChange={(e) => setHideQuietBriefings(e.target.checked)}
                />
                Hide [quiet]
              </label>
              <button
                type="button"
                className="icon-btn"
                onClick={() => void refresh()}
                disabled={loading}
                title="Refresh briefings"
                aria-label="Refresh briefings"
              >
                <RefreshCw size={13} className={loading ? 'spin' : ''} />
              </button>
            </div>
          </>
        )}

        {section === 'health' && (
          <>
            <div className="row-tight">
              <Activity size={14} className="muted-icon" />
              <span className="inbox-toolbar-title">Watchdog &amp; Setup Health</span>
              <span className="badge badge-muted mono">{runs.length} runs</span>
            </div>
            <div className="row-tight">
              <button
                type="button"
                className="secondary"
                onClick={() => void harvestSessions()}
                disabled={busy}
                title="Incrementally index Copilot CLI & Orca sessions into Vault FTS5, signals, and STATE.md"
              >
                Harvest sessions
              </button>
              <button type="button" className="secondary" onClick={() => void syncLedger()} disabled={busy}>
                Sync ledger
              </button>
              <button type="button" className="secondary" onClick={() => void exportPhase1()} disabled={busy}>
                Export Phase 1
              </button>
              <button
                type="button"
                className="icon-btn"
                onClick={() => void refresh()}
                disabled={loading || busy}
                title="Refresh health & watchdog"
                aria-label="Refresh health"
              >
                <RefreshCw size={13} className={loading ? 'spin' : ''} />
              </button>
            </div>
          </>
        )}
      </div>

      {error && <div className="error-banner compact">{error}</div>}
      {notice && <div className="gov-notice">{notice}</div>}

      <div className="gov-scroll">
        {section === 'rules' && (
          <section className="gov-section">
            {loading && entries.length === 0 ? (
              <div className="gov-empty">
                <Loader2 size={14} className="spin" /> Loading knowledge entries…
              </div>
            ) : filteredEntries.length === 0 ? (
              <EmptyState
                icon={<BookOpen size={20} />}
                title="No matching ledger rules"
                description="Sync your wiki ledger or adjust the status/search filter to inspect entries."
              />
            ) : (
              <>
                {visibleEntries.map((entry) => {
                  const isExpanded = expandedRuleId === entry.id
                  return (
                    <div key={entry.id} className={`gov-card gov-rule-row ${isExpanded ? 'expanded' : ''}`}>
                      <button
                        type="button"
                        className="gov-rule-summary"
                        aria-expanded={isExpanded}
                        onClick={() => setExpandedRuleId(isExpanded ? null : entry.id)}
                      >
                        {isExpanded ? <ChevronDown size={13} className="muted-icon" /> : <ChevronRight size={13} className="muted-icon" />}
                        <span className={knowledgeBadge(entry)}>{entry.status}</span>
                        <span className="badge badge-muted mono">{entry.authority_level}</span>
                        <span className="gov-rule-title truncate">{entry.title}</span>
                        <span className="muted-xs mono" style={{ marginLeft: 'auto', flexShrink: 0 }}>
                          {entry.scope}
                          {entry.scope_id ? `:${entry.scope_id}` : ''} · {entry.citation_count} cites
                        </span>
                      </button>

                      {isExpanded && (
                        <div className="gov-rule-detail">
                          <div className="row-tight" style={{ flexWrap: 'wrap' }}>
                            <span className="badge badge-muted mono">{entry.trust_tier}</span>
                            {entry.source_file && (
                              <span className="muted-xs mono">source: {entry.source_file}</span>
                            )}
                            {entry.evidence_status !== 'verified' && (
                              <span className="badge badge-amber">{entry.evidence_status}</span>
                            )}
                            {entry.superseded_by && (
                              <span className="badge badge-green mono">
                                superseded by {entry.superseded_by}
                              </span>
                            )}
                          </div>

                          <div className="gov-card-body">{entry.body}</div>

                          {(entry.applies_when || entry.failure_boundary) && (
                            <div className="gov-rule-meta">
                              {entry.applies_when && (
                                <div className="muted-xs">
                                  <strong>Applies when:</strong> {entry.applies_when}
                                </div>
                              )}
                              {entry.failure_boundary && (
                                <div className="muted-xs">
                                  <strong>Failure boundary:</strong> {entry.failure_boundary}
                                </div>
                              )}
                            </div>
                          )}

                          <div className="row-tight" style={{ flexWrap: 'wrap', paddingTop: 4 }}>
                            <button
                              type="button"
                              className="acp-btn acp-btn-xs"
                              disabled={busy || entry.authority_level === 'workaround'}
                              title={
                                entry.authority_level === 'workaround'
                                  ? '[workaround] entries cannot be promoted globally'
                                  : undefined
                              }
                              onClick={() => void promote(entry, 'advisory')}
                            >
                              Promote global
                            </button>
                            <button
                              type="button"
                              className="acp-btn acp-btn-xs"
                              disabled={busy || entry.authority_level === 'workaround'}
                              title={
                                entry.authority_level === 'workaround'
                                  ? '[workaround] entries cannot be pinned'
                                  : undefined
                              }
                              onClick={() => void promote(entry, 'trusted_kernel')}
                            >
                              <ShieldCheck size={12} /> Pin trusted
                            </button>
                            {entry.status !== 'retired' && (
                              <>
                                <input
                                  className="acp-input mono"
                                  style={{ width: 170, height: 22, fontSize: 'var(--text-2xs)' }}
                                  placeholder="rule:ast-grep/id"
                                  value={ruleRefs[entry.id] ?? ''}
                                  onChange={(e) =>
                                    setRuleRefs((prev) => ({ ...prev, [entry.id]: e.target.value }))
                                  }
                                  aria-label="Deterministic rule reference"
                                />
                                <button
                                  type="button"
                                  className="acp-btn acp-btn-xs"
                                  disabled={busy || !(ruleRefs[entry.id] ?? '').trim()}
                                  onClick={() => {
                                    const raw = (ruleRefs[entry.id] ?? '').trim()
                                    const ref = raw.startsWith('rule:') ? raw : `rule:${raw}`
                                    void retire(entry, ref)
                                  }}
                                >
                                  Graduate to rule
                                </button>
                                <button
                                  type="button"
                                  className="acp-btn acp-btn-ghost acp-btn-xs"
                                  disabled={busy}
                                  onClick={() => void retire(entry)}
                                >
                                  Retire
                                </button>
                              </>
                            )}
                          </div>
                        </div>
                      )}
                    </div>
                  )
                })}

                {filteredEntries.length > visibleEntries.length && (
                  <button
                    type="button"
                    className="secondary full-width"
                    onClick={() => setVisibleCount((c) => c + PAGE_SIZE)}
                  >
                    Load {Math.min(PAGE_SIZE, filteredEntries.length - visibleEntries.length)} more (
                    {visibleEntries.length} / {filteredEntries.length})
                  </button>
                )}
              </>
            )}
          </section>
        )}

        {section === 'briefings' && (
          <section className="gov-section">
            {loading && briefings.length === 0 ? (
              <div className="gov-empty">
                <Loader2 size={14} className="spin" /> Loading briefings…
              </div>
            ) : filteredBriefings.length === 0 ? (
              <EmptyState
                icon={<CheckCircle2 size={20} />}
                title="No briefings to show"
                description={
                  hideQuietBriefings
                    ? 'All recent briefings were [quiet]. Uncheck "Hide [quiet]" to inspect full history.'
                    : 'Scheduled 9–5 Boot, Wrap-up, and Dreaming briefings will appear here.'
                }
              />
            ) : (
              filteredBriefings.map((briefing) => (
                <div key={briefing.id} className="gov-card">
                  <div className="row-tight">
                    <span className={briefingBadge(briefing.status)}>{briefing.status}</span>
                    <span className="mono muted-xs">
                      {briefing.date_key} · {briefing.anchor_kind}
                    </span>
                  </div>
                  <pre className="gov-pre">{briefing.summary_md}</pre>
                  {briefing.unchecked_paths.length > 0 && (
                    <div className="gov-risk">
                      Unchecked: {briefing.unchecked_paths.join(', ')}
                    </div>
                  )}
                </div>
              ))
            )}
          </section>
        )}

        {section === 'health' && (
          <>
            {govMetrics && (
              <section className="gov-section">
                <div className="section-title">
                  <span>Governance Friction &amp; Reuse</span>
                </div>
                <div className="queue-metrics-grid">
                  <div className="scorecard-metric">
                    <span className="scorecard-metric-label">Briefing Ignore Rate</span>
                    <span className="scorecard-metric-val mono">{formatPct(govMetrics.ignore_rate)}</span>
                  </div>
                  <div className="scorecard-metric">
                    <span className="scorecard-metric-label">Human Undo / Edit Rate</span>
                    <span className="scorecard-metric-val mono">{formatPct(govMetrics.undo_rate)}</span>
                  </div>
                  <div className="scorecard-metric">
                    <span className="scorecard-metric-label">Global Rule Reuse</span>
                    <span className="scorecard-metric-val mono">
                      {govMetrics.reused_global_entries} / {govMetrics.active_global_entries}
                    </span>
                  </div>
                  <div className={`scorecard-metric ${govMetrics.expired_waivers > 0 ? 'warn' : ''}`}>
                    <span className="scorecard-metric-label">Waivers (Open / Expired)</span>
                    <span className="scorecard-metric-val mono">
                      {govMetrics.open_waivers} / {govMetrics.expired_waivers}
                    </span>
                  </div>
                </div>
              </section>
            )}

            <section className="gov-section">
              <div className="section-title">
                <span>0-LLM Watchdog Runs</span>
                <span className="badge badge-muted mono">{runs.length}</span>
              </div>
              {loading && runs.length === 0 ? (
                <div className="gov-empty">
                  <Loader2 size={14} className="spin" /> Loading watchdog runs…
                </div>
              ) : runs.length === 0 ? (
                <EmptyState
                  icon={<CheckCircle2 size={20} />}
                  title="No watchdog runs recorded"
                  description="5-check deterministic watchdog health runs will appear here."
                />
              ) : (
                runs.map((run) => {
                  const isOpen = expandedRunId === run.id
                  return (
                    <div key={run.id} className="gov-card gov-rule-row">
                      <button
                        type="button"
                        className="gov-rule-summary"
                        aria-expanded={isOpen}
                        onClick={() => setExpandedRunId(isOpen ? null : run.id)}
                      >
                        {isOpen ? <ChevronDown size={13} className="muted-icon" /> : <ChevronRight size={13} className="muted-icon" />}
                        <span className={watchdogBadge(run.overall_status)}>{run.overall_status}</span>
                        <span className="muted-xs mono">
                          #{run.id} · {new Date(run.created_at).toLocaleString()}
                        </span>
                      </button>
                      {isOpen && (
                        <div className="gov-rule-detail">
                          <pre className="gov-pre">{run.report_json}</pre>
                        </div>
                      )}
                    </div>
                  )
                })
              )}
            </section>
          </>
        )}
      </div>
    </div>
  )
}
