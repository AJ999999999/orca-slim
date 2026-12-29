import { useEffect, useMemo, useRef, useState } from 'react'
import { Send, Sparkles } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { FlowCard, PinnedAnnotation, V2CardRecord } from '../../types/v2'
import { ExperiencePulseBar, useExperiencePulse } from '../acp/ExperiencePulseBar'
import { FlowCardRenderer } from './FlowCardRenderer'

type QueueFilter = 'needs_you' | 'put_aside' | 'all' | 'done'

function toFlowCard(rec: V2CardRecord): FlowCard {
  if (rec.flow_card) {
    // Backfill rich context fields onto cards saved before Phase 6 hydration upgrades.
    const h = rec.flow_card.hydrated
    return {
      ...rec.flow_card,
      hydrated: {
        ...h,
        whatChanged: h.whatChanged ?? (rec.story?.what_changed?.length ? rec.story.what_changed : undefined),
        visualProof:
          h.visualProof ??
          (rec.visual_proof?.length
            ? rec.visual_proof.map((v) => ({ label: v.label, relPath: v.rel_path }))
            : undefined),
        diffFull: h.diffFull ?? (rec.diff_preview ? rec.diff_preview : undefined),
      },
    }
  }
  const isDecision = rec.archetype === 'decision'
  const impact = rec.summary.ten_second_box.done || rec.title
  const capsule: FlowCard['capsule'] = isDecision && (rec.choices?.length ?? 0) > 0
    ? {
        kind: 'decision_fork',
        anchor: rec.changed_files?.[0] ? `${rec.changed_files[0]}:1` : 'src/main.rs:1',
        discovery: impact,
        options: (rec.choices ?? []).slice(0, 4).map((c) => ({
          title: c.label,
          recommended: c.recommended,
          gets: c.gets || c.summary,
          trade_off: c.gives_up || 'trade-off pending',
          risk: c.recommended ? 'low' : 'med',
          scope: '1-repo',
          reversible: 'yes',
        })),
      }
    : {
        kind: 'merge_lite',
        impact,
        silent_decision: rec.summary.ten_second_box.silent_decisions?.[0],
        unchecked: rec.summary.ten_second_box.unproven?.[0] !== 'none'
          ? rec.summary.ten_second_box.unproven?.[0]
          : undefined,
        after_merge: rec.obligations?.[0],
      }

  return {
    id: rec.id,
    taskKey: rec.id.slice(0, 8).toUpperCase(),
    projectId: rec.project_id,
    projectName: rec.project_name ?? rec.project_id,
    branch: rec.task_branch ?? undefined,
    isolatedWorktree: Boolean(rec.isolated_worktree),
    kind: capsule.kind,
    priority: rec.severity === 'red' || rec.severity === 'yellow' ? 'urgent' : 'normal',
    status: rec.status === 'approved' ? 'merged' : rec.status === 'archived' ? 'discarded' : 'needs_you',
    title: rec.title,
    subtitle: rec.summary.header.breadcrumb,
    createdAt: Date.parse(rec.created_at) || Date.now(),
    sessionId: rec.session_id ?? undefined,
    worktreeId: rec.worktree_id ?? undefined,
    capsule,
    obligations: (rec.obligations ?? []).map((t, i) => ({
      id: `obl-${i}`,
      text: t,
      checked: (rec.checked_obligations ?? []).includes(i),
    })),
    pinnedAnnotations: [],
    thread: rec.replies.map((r) => ({ role: r.from, text: r.text, createdAt: r.at })),
    hydrated: {
      touchedFiles: rec.changed_file_stats,
      diffPeek: rec.diff_preview ? rec.diff_preview.split('\n').slice(0, 6).join('\n') : undefined,
      proofPills: rec.verification_rows?.map((v) => ({
        label: v.label,
        status: v.passed ? 'passed' : 'failed',
        rawOutput: v.output_excerpt,
      })),
      telemetry: {
        workSec: rec.time_breakdown?.working_sec ?? 0,
        checksSec: rec.time_breakdown?.checks_sec ?? 0,
        reviewSec: 0,
        credits: 0,
        criticBadge: rec.summary.header.reviewer_model ?? undefined,
      },
    },
  }
}

