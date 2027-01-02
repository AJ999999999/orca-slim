import { useEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode } from 'react'
import {
  AlertTriangle,
  ArrowUpRight,
  Check,
  ChevronRight,
  Clock,
  GitBranch,
  Maximize2,
  MessageSquare,
  PanelRightOpen,
  Play,
  RefreshCw,
  RotateCcw,
  Send,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react'
import { v2MediaPreview } from '../../rpc'
import type { FlowCard, PinnedAnnotation } from '../../types/v2'
import { MarkdownView } from '../acp/MarkdownView'
import { HistoryTickRail, type TickSectionItem } from './HistoryTickRail'
import type { HistoryTickEntry } from '../../utils/tickRailBuckets'
import { FlowDrilldownDrawer, type DrilldownState } from './FlowDrilldownDrawer'
import { VisualProofLightbox } from './VisualProofLightbox'

interface DeckCardRef {
  id: string
  taskKey: string
  title: string
  kind: FlowCard['kind']
  createdAt?: number
  subtitle?: string
  status?: FlowCard['status']
}

interface Props {
  card: FlowCard
  forensicOpen: boolean
  onToggleForensic: () => void
  onApproveMerge: () => void
  onDiscard: () => void
  onAnswerFork: (optionIndex?: number, customText?: string) => void
  onPutAside: (draftReply?: string, selectedOptionId?: string) => void
  onSavePins: (pins: PinnedAnnotation[]) => void
  onExecuteOutbox: (editedCommand?: string, editedMessageMd?: string, editedByHuman?: boolean) => void
  onRerunBench: () => void
  onResynthesize?: () => Promise<void> | void
  onVerifyCard?: () => void
  onReclassifyCard?: (targetKind: 'briefing') => void
  onReply: (text: string) => void
  onOpenLiveChat: () => void
  onForkToMindTree?: () => void
  onInspectDag: () => void
  onEscapeHatch: () => void
  selectedOptionIndex: number
  onSelectOptionIndex: (idx: number) => void
  deckCards?: DeckCardRef[]
  onSelectDeckCard?: (id: string) => void
}

function renderInlineCode(text: string): ReactNode[] {
  const parts = text.split(/(`[^`]+`)/g)
  return parts.map((part, i) =>
    part.startsWith('`') && part.endsWith('`') && part.length > 2 ? (
      <code key={i} className="fd-inline-code">
        {part.slice(1, -1)}
      </code>
    ) : (
      <span key={i}>{part}</span>
    ),
  )
}

function parseDiffSections(rawDiff: string, maxLines = 48): Map<string, string> {
  const map = new Map<string, string>()
  if (!rawDiff.trim()) return map
  const chunks = rawDiff.split(/^diff --git /m).filter((c) => c.trim().length > 0)
  for (const chunk of chunks) {
    const firstLine = chunk.split(/\r?\n/, 1)[0] ?? ''
    const path = firstLine.split(' b/')[1]?.trim() || firstLine.trim()
    if (!path) continue
    const lines = chunk.split(/\r?\n/)
    const body = lines.slice(1).filter((l) => !l.startsWith('index ') && !l.startsWith('new file mode '))
    map.set(path.replace(/\\/g, '/'), body.slice(0, maxLines).join('\n'))
  }
  return map
}

function renderTintedDiff(snippet: string): ReactNode {
  return snippet.split(/\r?\n/).map((line, i) => {
    const cls = line.startsWith('@@')
      ? 'fd-diff-hunk'
      : line.startsWith('+') && !line.startsWith('+++')
        ? 'fd-diff-add'
        : line.startsWith('-') && !line.startsWith('---')
          ? 'fd-diff-del'
          : ''
    return (
      <div key={i} className={`fd-code-line ${cls}`}>
        <span>{line || ' '}</span>
      </div>
    )
  })
}

function formatDuration(sec: number): string {
  if (!sec) return '0s'
  const m = Math.floor(sec / 60)
  const s = sec % 60
  return m > 0 ? `${m}m ${s}s` : `${s}s`
}

const KIND_LABELS: Record<FlowCard['kind'], string> = {
  briefing: 'Briefing',
  merge_lite: 'Merge',
  decision_fork: 'Fork',
  benchmark_perf: 'Perf',
  visual_ui: 'Visual UI',
  outbox_action: 'Outbox',
  watchdog: 'Watchdog',
}

export function FlowCardRenderer({
  card,
  forensicOpen,
  onToggleForensic,
  onApproveMerge,
  onDiscard,
  onAnswerFork,
  onPutAside,
  onSavePins,
  onExecuteOutbox,
  onRerunBench,
  onResynthesize,
  onVerifyCard,
  onReclassifyCard,
  onReply,
  onOpenLiveChat,
  onForkToMindTree,
  onInspectDag,
  onEscapeHatch,
  selectedOptionIndex,
  onSelectOptionIndex,
  deckCards = [],
  onSelectDeckCard,
}: Props) {
  const [replyDraft, setReplyDraft] = useState(card.putAside?.draftReply ?? '')
  const [forkCustom, setForkCustom] = useState('')
  const [outboxCmd, setOutboxCmd] = useState(
    card.capsule.kind === 'outbox_action' ? (card.capsule.command ?? '') : '',
  )
  const [outboxMsg, setOutboxMsg] = useState(
    card.capsule.kind === 'outbox_action' ? (card.capsule.message_md ?? '') : '',
  )
  const [outboxEdited, setOutboxEdited] = useState(false)
  const [sliderPct, setSliderPct] = useState(50)
  const [activeViewportIdx, setActiveViewportIdx] = useState(0)
  const [pins, setPins] = useState<PinnedAnnotation[]>(card.pinnedAnnotations ?? [])
  const [selectedDiffFile, setSelectedDiffFile] = useState<string | null>(null)
  const [visualThumbs, setVisualThumbs] = useState<Record<string, string>>({})
  const [resynthesizing, setResynthesizing] = useState(false)
  const [drilldown, setDrilldown] = useState<DrilldownState | null>(null)
  const [lightboxIdx, setLightboxIdx] = useState<number | null>(null)
  const [activeSectionId, setActiveSectionId] = useState<string>('impact')
  const [viewMode, setViewMode] = useState<'card' | 'report'>('card')
  const scrollRef = useRef<HTMLDivElement | null>(null)

  useEffect(() => {
    setReplyDraft(card.putAside?.draftReply ?? '')
    setForkCustom('')
    setOutboxCmd(card.capsule.kind === 'outbox_action' ? (card.capsule.command ?? '') : '')
    setOutboxMsg(card.capsule.kind === 'outbox_action' ? (card.capsule.message_md ?? '') : '')
    setOutboxEdited(false)
    setActiveViewportIdx(0)
    setPins(card.pinnedAnnotations ?? [])
    setSelectedDiffFile(null)
    setVisualThumbs({})
    setDrilldown(null)
    setLightboxIdx(null)
    setActiveSectionId('impact')
    setViewMode('card')
    if (scrollRef.current) scrollRef.current.scrollTop = 0
  }, [card.id])

  useEffect(() => {
    const scroller = scrollRef.current
    if (!scroller) return
    const onScroll = () => {
      const sections = Array.from(scroller.querySelectorAll<HTMLElement>('[data-section-id]'))
      if (sections.length === 0) return
      const scrollerTop = scroller.getBoundingClientRect().top
      let current = sections[0].dataset.sectionId ?? 'impact'
      for (const el of sections) {
        if (el.getBoundingClientRect().top - scrollerTop <= 96) {
          current = el.dataset.sectionId ?? current
        }
      }
      setActiveSectionId(current)
    }
    scroller.addEventListener('scroll', onScroll, { passive: true })
    return () => scroller.removeEventListener('scroll', onScroll)
  }, [card.id])

  useEffect(() => {
    const items = card.hydrated.visualProof ?? []
    if (items.length === 0) return
    if (typeof window === 'undefined' || !(window as unknown as { orca?: unknown }).orca) return
    let active = true
    for (const item of items) {
      void v2MediaPreview({
        project_id: card.projectId,
        worktree_id: card.worktreeId ?? null,
        rel_path: item.relPath,
      })
        .then((res) => {
          if (active && res?.data_url) {
            setVisualThumbs((prev) => ({ ...prev, [item.relPath]: res.data_url }))
          }
        })
        .catch(() => {})
    }
    return () => {
      active = false
    }
  }, [card.id, card.projectId, card.worktreeId, card.hydrated.visualProof])

  const diffSections = useMemo(
    () => parseDiffSections(card.hydrated.diffFull ?? '', 48),
    [card.hydrated.diffFull],
  )
  const diffSectionsFull = useMemo(
    () => parseDiffSections(card.hydrated.diffFull ?? '', 400),
    [card.hydrated.diffFull],
  )

  const handleVisualClick = (e: MouseEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect()
    const xPct = Math.round(((e.clientX - rect.left) / rect.width) * 100)
    const yPct = Math.round(((e.clientY - rect.top) / rect.height) * 100)
    const vpLabel = card.hydrated.visualReport?.viewports[activeViewportIdx]?.size ?? 'desktop'
    const nextPin: PinnedAnnotation = {
      id: `pin-${Date.now()}`,
      viewport: vpLabel.includes('390') ? 'mobile' : vpLabel.includes('1024') ? 'compact' : 'desktop',
      xPct,
      yPct,
      note: `Pin #${pins.length + 1} visual note`,
    }
    const nextPins = [...pins, nextPin]
    setPins(nextPins)
    onSavePins(nextPins)
  }

  const maxBarMs =
    card.hydrated.benchmark?.bars.reduce((m, b) => Math.max(m, b.beforeMs, b.afterMs), 1) ?? 1

  const capsule = card.capsule
  const isRevising = card.status === 'revising'
  const latestHumanNote = [...card.thread].reverse().find((t) => t.role === 'human')?.text
  const touched = card.hydrated.touchedFiles ?? []
  const proofPills = card.hydrated.proofPills ?? []
  const visualProofItems = card.hydrated.visualProof ?? []
  const telemetry = card.hydrated.telemetry
  const fullReportMd = card.hydrated.fullReportMd?.trim() ?? ''
  const verifyReview = card.hydrated.verificationReview
  const isVerifying = verifyReview?.status === 'running'
  const showViewToggle = Boolean(fullReportMd) && capsule.kind !== 'briefing'
  const isReadOnlyLowRisk =
    Boolean(card.hydrated.riskRadar) &&
    touched.length === 0 &&
    !card.isolatedWorktree &&
    card.hydrated.riskRadar?.level === 'low'

  const scrollToSection = (sectionId: string) => {
    setActiveSectionId(sectionId)
    const target = scrollRef.current?.querySelector<HTMLElement>(`[data-section-id="${sectionId}"]`)
    if (target) target.scrollIntoView({ behavior: 'smooth', block: 'start' })
  }

  const sectionItems: TickSectionItem[] = []
  sectionItems.push({
    id: 'impact',
    label:
      capsule.kind === 'merge_lite'
        ? 'Impact & Changes'
        : capsule.kind === 'briefing'
          ? 'Briefing Report'
          : 'Summary',
    onSelect: () => scrollToSection('impact'),
  })
  if (capsule.kind === 'merge_lite' && proofPills.length > 0) {
    sectionItems.push({
      id: 'proof',
      label: 'Verification Proof',
      meta: `${proofPills.length}`,
      onSelect: () => scrollToSection('proof'),
    })
  }
  if (capsule.kind === 'merge_lite' && visualProofItems.length > 0) {
    sectionItems.push({
      id: 'visual',
      label: 'Visual Proof',
      meta: `${visualProofItems.length}`,
      onSelect: () => scrollToSection('visual'),
    })
  }
  if (
    capsule.kind === 'merge_lite' &&
    (capsule.silent_decision || capsule.unchecked || capsule.after_merge)
  ) {
    sectionItems.push({
      id: 'gaps',
      label: 'Gaps & Next Steps',
      onSelect: () => scrollToSection('gaps'),
    })
  }
  if (touched.length > 0 || card.hydrated.diffPeek) {
    sectionItems.push({
      id: 'drawer-diff',
      label: 'Full Diff Drawer',
      meta: `${touched.length}`,
      onSelect: () =>
        setDrilldown({ tab: 'diff', filePath: selectedDiffFile ?? touched[0]?.path }),
    })
  }
  if (card.hydrated.riskRadar) {
    sectionItems.push({
      id: 'drawer-risk',
      label: 'Risk Audit Drawer',
      meta: `${card.hydrated.riskRadar.score}/${card.hydrated.riskRadar.axes.length * 3}`,
      onSelect: () => setDrilldown({ tab: 'risk' }),
    })
  }

  const historyItems: HistoryTickEntry[] =
    deckCards.length > 1 && onSelectDeckCard
      ? [...deckCards]
          .sort((a, b) => (a.createdAt ?? 0) - (b.createdAt ?? 0))
          .map((dc) => {
            const tone: HistoryTickEntry['tone'] =
              dc.status === 'revising'
                ? 'running'
                : dc.status === 'needs_you'
                  ? 'needs_you'
                  : dc.status === 'merged'
                    ? 'merged'
                    : dc.status === 'discarded' || dc.status === 'reverted'
                      ? 'discarded'
                      : 'default'
            return {
              id: dc.id,
              title: dc.title,
              summary: dc.subtitle,
              timestamp: dc.createdAt,
              meta: dc.taskKey,
              tone,
              onSelect: () => onSelectDeckCard(dc.id),
            }
          })
      : []

  return (
    <div className="fd-stage-split" data-testid={`flow-card-${card.kind}`}>
      {/* Primary 62% Decision Stage (matte single-layer inset + sticky footer + edge tick rail) */}
      <div className="fd-primary-wrap">
        <article className="fd-primary-pane lg-inset-pane">
          <div className="fd-primary-scroll" ref={scrollRef}>
            <div className="fd-card-head" data-section-id="impact">
              <div className="fd-card-head-row">
                <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)', flexWrap: 'wrap' }}>
                  <span className={`fd-kind-pill fd-kind-${card.kind}`}>{KIND_LABELS[card.kind]}</span>
                  <span className="fd-card-subtitle lg-tabular">{card.taskKey}</span>
                  <span className="fd-card-subtitle">{card.projectName}</span>
                  {card.isolatedWorktree && card.branch && (
                    <span className="fd-proof-pill">
                      <GitBranch size={11} />
                      <span>{card.branch}</span>
                    </span>
                  )}
                  {!card.isolatedWorktree && capsule.kind !== 'outbox_action' && capsule.kind !== 'watchdog' && (
                    <span className="fd-proof-pill">Folder Workspace</span>
                  )}
                  {card.hydrated.telemetry?.cardAuthor && (
                    <span
                      className={`fd-author-pill ${card.hydrated.telemetry.cardAuthor === 'first_mate' ? 'is-first-mate' : ''}`}
                      title={
                        card.hydrated.telemetry.cardAuthor === 'first_mate'
                          ? `Authored by First Mate${card.hydrated.telemetry.firstMateModel ? ` (${card.hydrated.telemetry.firstMateModel})` : ''}${card.hydrated.telemetry.synthesisLatencyMs ? ` · ${card.hydrated.telemetry.synthesisLatencyMs}ms` : ''}`
                          : 'Synthesized by deterministic fallback'
                      }
                    >
                      {card.hydrated.telemetry.cardAuthor === 'first_mate' ? 'First Mate' : 'Fallback'}
                    </span>
                  )}
                </div>
                <div className="fd-card-head-actions">
                  {showViewToggle && (
                    <div className="fd-view-seg" role="tablist" aria-label="Card display mode">
                      <button
                        type="button"
                        role="tab"
                        aria-selected={viewMode === 'card'}
                        className={`fd-view-seg-btn ${viewMode === 'card' ? 'active' : ''}`}
                        onClick={() => setViewMode('card')}
                      >
                        Card
                      </button>
                      <button
                        type="button"
                        role="tab"
                        aria-selected={viewMode === 'report'}
                        className={`fd-view-seg-btn ${viewMode === 'report' ? 'active' : ''}`}
                        onClick={() => setViewMode('report')}
                      >
                        Full Report
                      </button>
                    </div>
                  )}
                  {onVerifyCard && (
                    <button
                      type="button"
                      className="fd-btn-ghost fd-verify-trigger"
                      disabled={isVerifying}
                      onClick={onVerifyCard}
                      title="Ask an independent reviewer model to verify this card against your prompt"
                    >
                      {isVerifying ? (
                        <>
                          <RefreshCw size={12} className="acp-spin" />
                          <span>Verifying…</span>
                        </>
                      ) : (
                        <>
                          <ShieldCheck size={13} />
                          <span>Re-Verify</span>
                        </>
                      )}
                    </button>
                  )}
                  {onResynthesize && (
                    <button
                      type="button"
                      className="icon-btn"
                      disabled={resynthesizing}
                      onClick={() => {
                        setResynthesizing(true)
                        void Promise.resolve(onResynthesize()).finally(() => {
                          setResynthesizing(false)
                        })
                      }}
                      title="Re-author card with First Mate from latest journal & diff"
                      aria-label="Re-synthesize card"
                    >
                      <RefreshCw size={13} className={resynthesizing ? 'acp-spin' : undefined} />
                    </button>
                  )}
                  <button
                    type="button"
                    className="fd-btn-ghost fd-forensic-toggle"
                    onClick={onToggleForensic}
                    aria-label="Toggle forensic rail"
                  >
                    <PanelRightOpen size={13} />
                    <span>Evidence</span>
                  </button>
                </div>
              </div>
              <h1 className="fd-card-title">{card.title}</h1>
              {card.subtitle && <div className="fd-card-subtitle">{card.subtitle}</div>}
            </div>

            {/* Independent Reviewer Verdict Banner */}
            {verifyReview && (
              <div
                className={`fd-verify-banner verdict-${isVerifying ? 'running' : verifyReview.verdict}`}
                data-testid="flow-card-verify-banner"
              >
                <div className="fd-card-head-row">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)', flexWrap: 'wrap', minWidth: 0 }}>
                    <span className={`fd-verify-pill verdict-${isVerifying ? 'running' : verifyReview.verdict}`}>
                      {isVerifying ? 'VERIFYING…' : verifyReview.verdict.toUpperCase()}
                    </span>
                    <span className="fd-card-subtitle">
                      Verified by {verifyReview.reviewerModel}
                    </span>
                  </div>
                  {!isVerifying &&
                    verifyReview.suggestedKind === 'briefing' &&
                    card.kind !== 'briefing' &&
                    onReclassifyCard && (
                      <button
                        type="button"
                        className="fd-chip-action"
                        onClick={() => onReclassifyCard('briefing')}
                      >
                        <span>Switch to Briefing</span>
                        <ArrowUpRight size={10} />
                      </button>
                    )}
                </div>
                <div className="fd-verify-summary">{verifyReview.summary}</div>
                {verifyReview.gaps.length > 0 && (
                  <ul className="fd-verify-gaps">
                    {verifyReview.gaps.map((g, i) => (
                      <li key={i}>{g}</li>
                    ))}
                  </ul>
                )}
              </div>
            )}

            {/* Live status banner when Helm is actively resuming or revising */}
            {isRevising && (
              <div className="fd-revising-banner" data-testid="flow-card-revising-banner">
                <div style={{ display: 'flex', alignItems: 'flex-start', gap: 'var(--space-2)', minWidth: 0 }}>
                  <RefreshCw size={14} className="acp-spin" style={{ color: 'var(--lg-accent-blue)', flexShrink: 0, marginTop: 'var(--space-0-5)' }} />
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-0-5)', minWidth: 0 }}>
                    <strong style={{ fontSize: 'var(--text-xs)' }}>
                      {capsule.kind === 'decision_fork'
                        ? 'Helm is resuming with your choice…'
                        : 'Helm is revising this card…'}
                    </strong>
                    {latestHumanNote && (
                      <span className="fd-card-subtitle truncate">{latestHumanNote}</span>
                    )}
                  </div>
                </div>
                <button type="button" className="fd-btn-ghost" onClick={onOpenLiveChat}>
                  <MessageSquare size={12} />
                  <span>Watch Live Chat</span>
                </button>
              </div>
            )}

            {/* Status receipt when resolved */}
            {!isRevising && card.resolution && (
              <div className="lg-inset-card" style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
                {card.resolution.error ? (
                  <AlertTriangle size={14} style={{ color: 'var(--lg-accent-amber)' }} />
                ) : (
                  <Check size={14} style={{ color: 'var(--lg-accent-emerald)' }} />
                )}
                <span style={{ fontSize: 'var(--text-xs)' }}>
                  {card.resolution.action}
                  {card.resolution.commitSha ? ` · ${card.resolution.commitSha.slice(0, 7)}` : ''}
                  {card.resolution.payloadSha256 ? ` · sha ${card.resolution.payloadSha256.slice(0, 10)}` : ''}
                  {card.resolution.summary && !card.resolution.error ? ` · ${card.resolution.summary}` : ''}
                  {card.resolution.error ? ` · ${card.resolution.error}` : ''}
                </span>
              </div>
            )}

            {/* Glance Proof Strip — opens Slide-Out Proof Logs Drawer */}
            {proofPills.length > 0 && (
              <div className="fd-proof-strip">
                {proofPills.map((p, idx) => (
                  <button
                    key={`${p.label}-${idx}`}
                    type="button"
                    className={`fd-proof-pill ${p.status} ${drilldown?.tab === 'proof' && drilldown.proofIndex === idx ? 'active' : ''}`}
                    style={{ cursor: 'pointer' }}
                    onClick={() => setDrilldown({ tab: 'proof', proofIndex: idx })}
                    title={`Inspect ${p.label} logs`}
                  >
                    {p.status === 'passed' ? <Check size={11} /> : <AlertTriangle size={11} />}
                    <span>{p.label}</span>
                  </button>
                ))}
              </div>
            )}

            {/* Universal Full Report Override OR Polymorphic Template Body */}
            {viewMode === 'report' && fullReportMd ? (
              <div className="lg-inset-card fd-report-body" data-testid="flow-card-full-report">
                <div className="fd-card-head-row" style={{ marginBottom: 'var(--space-2)' }}>
                  <span className="fd-eyebrow">Full Worker Report</span>
                  <button
                    type="button"
                    className="fd-chip-action"
                    onClick={() => setViewMode('card')}
                  >
                    Back to Card
                  </button>
                </div>
                <MarkdownView content={fullReportMd} />
              </div>
            ) : (
              <>
            {capsule.kind === 'briefing' && (
              <>
                <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
                  <div className="fd-eyebrow">Key Takeaway</div>
                  <div style={{ fontSize: 'var(--text-sm)', fontWeight: 500, lineHeight: 'var(--leading-normal)' }}>
                    {renderInlineCode(capsule.headline)}
                  </div>
                  {capsule.recommendation && (
                    <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)', lineHeight: 'var(--leading-normal)' }}>
                      <strong style={{ color: 'var(--foreground)' }}>Recommendation:</strong>{' '}
                      {renderInlineCode(capsule.recommendation)}
                    </div>
                  )}
                </div>

                {fullReportMd ? (
                  <div className="lg-inset-card fd-report-body" data-testid="flow-card-briefing-report">
                    <div className="fd-eyebrow" style={{ marginBottom: 'var(--space-2)' }}>Full Briefing</div>
                    <MarkdownView content={fullReportMd} />
                  </div>
                ) : (capsule.highlights?.length ?? 0) > 0 ? (
                  <div className="lg-inset-card">
                    <div className="fd-eyebrow">Highlights</div>
                    <ul className="fd-what-changed-list">
                      {capsule.highlights!.map((item, i) => (
                        <li key={i}>{renderInlineCode(item)}</li>
                      ))}
                    </ul>
                  </div>
                ) : null}

                {(capsule.suggested_next?.length ?? 0) > 0 && (
                  <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
                    <div className="fd-eyebrow">Suggested Next Steps (Click to Draft Follow-Up)</div>
                    <div className="fd-next-chips">
                      {capsule.suggested_next!.map((step, i) => (
                        <button
                          key={i}
                          type="button"
                          className="fd-next-chip"
                          onClick={() => setReplyDraft(step)}
                        >
                          {step}
                        </button>
                      ))}
                    </div>
                  </div>
                )}
              </>
            )}

            {capsule.kind === 'merge_lite' && (
              <>
                <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
                  <div>
                    <div className="fd-eyebrow">Impact</div>
                    <div style={{ fontSize: 'var(--text-sm)', marginTop: 'var(--space-1)', lineHeight: 'var(--leading-normal)' }}>
                      {renderInlineCode(capsule.impact)}
                    </div>
                  </div>
                  {(card.hydrated.whatChanged?.length ?? 0) > 0 && (
                    <div style={{ borderTop: 'var(--lg-hairline-width) solid var(--lg-hairline)', paddingTop: 'var(--space-2)' }}>
                      <div className="fd-eyebrow">What Changed</div>
                      <ul className="fd-what-changed-list">
                        {card.hydrated.whatChanged!.map((item, i) => (
                          <li key={i}>{renderInlineCode(item)}</li>
                        ))}
                      </ul>
                    </div>
                  )}
                </div>

                {proofPills.length > 0 && (
                  <div
                    className="lg-inset-card"
                    data-section-id="proof"
                    style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}
                  >
                    <div className="fd-card-head-row">
                      <span className="fd-eyebrow">Verification Proof ({proofPills.length})</span>
                      <button
                        type="button"
                        className="fd-chip-action"
                        onClick={() => setDrilldown({ tab: 'proof', proofIndex: 0 })}
                      >
                        <span>Inspect Logs</span>
                        <ArrowUpRight size={11} />
                      </button>
                    </div>
                    {proofPills.map((p, idx) => (
                      <button
                        key={`row-${p.label}-${idx}`}
                        type="button"
                        className="fd-verify-row"
                        onClick={() => setDrilldown({ tab: 'proof', proofIndex: idx })}
                      >
                        <span className="fd-verify-label-wrap">
                          <span style={{ color: p.status === 'passed' ? 'var(--status-success)' : p.status === 'failed' ? 'var(--destructive)' : 'var(--lg-accent-amber)' }}>
                            {p.status === 'passed' ? '✓' : p.status === 'failed' ? '×' : '○'}
                          </span>
                          <span className="fd-verify-label">{p.label}</span>
                        </span>
                        <span className="fd-verify-summary-wrap">
                          <span className="fd-card-subtitle truncate">
                            {p.summary ?? (p.status === 'passed' ? 'passed' : p.status)}
                          </span>
                          <ChevronRight size={12} style={{ flexShrink: 0, color: 'var(--muted-foreground)' }} />
                        </span>
                      </button>
                    ))}
                  </div>
                )}

                {visualProofItems.length > 0 && (
                  <div
                    className="lg-inset-card"
                    data-section-id="visual"
                    style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}
                  >
                    <div className="fd-card-head-row">
                      <span className="fd-eyebrow">Visual Proof ({visualProofItems.length})</span>
                      <button
                        type="button"
                        className="fd-chip-action"
                        onClick={() => setLightboxIdx(0)}
                      >
                        <span>Open Gallery</span>
                        <Maximize2 size={10} />
                      </button>
                    </div>
                    <div className="fd-visual-thumb-strip">
                      {visualProofItems.map((vp, idx) => (
                        <button
                          key={vp.relPath}
                          type="button"
                          className="fd-visual-thumb-btn"
                          onClick={() => setLightboxIdx(idx)}
                          title={`Expand ${vp.label}`}
                        >
                          {visualThumbs[vp.relPath] ? (
                            <img src={visualThumbs[vp.relPath]} alt={vp.label} className="fd-visual-thumb-img" />
                          ) : (
                            <div className="fd-visual-thumb-placeholder">
                              <span className="fd-card-subtitle truncate">{vp.relPath}</span>
                            </div>
                          )}
                          <div className="fd-visual-thumb-caption truncate">{vp.label}</div>
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {(capsule.silent_decision || capsule.unchecked || capsule.after_merge) && (
                  <div data-section-id="gaps" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
                    {(capsule.silent_decision || capsule.unchecked) && (
                      <div className={`fd-callout-grid ${capsule.silent_decision && capsule.unchecked ? 'two-col' : ''}`}>
                        {capsule.silent_decision && (
                          <div className="lg-inset-card">
                            <div className="fd-eyebrow">Silent Decision</div>
                            <div style={{ fontSize: 'var(--text-xs)', marginTop: 'var(--space-1)', lineHeight: 'var(--leading-normal)' }}>
                              {renderInlineCode(capsule.silent_decision)}
                            </div>
                          </div>
                        )}
                        {capsule.unchecked && (
                          <div className="fd-amber-box">
                            <div className="fd-eyebrow">Unchecked Gap</div>
                            <div style={{ lineHeight: 'var(--leading-normal)' }}>
                              {renderInlineCode(capsule.unchecked)}
                            </div>
                          </div>
                        )}
                      </div>
                    )}

                    {capsule.after_merge && (
                      <div className="fd-amber-box">
                        <div className="fd-eyebrow">After Merging, You Need To…</div>
                        <div>{renderInlineCode(capsule.after_merge)}</div>
                      </div>
                    )}
                  </div>
                )}
              </>
            )}

        {capsule.kind === 'decision_fork' && (
          <>
            <div className="fd-proof-strip">
              <span className="fd-proof-pill">Paused Mid-Task · Warm Session</span>
              <span className="fd-proof-pill mono">FOUND AT {capsule.anchor}</span>
            </div>
            <div className="lg-inset-card">
              <div className="fd-card-head-row">
                <div className="fd-eyebrow">Discovery</div>
                {fullReportMd && fullReportMd.length > capsule.discovery.length + 40 && (
                  <button
                    type="button"
                    className="fd-chip-action"
                    onClick={() => setViewMode('report')}
                  >
                    <span>Read full findings</span>
                    <ArrowUpRight size={10} />
                  </button>
                )}
              </div>
              <div style={{ fontSize: 'var(--text-sm)', marginTop: 'var(--space-1)' }}>{capsule.discovery}</div>
            </div>
            <div className="fd-fork-grid">
              {capsule.options.map((opt, idx) => {
                const n = idx + 1
                const selected = selectedOptionIndex === n
                return (
                  <button
                    key={opt.title}
                    type="button"
                    disabled={isRevising}
                    className={`fd-fork-option ${selected ? 'selected' : ''}`}
                    onClick={() => onSelectOptionIndex(n)}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 'var(--space-1)' }}>
                      <strong style={{ fontSize: 'var(--text-xs)' }}>
                        [{n}] {opt.title}
                      </strong>
                      {opt.recommended && (
                        <span className="fd-kind-pill fd-kind-merge_lite">Recommended</span>
                      )}
                    </div>
                    <div style={{ fontSize: 'var(--text-2xs)', color: 'var(--status-success)' }}>+ {opt.gets}</div>
                    <div style={{ fontSize: 'var(--text-2xs)', color: 'var(--muted-foreground)' }}>− {opt.trade_off}</div>
                  </button>
                )
              })}
            </div>
            <input
              type="text"
              className="fd-ask-input"
              style={{
                border: 'var(--lg-hairline-width) solid var(--lg-hairline)',
                borderRadius: 'var(--radius-sm)',
                paddingInline: 'var(--space-2-5)',
                background: 'var(--lg-input-field)',
                height: 'var(--control-h-md)',
                flex: 'none',
              }}
              placeholder="Something else? Type a custom instruction to resume…"
              value={forkCustom}
              disabled={isRevising}
              onChange={(e) => setForkCustom(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !isRevising) {
                  e.preventDefault()
                  onAnswerFork(selectedOptionIndex, forkCustom.trim() || undefined)
                  setForkCustom('')
                }
              }}
            />
          </>
        )}

        {capsule.kind === 'benchmark_perf' && (
          <>
            <div className="fd-kpi-row">
              {(card.hydrated.benchmark?.kpis ?? []).map((kpi) => (
                <div key={kpi.label} className="fd-kpi-tile">
                  <span className="fd-eyebrow">{kpi.label}</span>
                  <span className="fd-kpi-val lg-tabular">{kpi.after}</span>
                  <span className="lg-tabular" style={{ fontSize: 'var(--text-2xs)', color: 'var(--lg-accent-emerald)' }}>
                    {kpi.before} → {kpi.delta}
                  </span>
                </div>
              ))}
            </div>
            <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
              <div className="fd-eyebrow">Before / After Latency</div>
              {(card.hydrated.benchmark?.bars ?? []).map((bar) => (
                <div key={bar.label} style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
                  <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 'var(--text-2xs)' }} className="lg-tabular">
                    <span>{bar.label}</span>
                    <span>{bar.beforeMs}ms → {bar.afterMs}ms</span>
                  </div>
                  <div className="fd-bar-track">
                    <div className="fd-bar-fill-before" style={{ width: `${Math.max(4, (bar.beforeMs / maxBarMs) * 100)}%` }} />
                  </div>
                  <div className="fd-bar-track">
                    <div className="fd-bar-fill-after" style={{ width: `${Math.max(4, (bar.afterMs / maxBarMs) * 100)}%` }} />
                  </div>
                </div>
              ))}
            </div>
            {capsule.change_chips.length > 0 && (
              <div className="fd-proof-strip">
                {capsule.change_chips.map((c) => (
                  <span key={c} className="fd-proof-pill">{c}</span>
                ))}
              </div>
            )}
            {capsule.unchecked && (
              <div className="fd-amber-box">
                <div className="fd-eyebrow">Unchecked</div>
                <div>{capsule.unchecked}</div>
              </div>
            )}
          </>
        )}

        {capsule.kind === 'visual_ui' && (
          <>
            <div className="fd-proof-strip">
              <span className="fd-proof-pill passed">0 Vision Tokens Used</span>
              <span className="fd-proof-pill passed">
                {card.hydrated.visualReport?.consoleErrors ?? 0} Console Errors
              </span>
              <span className="fd-proof-pill passed">
                {card.hydrated.visualReport?.overflowPx ?? 0}px Overflow
              </span>
              <span className="fd-proof-pill passed">
                Tokens {card.hydrated.visualReport?.tokensValid ? 'Valid' : 'Invalid'}
              </span>
            </div>
            <div
              className="fd-visual-stage"
              onClick={handleVisualClick}
              title="Click anywhere to drop a spatial annotation pin"
            >
              <div
                style={{
                  position: 'absolute',
                  inset: 0,
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'center',
                  fontSize: 'var(--text-xs)',
                  color: 'var(--muted-foreground)',
                  padding: 'var(--space-3)',
                  textAlign: 'center',
                }}
              >
                {card.hydrated.visualReport?.viewports[activeViewportIdx]
                  ? `${card.hydrated.visualReport.viewports[activeViewportIdx].size} · Split ${sliderPct}% · Pixel Δ ${card.hydrated.visualReport.viewports[activeViewportIdx].pixelDeltaPct}% (click to pin)`
                  : (card.hydrated.visualReport?.note ?? 'Click to drop a pinned review annotation')}
              </div>
              <div
                style={{
                  position: 'absolute',
                  top: 0,
                  bottom: 0,
                  left: `${sliderPct}%`,
                  width: 2,
                  background: 'var(--lg-accent-cyan)',
                  pointerEvents: 'none',
                }}
              />
              {pins.map((pin, idx) => (
                <div
                  key={pin.id}
                  className="fd-visual-pin"
                  style={{ left: `${pin.xPct}%`, top: `${pin.yPct}%` }}
                  title={`${pin.viewport} (${pin.xPct}%, ${pin.yPct}%): ${pin.note}`}
                >
                  {idx + 1}
                </div>
              ))}
            </div>
            <input
              type="range"
              min={0}
              max={100}
              value={sliderPct}
              onChange={(e) => setSliderPct(Number(e.target.value))}
              aria-label="Before and after split slider"
            />
            {pins.length > 0 && (
              <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
                <div className="fd-eyebrow">Pinned Annotations ({pins.length})</div>
                {pins.map((p, i) => (
                  <div key={p.id} style={{ fontSize: 'var(--text-2xs)', display: 'flex', justifyContent: 'space-between' }}>
                    <span>#{i + 1} @ {p.viewport} ({p.xPct}%, {p.yPct}%): {p.note}</span>
                    <button
                      type="button"
                      className="icon-btn"
                      onClick={() => {
                        const next = pins.filter((x) => x.id !== p.id)
                        setPins(next)
                        onSavePins(next)
                      }}
                      aria-label="Remove pin"
                    >
                      <X size={10} />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </>
        )}

        {capsule.kind === 'outbox_action' && (
          <>
            <div className="fd-proof-strip">
              {capsule.targets.map((t) => (
                <span key={`${t.type}-${t.ref}`} className="fd-kind-pill fd-kind-outbox_action">
                  <span>{t.type}: {t.ref}</span>
                  {t.status && (
                    <span className={`fd-target-status status-${t.status}`}>
                      {t.status}
                    </span>
                  )}
                </span>
              ))}
            </div>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
              <div className="fd-eyebrow">
                Exact Outbound Payload {outboxEdited ? '(Edited by human — will re-validate)' : '(Verbatim)'}
              </div>
              {capsule.command !== undefined && (
                <textarea
                  className="fd-textarea"
                  value={outboxCmd}
                  onChange={(e) => {
                    setOutboxCmd(e.target.value)
                    setOutboxEdited(true)
                  }}
                />
              )}
              {capsule.message_md !== undefined && (
                <textarea
                  className="fd-textarea"
                  value={outboxMsg}
                  onChange={(e) => {
                    setOutboxMsg(e.target.value)
                    setOutboxEdited(true)
                  }}
                />
              )}
            </div>
            <div className="fd-amber-box">
              <div className="fd-eyebrow">30s Friction Check · Likely Failure Point</div>
              <div>{capsule.likely_failure_point}</div>
              <div className="mono" style={{ fontSize: 'var(--text-2xs)', color: 'var(--muted-foreground)' }}>
                Rollback: {capsule.rollback_cmd}
              </div>
            </div>
          </>
        )}

        {capsule.kind === 'watchdog' && (
          <div className="fd-amber-box">
            <div className="fd-eyebrow" style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1)' }}>
              <ShieldAlert size={12} />
              <span>2-Strike Circuit Breaker · {capsule.severity.toUpperCase()}</span>
            </div>
            <div style={{ fontSize: 'var(--text-sm)', fontWeight: 600 }}>{capsule.trigger}</div>
            <div style={{ fontSize: 'var(--text-xs)' }}>{capsule.recommended_action}</div>
          </div>
        )}
              </>
            )}

          </div>

          {/* Sticky Footer: Revise + Primary Action Bar always 1-click visible */}
          <div className="fd-sticky-footer">
            {capsule.kind !== 'watchdog' && (
              <div style={{ display: 'flex', gap: 'var(--space-2)', alignItems: 'center' }}>
                <input
                  type="text"
                  className="fd-ask-input"
                  style={{
                    border: 'var(--lg-hairline-width) solid var(--lg-hairline)',
                    borderRadius: 'var(--radius-sm)',
                    paddingInline: 'var(--space-2-5)',
                    background: 'var(--lg-input-field)',
                    height: 'var(--control-h-md)',
                  }}
                  placeholder="Anything to add? Revise this card in place…"
                  value={replyDraft}
                  disabled={isRevising}
                  onChange={(e) => setReplyDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && replyDraft.trim() && !isRevising) {
                      onReply(replyDraft.trim())
                      setReplyDraft('')
                    }
                  }}
                />
                <button
                  type="button"
                  className="fd-btn-ghost"
                  disabled={isRevising || !replyDraft.trim()}
                  onClick={() => {
                    onReply(replyDraft.trim())
                    setReplyDraft('')
                  }}
                >
                  <Send size={13} />
                  <span>Revise</span>
                </button>
              </div>
            )}

            <div className="fd-action-bar">
              {capsule.kind === 'briefing' ? (
                <button type="button" className="fd-btn-emerald" disabled={isRevising} onClick={onApproveMerge}>
                  <Check size={14} />
                  <span>Got it · Mark Done</span>
                </button>
              ) : capsule.kind === 'merge_lite' || capsule.kind === 'visual_ui' ? (
                <button type="button" className="fd-btn-emerald" disabled={isRevising} onClick={onApproveMerge}>
                  <Check size={14} />
                  <span>{card.isolatedWorktree ? 'Approve & Merge' : 'Mark Done'}</span>
                </button>
              ) : capsule.kind === 'decision_fork' ? (
                <button
                  type="button"
                  className="fd-btn-indigo"
                  disabled={isRevising}
                  onClick={() => {
                    onAnswerFork(selectedOptionIndex, forkCustom.trim() || undefined)
                    setForkCustom('')
                  }}
                >
                  {isRevising ? (
                    <>
                      <RefreshCw size={13} className="acp-spin" />
                      <span>Resuming…</span>
                    </>
                  ) : (
                    <>
                      <Play size={13} />
                      <span>
                        {forkCustom.trim()
                          ? 'Confirm Custom & Resume'
                          : `Confirm #${selectedOptionIndex} & Resume`}
                      </span>
                    </>
                  )}
                </button>
              ) : capsule.kind === 'benchmark_perf' ? (
                <>
                  <button type="button" className="fd-btn-emerald" disabled={isRevising} onClick={onApproveMerge}>
                    <Check size={14} />
                    <span>Approve &amp; Merge</span>
                  </button>
                  <button type="button" className="fd-btn-ghost" disabled={isRevising} onClick={onRerunBench}>
                    <RefreshCw size={13} />
                    <span>Re-run Bench</span>
                  </button>
                </>
              ) : capsule.kind === 'outbox_action' ? (
                <button
                  type="button"
                  className="fd-btn-emerald"
                  disabled={isRevising}
                  onClick={() =>
                    onExecuteOutbox(
                      capsule.command !== undefined ? outboxCmd : undefined,
                      capsule.message_md !== undefined ? outboxMsg : undefined,
                      outboxEdited,
                    )
                  }
                >
                  <Check size={14} />
                  <span>Approve &amp; Execute</span>
                </button>
              ) : (
                <>
                  <button type="button" className="fd-btn-indigo" onClick={onEscapeHatch}>
                    <RotateCcw size={13} />
                    <span>Escape Hatch (Ctrl+Shift+E)</span>
                  </button>
                  <button type="button" className="fd-btn-ghost" onClick={onInspectDag}>
                    <Sparkles size={13} />
                    <span>Inspect DAG</span>
                  </button>
                </>
              )}

              <button
                type="button"
                className="fd-btn-ghost"
                onClick={() => onPutAside(replyDraft || undefined, String(selectedOptionIndex))}
                title="Put Aside (Ctrl+Shift+M)"
              >
                <Clock size={13} />
                <span>Put Aside</span>
              </button>

              <button type="button" className="fd-btn-ghost" onClick={onOpenLiveChat} title="Open Focus Workbench (Ctrl+L)">
                <MessageSquare size={13} />
                <span>Live Chat</span>
              </button>

              {onForkToMindTree && (capsule.kind === 'decision_fork' || capsule.kind === 'briefing') && (
                <button
                  type="button"
                  className="fd-btn-ghost"
                  onClick={onForkToMindTree}
                  title="Fork options into a branching MindTree (Ctrl+Shift+T)"
                >
                  <GitBranch size={13} />
                  <span>Fork to MindTree</span>
                </button>
              )}

              {capsule.kind !== 'watchdog' && (
                <button type="button" className="fd-btn-danger" onClick={onDiscard}>
                  <Trash2 size={13} />
                  <span>Discard</span>
                </button>
              )}
            </div>
          </div>
        </article>

        {/* Adaptive AGY-style Tick Rail (sections + bucketed card history) */}
        <HistoryTickRail
          sectionItems={sectionItems}
          activeSectionId={activeSectionId}
          historyItems={historyItems}
          activeHistoryId={card.id}
          ariaLabel="Card section and deck history jump"
        />
      </div>

      {/* Forensic 38% Rail (matte single-layer inset) */}
      <aside className={`fd-forensic-rail lg-inset-pane ${forensicOpen ? 'open-drawer' : ''}`}>
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
          <span className="fd-eyebrow">Forensic Evidence</span>
          <button
            type="button"
            className="icon-btn fd-forensic-toggle"
            onClick={onToggleForensic}
            aria-label="Close evidence rail"
          >
            <X size={13} />
          </button>
        </div>

        {/* Decision Fork ground-truth code snippet + Trade-off Matrix */}
        {capsule.kind === 'decision_fork' && card.hydrated.codeAnchorSnippet && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
            <div className="fd-eyebrow">Disk Snippet · {card.hydrated.codeAnchorSnippet.path}</div>
            <pre className="fd-code-snippet">
              {card.hydrated.codeAnchorSnippet.lines.map((line, i) => {
                const ln = card.hydrated.codeAnchorSnippet!.startLine + i
                const hi = ln === card.hydrated.codeAnchorSnippet!.highlightLine
                return (
                  <div key={ln} className={`fd-code-line ${hi ? 'highlight' : ''}`}>
                    <span className="fd-line-no lg-tabular">{ln}</span>
                    <span>{line}</span>
                  </div>
                )
              })}
            </pre>
          </div>
        )}

        {capsule.kind === 'decision_fork' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
            <div className="fd-eyebrow">Option Trade-Off Matrix</div>
            <table className="fd-matrix-table">
              <thead>
                <tr>
                  <th>Opt</th>
                  <th>Risk</th>
                  <th>Scope</th>
                  <th>Undo</th>
                </tr>
              </thead>
              <tbody>
                {capsule.options.map((o, idx) => (
                  <tr
                    key={o.title}
                    className={selectedOptionIndex === idx + 1 ? 'selected' : ''}
                  >
                    <td className="lg-tabular">#{idx + 1}</td>
                    <td>{o.risk}</td>
                    <td>{o.scope}</td>
                    <td>{o.reversible}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}

        {/* Visual UI Viewport Matrix */}
        {capsule.kind === 'visual_ui' && (card.hydrated.visualReport?.viewports.length ?? 0) > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
            <div className="fd-eyebrow">Viewport Matrix</div>
            {card.hydrated.visualReport!.viewports.map((vp, idx) => (
              <button
                key={vp.size}
                type="button"
                className={`fd-queue-item ${activeViewportIdx === idx ? 'active' : ''}`}
                onClick={() => setActiveViewportIdx(idx)}
              >
                <div className="fd-queue-item-top">
                  <span className="lg-tabular" style={{ fontSize: 'var(--text-xs)' }}>{vp.size}</span>
                  <span className="fd-proof-pill passed">Δ {vp.pixelDeltaPct}%</span>
                </div>
              </button>
            ))}
          </div>
        )}

        {/* Outbox Receipt & Guardrail Summary */}
        {capsule.kind === 'outbox_action' && (
          <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
            <div className="fd-eyebrow">Outbox Receipt</div>
            <div className="fd-card-subtitle lg-tabular">
              Targets: {capsule.targets.length}
            </div>
            {card.hydrated.payloadSha256 && (
              <div className="fd-card-subtitle lg-tabular" style={{ wordBreak: 'break-all' }}>
                SHA-256: {card.hydrated.payloadSha256}
              </div>
            )}
            <div className="fd-eyebrow" style={{ marginTop: 'var(--space-1)' }}>Rollback Command</div>
            <div className="fd-card-subtitle" style={{ wordBreak: 'break-word' }}>
              {capsule.rollback_cmd}
            </div>
          </div>
        )}

        {/* Benchmark Harness Metadata */}
        {capsule.kind === 'benchmark_perf' && card.hydrated.benchmark && (
          <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
            <div className="fd-eyebrow">Benchmark Harness</div>
            <div className="fd-card-subtitle lg-tabular">Base: {card.hydrated.benchmark.baseSha}</div>
            <div className="fd-card-subtitle lg-tabular">CLI: {card.hydrated.benchmark.cliVersion}</div>
            <div className="fd-card-subtitle lg-tabular">Samples: {card.hydrated.benchmark.samples}</div>
            <div className="fd-card-subtitle">Host: {card.hydrated.benchmark.host}</div>
          </div>
        )}

        {/* 7-Axis Risk Summary (compact single-row card for pure read-only briefings) */}
        {card.hydrated.riskRadar && (
          isReadOnlyLowRisk ? (
            <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
              <div className="fd-card-head-row">
                <span className="fd-eyebrow">Risk Radar</span>
                <button
                  type="button"
                  className="fd-chip-action"
                  onClick={() => setDrilldown({ tab: 'risk' })}
                  aria-label="Open Risk Audit drawer"
                >
                  <span>Inspect</span>
                  <ArrowUpRight size={10} />
                </button>
              </div>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 'var(--space-2)' }}>
                <span className="fd-proof-pill passed">Read-Only · No Code Risk</span>
                <span className="fd-card-subtitle lg-tabular">
                  {card.hydrated.riskRadar.score}/{card.hydrated.riskRadar.axes.length * 3}
                </span>
              </div>
            </div>
          ) : (
            <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
              <div className="fd-card-head-row">
                <span className="fd-eyebrow">Risk Radar</span>
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1-5)' }}>
                  <span className="fd-proof-pill lg-tabular">
                    {card.hydrated.riskRadar.level.toUpperCase()} · {card.hydrated.riskRadar.score}/{card.hydrated.riskRadar.axes.length * 3}
                  </span>
                  <button
                    type="button"
                    className="fd-chip-action"
                    onClick={() => setDrilldown({ tab: 'risk' })}
                    aria-label="Open Risk Audit drawer"
                  >
                    <span>Inspect</span>
                    <ArrowUpRight size={10} />
                  </button>
                </div>
              </div>
              {card.hydrated.riskRadar.axes.map((ax) => (
                <div key={ax.axis} className="fd-risk-row" title={ax.reason}>
                  <div style={{ display: 'flex', justifyContent: 'space-between', gap: 'var(--space-2)', fontSize: 'var(--text-2xs)' }}>
                    <span>{ax.axis}</span>
                    <span className="lg-tabular" style={{ color: ax.score >= 2 ? 'var(--lg-accent-amber)' : 'var(--muted-foreground)' }}>
                      {ax.score}/3
                    </span>
                  </div>
                  {ax.score >= 2 && ax.reason && (
                    <div className="fd-risk-reason">{ax.reason}</div>
                  )}
                </div>
              ))}
            </div>
          )
        )}

        {/* Clickable Touched Files & Syntax-Tinted Diff Peek */}
        {touched.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
            <div className="fd-card-head-row">
              <span className="fd-eyebrow">Touched Files ({touched.length})</span>
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1)' }}>
                {selectedDiffFile && (
                  <button
                    type="button"
                    className="fd-filter-chip"
                    onClick={() => setSelectedDiffFile(null)}
                  >
                    Top Diff
                  </button>
                )}
                <button
                  type="button"
                  className="fd-chip-action"
                  onClick={() =>
                    setDrilldown({ tab: 'diff', filePath: selectedDiffFile ?? touched[0]?.path })
                  }
                  aria-label="Open Full Diff drawer"
                >
                  <span>Full Diff</span>
                  <ArrowUpRight size={10} />
                </button>
              </div>
            </div>
            {touched.map((f) => {
              const norm = f.path.replace(/\\/g, '/')
              const active = selectedDiffFile === norm
              const canPick = diffSections.has(norm)
              return (
                <button
                  key={f.path}
                  type="button"
                  className={`fd-file-row fd-file-btn ${active ? 'active' : ''}`}
                  style={{ cursor: canPick ? 'pointer' : 'default' }}
                  onClick={() => canPick && setSelectedDiffFile((cur) => (cur === norm ? null : norm))}
                  title={canPick ? `Preview diff for ${f.path}` : f.path}
                >
                  <span className="truncate">{f.path}</span>
                  <span className="lg-tabular" style={{ whiteSpace: 'nowrap' }}>
                    <span style={{ color: 'var(--diff-added)' }}>+{f.added}</span>{' '}
                    <span style={{ color: 'var(--diff-removed)' }}>−{f.removed}</span>
                  </span>
                </button>
              )
            })}
          </div>
        )}

        {(selectedDiffFile && diffSections.get(selectedDiffFile)
          ? diffSections.get(selectedDiffFile)
          : card.hydrated.diffPeek) && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
            <div className="fd-card-head-row">
              <span className="fd-eyebrow truncate">
                Diff Peek · {selectedDiffFile ?? 'primary code change'}
              </span>
              <button
                type="button"
                className="fd-chip-action"
                onClick={() =>
                  setDrilldown({ tab: 'diff', filePath: selectedDiffFile ?? touched[0]?.path })
                }
              >
                <span>Expand</span>
                <ArrowUpRight size={10} />
              </button>
            </div>
            <pre
              className="fd-code-snippet fd-diff-peek-clickable"
              onClick={() =>
                setDrilldown({ tab: 'diff', filePath: selectedDiffFile ?? touched[0]?.path })
              }
              title="Click to open full syntax-tinted diff drawer"
            >
              {renderTintedDiff(
                (selectedDiffFile && diffSections.get(selectedDiffFile)) ||
                  card.hydrated.diffPeek ||
                  '',
              )}
            </pre>
          </div>
        )}

        {/* Telemetry */}
        {telemetry && (
          <div className="lg-inset-card" style={{ display: 'flex', justifyContent: 'space-between', flexWrap: 'wrap', gap: 'var(--space-1-5)', fontSize: 'var(--text-2xs)' }}>
            <span className="lg-tabular">
              {telemetry.checksSec > 0
                ? `${formatDuration(telemetry.workSec)} work · ${formatDuration(telemetry.checksSec)} checks`
                : formatDuration(telemetry.workSec + telemetry.checksSec)}
            </span>
            <span className="lg-tabular">{telemetry.credits.toFixed(1)} Credits</span>
            {telemetry.criticBadge && <span>{telemetry.criticBadge}</span>}
          </div>
        )}
      </aside>

      {/* Slide-Out Liquid Glass Drill-Down Drawer */}
      <FlowDrilldownDrawer
        open={drilldown !== null}
        state={drilldown ?? { tab: 'proof', proofIndex: 0 }}
        card={card}
        diffSectionsFull={diffSectionsFull}
        onChangeState={(next) => setDrilldown(next)}
        onClose={() => setDrilldown(null)}
        onOpenLiveChat={onOpenLiveChat}
      />

      {/* Full-Resolution Liquid Glass Screenshot Lightbox */}
      <VisualProofLightbox
        items={visualProofItems.map((vp) => ({
          label: vp.label,
          relPath: vp.relPath,
          dataUrl: visualThumbs[vp.relPath],
        }))}
        activeIndex={lightboxIdx}
        onSelectIndex={setLightboxIdx}
        onClose={() => setLightboxIdx(null)}
      />
    </div>
  )
}
