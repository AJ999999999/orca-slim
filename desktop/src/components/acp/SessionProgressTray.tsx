import { useEffect, useState } from 'react'
import {
  ChevronDown,
  ChevronRight,
  Circle,
  CircleCheck,
  CircleDot,
  CircleMinus,
  CircleX,
  ListChecks,
  Loader2,
  Square,
} from 'lucide-react'
import type { ChatTurnItem, PlanEntry, PlanEntryStatus } from '../../types/acp'
import { formatDurationMs } from './ToolActivityRun'

const PLAN_ICONS: Record<PlanEntryStatus, typeof Circle> = {
  completed: CircleCheck,
  in_progress: CircleDot,
  failed: CircleX,
  skipped: CircleMinus,
  pending: Circle,
}

interface Props {
  plan: PlanEntry[]
  turns: ChatTurnItem[]
  promptInFlight: boolean
  promptStartedAt: number | null
  onCancel?: () => void
}

export function SessionProgressTray({
  plan,
  turns,
  promptInFlight,
  promptStartedAt,
  onCancel,
}: Props) {
  const [planOpen, setPlanOpen] = useState(false)
  const [nowMs, setNowMs] = useState(() => Date.now())

  useEffect(() => {
    if (!promptInFlight) return
    setNowMs(Date.now())
    const timer = window.setInterval(() => setNowMs(Date.now()), 500)
    return () => window.clearInterval(timer)
  }, [promptInFlight])

  const lastAssistant =
    turns.length > 0 && turns[turns.length - 1].role === 'assistant'
      ? turns[turns.length - 1]
      : null

  const runningTools = lastAssistant ? lastAssistant.tools.filter((t) => t.status === 'running') : []
  const failedTools = lastAssistant ? lastAssistant.tools.filter((t) => t.status === 'failed') : []
  const totalTools = lastAssistant ? lastAssistant.tools.length : 0

  const completedPlanCount = plan.filter((p) => p.status === 'completed').length
  const activePlanItem = plan.find((p) => p.status === 'in_progress') ?? null

  if (!promptInFlight && plan.length === 0) return null

  let phaseText = 'Working…'
  if (runningTools.length > 0) {
    const latest = runningTools[runningTools.length - 1]
    const label = latest.name && latest.name !== 'tool' ? latest.name : 'tool'
    phaseText =
      runningTools.length === 1
        ? `Running ${label}`
        : `Running ${runningTools.length} tools · ${label}`
  } else if (lastAssistant?.thinking && !lastAssistant.text) {
    phaseText = `Thinking… (${lastAssistant.thinking.length.toLocaleString()} chars)`
  } else if (lastAssistant?.text) {
    phaseText = 'Writing response…'
  }

  const elapsed =
    promptStartedAt !== null ? formatDurationMs(Math.max(0, nowMs - promptStartedAt)) : null

  return (
    <div className="acp-progress-tray-wrap" data-testid="session-progress-tray">
      <div className="acp-progress-tray">
        {plan.length > 0 && (
          <div className="acp-plan-tray">
            <button
              type="button"
              className="acp-plan-tray-head"
              onClick={() => setPlanOpen((v) => !v)}
              aria-expanded={planOpen}
            >
              <ListChecks size={13} className="acp-plan-icon" />
              <span className="acp-plan-title">Tasks</span>
              {activePlanItem && !planOpen && (
                <span className="acp-plan-active-preview">{activePlanItem.content}</span>
              )}
              <span className="acp-plan-count mono">
                {completedPlanCount}/{plan.length}
              </span>
              {planOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
            </button>

            {planOpen && (
              <ul className="acp-plan-list" aria-label="Session task plan">
                {plan.map((item, idx) => {
                  const Icon = PLAN_ICONS[item.status]
                  return (
                    <li key={`${idx}-${item.content}`} className={`acp-plan-item ${item.status}`}>
                      <Icon size={12} className="acp-plan-item-icon" />
                      <span className="acp-plan-item-text">{item.content}</span>
                    </li>
                  )
                })}
              </ul>
            )}
          </div>
        )}

        {promptInFlight && (
          <div className="acp-working-strip" aria-live="polite">
            <Loader2 size={12} className="acp-spin acp-tone-running" />
            <span className="acp-working-phase" title={phaseText}>
              {phaseText}
            </span>
            <span className="acp-working-meta">
              {totalTools > 0 && (
                <span className="mono muted-xs">
                  {totalTools} step{totalTools === 1 ? '' : 's'}
                  {failedTools.length > 0 ? ` · ${failedTools.length} failed` : ''}
                </span>
              )}
              {elapsed && <span className="acp-tool-duration mono">{elapsed}</span>}
              {onCancel && (
                <button
                  type="button"
                  className="acp-btn acp-btn-ghost acp-btn-xs"
                  onClick={onCancel}
                  title="Stop current run"
                >
                  <Square size={10} />
                  <span>Stop</span>
                </button>
              )}
            </span>
          </div>
        )}
      </div>
    </div>
  )
}
