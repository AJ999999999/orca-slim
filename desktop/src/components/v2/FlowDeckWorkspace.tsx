import { useEffect, useMemo, useRef, useState } from 'react'
import { ArrowLeft, Compass } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useMindTreeStore } from '../../stores/mindTreeStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { FlowCard, PinnedAnnotation, V2CardRecord } from '../../types/v2'
import { ExperiencePulseBar, useExperiencePulse } from '../acp/ExperiencePulseBar'
import { FlowCardRenderer } from './FlowCardRenderer'
import { WeeklyReviewPanel } from './WeeklyReviewPanel'

type QueueFilter = 'needs_you' | 'put_aside' | 'all' | 'done' | 'weekly'

function deriveFlowCardStatus(rec: V2CardRecord): FlowCard['status'] {
  if (rec.status === 'approved') return 'merged'
  if (rec.status === 'rejected' || rec.status === 'archived' || rec.mailbox_folder === 'archive') {
    return 'discarded'
  }
  if (rec.resolution?.status === 'revising') return 'revising'
  return rec.flow_card?.status ?? 'needs_you'
}

function stripOrcaCardFences(md: string): string {
  const withoutXml = md.replace(/<final_answer>[\s\S]*?<\/final_answer>/gi, '').replace(/<\/?final_answer>/gi, '')
  const withoutCapsules = withoutXml.replace(/```(?:orca-card|json)\s*\r?\n[\s\S]*?```/gi, (block) =>
    block.includes('"kind"') ? '' : block,
  )
  return withoutCapsules.trim()
}

