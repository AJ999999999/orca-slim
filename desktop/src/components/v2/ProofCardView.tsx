import { useEffect, useMemo, useRef, useState } from 'react'
import {
  AlertTriangle,
  Archive,
  ArrowLeft,
  ArrowUpRight,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  FileCode2,
  Flag,
  GitBranch,
  Image as ImageIcon,
  Loader2,
  RotateCcw,
  Send,
  ShieldAlert,
  Star,
  TerminalSquare,
  Undo2,
  X,
  Zap,
} from 'lucide-react'
import { v2MediaPreview } from '../../rpc'
import { isApproveBlocked, useV2Store } from '../../stores/v2Store'
import type { V2CardRecord, V2DetailTab, V2VisualProofItem } from '../../types/v2'
import { formatDurationCompact, resolveCardViewModel } from './cardParser'
import { RiskChart } from './RiskChart'
import { countDiffLines, formatMilestone, formatRelativeTime } from './v2Utils'

interface Props {
  card: V2CardRecord
  onMobileBack: () => void
}

function VisualProofThumb({
  item,
  projectId,
  worktreeId,
  onOpen,
}: {
  item: V2VisualProofItem
  projectId: string
  worktreeId?: string | null
  onOpen: (src: string, label: string) => void
}) {
  const [src, setSrc] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    let alive = true
    setSrc(null)
    setFailed(false)
    void v2MediaPreview({
      project_id: projectId,
      worktree_id: worktreeId ?? undefined,
      rel_path: item.rel_path,
    })
      .then((res) => {
        if (alive) setSrc(res.data_url)
      })
      .catch(() => {
        if (alive) setFailed(true)
      })
    return () => {
      alive = false
    }
  }, [item.rel_path, projectId, worktreeId])

  if (failed) {
    return (
      <div className="dc-visual-fallback">
        <ImageIcon size={14} />
        <span className="truncate">{item.label}</span>
      </div>
    )
  }

  return (
    <button
      type="button"
      className="dc-visual-card"
      disabled={!src}
      onClick={() => src && onOpen(src, item.label)}
      title={`Inspect ${item.rel_path}`}
    >
      {src ? (
        <img src={src} alt={item.label} className="dc-visual-img" />
      ) : (
        <div className="dc-visual-loading">
          <Loader2 size={14} />
        </div>
      )}
      <span className="dc-visual-caption truncate">{item.label}</span>
    </button>
  )
}

