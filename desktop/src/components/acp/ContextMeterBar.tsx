import { useEffect, useState } from 'react'
import { AlertTriangle, Cpu, Minimize2, Sparkles } from 'lucide-react'
import type { ContextUsage } from '../../rpc'
import type { CompactionViewState } from '../../types/acp'

const CACHE_SPIKE_MIN_WRITE_TOKENS = 4_000
const CACHE_SPIKE_MAX_HIT_RATIO = 0.25

function formatTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`
  return String(n)
}

interface Props {
  usage: ContextUsage | null
  compaction: CompactionViewState
  disabled?: boolean
  onCompactNow: () => void
  onToggleAutoCompact?: (disabled: boolean) => void
}

export function ContextMeterBar({
  usage,
  compaction,
  disabled,
  onCompactNow,
  onToggleAutoCompact,
}: Props) {
  const [nowMs, setNowMs] = useState(() => Date.now())

  useEffect(() => {
    if (compaction.phase !== 'scheduled' || !compaction.deadlineAtMs) return
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [compaction.phase, compaction.deadlineAtMs])

  const used = usage?.used_tokens ?? 0
  const windowSize = usage?.context_window ?? 0
  const occupancyPct = windowSize > 0 ? Math.min(100, Math.round((used / windowSize) * 100)) : 0
  const fillClass = occupancyPct >= 85 ? 'danger' : occupancyPct >= 65 ? 'warn' : ''

  const cacheRead = usage?.cache_read_tokens ?? 0
  const cacheWrite = usage?.cache_write_tokens ?? 0
  const cacheTotal = cacheRead + cacheWrite
  const cacheHitRatio = cacheTotal > 0 ? cacheRead / cacheTotal : null
  const cacheHitPct = cacheHitRatio !== null ? Math.round(cacheHitRatio * 100) : null
  const cacheSpikeWarning =
    cacheHitRatio !== null &&
    cacheWrite >= CACHE_SPIKE_MIN_WRITE_TOKENS &&
    cacheHitRatio < CACHE_SPIKE_MAX_HIT_RATIO

  const countdownSec =
    compaction.phase === 'scheduled' && compaction.deadlineAtMs
      ? Math.max(0, Math.ceil((compaction.deadlineAtMs - nowMs) / 1000))
      : null

  return (
    <div className="acp-context-bar">
      <div className="acp-context-meter-wrap">
        <Cpu size={13} style={{ color: 'var(--muted)', flexShrink: 0 }} />
        <span style={{ color: 'var(--text-secondary)', whiteSpace: 'nowrap' }}>
          {windowSize > 0
            ? `${formatTokens(used)} / ${formatTokens(windowSize)} (${occupancyPct}%)`
            : `${formatTokens(used)} tokens`}
        </span>
        <div className="acp-context-track" aria-label="Context occupancy">
          <div className={`acp-context-fill ${fillClass}`} style={{ width: `${occupancyPct}%` }} />
        </div>
      </div>

      <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
        <span className="acp-pill">Epoch {compaction.contextEpoch}</span>

        {cacheHitPct !== null && (
          <span
            className={`acp-pill ${cacheHitPct >= 60 ? 'green' : cacheHitPct >= 25 ? 'amber' : 'red'}`}
            title={`Cache read: ${formatTokens(cacheRead)} / Cache write: ${formatTokens(cacheWrite)}`}
          >
            <Sparkles size={11} />
            <span>Cache Hit {cacheHitPct}%</span>
          </span>
        )}

        {cacheSpikeWarning && (
          <span
            className="acp-pill red"
            title={`Large cache write (${formatTokens(cacheWrite)} tokens) with <25% cache hit ratio`}
          >
            <AlertTriangle size={11} />
            <span>Cache Spike</span>
          </span>
        )}

        {compaction.phase === 'running' && (
          <span className="acp-pill cyan">Compacting…</span>
        )}

        {compaction.phase === 'scheduled' && countdownSec !== null && (
          <span className="acp-pill amber">Auto-compact in {countdownSec}s</span>
        )}

        {onToggleAutoCompact && (
          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            disabled={disabled}
            onClick={() => onToggleAutoCompact(!compaction.autoCompactDisabled)}
            title="Toggle idle auto-compaction"
          >
            {compaction.autoCompactDisabled ? 'Auto: Off' : 'Auto: On'}
          </button>
        )}

        <button
          type="button"
          className="acp-btn acp-btn-xs"
          disabled={disabled || compaction.phase === 'running'}
          onClick={onCompactNow}
        >
          <Minimize2 size={11} />
          <span>Compact Now</span>
        </button>
      </div>
    </div>
  )
}