function toFlowCard(rec: V2CardRecord): FlowCard {
  const backfilledReport = rec.assistant_summary ? stripOrcaCardFences(rec.assistant_summary) : ''
  if (rec.flow_card) {
    // Backfill rich context fields onto cards saved before Phase 6 hydration upgrades.
    const h = rec.flow_card.hydrated
    const mappedResolution: FlowCard['resolution'] =
      rec.flow_card.resolution ??
      (rec.resolution
        ? {
            action: rec.resolution.action,
            commitSha: rec.resolution.commit_sha ?? undefined,
            revertSha: rec.resolution.revert_sha ?? undefined,
            summary: rec.resolution.summary ?? undefined,
            error: rec.resolution.error ?? undefined,
            resolvedAt: rec.resolution.at,
          }
        : undefined)
    const thread =
      rec.flow_card.thread && rec.flow_card.thread.length > 0
        ? rec.flow_card.thread
        : rec.replies.map((r) => ({ role: r.from, text: r.text, createdAt: r.at }))
    return {
      ...rec.flow_card,
      status: deriveFlowCardStatus(rec),
      resolution: mappedResolution,
      thread,
      hydrated: {
        ...h,
        whatChanged: h.whatChanged ?? (rec.story?.what_changed?.length ? rec.story.what_changed : undefined),
        visualProof:
          h.visualProof ??
          (rec.visual_proof?.length
            ? rec.visual_proof.map((v) => ({ label: v.label, relPath: v.rel_path }))
            : undefined),
        diffFull: h.diffFull ?? (rec.diff_preview ? rec.diff_preview : undefined),
        fullReportMd: h.fullReportMd ?? (backfilledReport || undefined),
      },
    }
  }
  const isDecision = rec.archetype === 'decision'
  const isNote = rec.archetype === 'note' && (rec.changed_file_stats?.length ?? 0) === 0
  const impact = rec.summary.ten_second_box.done || rec.title
  const capsule: FlowCard['capsule'] =
    isDecision && (rec.choices?.length ?? 0) > 0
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
      : isNote
        ? {
            kind: 'briefing',
            headline: impact,
            highlights: rec.story?.what_changed?.slice(0, 6) ?? [],
            suggested_next: rec.obligations?.slice(0, 4) ?? [],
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
    status: deriveFlowCardStatus(rec),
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
      fullReportMd: backfilledReport || undefined,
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
  const activeFlowCardId = useV2Store((s) => s.activeFlowCardId)
  const setActiveFlowCardId = useV2Store((s) => s.setActiveFlowCardId)
  const actOnCard = useV2Store((s) => s.actOnCard)
  const replyToCard = useV2Store((s) => s.replyToCard)
  const openLiveChatForCard = useV2Store((s) => s.openLiveChatForCard)
  const openSessionInLiveChat = useV2Store((s) => s.openSessionInLiveChat)
  const answerForkCard = useV2Store((s) => s.answerForkCard)
  const putAsideCard = useV2Store((s) => s.putAsideCard)
  const saveCardPins = useV2Store((s) => s.saveCardPins)
  const executeOutboxCard = useV2Store((s) => s.executeOutboxCard)
  const rerunBenchCard = useV2Store((s) => s.rerunBenchCard)
  const resynthesizeCard = useV2Store((s) => s.resynthesizeCard)
  const verifyCard = useV2Store((s) => s.verifyCard)
  const reclassifyCard = useV2Store((s) => s.reclassifyCard)

  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const activeProject = useWorkspaceStore((s) => s.projects.find((p) => p.id === activeProjectId) ?? null)
  const setDagDrawerOpen = useLayoutStore((s) => s.setDagDrawerOpen)
  const setMindTreeOverlayOpen = useLayoutStore((s) => s.setMindTreeOverlayOpen)
  const focusHelmComposer = useLayoutStore((s) => s.focusHelmComposer)
  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)

  const [filter, setFilter] = useState<QueueFilter>('needs_you')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [selectedOptionIndex, setSelectedOptionIndex] = useState(1)
  const [forensicOpen, setForensicOpen] = useState(false)
  const [mobilePane, setMobilePane] = useState<'queue' | 'card'>('card')
  const prevNeedsYouCountRef = useRef(0)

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

  // Sync card selection when navigating via Helm Command or Stage Switcher Ribbon
  useEffect(() => {
    if (!activeFlowCardId) return
    const target = allFlowCards.find((c) => c.id === activeFlowCardId)
    if (!target) return
    if (
      filter === 'needs_you' &&
      target.status !== 'needs_you' &&
      target.status !== 'revising'
    ) {
      setFilter('all')
    }
    setSelectedId(target.id)
    setSelectedOptionIndex(1)
    setMobilePane('card')
    setActiveFlowCardId(null)
  }, [activeFlowCardId, allFlowCards, filter, setActiveFlowCardId])

  // Auto-glide back to Helm Command after resolving the last remaining Needs You card
  const needsYouCount = useMemo(
    () => allFlowCards.filter((c) => c.status === 'needs_you' || c.status === 'revising').length,
    [allFlowCards],
  )
  useEffect(() => {
    if (
      activeWorkspace === 'flow' &&
      filter === 'needs_you' &&
      prevNeedsYouCountRef.current > 0 &&
      needsYouCount === 0
    ) {
      const timer = window.setTimeout(() => {
        if (useLayoutStore.getState().activeWorkspace === 'flow') {
          setActiveWorkspace('helm')
        }
      }, 220)
      prevNeedsYouCountRef.current = needsYouCount
      return () => window.clearTimeout(timer)
    }
    prevNeedsYouCountRef.current = needsYouCount
  }, [needsYouCount, activeWorkspace, filter, setActiveWorkspace])

  // Support reproducible `?card=<kind>` and `?view=weekly` URL queries used by scripts/visual-check.mjs
  useEffect(() => {
    if (typeof window === 'undefined') return
    const qs = new URLSearchParams(window.location.search)
    if (qs.get('view') === 'weekly') {
      setFilter('weekly')
      return
    }
    const targetKind = qs.get('card')
    if (!targetKind) return
    const match = allFlowCards.find((c) => c.kind === targetKind)
    if (match) {
      setFilter('all')
      setSelectedId(match.id)
    }
  }, [allFlowCards.length])

  const activeCard = filtered.find((c) => c.id === selectedId) ?? filtered[0] ?? null

  const runningRuns = runs.filter((r) => r.lifecycle === 'staged')
  const revisingCards = allFlowCards.filter((c) => c.status === 'revising')
  const bgActiveCount = runningRuns.length + revisingCards.length

  // Global keyboard-first shortcuts (Flow Deck)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null
      const typing = Boolean(target && target.closest('input, textarea, select, [contenteditable]'))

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
        if (activeCard.status === 'revising') return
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

  return (
    <div className="fd-shell" data-testid="flow-deck-workspace">
      <button
        type="button"
        className="fd-helm-peek"
        data-testid="flow-helm-peek"
        onClick={focusHelmComposer}
        title="Back to Helm Command (Ctrl+K / Ctrl+1)"
        aria-label="Back to Helm Command"
      >
        <ArrowLeft size={13} />
        <span className="fd-helm-peek-label">Helm</span>
      </button>

      <div className="fd-root">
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

      {/* Main 3-Column Split (or full-width Weekly Review ledger) */}
      <div className={`fd-grid mobile-pane-${mobilePane} ${filter === 'weekly' ? 'is-weekly' : ''}`}>
        <aside className="fd-queue lg-inset-pane" data-testid="flow-queue-rail" aria-label="Priority queue">
          <div className="fd-queue-header">
            <div className="fd-eyebrow lg-tabular">
              {filter === 'weekly' ? 'Weekly Review' : `Priority Queue (${filtered.length})`}
            </div>
            <div className="fd-queue-filters">
              {(
                [
                  ['needs_you', 'Needs You'],
                  ['put_aside', 'Put Aside'],
                  ['all', 'All'],
                  ['done', 'Done'],
                  ['weekly', 'Weekly'],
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
                    {c.status === 'revising' ? (
                      <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1)', color: 'var(--lg-accent-blue)' }}>
                        <span className="fd-pulse-dot" />
                        <span>{c.kind === 'decision_fork' ? 'Resuming…' : 'Revising…'}</span>
                      </span>
                    ) : (
                      c.priority === 'urgent' && (
                        <span style={{ color: 'var(--lg-accent-amber)' }}>URGENT</span>
                      )
                    )}
                  </div>
                </button>
              ))
            )}
          </div>

          <div className="fd-bg-workers">
            <div className="fd-eyebrow lg-tabular">
              Running in Background ({bgActiveCount})
            </div>
            {bgActiveCount === 0 ? (
              <div style={{ fontSize: 'var(--text-3xs)', color: 'var(--muted-foreground)' }}>
                No active background worktrees.
              </div>
            ) : (
              <>
                {revisingCards.slice(0, 4).map((c) => (
                  <button
                    key={`rev-${c.id}`}
                    type="button"
                    className="fd-bg-worker-row clickable"
                    title={c.sessionId ? 'Open live Copilot session' : 'Select card'}
                    onClick={() => {
                      if (c.sessionId) {
                        void openSessionInLiveChat(
                          c.projectId,
                          c.worktreeId ?? null,
                          c.sessionId,
                          { from: 'flow', cardId: c.id, taskKey: c.taskKey, title: c.title },
                        )
                      } else {
                        setSelectedId(c.id)
                      }
                    }}
                  >
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1)', minWidth: 0 }}>
                      <span className="fd-pulse-dot" />
                      <span className="truncate">{c.title}</span>
                    </span>
                    <span className="lg-tabular">
                      {c.kind === 'decision_fork' ? 'resuming' : 'revising'}
                    </span>
                  </button>
                ))}
                {runningRuns.slice(0, Math.max(0, 4 - revisingCards.length)).map((r) => (
                  <button
                    key={r.id}
                    type="button"
                    className="fd-bg-worker-row clickable"
                    title="Open live Copilot session"
                    onClick={() =>
                      void openSessionInLiveChat(
                        r.project_id,
                        r.worktree_id ?? null,
                        r.session_id ?? null,
                        { from: 'flow', title: r.goal },
                      )
                    }
                  >
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1)', minWidth: 0 }}>
                      <span className="fd-pulse-dot" />
                      <span className="truncate">{r.goal}</span>
                    </span>
                    <span className="lg-tabular">live</span>
                  </button>
                ))}
              </>
            )}
          </div>
        </aside>

        {filter === 'weekly' ? (
          <WeeklyReviewPanel
            onOpenCard={(cardId) => {
              setFilter('all')
              setSelectedId(cardId)
              setSelectedOptionIndex(1)
              setMobilePane('card')
            }}
          />
        ) : activeCard ? (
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
            onVerifyCard={() => void verifyCard(activeCard.id)}
            onReclassifyCard={(targetKind) => void reclassifyCard(activeCard.id, targetKind)}
            onReply={(text) => replyToCard(activeCard.id, text)}
            onOpenLiveChat={() => openLiveChatForCard(activeCard.id)}
            onForkToMindTree={() => {
              const rec = cards.find((c) => c.id === activeCard.id)
              if (!rec) return
              void useMindTreeStore.getState().forkFromCard(rec)
              setMindTreeOverlayOpen(true)
            }}
            onInspectDag={() => setDagDrawerOpen(true)}
            onEscapeHatch={() => setDagDrawerOpen(true)}
            selectedOptionIndex={selectedOptionIndex}
            onSelectOptionIndex={setSelectedOptionIndex}
            deckCards={filtered.map((c) => ({
              id: c.id,
              taskKey: c.taskKey,
              title: c.title,
              kind: c.kind,
              createdAt: c.createdAt,
              subtitle: c.subtitle,
              status: c.status,
            }))}
            onSelectDeckCard={(id) => {
              setSelectedId(id)
              setSelectedOptionIndex(1)
              setMobilePane('card')
            }}
          />
        ) : (
          <div className="lg-inset-pane fd-empty-stage">
            <Compass size={22} style={{ color: 'var(--lg-accent-blue)' }} />
            <span>Queue clear — no cards waiting on your decision.</span>
            <button type="button" className="fd-btn-indigo" onClick={focusHelmComposer}>
              <ArrowLeft size={13} />
              <span>Back to Helm Command (Ctrl+K)</span>
            </button>
          </div>
        )}
      </div>

      {/* Silenced ExperiencePulseBar (surfaces strictly Approve to Soul & Graduate to Rule) */}
      <ExperiencePulseBar controller={pulse} />
      </div>
    </div>
  )
}
