import { useEffect } from 'react'
import { Check, RefreshCw, RotateCcw, Play, AlertTriangle } from 'lucide-react'
import { useSchedulerStore } from '../stores/schedulerStore'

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

  useEffect(() => {
    void refreshQueue()
    void refreshMetrics()
  }, [refreshQueue, refreshMetrics])

  const rho = metrics?.rho ?? liveState?.estimated_rho ?? null
  const rhoWarn = rho != null && rho >= (metrics?.target_rho ?? 0.7)

  return (
    <div className="panel" data-testid="review-queue-panel" style={{ padding: '12px', overflowY: 'auto', height: '100%' }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '12px' }}>
        <div style={{ fontWeight: 600, fontSize: '13px' }}>Review Queue & Pressure</div>
        <button
          className="icon-btn"
          onClick={() => {
            void refreshQueue()
            void refreshMetrics()
          }}
          title="Refresh Review Queue"
          disabled={loading}
        >
          <RefreshCw size={13} />
        </button>
      </div>

      {error && (
        <div className="wb-error-bar" style={{ marginBottom: '10px', borderRadius: '6px' }}>
          <span>{error}</span>
        </div>
      )}

      {liveState?.paused_reason && (
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: '6px',
            padding: '8px 10px',
            marginBottom: '10px',
            borderRadius: '6px',
            border: '1px solid rgba(245, 158, 11, 0.35)',
            background: 'rgba(245, 158, 11, 0.1)',
            fontSize: '12px',
          }}
        >
          <AlertTriangle size={13} />
          <span>
            Dispatch paused: <strong className="mono">{liveState.paused_reason}</strong>
          </span>
        </div>
      )}

      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'repeat(2, minmax(0, 1fr))',
          gap: '8px',
          marginBottom: '14px',
        }}
      >
        <MetricCard label="Utilization ρ" value={formatPct(rho)} warn={rhoWarn} />
        <MetricCard
          label="Review WIP"
          value={`${liveState?.review_wip ?? blockingPrompts.length + deliverables.length} / ${metrics?.max_review_wip ?? 3}`}
          warn={(liveState?.review_wip ?? 0) >= (metrics?.max_review_wip ?? 3)}
        />
        <MetricCard label="Avg Wait" value={formatMs(metrics?.avg_wait_ms)} />
        <MetricCard label="Avg Service" value={formatMs(metrics?.avg_service_ms)} />
        <MetricCard label="Variance c_s" value={metrics?.c_s != null ? metrics.c_s.toFixed(2) : '—'} warn={(metrics?.c_s ?? 0) > 1} />
        <MetricCard label="Rework Rate p" value={formatPct(metrics?.rework_rate_p)} />
      </div>

      <section style={{ marginBottom: '14px' }}>
        <div className="muted-text" style={{ fontSize: '11px', textTransform: 'uppercase', letterSpacing: '0.04em', marginBottom: '6px' }}>
          Tier 1 · Blocking Prompts ({blockingPrompts.length})
        </div>
        {blockingPrompts.length === 0 ? (
          <div className="muted-text" style={{ fontSize: '12px' }}>No pending permission or elicitation prompts.</div>
        ) : (
          <div style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
            {blockingPrompts.map((p) => (
              <div
                key={`${p.session_id}:${String(p.request_id)}`}
                style={{
                  padding: '8px 10px',
                  borderRadius: '6px',
                  border: '1px solid var(--border, rgba(255,255,255,0.1))',
                  fontSize: '12px',
                }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: '2px' }}>
                  <strong className="mono">{p.kind}</strong>
                  <span className="muted-text mono">{p.session_id.slice(0, 8)}</span>
                </div>
                <div className="muted-text mono" style={{ fontSize: '11px' }}>{p.method}</div>
              </div>
            ))}
          </div>
        )}
      </section>

      <section>
        <div className="muted-text" style={{ fontSize: '11px', textTransform: 'uppercase', letterSpacing: '0.04em', marginBottom: '6px' }}>
          Tier 2 · Deliverables ({deliverables.length})
        </div>
        {deliverables.length === 0 ? (
          <div className="muted-text" style={{ fontSize: '12px' }}>Queue is clear.</div>
        ) : (
          <div style={{ display: 'flex', flexDirection: 'column', gap: '8px' }}>
            {deliverables.map((task) => (
              <div
                key={task.task_id}
                style={{
                  padding: '8px 10px',
                  borderRadius: '6px',
                  border: '1px solid var(--border, rgba(255,255,255,0.1))',
                  fontSize: '12px',
                }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', gap: '8px', marginBottom: '4px' }}>
                  <strong className="mono">{task.task_id.slice(0, 8)}</strong>
                  <span className="muted-text mono">{task.status}</span>
                </div>
                <div className="muted-text" style={{ fontSize: '11px', marginBottom: '6px' }}>
                  {task.assigned_agent} · age {task.age_minutes.toFixed(1)}m · drift {task.drift_commits} · retries {task.retry_count}
                </div>
                <div style={{ display: 'flex', gap: '6px' }}>
                  {task.status === 'ready_for_review' && (
                    <button
                      className="topbar-toggle"
                      style={{ fontSize: '11px', padding: '3px 8px' }}
                      onClick={() => void startReview(task.task_id)}
                    >
                      <Play size={11} /> Start
                    </button>
                  )}
                  <button
                    className="topbar-toggle"
                    style={{ fontSize: '11px', padding: '3px 8px' }}
                    onClick={() => void resolveReview(task.task_id, 'approved')}
                  >
                    <Check size={11} /> Approve
                  </button>
                  <button
                    className="topbar-toggle"
                    style={{ fontSize: '11px', padding: '3px 8px' }}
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
    </div>
  )
}

function MetricCard({ label, value, warn = false }: { label: string; value: string; warn?: boolean }) {
  return (
    <div
      style={{
        padding: '8px 10px',
        borderRadius: '6px',
        border: warn ? '1px solid rgba(245, 158, 11, 0.45)' : '1px solid var(--border, rgba(255,255,255,0.08))',
        background: warn ? 'rgba(245, 158, 11, 0.08)' : 'rgba(255,255,255,0.02)',
      }}
    >
      <div className="muted-text" style={{ fontSize: '10px', marginBottom: '2px' }}>{label}</div>
      <div className="mono" style={{ fontSize: '13px', fontWeight: 600 }}>{value}</div>
    </div>
  )
}
