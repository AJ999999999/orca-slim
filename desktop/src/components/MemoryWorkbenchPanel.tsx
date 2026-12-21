import { useEffect, useState } from 'react'
import { BookOpen, Loader2, RefreshCw, ShieldCheck } from 'lucide-react'
import {
  briefingList,
  knowledgeList,
  knowledgePromote,
  knowledgeRetire,
  ledgerExportPhase1,
  ledgerSync,
  watchdogListRuns,
} from '../rpc'
import type {
  KnowledgeEntryRecord,
  WatchdogRunRecord,
  WorkdayBriefingRecord,
} from '../types/workbench'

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

export function MemoryWorkbenchPanel() {
  const [entries, setEntries] = useState<KnowledgeEntryRecord[]>([])
  const [briefings, setBriefings] = useState<WorkdayBriefingRecord[]>([])
  const [runs, setRuns] = useState<WatchdogRunRecord[]>([])
  const [loading, setLoading] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [ruleRefs, setRuleRefs] = useState<Record<string, string>>({})

  const refresh = async () => {
    setLoading(true)
    setError(null)
    try {
      const [nextEntries, nextBriefings, nextRuns] = await Promise.all([
        knowledgeList({ limit: 200 }),
        briefingList(20),
        watchdogListRuns(20),
      ])
      setEntries(nextEntries)
      setBriefings(nextBriefings)
      setRuns(nextRuns)
    } catch (err) {
      setError(errText(err))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void refresh()
  }, [])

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
      <div className="gov-toolbar">
        <div className="row-tight">
          <BookOpen size={14} className="muted-icon" />
          <span className="inbox-toolbar-title">Memory &amp; App Workbench</span>
          <span className="badge badge-muted mono">{entries.length}</span>
        </div>
        <div className="row-tight">
          <button type="button" onClick={() => void syncLedger()} disabled={busy}>
            Sync ledger
          </button>
          <button type="button" onClick={() => void exportPhase1()} disabled={busy}>
            Export Phase 1
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={() => void refresh()}
            disabled={loading || busy}
            title="Refresh memory workbench"
            aria-label="Refresh memory workbench"
          >
            <RefreshCw size={13} className={loading ? 'spin' : ''} />
          </button>
        </div>
      </div>

      {error && <div className="error-banner compact">{error}</div>}
      {notice && <div className="gov-notice">{notice}</div>}

      <div className="gov-scroll">
        <section className="gov-section">
          <div className="section-title">
            <span className="row-tight">
              <BookOpen size={13} /> Knowledge entries
            </span>
            {loading && <Loader2 size={12} className="spin" />}
          </div>
          {entries.length === 0 ? (
            <div className="gov-empty">No knowledge entries yet.</div>
          ) : (
            entries.map((entry) => (
              <div key={entry.id} className="gov-card">
                <div className="row-tight">
                  <span className={knowledgeBadge(entry)}>{entry.status}</span>
                  <span className="badge badge-muted mono">{entry.authority_level}</span>
                  <span className="badge badge-muted mono">{entry.trust_tier}</span>
                  <span className="muted-xs">
                    {entry.scope}
                    {entry.scope_id ? `:${entry.scope_id}` : ''}
                  </span>
                </div>
                <div className="gov-item-title">{entry.title}</div>
                <div className="gov-card-body">{entry.body}</div>
                <div className="row-tight muted-xs">
                  <span>citations: {entry.citation_count}</span>
                  {entry.source_file && <span>source: {entry.source_file}</span>}
                  {entry.evidence_status !== 'verified' && (
                    <span className="badge badge-amber">{entry.evidence_status}</span>
                  )}
                </div>
                <div className="row-tight">
                  <button
                    type="button"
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
                        placeholder="rule:ast-grep/id"
                        value={ruleRefs[entry.id] ?? ''}
                        onChange={(e) =>
                          setRuleRefs((prev) => ({ ...prev, [entry.id]: e.target.value }))
                        }
                        aria-label="Deterministic rule reference"
                      />
                      <button
                        type="button"
                        disabled={busy || !(ruleRefs[entry.id] ?? '').trim()}
                        onClick={() => {
                          const raw = (ruleRefs[entry.id] ?? '').trim()
                          const ref = raw.startsWith('rule:') ? raw : `rule:${raw}`
                          void retire(entry, ref)
                        }}
                      >
                        Graduate to rule
                      </button>
                      <button type="button" disabled={busy} onClick={() => void retire(entry)}>
                        Retire
                      </button>
                    </>
                  )}
                </div>
              </div>
            ))
          )}
        </section>

        <section className="gov-section">
          <div className="section-title">
            <span className="row-tight">9–5 Briefings</span>
            <span className="badge badge-muted mono">{briefings.length}</span>
          </div>
          {briefings.length === 0 ? (
            <div className="gov-empty">No briefings recorded.</div>
          ) : (
            briefings.map((briefing) => (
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

        <section className="gov-section">
          <div className="section-title">
            <span className="row-tight">Watchdog runs</span>
            <span className="badge badge-muted mono">{runs.length}</span>
          </div>
          {runs.length === 0 ? (
            <div className="gov-empty">No watchdog runs recorded.</div>
          ) : (
            runs.map((run) => (
              <div key={run.id} className="gov-card">
                <div className="row-tight">
                  <span className={watchdogBadge(run.overall_status)}>{run.overall_status}</span>
                  <span className="muted-xs mono">
                    #{run.id} · {new Date(run.created_at).toLocaleString()}
                  </span>
                </div>
              </div>
            ))
          )}
        </section>
      </div>
    </div>
  )
}