export function FlowDeckWorkspace() {
  const cards = useV2Store((s) => s.cards)
  const runs = useV2Store((s) => s.runs)
  const dispatchMode = useV2Store((s) => s.dispatchMode)
  const setDispatchMode = useV2Store((s) => s.setDispatchMode)
  const dispatchHelm = useV2Store((s) => s.dispatchHelm)
  const actOnCard = useV2Store((s) => s.actOnCard)
  const replyToCard = useV2Store((s) => s.replyToCard)
  const openLiveChatForCard = useV2Store((s) => s.openLiveChatForCard)
  const answerForkCard = useV2Store((s) => s.answerForkCard)
  const putAsideCard = useV2Store((s) => s.putAsideCard)
  const saveCardPins = useV2Store((s) => s.saveCardPins)
  const executeOutboxCard = useV2Store((s) => s.executeOutboxCard)
  const rerunBenchCard = useV2Store((s) => s.rerunBenchCard)
  const resynthesizeCard = useV2Store((s) => s.resynthesizeCard)

  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const activeProject = useWorkspaceStore((s) => s.projects.find((p) => p.id === activeProjectId) ?? null)
  const openSettings = useLayoutStore((s) => s.openSettings)
  const setDagDrawerOpen = useLayoutStore((s) => s.setDagDrawerOpen)

  const [askText, setAskText] = useState('')
  const [filter, setFilter] = useState<QueueFilter>('needs_you')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [selectedOptionIndex, setSelectedOptionIndex] = useState(1)
  const [forensicOpen, setForensicOpen] = useState(false)
  const [mobilePane, setMobilePane] = useState<'queue' | 'card'>('card')
  const askRef = useRef<HTMLInputElement>(null)

  const pulse = useExperiencePulse(activeProjectId, activeProject?.name ?? null)

  const allFlowCards = useMemo(() => {
    const mapped = cards.map(toFlowCard)
    mapped.sort((a, b) => {
      if (a.priority !== b.priority) return a.priority === 'urgent' ? -1 : 1
      return a.createdAt - b.createdAt
    })
    return mapped
  }, [cards])

  const filtered = useMemo(() => {
    return allFlowCards.filter((c) => {
      if (filter === 'needs_you') return c.status === 'needs_you' || c.status === 'revising'
      if (filter === 'put_aside') return c.status === 'put_aside'
      if (filter === 'done') return c.status === 'merged' || c.status === 'discarded' || c.status === 'reverted'
      return true
    })
  }, [allFlowCards, filter])

  // Support reproducible `?card=<kind>` URL query used by scripts/visual-check.mjs
  useEffect(() => {
    if (typeof window === 'undefined') return
    const targetKind = new URLSearchParams(window.location.search).get('card')
    if (!targetKind) return
    const match = allFlowCards.find((c) => c.kind === targetKind)
    if (match) {
      setFilter('all')
      setSelectedId(match.id)
    }
  }, [allFlowCards.length])

  const activeCard =
    filtered.find((c) => c.id === selectedId) ??
    allFlowCards.find((c) => c.id === selectedId) ??
    filtered[0] ??
    allFlowCards[0] ??
    null

  const runningRuns = runs.filter((r) => r.lifecycle === 'staged')

  // Global keyboard-first shortcuts (Flow Deck)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null
      const typing = Boolean(target && target.closest('input, textarea, select, [contenteditable]'))

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        askRef.current?.focus()
        return
      }
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === 'm' && activeCard) {
        e.preventDefault()
        void putAsideCard(activeCard.id, { selectedOptionId: String(selectedOptionIndex) })
        return
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'l' && activeCard) {
        e.preventDefault()
        openLiveChatForCard(activeCard.id)
        return
      }
      if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && activeCard && !typing) {
        e.preventDefault()
        if (activeCard.capsule.kind === 'decision_fork') {
          void answerForkCard(activeCard.id, selectedOptionIndex)
        } else if (activeCard.capsule.kind === 'outbox_action') {
          void executeOutboxCard(activeCard.id)
        } else {
          actOnCard(activeCard.id, 'approve')
        }
        return
      }
      if (typing) return
      if (e.key.toLowerCase() === 'j' || e.key === 'ArrowDown') {
        if (filtered.length === 0) return
        e.preventDefault()
        const idx = filtered.findIndex((c) => c.id === activeCard?.id)
        setSelectedId(filtered[(idx + 1) % filtered.length].id)
      } else if (e.key.toLowerCase() === 'k' || e.key === 'ArrowUp') {
        if (filtered.length === 0) return
        e.preventDefault()
        const idx = filtered.findIndex((c) => c.id === activeCard?.id)
        setSelectedId(filtered[(idx - 1 + filtered.length) % filtered.length].id)
      } else if (['1', '2', '3', '4'].includes(e.key) && activeCard?.capsule.kind === 'decision_fork') {
        setSelectedOptionIndex(Number(e.key))
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [activeCard, filtered, selectedOptionIndex, actOnCard, answerForkCard, executeOutboxCard, openLiveChatForCard, putAsideCard])

  const submitAskHelm = () => {
    if (!askText.trim()) return
    dispatchHelm(askText.trim(), activeProjectId ?? undefined)
    setAskText('')
  }

  return (
    <div className="fd-root" data-testid="flow-deck-workspace">
      {/* Ask Helm Compact Command Bar */}
      <form
        className="fd-ask-bar"
        data-testid="flow-ask-helm"
        onSubmit={(e) => {
          e.preventDefault()
          submitAskHelm()
        }}
      >
        <Sparkles size={14} style={{ color: 'var(--lg-accent-blue)', flexShrink: 0 }} />
        <input
          ref={askRef}
          type="text"
          className="fd-ask-input"
          placeholder="Ask Helm to dispatch an isolated worktree task… (Ctrl+K)"
          value={askText}
          onChange={(e) => setAskText(e.target.value)}
        />
        <div className="fd-mode-group" role="tablist" aria-label="Dispatch mode">
          <button
            type="button"
            role="tab"
            aria-selected={dispatchMode === 'direct'}
            className={`fd-mode-btn ${dispatchMode === 'direct' ? 'active' : ''}`}
            onClick={() => setDispatchMode('direct')}
          >
            Direct
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={dispatchMode === 'campaign_pilot'}
            className={`fd-mode-btn ${dispatchMode === 'campaign_pilot' ? 'active' : ''}`}
            onClick={() => setDispatchMode('campaign_pilot')}
          >
            Campaign
          </button>
        </div>
        <button
          type="button"
          className="fd-tier-pill"
          onClick={() => openSettings('routing')}
          title="Open Model Routing settings"
        >
          <span>DeepSeek → MiniMax</span>
        </button>
        <button type="submit" className="fd-send-btn" disabled={!askText.trim()}>
          <Send size={12} />
          <span>Dispatch</span>
        </button>
      </form>

      {/* Mobile Queue / Card toggle */}
      <div className="fd-mobile-toggle-bar">
        <button
          type="button"
          className={`fd-filter-chip ${mobilePane === 'queue' ? 'active' : ''}`}
          onClick={() => setMobilePane('queue')}
        >
          Queue ({filtered.length})
        </button>
        <button
          type="button"
          className={`fd-filter-chip ${mobilePane === 'card' ? 'active' : ''}`}
          onClick={() => setMobilePane('card')}
        >
          Active Card
        </button>
      </div>

      {/* Main 3-Column Split */}
      <div className={`fd-grid mobile-pane-${mobilePane}`}>
        <aside className="fd-queue lg-inset-pane" data-testid="flow-queue-rail" aria-label="Priority queue">
          <div className="fd-queue-header">
            <div className="fd-eyebrow lg-tabular">Priority Queue ({filtered.length})</div>
            <div className="fd-queue-filters">
              {(
                [
                  ['needs_you', 'Needs You'],
                  ['put_aside', 'Put Aside'],
                  ['all', 'All'],
                  ['done', 'Done'],
                ] as Array<[QueueFilter, string]>
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  className={`fd-filter-chip ${filter === id ? 'active' : ''}`}
                  onClick={() => setFilter(id)}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="fd-queue-list">
            {filtered.length === 0 ? (
              <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)', padding: 'var(--space-2)' }}>
                Queue clear.
              </div>
            ) : (
              filtered.map((c) => (
                <button
                  key={c.id}
                  type="button"
                  className={`fd-queue-item ${activeCard?.id === c.id ? 'active' : ''}`}
                  onClick={() => {
                    setSelectedId(c.id)
                    setSelectedOptionIndex(1)
                    setMobilePane('card')
                  }}
                >
                  <div className="fd-queue-item-top">
                    <span className={`fd-kind-pill fd-kind-${c.kind}`}>
                      {c.kind.replace('_', ' ')}
                    </span>
                    <span className="fd-card-subtitle lg-tabular">{c.taskKey}</span>
                  </div>
                  <div className="fd-queue-title">{c.title}</div>
                  <div className="fd-queue-meta">
                    <span className="truncate">{c.projectName}</span>
                    {c.priority === 'urgent' && (
                      <span style={{ color: 'var(--lg-accent-amber)' }}>URGENT</span>
                    )}
                  </div>
                </button>
              ))
            )}
          </div>

          <div className="fd-bg-workers">
            <div className="fd-eyebrow lg-tabular">
              Running in Background ({runningRuns.length})
            </div>
            {runningRuns.length === 0 ? (
              <div style={{ fontSize: 'var(--text-3xs)', color: 'var(--muted-foreground)' }}>
                No active background worktrees.
              </div>
            ) : (
              runningRuns.slice(0, 4).map((r) => (
                <div key={r.id} className="fd-bg-worker-row">
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1)', minWidth: 0 }}>
                    <span className="fd-pulse-dot" />
                    <span className="truncate">{r.goal}</span>
                  </span>
                  <span className="lg-tabular">live</span>
                </div>
              ))
            )}
          </div>
        </aside>

        {activeCard ? (
          <FlowCardRenderer
            card={activeCard}
            forensicOpen={forensicOpen}
            onToggleForensic={() => setForensicOpen((v) => !v)}
            onApproveMerge={() => actOnCard(activeCard.id, 'approve')}
            onDiscard={() => actOnCard(activeCard.id, 'reject')}
            onAnswerFork={(optIdx, custom) => void answerForkCard(activeCard.id, optIdx, custom)}
            onPutAside={(draft, optId) =>
              void putAsideCard(activeCard.id, { draftReply: draft, selectedOptionId: optId })
            }
            onSavePins={(nextPins: PinnedAnnotation[]) => void saveCardPins(activeCard.id, nextPins)}
            onExecuteOutbox={(cmd, msg, edited) =>
              void executeOutboxCard(activeCard.id, cmd, msg, edited)
            }
            onRerunBench={() => void rerunBenchCard(activeCard.id)}
            onResynthesize={() => void resynthesizeCard(activeCard.id)}
            onReply={(text) => replyToCard(activeCard.id, text)}
            onOpenLiveChat={() => openLiveChatForCard(activeCard.id)}
            onInspectDag={() => setDagDrawerOpen(true)}
            onEscapeHatch={() => setDagDrawerOpen(true)}
            selectedOptionIndex={selectedOptionIndex}
            onSelectOptionIndex={setSelectedOptionIndex}
            deckCards={filtered.map((c) => ({
              id: c.id,
              taskKey: c.taskKey,
              title: c.title,
              kind: c.kind,
            }))}
            onSelectDeckCard={(id) => {
              setSelectedId(id)
              setSelectedOptionIndex(1)
              setMobilePane('card')
            }}
          />
        ) : (
          <div className="lg-inset-pane" style={{ padding: 'var(--space-6)', display: 'flex', alignItems: 'center', justifyContent: 'center', color: 'var(--muted-foreground)', fontSize: 'var(--text-sm)' }}>
            All clear. Dispatch a task from Ask Helm above (Ctrl+K).
          </div>
        )}
      </div>

      {/* Silenced ExperiencePulseBar (surfaces strictly Approve to Soul & Graduate to Rule) */}
      <ExperiencePulseBar controller={pulse} />
    </div>
  )
}
