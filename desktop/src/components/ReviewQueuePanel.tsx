import { useEffect, useState } from 'react'
import {
  Activity,
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Play,
  RefreshCw,
  RotateCcw,
} from 'lucide-react'
import { useSchedulerStore } from '../stores/schedulerStore'
import { EmptyState } from './ui/EmptyState'

function formatMs(ms?: number | null): string {
  if (ms == null || Number.isNaN(ms)) return '—'
  if (ms < 1000) return `${Math.round(ms)}ms`
  const s = ms / 1000
  if (s < 60) return `${s.toFixed(1)}s`
  return `${(s / 60).toFixed(1)}m`
}

function formatPct(v?: number | null): string {
  if (v == null || Number.isNaN(v)) return '—'
  return `${Math.round(v * 100)}%`
}

export function ReviewQueuePanel() {
  const {
    liveState,
    blockingPrompts,
    deliverables,
    metrics,
    loading,
    error,
    refreshQueue,
    refreshMetrics,
    startReview,
    resolveReview,
  } = useSchedulerStore()

  const [metricsExpanded, setMetricsExpanded] = useState(false)

  useEffect(() => {
    void refreshQueue()
    void refreshMetrics()
  }, [refreshQueue, refreshMetrics])

  const rho = metrics?.rho ?? liveState?.estimated_rho ?? null
  const rhoWarn = rho != null && rho >= (metrics?.target_rho ?? 0.7)
  const currentWip = liveState?.review_wip ?? blockingPrompts.length + deliverables.length
  const maxWip = metrics?.max_review_wip ?? 3
  const wipWarn = currentWip >= maxWip

  return (
    <div className="gov-panel" data-testid="review-queue-panel">
      <div className="gov-toolbar">
        <button
          type="button"
          className="queue-pressure-toggle"
          onClick={() => setMetricsExpanded((v) => !v)}
          aria-expanded={metricsExpanded}
        >
          {metricsExpanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          <Activity size={13} className="muted-icon" />
          <span className="inbox-toolbar-title">Queue Pressure</span>
          <span className={`badge ${rhoWarn ? 'badge-amber' : 'badge-muted'} mono`}>
            ρ {formatPct(rho)}
          </span>
          <span className={`badge ${wipWarn ? 'badge-amber' : 'badge-muted'} mono`}>
            WIP {currentWip}/{maxWip}
          </span>
        </button>

        <button
          type="button"
          className="icon-btn"
          onClick={() => {
            void refreshQueue()
            void refreshMetrics()
          }}
          title="Refresh Review Queue"
          aria-label="Refresh review queue"
          disabled={loading}
        >
          <RefreshCw size={13} className={loading ? 'spin' : ''} />
        </button>
      </div>

      <div className="gov-scroll">
        {error && <div className="error-banner compact">{error}</div>}

        {liveState?.paused_reason && (
          <div className="warn-banner compact row-tight">
            <AlertTriangle size={13} />
            <span>
              Dispatch paused: <strong className="mono">{liveState.paused_reason}</strong>
            </span>
          </div>
        )}

        {/* Progressive disclosure: 6 detailed queuing metrics expand on demand */}
        {metricsExpanded && (
          <div className="queue-metrics-grid">
            <MetricCard label="Utilization ρ" value={formatPct(rho)} warn={rhoWarn} />
            <MetricCard label="Review WIP" value={`${currentWip} / ${maxWip}`} warn={wipWarn} />
            <MetricCard label="Avg Wait" value={formatMs(metrics?.avg_wait_ms)} />
            <MetricCard label="Avg Service" value={formatMs(metrics?.avg_service_ms)} />
            <MetricCard
              label="Variance c_s"
              value={metrics?.c_s != null ? metrics.c_s.toFixed(2) : '—'}
              warn={(metrics?.c_s ?? 0) > 1}
            />
            <MetricCard label="Rework Rate p" value={formatPct(metrics?.rework_rate_p)} />
          </div>
        )}

        {blockingPrompts.length === 0 && deliverables.length === 0 && !loading ? (
          <EmptyState
            icon={<CheckCircle2 size={20} />}
            title="Live queue is clear"
            description="No blocking permission prompts or scheduler deliverables waiting for review."
          />
        ) : (
          <>
            <section className="gov-section">
              <div className="section-title">
                <span>Tier 1 · Blocking Prompts</span>
                <span className="badge badge-muted mono">{blockingPrompts.length}</span>
              </div>
              {blockingPrompts.length === 0 ? (
                <div className="empty-hint">No pending permission or elicitation prompts.</div>
              ) : (
                <div className="scorecard-list">
                  {blockingPrompts.map((p) => (
                    <div key={`${p.session_id}:${String(p.request_id)}`} className="gov-card">
                      <div className="gov-detail-head">
                        <strong className="mono">{p.kind}</strong>
                        <span className="badge badge-amber mono">{p.session_id.slice(0, 8)}</span>
                      </div>
                      <div className="muted-xs mono">{p.method}</div>
                    </div>
                  ))}
                </div>
              )}
            </section>

            <section className="gov-section">
              <div className="section-title">
                <span>Tier 2 · Deliverables</span>
                <span className="badge badge-muted mono">{deliverables.length}</span>
              </div>
              {deliverables.length === 0 ? (
                <div className="empty-hint">No deliverables queued.</div>
              ) : (
                <div className="scorecard-list">
                  {deliverables.map((task) => (
                    <div key={task.task_id} className="gov-card">
                      <div className="gov-detail-head">
                        <strong className="mono">{task.task_id.slice(0, 8)}</strong>
                        <span className="badge badge-muted mono">{task.status}</span>
                      </div>
                      <div className="muted-xs">
                        {task.assigned_agent} · age {task.age_minutes.toFixed(1)}m · drift{' '}
                        {task.drift_commits} · retries {task.retry_count}
                      </div>
                      <div className="row-tight" style={{ marginTop: 4 }}>
                        {task.status === 'ready_for_review' && (
                          <button
                            type="button"
                            className="acp-btn acp-btn-xs"
                            onClick={() => void startReview(task.task_id)}
                          >
                            <Play size={11} /> Start
                          </button>
                        )}
                        <button
                          type="button"
                          className="acp-btn acp-btn-primary acp-btn-xs"
                          onClick={() => void resolveReview(task.task_id, 'approved')}
                        >
                          <Check size={11} /> Approve
                        </button>
                        <button
                          type="button"
                          className="acp-btn acp-btn-xs"
                          onClick={() => void resolveReview(task.task_id, 'rework')}
                        >
                          <RotateCcw size={11} /> Rework
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </section>
          </>
        )}
      </div>
    </div>
  )
}

function MetricCard({ label, value, warn = false }: { label: string; value: string; warn?: boolean }) {
  return (
    <div className={`scorecard-metric ${warn ? 'warn' : ''}`}>
      <span className="scorecard-metric-label">{label}</span>
      <span className="scorecard-metric-val mono">{value}</span>
    </div>
  )
}
