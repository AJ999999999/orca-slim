import { Inbox, ListChecks, Send } from 'lucide-react'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useReviewInboxStore } from '../../stores/reviewInboxStore'
import { useSchedulerStore } from '../../stores/schedulerStore'
import type { TriageTab } from '../../types/workbench'
import { ActionOutboxPanel } from '../ActionOutboxPanel'
import { ReviewQueuePanel } from '../ReviewQueuePanel'
import { DecisionInboxPanel } from '../review/DecisionInboxPanel'
import { PanelErrorBoundary } from '../workbench/PanelErrorBoundary'

export function TriageWorkspace() {
  const triageTab = useLayoutStore((s) => s.triageTab)
  const setTriageTab = useLayoutStore((s) => s.setTriageTab)

  const gatesCount = useReviewInboxStore((s) => s.gates.length)
  const outboxCount = useAmbientStore((s) => s.pendingOutboxCount)
  const queueCount = useSchedulerStore(
    (s) => s.liveState?.review_wip ?? s.blockingPrompts.length + s.deliverables.length,
  )

  const tabs: Array<{ id: TriageTab; label: string; icon: typeof Inbox; count: number }> = [
    { id: 'gates', label: 'Decision Gates', icon: Inbox, count: gatesCount },
    { id: 'outbox', label: 'Action Outbox', icon: Send, count: outboxCount },
    { id: 'queue', label: 'Live Queue', icon: ListChecks, count: queueCount },
  ]

  return (
    <div className="ws-shell" data-testid="triage-workspace">
      <div className="ws-header">
        <div className="ws-tabs" role="tablist" aria-label="Triage queues">
          {tabs.map((t) => {
            const Icon = t.icon
            const active = triageTab === t.id
            return (
              <button
                key={t.id}
                type="button"
                role="tab"
                aria-selected={active}
                className={`pane-tab ${active ? 'active' : ''}`}
                onClick={() => setTriageTab(t.id)}
              >
                <Icon size={13} />
                <span>{t.label}</span>
                {t.count > 0 && <span className="badge badge-amber mono">{t.count}</span>}
              </button>
            )
          })}
        </div>
        <span className="muted-xs ws-header-hint">
          {triageTab === 'gates'
            ? 'j / k navigate · a approve · r changes · s skip · Space pack'
            : triageTab === 'outbox'
              ? 'Review & approve staged external actions before execution'
              : 'Blocking permission prompts & scheduler review deliverables'}
        </span>
      </div>

      <div className="ws-body">
        <PanelErrorBoundary key={triageTab} label={`Triage ${triageTab}`}>
          {triageTab === 'gates' ? (
            <DecisionInboxPanel />
          ) : triageTab === 'outbox' ? (
            <ActionOutboxPanel />
          ) : (
            <ReviewQueuePanel />
          )}
        </PanelErrorBoundary>
      </div>
    </div>
  )
}
