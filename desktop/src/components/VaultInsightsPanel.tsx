import { useEffect, useState } from 'react'
import { BookOpen, Database, Loader2, RefreshCw, Search, Sparkles } from 'lucide-react'
import { useVaultStore } from '../stores/vaultStore'
import { memoryHarvest, type HarvestReport, type InsightRecord } from '../rpc'

interface Props {
  activeProjectId: string | null
}

const INSIGHT_KINDS: Array<InsightRecord['kind'] | 'all'> = [
  'all',
  'decision',
  'failure_signature',
  'convention',
  'artifact',
  'judgment_asset',
]

export function VaultInsightsPanel({ activeProjectId }: Props) {
  const {
    hits,
    nextCursor,
    totalInSnapshot,
    insights,
    lastQuery,
    maxTokens,
    searching,
    loadingInsights,
    distilling,
    error,
    setMaxTokens,
    searchVault,
    queryInsights,
    distillNote,
  } = useVaultStore()

  const [query, setQuery] = useState('')
  const [scoped, setScoped] = useState(true)
  const [note, setNote] = useState('')
  const [kindFilter, setKindFilter] = useState<InsightRecord['kind'] | 'all'>('all')
  const [harvesting, setHarvesting] = useState(false)
  const [harvestSummary, setHarvestSummary] = useState<string | null>(null)

  const projectFilter = scoped ? activeProjectId : null

  const runHarvest = async () => {
    setHarvesting(true)
    setHarvestSummary(null)
    try {
      const rep: HarvestReport = await memoryHarvest()
      setHarvestSummary(
        `${rep.vault_stats.sessions} sessions · ${rep.vault_stats.messages} msgs · ${rep.vault_stats.signals} signals`,
      )
      void queryInsights(query, projectFilter)
      if (query.trim()) {
        void searchVault(query, projectFilter, null)
      }
    } finally {
      setHarvesting(false)
    }
  }

  useEffect(() => {
    if (activeProjectId) {
      void queryInsights('', activeProjectId)
    }
  }, [activeProjectId, queryInsights])

  const runSearch = () => {
    void searchVault(query, projectFilter, null)
    void queryInsights(query, projectFilter)
  }

  const filteredInsights =
    kindFilter === 'all' ? insights : insights.filter((ins) => ins.kind === kindFilter)

  const usedInsightTokens = filteredInsights.reduce((acc, ins) => acc + ins.token_cost, 0)

  return (
    <div className="vault-panel" data-testid="vault-insights-panel">
      {error && <div className="error-banner compact">{error}</div>}

      <section className="vault-section">
        <div className="section-title">
          <span className="row-tight">
            <Database size={13} />
            AI Vault FTS5 Search
          </span>
          <span className="row-tight">
            {harvestSummary && <span className="badge badge-muted mono">{harvestSummary}</span>}
            {totalInSnapshot > 0 && (
              <span className="badge badge-muted">
                {hits.length} / {totalInSnapshot}
              </span>
            )}
            <button
              type="button"
              className="secondary"
              disabled={harvesting}
              onClick={() => void runHarvest()}
              title="Index all Copilot CLI & Orca sessions into Vault FTS5 and refresh STATE.md"
            >
              {harvesting ? <Loader2 size={12} className="spin" /> : <RefreshCw size={12} />}
              <span>Harvest</span>
            </button>
          </span>
        </div>

        <form
          className="vault-search-form"
          onSubmit={(e) => {
            e.preventDefault()
            runSearch()
          }}
        >
          <div className="search-input-wrap">
            <Search size={13} className="search-icon" />
            <input
              placeholder="Search session transcripts..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
          <button className="primary" type="submit" disabled={searching}>
            {searching ? <Loader2 size={13} className="spin" /> : 'Search'}
          </button>
        </form>

        <div className="vault-controls">
          <label className="checkbox-label">
            <input type="checkbox" checked={scoped} onChange={(e) => setScoped(e.target.checked)} />
            Active project only
          </label>
          <label className="row-tight muted-xs">
            Budget:
            <select
              value={maxTokens}
              onChange={(e) => {
                const next = Number(e.target.value)
                setMaxTokens(next)
                void queryInsights(query, projectFilter, next)
              }}
            >
              <option value={1000}>1k tok</option>
              <option value={2000}>2k tok</option>
              <option value={4000}>4k tok</option>
              <option value={8000}>8k tok</option>
            </select>
          </label>
        </div>

        <div className="vault-results">
          {hits.length === 0 ? (
            <div className="empty-hint">
              {lastQuery ? `No transcript hits for "${lastQuery}".` : 'Enter a query to search FTS5 transcripts.'}
            </div>
          ) : (
            hits.map((h) => (
              <div key={h.message_id} className="vault-hit">
                <div className="vault-hit-meta mono">
                  <span className="badge badge-accent">{h.role}</span>
                  <span>{h.session_id.slice(0, 8)}</span>
                  <span>{new Date(h.created_at).toLocaleString()}</span>
                </div>
                <div className="vault-hit-snippet">{h.snippet}</div>
              </div>
            ))
          )}
          {nextCursor && (
            <button
              className="secondary full-width"
              disabled={searching}
              onClick={() => void searchVault(lastQuery, projectFilter, nextCursor)}
            >
              {searching ? 'Loading...' : `Load Next Page (${hits.length} / ${totalInSnapshot})`}
            </button>
          )}
        </div>
      </section>

      <section className="vault-section">
        <div className="section-title">
          <span className="row-tight">
            <Sparkles size={13} />
            Insights & Decision Graph
          </span>
          <span className="mono muted-xs">
            ~{usedInsightTokens} / {maxTokens} tok
          </span>
        </div>

        <form
          className="row"
          onSubmit={(e) => {
            e.preventDefault()
            if (!activeProjectId || !note.trim()) return
            void distillNote(activeProjectId, note.trim())
            setNote('')
          }}
        >
          <input
            style={{ flex: 1 }}
            placeholder="Distill note (Decision: / Error: / Rule: ...)"
            value={note}
            onChange={(e) => setNote(e.target.value)}
          />
          <button className="secondary" type="submit" disabled={!activeProjectId || !note.trim() || distilling}>
            {distilling ? <Loader2 size={13} className="spin" /> : 'Distill'}
          </button>
        </form>

        <div className="pill-filter-row">
          {INSIGHT_KINDS.map((k) => (
            <button
              key={k}
              className={`pill-btn ${kindFilter === k ? 'active' : ''}`}
              onClick={() => setKindFilter(k)}
            >
              {k.replace('_', ' ')}
            </button>
          ))}
        </div>

        <div className="vault-results">
          {loadingInsights ? (
            <div className="empty-hint">
              <Loader2 size={14} className="spin" /> Loading insights...
            </div>
          ) : filteredInsights.length === 0 ? (
            <div className="empty-hint">
              <BookOpen size={14} /> No insights recorded yet for this filter.
            </div>
          ) : (
            filteredInsights.map((ins) => (
              <div key={ins.id} className="insight-card">
                <div className="insight-card-header">
                  <span className={`badge badge-kind-${ins.kind}`}>{ins.kind}</span>
                  <span className="mono muted-xs">~{ins.token_cost} tok</span>
                </div>
                <div className="insight-summary">{ins.summary}</div>
                {ins.entities.length > 0 && (
                  <div className="insight-entities">
                    {ins.entities.map((ent) => (
                      <span key={ent} className="entity-chip mono">
                        {ent}
                      </span>
                    ))}
                  </div>
                )}
              </div>
            ))
          )}
        </div>
      </section>
    </div>
  )
}