export function ProofCardView({ card, onMobileBack }: Props) {
  const detailTab = useV2Store((s) => s.detailTab)
  const setDetailTab = useV2Store((s) => s.setDetailTab)
  const performCardAction = useV2Store((s) => s.performCardAction)
  const actionPending = useV2Store((s) => Boolean(s.actionPendingByCard[card.id]))
  const replyToCard = useV2Store((s) => s.replyToCard)
  const openSessionInLiveChat = useV2Store((s) => s.openSessionInLiveChat)

  const [replyDraft, setReplyDraft] = useState('')
  const [rawTraceOpen, setRawTraceOpen] = useState(false)
  const [silentOpen, setSilentOpen] = useState(false)
  const [remindOpen, setRemindOpen] = useState(false)
  const [expandedChecks, setExpandedChecks] = useState<Record<number, boolean>>({})
  const [selectedChoiceId, setSelectedChoiceId] = useState<string | null>(null)
  const [lightbox, setLightbox] = useState<{ src: string; label: string } | null>(null)
  const replyInputRef = useRef<HTMLInputElement | null>(null)

  const locked = isApproveBlocked(card)
  const isPilot = card.card_type === 'pilot_review'
  const resolution = card.resolution ?? null
  const isRevising = resolution?.status === 'revising'
  const isConflict = resolution?.status === 'conflict'
  const isResolved = card.status !== 'inbox' && !isRevising && !isConflict
  const checkedObligations = card.checked_obligations ?? []
  const { ten_second_box: box, gates, header, compressed_milestones: milestones, attachments } =
    card.summary

  const vm = useMemo(() => resolveCardViewModel(card), [card])
  const diffCounts = countDiffLines(card.diff_preview)
  const totalCalls = milestones.reduce((acc, m) => acc + m.raw_tool_count, 0)
  const totalSec = Math.max(1, vm.timeBreakdown.total_sec)
  const workPct = Math.round((vm.timeBreakdown.working_sec / totalSec) * 100)
  const checkPct = Math.round((vm.timeBreakdown.checks_sec / totalSec) * 100)
  const waitPct = Math.max(0, 100 - workPct - checkPct)

  const archetypeLabel =
    vm.archetype === 'merge' ? 'MERGE CARD' : vm.archetype === 'decision' ? 'DECISION' : 'NOTE'

  const tabs: Array<{ id: V2DetailTab; label: string }> = [
    { id: 'summary', label: 'Decision Card' },
    { id: 'diff', label: `Diff (-${diffCounts.removed}/+${diffCounts.added})` },
    { id: 'milestones', label: `Timeline (${totalCalls})` },
    { id: 'handoff', label: `Handoff (v${card.living_handoff.version})` },
    { id: 'second_opinion', label: '2nd Opinion' },
  ]

  useEffect(() => {
    setSelectedChoiceId(null)
    setExpandedChecks({})
    setRawTraceOpen(false)
    setSilentOpen(false)
  }, [card.id])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null
      if (
        target &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT')
      ) {
        return
      }
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === 'm') {
        e.preventDefault()
        setRemindOpen((v) => !v)
        return
      }
      if (e.ctrlKey || e.metaKey || e.altKey) return
      const key = e.key.toLowerCase()
      if (isResolved || actionPending || isRevising) {
        if (key === 'h') {
          e.preventDefault()
          setRemindOpen((v) => !v)
        }
        return
      }
      if (key === 'a' && !locked) {
        e.preventDefault()
        if (vm.archetype === 'decision' && vm.choices.length > 0) {
          const picked =
            vm.choices.find((c) => c.id === selectedChoiceId) ??
            vm.choices.find((c) => c.recommended || c.is_default) ??
            vm.choices[0]
          void performCardAction(card.id, 'approve', {
            choiceId: picked.id,
            choiceText: picked.summary,
          })
        } else {
          void performCardAction(card.id, 'approve')
        }
      } else if (key === 'p' && isPilot && !locked) {
        e.preventDefault()
        void performCardAction(card.id, 'approve_as_precedent')
      } else if (key === 'r') {
        e.preventDefault()
        void performCardAction(card.id, 'reject')
      } else if (key === '2') {
        e.preventDefault()
        void performCardAction(card.id, 'ask_second_model')
      } else if (key === 'h') {
        e.preventDefault()
        setRemindOpen((v) => !v)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [
    actionPending,
    card.id,
    isPilot,
    isRevising,
    isResolved,
    locked,
    performCardAction,
    selectedChoiceId,
    vm.archetype,
    vm.choices,
  ])

  const submitReply = (overrideText?: string) => {
    const txt = (overrideText ?? replyDraft).trim()
    if (!txt) return
    replyToCard(card.id, txt)
    if (!overrideText) setReplyDraft('')
  }

  const handleConfirmChoice = () => {
    const choice =
      vm.choices.find((c) => c.id === selectedChoiceId) ??
      vm.choices.find((c) => c.recommended || c.is_default) ??
      vm.choices[0]
    if (!choice) {
      void performCardAction(card.id, 'approve')
      return
    }
    void performCardAction(card.id, 'approve', {
      choiceId: choice.id,
      choiceText: choice.summary,
    })
  }

  const statusTone =
    resolution?.status === 'merged' || resolution?.status === 'approved' || card.status === 'approved'
      ? 'tone-ok'
      : resolution?.status === 'conflict' ||
          resolution?.status === 'error' ||
          resolution?.status === 'discarded' ||
          card.status === 'rejected'
        ? 'tone-danger'
        : resolution?.status === 'revising' || resolution?.status === 'reverted' || resolution?.status === 'revised'
          ? 'tone-warn'
          : 'tone-neutral'

  const statusTitle =
    resolution?.status === 'merged'
      ? `Merged into ${resolution.target_branch ?? card.base_branch ?? 'main'}`
      : resolution?.status === 'error'
        ? 'Follow-up failed'
        : resolution?.status === 'reverted'
          ? 'Merge Reverted'
          : resolution?.status === 'conflict'
            ? 'Merge Blocked — Conflict'
            : resolution?.status === 'revising'
              ? 'Helm is revising in isolated worktree…'
              : resolution?.status === 'revised'
                ? 'Revised in place — ready for review'
                : resolution?.status === 'discarded' || card.status === 'rejected'
                  ? 'Discarded'
                  : resolution?.status === 'approved' || card.status === 'approved'
                    ? 'Approved'
                    : 'Archived'

  const resolvedBadgeLabel =
    resolution?.status === 'merged'
      ? `Merged${resolution.commit_sha ? ` @ ${resolution.commit_sha}` : ''}`
      : resolution?.status === 'error'
        ? 'Follow-up Error'
        : resolution?.status === 'reverted'
          ? `Reverted${resolution.revert_sha ? ` @ ${resolution.revert_sha}` : ''}`
          : card.status === 'approved'
            ? 'Approved'
            : card.status === 'rejected'
              ? 'Discarded'
              : 'Archived'

  const diffLines = useMemo(() => (card.diff_preview ? card.diff_preview.split(/\r?\n/) : []), [card.diff_preview])
  const silentList = box.silent_decisions.filter((s) => s && s !== 'none')

  return (
    <section className="v2-mb-detail" data-testid="v2-proof-card">
      {/* Top Sticky Context-Aware Action Toolbar */}
      <div className="v2-detail-toolbar">
        <button type="button" className="v2-btn v2-btn-sm v2-mobile-back" onClick={onMobileBack}>
          <ArrowLeft size={12} />
          <span>Back</span>
        </button>

        {isRevising ? (
          <>
            <span className="dc-toolbar-status tone-warn">
              <Loader2 size={12} />
              <span>Helm is revising in isolated worktree…</span>
            </span>
            <button
              type="button"
              className="v2-btn"
              onClick={() =>
                void openSessionInLiveChat(
                  card.project_id,
                  card.worktree_id ?? null,
                  card.session_id ?? null,
                )
              }
            >
              <TerminalSquare size={12} />
              <span>Live Chat</span>
            </button>
          </>
        ) : isConflict ? (
          <>
            <span className="dc-toolbar-status tone-danger">
              <AlertTriangle size={12} />
              <span>Merge Conflict</span>
            </span>
            <button
              type="button"
              className="v2-btn v2-btn-approve"
              disabled={actionPending}
              data-testid="v2-approve-btn"
              onClick={() => void performCardAction(card.id, 'approve')}
            >
              {actionPending ? <Loader2 size={13} /> : <Check size={13} />}
              <span>{actionPending ? 'Merging…' : 'Retry Merge (A)'}</span>
            </button>
            <button
              type="button"
              className="v2-btn v2-btn-danger"
              disabled={actionPending}
              onClick={() => void performCardAction(card.id, 'reject')}
            >
              <X size={13} />
              <span>Discard (R)</span>
            </button>
            <button
              type="button"
              className="v2-btn"
              onClick={() =>
                void openSessionInLiveChat(
                  card.project_id,
                  card.worktree_id ?? null,
                  card.session_id ?? null,
                )
              }
            >
              <TerminalSquare size={12} />
              <span>Live Chat</span>
            </button>
          </>
        ) : isResolved ? (
          <>
            <span className={`dc-toolbar-status ${statusTone}`}>
              {resolution?.status === 'merged' || card.status === 'approved' ? (
                <CheckCircle2 size={12} />
              ) : (
                <Archive size={12} />
              )}
              <span>{resolvedBadgeLabel}</span>
            </span>
            {resolution?.status === 'merged' && resolution.commit_sha && (
              <button
                type="button"
                className="v2-btn v2-btn-danger"
                disabled={actionPending}
                onClick={() => void performCardAction(card.id, 'revert')}
              >
                <Undo2 size={12} />
                <span>{actionPending ? 'Reverting…' : 'Revert Merge'}</span>
              </button>
            )}
            <button
              type="button"
              className="v2-btn"
              disabled={actionPending}
              onClick={() => void performCardAction(card.id, 'reopen')}
            >
              <RotateCcw size={12} />
              <span>Reopen</span>
            </button>
            <button
              type="button"
              className={`v2-btn ${card.is_flagged ? 'v2-btn-flagged' : ''}`}
              aria-label="Flag card"
              aria-pressed={card.is_flagged}
              onClick={() => void performCardAction(card.id, 'flag')}
            >
              <Flag size={12} fill={card.is_flagged ? 'currentColor' : 'none'} />
              <span>Flag</span>
            </button>
          </>
        ) : (
          <>
            {vm.archetype === 'note' ? (
              <button
                type="button"
                className="v2-btn v2-btn-approve"
                disabled={locked || actionPending}
                data-testid="v2-approve-btn"
                onClick={() => void performCardAction(card.id, 'approve')}
              >
                <Check size={13} />
                <span>Got it (A)</span>
              </button>
            ) : (
              <button
                type="button"
                className="v2-btn v2-btn-approve"
                disabled={locked || actionPending}
                aria-disabled={locked || actionPending}
                data-testid="v2-approve-btn"
                title={
                  locked
                    ? 'Locked: inspect gaps / danger flags or request [2] cross-family review first'
                    : vm.archetype === 'decision'
                      ? 'Send selected option to Helm and build [A]'
                      : card.isolated_worktree
                        ? 'Merge isolated task branch into target branch [A]'
                        : 'Approve card [A]'
                }
                onClick={() =>
                  vm.archetype === 'decision' && vm.choices.length > 0
                    ? handleConfirmChoice()
                    : void performCardAction(card.id, 'approve')
                }
              >
                {actionPending ? <Loader2 size={13} /> : <Check size={13} />}
                <span>
                  {actionPending
                    ? card.isolated_worktree
                      ? 'Merging…'
                      : 'Working…'
                    : vm.archetype === 'decision'
                      ? 'Approve & Build (A)'
                      : card.isolated_worktree
                        ? 'Approve / Merge (A)'
                        : 'Approve (A)'}
                </span>
              </button>
            )}

            {isPilot && (
              <button
                type="button"
                className="v2-btn v2-btn-precedent"
                disabled={locked || actionPending}
                aria-disabled={locked || actionPending}
                onClick={() => void performCardAction(card.id, 'approve_as_precedent')}
              >
                <Star size={12} />
                <span>Set as Precedent (P)</span>
              </button>
            )}

            {vm.archetype !== 'note' && (
              <button
                type="button"
                className="v2-btn v2-btn-danger"
                disabled={actionPending}
                onClick={() => void performCardAction(card.id, 'reject')}
              >
                <X size={13} />
                <span>{vm.archetype === 'merge' ? 'Discard (R)' : 'Decline (R)'}</span>
              </button>
            )}

            <button
              type="button"
              className="v2-btn v2-btn-purple"
              disabled={actionPending}
              onClick={() => void performCardAction(card.id, 'ask_second_model')}
            >
              <ArrowUpRight size={13} />
              <span>2nd Model (2)</span>
            </button>

            <button
              type="button"
              className="v2-btn"
              title="Put aside / remind later (H or Ctrl+Shift+M)"
              onClick={() => setRemindOpen((v) => !v)}
            >
              <Clock size={12} />
              <span>Put aside (H)</span>
            </button>

            <button
              type="button"
              className={`v2-btn ${card.is_flagged ? 'v2-btn-flagged' : ''}`}
              aria-label="Flag card"
              aria-pressed={card.is_flagged}
              onClick={() => void performCardAction(card.id, 'flag')}
            >
              <Flag size={12} fill={card.is_flagged ? 'currentColor' : 'none'} />
              <span>Flag</span>
            </button>

            <button
              type="button"
              className="v2-btn"
              disabled={actionPending}
              onClick={() => void performCardAction(card.id, 'archive')}
            >
              <Archive size={12} />
              <span>Archive</span>
            </button>
          </>
        )}
      </div>

      {remindOpen && (
        <div className="v2-snooze-strip">
          <span className="v2-snooze-label">Put aside until:</span>
          <button
            type="button"
            className="v2-btn v2-btn-sm"
            onClick={() => {
              void performCardAction(card.id, 'remind_later', {
                remindAt: new Date(Date.now() + 3600_000).toISOString(),
              })
              setRemindOpen(false)
            }}
          >
            In 1 hour
          </button>
          <button
            type="button"
            className="v2-btn v2-btn-sm"
            onClick={() => {
              const tm = new Date()
              tm.setDate(tm.getDate() + 1)
              tm.setHours(9, 0, 0, 0)
              void performCardAction(card.id, 'remind_later', { remindAt: tm.toISOString() })
              setRemindOpen(false)
            }}
          >
            Tomorrow 09:00
          </button>
        </div>
      )}

      {/* Unified Scroll Body (keeps sticky top toolbar & bottom reply dock always visible even on 768px height) */}
      <div className="dc-body-scroll">
        {/* Card Header + 7-Axis Risk Chart (for Merge / Code Cards) */}
        <div className="dc-header-band">
        <div className="dc-header-main">
          <div className="dc-kicker-row">
            <span className={`dc-archetype-badge type-${vm.archetype}`}>{archetypeLabel}</span>
            <span className="dc-project-chip">{card.project_name ?? card.project_id}</span>
            {card.isolated_worktree && card.task_branch && (
              <span className="dc-branch-chip" title={`Isolated git worktree: ${card.worktree_path ?? card.task_branch}`}>
                <GitBranch size={10} />
                <span>
                  {card.task_branch}
                  {card.base_branch ? ` → ${card.base_branch}` : ''}
                </span>
              </span>
            )}
            <span className="dc-meta-time">{formatRelativeTime(card.updated_at)}</span>
          </div>

          <h2 className="v2-card-title">{header.title}</h2>

          <div className="v2-card-submeta">
            <span>
              {header.executor_model}
              {header.reviewer_model ? ` → Review: ${header.reviewer_model}` : ''}
            </span>
          </div>

          <div className="v2-badge-row">
            <span className={`v2-pill ${gates.kripke === 'true' ? 'v2-pill-ok' : 'v2-pill-danger'}`}>
              Kripke: {gates.kripke.toUpperCase()}
            </span>
            {gates.kripke === 'true' && (
              <span className="v2-pill v2-pill-ok">fails-on-base: VERIFIED</span>
            )}
            <span className={`v2-pill ${gates.danger_flags.length === 0 ? '' : 'v2-pill-danger'}`}>
              Matzinger: {gates.danger_flags.length}
            </span>
            {gates.danger_flags.map((flag) => (
              <span key={flag} className="v2-pill v2-pill-danger">
                <ShieldAlert size={11} />
                <span>{flag}</span>
              </span>
            ))}
            {locked && <span className="v2-pill v2-pill-warn">Anti-rubber-stamp lock active</span>}
          </div>
        </div>

        {vm.archetype === 'merge' && <RiskChart axes={vm.riskProfile} />}
        </div>

        {/* Tabs */}
        <div className="v2-tabs" role="tablist" aria-label="Card details">
        {tabs.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            aria-selected={detailTab === t.id}
            className={`v2-tab-btn ${detailTab === t.id ? 'active' : ''}`}
            onClick={() => setDetailTab(t.id)}
          >
            {t.label}
          </button>
        ))}
      </div>

      {/* Scrollable Stage */}
      <div className="dc-stage">
        {detailTab === 'summary' && (
          <div className="dc-story-stack" data-testid="v2-ten-second-box">
            {/* Persistent Follow-Up Resolution Banner */}
            {(resolution || card.status !== 'inbox') && (
              <div className={`dc-resolution-banner ${statusTone}`} role="status">
                <div className="dc-resolution-icon">
                  {resolution?.status === 'revising' ? (
                    <Loader2 size={14} />
                  ) : resolution?.status === 'conflict' ||
                      resolution?.status === 'error' ||
                      resolution?.status === 'discarded' ||
                      card.status === 'rejected' ? (
                    <AlertTriangle size={14} />
                  ) : resolution?.status === 'merged' || resolution?.status === 'approved' || card.status === 'approved' ? (
                    <CheckCircle2 size={14} />
                  ) : (
                    <Archive size={14} />
                  )}
                </div>
                <div className="dc-resolution-body">
                  <div className="dc-resolution-head">
                    <span className="dc-resolution-title">{statusTitle}</span>
                    {resolution?.commit_sha && (
                      <span className="dc-sha-chip">@ {resolution.commit_sha}</span>
                    )}
                    {resolution?.revert_sha && (
                      <span className="dc-sha-chip">revert @ {resolution.revert_sha}</span>
                    )}
                    {resolution?.at && (
                      <span className="dc-meta-time">{formatRelativeTime(resolution.at)}</span>
                    )}
                  </div>
                  <div className="dc-resolution-summary">
                    {resolution?.summary ?? `Card status: ${card.status}.`}
                  </div>
                  {resolution?.error && (
                    <div className="dc-resolution-error">{resolution.error}</div>
                  )}
                  <div className="dc-resolution-meta">
                    {resolution?.task_branch && (
                      <span>Branch: {resolution.task_branch}</span>
                    )}
                    {typeof resolution?.worktree_cleaned === 'boolean' && (
                      <span>
                        {resolution.worktree_cleaned ? 'Worktree cleaned' : 'Worktree preserved'}
                      </span>
                    )}
                    {resolution?.files_merged && resolution.files_merged.length > 0 && (
                      <span>{resolution.files_merged.length} file(s) merged</span>
                    )}
                  </div>
                </div>
              </div>
            )}

            {/* Hoisted Top Obligation Banner (Trackable Checkboxes + Direct Push-to-Action) */}
            {vm.story.obligations.length > 0 && (() => {
              const uncheckedIndices = vm.story.obligations
                .map((_, i) => i)
                .filter((i) => !checkedObligations.includes(i))
              const doneCount = vm.story.obligations.length - uncheckedIndices.length
              return (
                <div className="dc-obligation-banner" role="region" aria-label="Post-merge obligations">
                  <AlertTriangle size={14} className="dc-obligation-icon" />
                  <div className="dc-obligation-body">
                    <div className="dc-obligation-head">
                      <span className="dc-obligation-title">
                        {vm.archetype === 'merge' ? 'After merging, you need to…' : 'Needs you'} (
                        {doneCount}/{vm.story.obligations.length})
                      </span>
                      {uncheckedIndices.length > 1 && (
                        <button
                          type="button"
                          className="v2-btn v2-btn-xs v2-btn-primary"
                          disabled={isRevising || actionPending}
                          onClick={() =>
                            void performCardAction(card.id, 'run_obligation', {
                              indices: uncheckedIndices,
                            })
                          }
                        >
                          <Zap size={11} />
                          <span>Ask Helm to handle all ({uncheckedIndices.length})</span>
                        </button>
                      )}
                    </div>
                    <div className="dc-obligation-hint">
                      Check off items you handled manually, or click Ask Helm to run them.
                    </div>
                    {vm.story.obligations.map((ob, i) => {
                      const done = checkedObligations.includes(i)
                      return (
                        <div key={i} className={`dc-obligation-row ${done ? 'checked' : ''}`}>
                          <label
                            className={`dc-obligation-item dc-obligation-check ${done ? 'checked' : ''}`}
                            title="Mark done manually"
                          >
                            <input
                              type="checkbox"
                              checked={done}
                              onChange={() =>
                                void performCardAction(card.id, 'toggle_obligation', { index: i })
                              }
                            />
                            <span>{ob}</span>
                          </label>
                          {!done && (
                            <button
                              type="button"
                              className="v2-btn v2-btn-xs dc-obligation-run-btn"
                              disabled={isRevising || actionPending}
                              onClick={() =>
                                void performCardAction(card.id, 'run_obligation', { indices: [i] })
                              }
                            >
                              <span>Ask Helm</span>
                            </button>
                          )}
                        </div>
                      )
                    })}
                  </div>
                </div>
              )
            })()}

            {/* 1. Why */}
            <section className="dc-section">
              <div className="v2-eyebrow">WHY</div>
              <p className="dc-why-text">{vm.story.why}</p>
            </section>

            {/* 2. What Changed / Key Findings */}
            {(vm.story.what_changed.length > 0 || vm.changedFileStats.length > 0) && (
              <section className="dc-section">
                <div className="v2-eyebrow">
                  {vm.archetype === 'merge' ? 'WHAT CHANGED' : 'KEY FINDINGS'}
                </div>
                {vm.story.what_changed.length > 0 && (
                  <ul className="dc-bullets">
                    {vm.story.what_changed.map((b, i) => (
                      <li key={i}>{b}</li>
                    ))}
                  </ul>
                )}
                {vm.changedFileStats.length > 0 && (
                  <div className="dc-file-chips">
                    {vm.changedFileStats.map((st) => (
                      <button
                        key={st.path}
                        type="button"
                        className="dc-file-chip"
                        onClick={() => setDetailTab('diff')}
                        title="Open diff"
                      >
                        <FileCode2 size={11} />
                        <span className="truncate">{st.path.split('/').pop()}</span>
                        <span className="dc-stat-add">+{st.added}</span>
                        <span className="dc-stat-del">-{st.removed}</span>
                      </button>
                    ))}
                  </div>
                )}
              </section>
            )}

            {/* 3. Interactive Decision Choices (Trade-off framing) */}
            {vm.choices.length > 0 && (
              <section className="dc-section">
                <div className="v2-eyebrow">YOUR DECISION</div>
                <div className="dc-choices-grid">
                  {vm.choices.map((ch) => {
                    const selected = selectedChoiceId === ch.id
                    return (
                      <button
                        key={ch.id}
                        type="button"
                        className={`dc-choice-card ${selected ? 'selected' : ''}`}
                        onClick={() => setSelectedChoiceId(ch.id)}
                      >
                        <div className="dc-choice-top">
                          <span className="dc-choice-label">{ch.label}</span>
                          {ch.recommended && <span className="dc-choice-tag rec">Recommended</span>}
                          {ch.is_default && !ch.recommended && (
                            <span className="dc-choice-tag def">Default</span>
                          )}
                        </div>
                        <div className="dc-choice-summary">{ch.summary}</div>
                        <div className="dc-tradeoffs">
                          <div>
                            <strong className="dc-trade-ok">Gets:</strong> {ch.gets}
                          </div>
                          <div>
                            <strong className="dc-trade-warn">Gives up:</strong> {ch.gives_up}
                          </div>
                        </div>
                      </button>
                    )
                  })}
                  <button
                    type="button"
                    className="dc-choice-other"
                    onClick={() => replyInputRef.current?.focus()}
                  >
                    Something else… (reply in thread below)
                  </button>
                </div>
              </section>
            )}

            {/* 4. Visual Proof Thumbnails */}
            {vm.visualProof.length > 0 && (
              <section className="dc-section">
                <div className="v2-eyebrow">VISUAL PROOF</div>
                <div className="dc-visual-grid">
                  {vm.visualProof.map((vp) => (
                    <VisualProofThumb
                      key={vp.rel_path}
                      item={vp}
                      projectId={card.project_id}
                      worktreeId={card.worktree_id}
                      onOpen={(src, label) => setLightbox({ src, label })}
                    />
                  ))}
                </div>
              </section>
            )}

            {/* 5. Verification Proof & Explicit Gaps (Folded Disclosure) */}
            <section className="dc-section">
              <div className="v2-eyebrow">VERIFICATION PROOF</div>
              {vm.verificationRows.length > 0 ? (
                <div className="dc-check-list">
                  {vm.verificationRows.map((row, idx) => {
                    const isOpen = Boolean(expandedChecks[idx])
                    return (
                      <div key={idx} className="dc-check-item">
                        <button
                          type="button"
                          className="dc-check-row"
                          onClick={() =>
                            setExpandedChecks((prev) => ({ ...prev, [idx]: !prev[idx] }))
                          }
                        >
                          {row.passed ? (
                            <CheckCircle2 size={13} className="v2-ms-icon ok" />
                          ) : (
                            <AlertTriangle size={13} className="v2-ms-icon danger" />
                          )}
                          <span className="dc-check-label">{row.label}</span>
                          <span className="dc-check-summary truncate">{row.summary}</span>
                          {row.output_excerpt &&
                            (isOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />)}
                        </button>
                        {isOpen && row.output_excerpt && (
                          <pre className="dc-check-excerpt">{row.output_excerpt}</pre>
                        )}
                      </div>
                    )
                  })}
                </div>
              ) : (
                <div className="dc-proof-line">{box.proof}</div>
              )}

              {vm.story.not_checked.length > 0 && (
                <div className="dc-not-checked">
                  <span className="dc-nc-label">Not checked:</span>
                  <span>{vm.story.not_checked.join(' · ')}</span>
                </div>
              )}

              {silentList.length > 0 && (
                <div className="dc-fold">
                  <button
                    type="button"
                    className="dc-fold-btn"
                    onClick={() => setSilentOpen((v) => !v)}
                  >
                    {silentOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                    <span>Silent decisions ({silentList.length})</span>
                  </button>
                  {silentOpen && (
                    <ul className="dc-bullets dc-fold-body">
                      {silentList.map((s, i) => (
                        <li key={i}>{s}</li>
                      ))}
                    </ul>
                  )}
                </div>
              )}
            </section>

            {attachments.tournament_gems.length > 0 && (
              <section className="dc-section">
                <div className="v2-eyebrow">TOURNAMENT BOUNDARY GEMS</div>
                <ul className="dc-bullets">
                  {attachments.tournament_gems.map((g) => (
                    <li key={g}>{g}</li>
                  ))}
                </ul>
              </section>
            )}

            {card.replies.length > 0 && (
              <section className="dc-section">
                <div className="v2-eyebrow">THREAD</div>
                <div className="dc-thread-list">
                  {card.replies.map((r, i) => (
                    <div key={i} className="v2-reply-entry">
                      <strong>{r.from}:</strong> {r.text}
                    </div>
                  ))}
                </div>
              </section>
            )}
          </div>
        )}

        {detailTab === 'diff' && (
          diffLines.length === 0 ? (
            <div className="v2-empty-hint">No git diff attached to this card.</div>
          ) : (
            <div className="dc-diff-view">
              {diffLines.map((line, i) => {
                const cls = line.startsWith('@@')
                  ? 'hunk'
                  : line.startsWith('+++') || line.startsWith('---')
                    ? 'meta'
                    : line.startsWith('+')
                      ? 'add'
                      : line.startsWith('-')
                        ? 'del'
                        : 'ctx'
                return (
                  <div key={i} className={`dc-diff-line ${cls}`}>
                    {line || ' '}
                  </div>
                )
              })}
            </div>
          )
        )}

        {detailTab === 'milestones' && (
          <div className="dc-story-stack">
            {/* Infinitary Time-Lane Bar */}
            {vm.timeBreakdown.total_sec > 0 && (
              <section className="dc-section">
                <div className="dc-lane-head">
                  <span className="v2-eyebrow">TIME BREAKDOWN</span>
                  <span className="dc-meta-time">
                    Total {formatDurationCompact(vm.timeBreakdown.total_sec)}
                  </span>
                </div>
                <div className="dc-lane-bar" aria-label="Task time breakdown">
                  <div className="dc-lane-seg work" style={{ width: `${workPct}%` }} />
                  <div className="dc-lane-seg check" style={{ width: `${checkPct}%` }} />
                  <div className="dc-lane-seg wait" style={{ width: `${waitPct}%` }} />
                </div>
                <div className="dc-lane-legend">
                  <span>
                    <i className="dc-leg-dot work" /> Working {formatDurationCompact(vm.timeBreakdown.working_sec)}
                  </span>
                  <span>
                    <i className="dc-leg-dot check" /> Checks {formatDurationCompact(vm.timeBreakdown.checks_sec)}
                  </span>
                  <span>
                    <i className="dc-leg-dot wait" /> Waiting {formatDurationCompact(vm.timeBreakdown.waiting_sec)}
                  </span>
                </div>
              </section>
            )}

            <section className="dc-section">
              <div className="v2-eyebrow">
                COMPRESSED MILESTONES ({totalCalls} raw tool calls collapsed)
              </div>
              {milestones.length === 0 ? (
                <div className="v2-empty-hint">No milestones recorded yet.</div>
              ) : (
                milestones.map((m, idx) => {
                  const fmt = formatMilestone(m.phase, m.label)
                  return (
                    <div key={idx} className="v2-milestone">
                      <span className="v2-milestone-left">
                        {m.status === 'blocked' ? (
                          <AlertTriangle size={13} className="v2-ms-icon danger" />
                        ) : m.status === 'running' ? (
                          <Loader2 size={13} className="v2-ms-icon warn" />
                        ) : (
                          <CheckCircle2 size={13} className="v2-ms-icon ok" />
                        )}
                        <span>
                          <strong>{fmt.prefix}:</strong> {fmt.body}
                        </span>
                      </span>
                      <span
                        className={`v2-pill ${
                          m.status === 'ok'
                            ? 'v2-pill-ok'
                            : m.status === 'blocked'
                              ? 'v2-pill-danger'
                              : ''
                        }`}
                      >
                        {m.raw_tool_count} call(s)
                      </span>
                    </div>
                  )
                })
              )}
            </section>

            {/* Off-Card Raw Agent Log (Strictly Collapsed by Default) */}
            <div className="dc-fold">
              <button
                type="button"
                className="dc-fold-btn"
                onClick={() => setRawTraceOpen((v) => !v)}
              >
                {rawTraceOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                <span>Raw Agent Log (off-card forensic view)</span>
              </button>
              {rawTraceOpen && (
                <pre className="v2-diff-pre dc-raw-log">
                  {vm.rawLog || JSON.stringify(milestones, null, 2)}
                </pre>
              )}
            </div>
          </div>
        )}

        {detailTab === 'handoff' && (
          <div className="v2-panel-card v2-handoff-card">
            <div className="v2-panel-heading">
              <span>Living Handoff</span>
              <span className="v2-pill">v{card.living_handoff.version}</span>
            </div>
            <div>
              <strong>Workstream:</strong> {card.living_handoff.workstream_id}
            </div>
            <div>
              <strong>Goal:</strong> {card.living_handoff.goal}
            </div>
            <div>
              <strong>Completed:</strong> {card.living_handoff.completed.join(' · ') || 'none'}
            </div>
            <div>
              <strong>In progress:</strong> {card.living_handoff.in_progress.join(' · ') || 'none'}
            </div>
            <div>
              <strong>Blockers:</strong> {card.living_handoff.blockers.join(' · ') || 'none'}
            </div>
            <div>
              <strong>Next step:</strong> {card.living_handoff.next_step}
            </div>
          </div>
        )}

        {detailTab === 'second_opinion' && (
          <div className="v2-panel-card v2-handoff-card">
            {attachments.second_opinion ? (
              <>
                <div className="v2-panel-heading">
                  <span>{attachments.second_opinion.reviewer_model}</span>
                  <span className="v2-pill v2-pill-ok">
                    {attachments.second_opinion.verdict.toUpperCase()}
                  </span>
                </div>
                <div>Family: {attachments.second_opinion.reviewer_family}</div>
                <div>{attachments.second_opinion.note}</div>
              </>
            ) : (
              <div>
                No second opinion yet. Press [2] for an orthogonal cross-family critique.
              </div>
            )}
          </div>
        )}
        </div>
      </div>

      {/* Bottom Quick Reply Dock */}
      <div className="v2-reply-dock">
        <input
          ref={replyInputRef}
          type="text"
          className="v2-input v2-reply-input"
          placeholder="Anything to add? Reply to revise this card in place…"
          value={replyDraft}
          onChange={(e) => setReplyDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && (e.ctrlKey || e.metaKey || !e.shiftKey)) {
              submitReply()
            }
          }}
        />
        <div className="v2-reply-actions">
          <div className="v2-control-row">
            <button
              type="button"
              className="v2-btn v2-btn-primary v2-btn-sm"
              onClick={() => submitReply()}
            >
              <Send size={12} />
              <span>Send Reply (Ctrl+Enter)</span>
            </button>
            <button
              type="button"
              className="v2-btn v2-btn-sm"
              onClick={() =>
                void openSessionInLiveChat(
                  card.project_id,
                  card.worktree_id ?? null,
                  card.session_id ?? null,
                )
              }
              title="Open this card's exact Copilot worker session in Live Chat"
            >
              <TerminalSquare size={12} />
              <span>Live Chat</span>
            </button>
          </div>
          {isPilot && (
            <button
              type="button"
              className="v2-btn v2-btn-approve v2-btn-sm"
              disabled={locked}
              aria-disabled={locked}
              onClick={() => performCardAction(card.id, 'approve_as_precedent')}
            >
              <Zap size={12} />
              <span>Approve &amp; Run Batch</span>
            </button>
          )}
        </div>
      </div>

      {/* Visual Proof Lightbox */}
      {lightbox && (
        <div
          className="dc-lightbox-backdrop"
          onClick={() => setLightbox(null)}
          role="dialog"
          aria-modal="true"
          aria-label={lightbox.label}
        >
          <div className="dc-lightbox-card" onClick={(e) => e.stopPropagation()}>
            <div className="dc-lightbox-head">
              <span className="truncate">{lightbox.label}</span>
              <button
                type="button"
                className="v2-btn v2-btn-sm"
                onClick={() => setLightbox(null)}
                aria-label="Close preview"
              >
                <X size={13} />
              </button>
            </div>
            <img src={lightbox.src} alt={lightbox.label} className="dc-lightbox-img" />
          </div>
        </div>
      )}
    </section>
  )
}
