import { useEffect, useState } from 'react'
import {
  ArrowLeft,
  Check,
  ChevronDown,
  ChevronRight,
  Clock,
  ShieldAlert,
  Send,
  Star,
  TerminalSquare,
  X,
} from 'lucide-react'
import { isApproveBlocked, useV2Store } from '../../stores/v2Store'
import type { V2CardRecord, V2DetailTab } from '../../types/v2'

interface Props {
  card: V2CardRecord
  onMobileBack: () => void
}

const TABS: Array<{ id: V2DetailTab; label: string }> = [
  { id: 'summary', label: 'Summary & Preview' },
  { id: 'diff', label: 'Diff' },
  { id: 'milestones', label: 'Milestones' },
  { id: 'handoff', label: 'Living Handoff' },
  { id: 'second_opinion', label: '2nd Opinion' },
]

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
  const { ten_second_box: box, gates, header, compressed_milestones: milestones, attachments } = card.summary

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT')) {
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
      <div className="v2-card-header">
        <div className="v2-control-row" style={{ justifyContent: 'space-between' }}>
          <div className="v2-control-row">
            <button type="button" className="v2-btn v2-btn-sm v2-mobile-back" onClick={onMobileBack}>
              <ArrowLeft size={12} />
              <span>Back</span>
            </button>
            <span style={{ fontSize: 'var(--text-2xs)', color: 'var(--muted-foreground)' }}>
              {header.breadcrumb}
            </span>
          </div>
          <div className="v2-control-row">
            <button
              type="button"
              className="v2-btn v2-btn-sm"
              aria-label="Flag card"
              aria-pressed={card.is_flagged}
              onClick={() => performCardAction(card.id, 'flag')}
            >
              <Star size={12} fill={card.is_flagged ? 'currentColor' : 'none'} />
            </button>
            <button
              type="button"
              className="v2-btn v2-btn-sm"
              onClick={() => setRemindOpen((v) => !v)}
            >
              <Clock size={12} />
              <span>[H] Remind</span>
            </button>
          </div>
        </div>

        <h2 className="v2-card-title">{header.title}</h2>

        <div className="v2-badge-row">
          <span className={`v2-pill ${gates.kripke === 'true' ? 'v2-pill-ok' : 'v2-pill-danger'}`}>
            Kripke: {gates.kripke.toUpperCase()}
          </span>
          <span className="v2-pill">{header.executor_model}</span>
          {header.reviewer_model && <span className="v2-pill">Review: {header.reviewer_model}</span>}
          {gates.danger_flags.map((flag) => (
            <span key={flag} className="v2-pill v2-pill-danger">
              <ShieldAlert size={11} />
              <span>{flag}</span>
            </span>
          ))}
        </div>

        {remindOpen && (
          <div className="v2-control-row">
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
      </div>

      {/* Locked 4-Row 10-Second Decision Box */}
      <div className="v2-ten-sec-box" data-testid="v2-ten-second-box">
        <div className="v2-ts-label">Done</div>
        <div>{box.done}</div>
        <div className="v2-ts-label">Proof</div>
        <div>{box.proof}</div>
        <div className="v2-ts-label">Unproven</div>
        <div>{box.unproven.join(' · ')}</div>
        <div className="v2-ts-label">Silent decisions</div>
        <div>{box.silent_decisions.length > 0 ? box.silent_decisions.join(' · ') : 'none'}</div>
      </div>

      {/* Anti-Rubber-Stamp Action Bar */}
      <div className="v2-action-bar">
        <button
          type="button"
          className="v2-btn v2-btn-primary"
          disabled={locked}
          aria-disabled={locked}
          data-testid="v2-approve-btn"
          title={locked ? 'Locked: inspect Unproven / danger_flags or request [2] cross-family review first' : 'Approve [A]'}
          onClick={() => performCardAction(card.id, 'approve')}
        >
          <Check size={12} />
          <span>[A] Approve</span>
        </button>

        {isPilot && (
          <button
            type="button"
            className="v2-btn"
            disabled={locked}
            aria-disabled={locked}
            onClick={() => performCardAction(card.id, 'approve_as_precedent')}
          >
            <span>[P] Approve & Set Precedent</span>
          </button>
        )}

        <button
          type="button"
          className="v2-btn v2-btn-danger"
          onClick={() => performCardAction(card.id, 'reject')}
        >
          <X size={12} />
          <span>[R] Reject</span>
        </button>

        <button
          type="button"
          className="v2-btn"
          onClick={() => performCardAction(card.id, 'ask_second_model')}
        >
          <span>[2] Ask 2nd Model</span>
        </button>

        {locked && (
          <span className="v2-pill v2-pill-warn">Anti-rubber-stamp lock active</span>
        )}
      </div>

      {/* Tabs */}
      <div className="v2-tabs" role="tablist" aria-label="Card details">
        {TABS.map((t) => (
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
                style={{ width: '100%', minHeight: 260, border: 'var(--stroke-thin) solid var(--border)', borderRadius: 'var(--radius-md)' }}
              />
            ) : card.assistant_summary ? (
              <pre className="v2-diff-pre">{card.assistant_summary}</pre>
            ) : (
              <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)' }}>
                Structured card contract active. Raw AI markdown is intentionally suppressed here.
              </div>
            )}
            {attachments.tournament_gems.length > 0 && (
              <div className="v2-panel-card">
                <div className="v2-panel-heading">Tournament Boundary Gems</div>
                {attachments.tournament_gems.map((g) => (
                  <div key={g} style={{ fontSize: 'var(--text-xs)' }}>{g}</div>
                ))}
              </div>
            )}
            {card.replies.length > 0 && (
              <div className="v2-panel-card">
                <div className="v2-panel-heading">Thread Replies</div>
                {card.replies.map((r, i) => (
                  <div key={i} style={{ fontSize: 'var(--text-xs)' }}>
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
            {milestones.length === 0 ? (
              <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)' }}>No milestones yet.</div>
            ) : (
              milestones.map((m, idx) => (
                <div key={idx} className="v2-milestone">
                  <span>{m.label}</span>
                  <span className={`v2-pill ${m.status === 'ok' ? 'v2-pill-ok' : m.status === 'blocked' ? 'v2-pill-danger' : ''}`}>
                    {m.raw_tool_count} call(s) · {m.status}
                  </span>
                </div>
              ))
            )}
            <button
              type="button"
              className="v2-btn v2-btn-sm"
              onClick={() => setRawTraceOpen((v) => !v)}
            >
              {rawTraceOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
              <span>Raw Trace Drawer (default collapsed)</span>
            </button>
            {rawTraceOpen && (
              <pre className="v2-diff-pre">
                {JSON.stringify(milestones, null, 2)}
              </pre>
            )}
          </>
        )}

        {detailTab === 'handoff' && (
          <div className="v2-panel-card" style={{ fontSize: 'var(--text-xs)' }}>
            <div className="v2-panel-heading">
              <span>Living Handoff</span>
              <span className="v2-pill">v{card.living_handoff.version}</span>
            </div>
            <div><strong>Workstream:</strong> {card.living_handoff.workstream_id}</div>
            <div><strong>Goal:</strong> {card.living_handoff.goal}</div>
            <div><strong>Completed:</strong> {card.living_handoff.completed.join(' · ') || 'none'}</div>
            <div><strong>In progress:</strong> {card.living_handoff.in_progress.join(' · ') || 'none'}</div>
            <div><strong>Blockers:</strong> {card.living_handoff.blockers.join(' · ') || 'none'}</div>
            <div><strong>Next step:</strong> {card.living_handoff.next_step}</div>
          </div>
        )}

        {detailTab === 'second_opinion' && (
          <div className="v2-panel-card" style={{ fontSize: 'var(--text-xs)' }}>
            {attachments.second_opinion ? (
              <>
                <div className="v2-panel-heading">
                  <span>{attachments.second_opinion.reviewer_model}</span>
                  <span className="v2-pill v2-pill-ok">{attachments.second_opinion.verdict.toUpperCase()}</span>
                </div>
                <div>Family: {attachments.second_opinion.reviewer_family}</div>
                <div>{attachments.second_opinion.note}</div>
              </>
            ) : (
              <div>No second opinion yet. Press [2] Ask 2nd Model for an orthogonal cross-family critique.</div>
            )}
          </div>
        )}
      </div>

      {/* Bottom Quick Reply & Live Chat Escape Hatch */}
      <div className="v2-reply-bar">
        <button
          type="button"
          className="v2-btn v2-btn-sm"
          onClick={() => void openSessionInLiveChat(card.project_id, card.worktree_id ?? null, card.session_id ?? null)}
          title="Open this card's exact Copilot worker session in Live Chat"
        >
          <TerminalSquare size={12} />
          <span>Live Chat</span>
        </button>
        <input
          type="text"
          className="v2-input"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="Reply to First Mate (or 'apply this precedent to remaining 9')…"
          value={replyDraft}
          onChange={(e) => setReplyDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') submitReply()
          }}
        />
        <button type="button" className="v2-btn v2-btn-primary v2-btn-sm" onClick={submitReply}>
          <Send size={12} />
          <span>Send</span>
        </button>
      </div>
    </section>
  )
}
