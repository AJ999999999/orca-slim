import { useEffect, useState } from 'react'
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
  Flag,
  Loader2,
  Send,
  ShieldAlert,
  Star,
  TerminalSquare,
  X,
  Zap,
} from 'lucide-react'
import { isApproveBlocked, useV2Store } from '../../stores/v2Store'
import type { V2CardRecord, V2DetailTab } from '../../types/v2'
import { countDiffLines, formatMilestone, formatRelativeTime } from './v2Utils'

interface Props {
  card: V2CardRecord
  onMobileBack: () => void
}

export function ProofCardView({ card, onMobileBack }: Props) {
  const detailTab = useV2Store((s) => s.detailTab)
  const setDetailTab = useV2Store((s) => s.setDetailTab)
  const performCardAction = useV2Store((s) => s.performCardAction)
  const replyToCard = useV2Store((s) => s.replyToCard)
  const openSessionInLiveChat = useV2Store((s) => s.openSessionInLiveChat)

  const [replyDraft, setReplyDraft] = useState('')
  const [rawTraceOpen, setRawTraceOpen] = useState(false)
  const [remindOpen, setRemindOpen] = useState(false)

  const locked = isApproveBlocked(card)
  const isPilot = card.card_type === 'pilot_review'
  const { ten_second_box: box, gates, header, compressed_milestones: milestones, attachments } =
    card.summary

  const diffCounts = countDiffLines(card.diff_preview)
  const totalCalls = milestones.reduce((acc, m) => acc + m.raw_tool_count, 0)

  const tabs: Array<{ id: V2DetailTab; label: string }> = [
    { id: 'summary', label: 'Decision Card' },
    { id: 'diff', label: `Diff (-${diffCounts.removed}/+${diffCounts.added})` },
    { id: 'milestones', label: `Milestones (${totalCalls})` },
    { id: 'handoff', label: `Handoff (v${card.living_handoff.version})` },
    { id: 'second_opinion', label: '2nd Opinion' },
  ]

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null
      if (
        target &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT')
      ) {
        return
      }
      if (e.ctrlKey || e.metaKey || e.altKey) return
      const key = e.key.toLowerCase()
      if (key === 'a') {
        if (!locked) {
          e.preventDefault()
          performCardAction(card.id, 'approve')
        }
      } else if (key === 'p' && isPilot) {
        if (!locked) {
          e.preventDefault()
          performCardAction(card.id, 'approve_as_precedent')
        }
      } else if (key === 'r') {
        e.preventDefault()
        performCardAction(card.id, 'reject')
      } else if (key === '2') {
        e.preventDefault()
        performCardAction(card.id, 'ask_second_model')
      } else if (key === 'h') {
        e.preventDefault()
        setRemindOpen((v) => !v)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [card.id, isPilot, locked, performCardAction])

  const submitReply = () => {
    if (!replyDraft.trim()) return
    replyToCard(card.id, replyDraft)
    setReplyDraft('')
  }

  return (
    <section className="v2-mb-detail" data-testid="v2-proof-card">
      {/* Top Sticky Semantic Action Toolbar */}
      <div className="v2-detail-toolbar">
        <button type="button" className="v2-btn v2-btn-sm v2-mobile-back" onClick={onMobileBack}>
          <ArrowLeft size={12} />
          <span>Back</span>
        </button>

        <button
          type="button"
          className="v2-btn v2-btn-approve"
          disabled={locked}
          aria-disabled={locked}
          data-testid="v2-approve-btn"
          title={
            locked
              ? 'Locked: inspect Unproven / danger_flags or request [2] cross-family review first'
              : 'Approve [A]'
          }
          onClick={() => performCardAction(card.id, 'approve')}
        >
          <Check size={13} />
          <span>Approve (A)</span>
        </button>

        {isPilot && (
          <button
            type="button"
            className="v2-btn v2-btn-precedent"
            disabled={locked}
            aria-disabled={locked}
            onClick={() => performCardAction(card.id, 'approve_as_precedent')}
          >
            <Star size={12} />
            <span>Set as Precedent (P)</span>
          </button>
        )}

        <button
          type="button"
          className="v2-btn v2-btn-danger"
          onClick={() => performCardAction(card.id, 'reject')}
        >
          <X size={13} />
          <span>Reject (R)</span>
        </button>

        <button
          type="button"
          className="v2-btn v2-btn-purple"
          onClick={() => performCardAction(card.id, 'ask_second_model')}
        >
          <ArrowUpRight size={13} />
          <span>Ask 2nd Model (2)</span>
        </button>

        <button
          type="button"
          className="v2-btn"
          onClick={() => setRemindOpen((v) => !v)}
        >
          <Clock size={12} />
          <span>Remind (H)</span>
        </button>

        <button
          type="button"
          className={`v2-btn ${card.is_flagged ? 'v2-btn-flagged' : ''}`}
          aria-label="Flag card"
          aria-pressed={card.is_flagged}
          onClick={() => performCardAction(card.id, 'flag')}
        >
          <Flag size={12} fill={card.is_flagged ? 'currentColor' : 'none'} />
          <span>Flag</span>
        </button>

        <button
          type="button"
          className="v2-btn"
          onClick={() => performCardAction(card.id, 'archive')}
        >
          <Archive size={12} />
          <span>Archive</span>
        </button>
      </div>

      {remindOpen && (
        <div className="v2-snooze-strip">
          <span className="v2-snooze-label">Snooze reminder:</span>
          <button
            type="button"
            className="v2-btn v2-btn-sm"
            onClick={() => {
              performCardAction(card.id, 'remind_later', new Date(Date.now() + 3600_000).toISOString())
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
              performCardAction(card.id, 'remind_later', tm.toISOString())
              setRemindOpen(false)
            }}
          >
            Tomorrow 09:00
          </button>
        </div>
      )}

      {/* Header & Gate Badges */}
      <div className="v2-card-header">
        <h2 className="v2-card-title">{header.title}</h2>
        <div className="v2-card-submeta">
          <span>{header.breadcrumb}</span>
          <span>
            Executor: {header.executor_model}
            {header.reviewer_model ? ` · Reviewer: ${header.reviewer_model}` : ''}
            {card.updated_at ? ` · ${formatRelativeTime(card.updated_at)}` : ''}
          </span>
        </div>

        <div className="v2-badge-row">
          <span className={`v2-pill ${gates.kripke === 'true' ? 'v2-pill-ok' : 'v2-pill-danger'}`}>
            Kripke: {gates.kripke.toUpperCase()}
          </span>
          {gates.kripke === 'true' && (
            <span className="v2-pill v2-pill-ok">fails-on-base: VERIFIED ✓</span>
          )}
          <span className={`v2-pill ${gates.danger_flags.length === 0 ? '' : 'v2-pill-danger'}`}>
            Matzinger: {gates.danger_flags.length} Alert{gates.danger_flags.length === 1 ? '' : 's'}
          </span>
          {gates.danger_flags.map((flag) => (
            <span key={flag} className="v2-pill v2-pill-danger">
              <ShieldAlert size={11} />
              <span>{flag}</span>
            </span>
          ))}
          {locked && (
            <span className="v2-pill v2-pill-warn">Anti-rubber-stamp lock active</span>
          )}
        </div>
      </div>

      {/* 10-Second Decision Card (2x2 grid) */}
      <div className="v2-ten-sec-card" data-testid="v2-ten-second-box">
        <div className="v2-eyebrow">10-SECOND DECISION CARD</div>
        <div className="v2-ten-sec-grid">
          <div className="v2-ts-cell">
            <div className="v2-ts-kicker">DONE</div>
            <div className="v2-ts-value">{box.done}</div>
          </div>
          <div className="v2-ts-cell">
            <div className="v2-ts-kicker">PROOF</div>
            <div className="v2-ts-value">{box.proof}</div>
          </div>
          <div className="v2-ts-cell">
            <div className="v2-ts-kicker">UNPROVEN</div>
            <div className="v2-ts-value">{box.unproven.join(' · ')}</div>
          </div>
          <div className="v2-ts-cell">
            <div className="v2-ts-kicker">SILENT DECISIONS</div>
            <div className="v2-ts-value">
              {box.silent_decisions.length > 0 ? box.silent_decisions.join(' · ') : 'none'}
            </div>
          </div>
        </div>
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

      <div className="v2-detail-scroll">
        {detailTab === 'summary' && (
          <>
            {card.review_html ? (
              <iframe
                title="Review pack preview"
                sandbox="allow-scripts"
                srcDoc={card.review_html}
                className="v2-review-iframe"
              />
            ) : card.assistant_summary ? (
              <pre className="v2-diff-pre">{card.assistant_summary}</pre>
            ) : (
              <div className="v2-milestone-block">
                <div className="v2-milestone-head">
                  Compressed Milestones ({totalCalls} raw tool calls collapsed)
                </div>
                {milestones.length === 0 ? (
                  <div className="v2-empty-hint">
                    Structured card contract active. Raw AI markdown is intentionally suppressed here.
                  </div>
                ) : (
                  milestones.map((m, idx) => {
                    const fmt = formatMilestone(m.phase, m.label)
                    return (
                      <div key={idx} className="v2-milestone-line">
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
                      </div>
                    )
                  })
                )}
              </div>
            )}

            {attachments.tournament_gems.length > 0 && (
              <div className="v2-panel-card">
                <div className="v2-panel-heading">Tournament Boundary Gems</div>
                {attachments.tournament_gems.map((g) => (
                  <div key={g} className="v2-empty-hint">
                    {g}
                  </div>
                ))}
              </div>
            )}

            {card.replies.length > 0 && (
              <div className="v2-panel-card">
                <div className="v2-panel-heading">Thread Replies</div>
                {card.replies.map((r, i) => (
                  <div key={i} className="v2-reply-entry">
                    <strong>{r.from}:</strong> {r.text}
                  </div>
                ))}
              </div>
            )}
          </>
        )}

        {detailTab === 'diff' && (
          <pre className="v2-diff-pre">{card.diff_preview || 'No diff attached.'}</pre>
        )}

        {detailTab === 'milestones' && (
          <>
            <div className="v2-milestone-head">
              Compressed Milestones ({totalCalls} raw tool calls collapsed)
            </div>
            {milestones.length === 0 ? (
              <div className="v2-empty-hint">No milestones yet.</div>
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
                        m.status === 'ok' ? 'v2-pill-ok' : m.status === 'blocked' ? 'v2-pill-danger' : ''
                      }`}
                    >
                      {m.raw_tool_count} call(s)
                    </span>
                  </div>
                )
              })
            )}
            <button
              type="button"
              className="v2-btn v2-btn-sm v2-trace-toggle"
              onClick={() => setRawTraceOpen((v) => !v)}
            >
              {rawTraceOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
              <span>Raw Trace Drawer (default collapsed)</span>
            </button>
            {rawTraceOpen && (
              <pre className="v2-diff-pre">{JSON.stringify(milestones, null, 2)}</pre>
            )}
          </>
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
                No second opinion yet. Press [2] Ask 2nd Model for an orthogonal cross-family critique.
              </div>
            )}
          </div>
        )}
      </div>

      {/* Bottom Quick Reply Dock */}
      <div className="v2-reply-dock">
        <div className="v2-reply-label">
          Reply to First Mate (e.g. &ldquo;Approve and let #2–#10 auto-approve based on this sample…&rdquo;):
        </div>
        <input
          type="text"
          className="v2-input v2-reply-input"
          placeholder="Reply to First Mate or type prompt…"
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
              onClick={submitReply}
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
    </section>
  )
}
