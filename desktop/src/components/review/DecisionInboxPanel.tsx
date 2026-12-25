import { useCallback, useEffect, useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Inbox,
  Loader2,
  RefreshCw,
  SkipForward,
  Sparkles,
  XCircle,
} from 'lucide-react'
import { workItemEscapeHatch } from '../../rpc'
import { useAcpModalStore } from '../../stores/acpModalStore'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { SANGUO_ASSETS } from '../workbench/sanguoAssets'
import { useReviewInboxStore } from '../../stores/reviewInboxStore'
import type {
  ReviewDecision,
  ReviewHostAction,
  ReviewVerdict,
} from '../../types/workbench'
import { ReviewPackFrame } from './ReviewPackFrame'

function isEditableTarget(el: EventTarget | null): boolean {
  if (!(el instanceof Element)) return false
  return Boolean(el.closest('input, textarea, select, [contenteditable], .cm-editor'))
}

export function DecisionInboxPanel() {
  const {
    gates,
    activeGateId,
    activeGate,
    activeWorkItem,
    packHtml,
    existingVerdict,
    loadingList,
    loadingPack,
    submitting,
    daemonUnavailable,
    packUnavailableReason,
    error,
    batchEligible,
    batchSkippedCount,
    batchApproving,
    clearError,
    refresh,
    batchApproveGreen,
    selectGate,
    selectRelativeGate,
    submitVerdict,
  } = useReviewInboxStore(
    useShallow((s) => ({
      gates: s.gates,
      activeGateId: s.activeGateId,
      activeGate: s.activeGate,
      activeWorkItem: s.activeWorkItem,
      packHtml: s.packHtml,
      existingVerdict: s.existingVerdict,
      loadingList: s.loadingList,
      loadingPack: s.loadingPack,
      submitting: s.submitting,
      daemonUnavailable: s.daemonUnavailable,
      packUnavailableReason: s.packUnavailableReason,
      error: s.error,
      batchEligible: s.batchEligible,
      batchSkippedCount: s.batchSkippedCount,
      batchApproving: s.batchApproving,
      clearError: s.clearError,
      refresh: s.refresh,
      batchApproveGreen: s.batchApproveGreen,
      selectGate: s.selectGate,
      selectRelativeGate: s.selectRelativeGate,
      submitVerdict: s.submitVerdict,
    })),
  )

  const theme = useLayoutStore((s) => s.theme)
  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const triageTab = useLayoutStore((s) => s.triageTab)
  const toggleSidebar = useLayoutStore((s) => s.toggleSidebar)
  const setCommandPaletteOpen = useLayoutStore((s) => s.setCommandPaletteOpen)
  const commandPaletteOpen = useLayoutStore((s) => s.commandPaletteOpen)
  const settingsOpen = useLayoutStore((s) => s.settingsOpen)
  const requestConfirm = useLayoutStore((s) => s.requestConfirm)

  const promptQueueLen = useAcpModalStore((s) => s.promptQueue.length)
  const handoffModalOpen = useAcpModalStore((s) => s.handoffModalOpen)

  const [viewMode, setViewMode] = useState<'pack' | 'summary'>('pack')
  const [noteOpen, setNoteOpen] = useState(false)
  const [note, setNote] = useState('')
  const [selectedOptionId, setSelectedOptionId] = useState<string | undefined>(undefined)
  const [saveAsGolden, setSaveAsGolden] = useState(false)

  const activeSummary = gates.find((g) => g.id === activeGateId) ?? null
  const isInboxActive = activeWorkspace === 'triage' && triageTab === 'gates'
  const hasModalOpen = commandPaletteOpen || settingsOpen || handoffModalOpen || promptQueueLen > 0

  useEffect(() => {
    void refresh()
  }, [refresh])

  useEffect(() => {
    setNote(existingVerdict?.note ?? '')
    setSelectedOptionId(
      existingVerdict?.selectedOptionId ??
        activeGate?.options.find((o) => o.recommended)?.id ??
        activeGate?.options[0]?.id,
    )
    setSaveAsGolden(Boolean(existingVerdict?.saveAsGolden))
    setNoteOpen(false)
    setViewMode(packHtml ? 'pack' : 'summary')
  }, [activeGateId, activeGate, existingVerdict, packHtml])

  const hasFrictionBanner = Boolean(
    activeGate &&
      (activeGate.summary.likely_failure_point || activeGate.summary.strongest_counter_argument),
  )
  const isCircuitBreaker = Boolean(
    activeGate &&
      (activeGate.id.endsWith('-circuit') ||
        activeGate.options.some((opt) => opt.id === 'escape_hatch')),
  )
  const approveBlockedOnBreaker = isCircuitBreaker && selectedOptionId !== 'override'

  const handleNativeVerdict = useCallback(
    async (decision: ReviewDecision) => {
      if (submitting || loadingPack || !activeSummary || !activeGate) return
      if (
        (decision === 'approve' || decision === 'approve_with_note') &&
        approveBlockedOnBreaker
      ) {
        return
      }
      const trimmed = note.trim()
      const ok = await submitVerdict({
        decision,
        selectedOptionId,
        note: trimmed || undefined,
        pinnedComments: existingVerdict?.pinnedComments ?? [],
        saveAsGolden,
      })
      if (ok) void useAmbientStore.getState().refreshLightCounts()
    },
    [
      submitting,
      loadingPack,
      activeSummary,
      activeGate,
      approveBlockedOnBreaker,
      note,
      submitVerdict,
      selectedOptionId,
      existingVerdict,
      saveAsGolden,
    ],
  )

  const handleIframeAction = (action: ReviewHostAction) => {
    if (action === 'next') void selectRelativeGate(1)
    else if (action === 'prev') void selectRelativeGate(-1)
    else if (action === 'palette') setCommandPaletteOpen(true)
    else if (action === 'toggle_sidebar') toggleSidebar()
  }

  const handleIframeVerdict = useCallback(
    async (v: ReviewVerdict) => {
      if (submitting || loadingPack || !activeSummary || !activeGate) return
      // Untrusted review.html iframe postMessage can never bypass host friction/circuit-breaker checks.
      if (
        (v.decision === 'approve' || v.decision === 'approve_with_note') &&
        (hasFrictionBanner || isCircuitBreaker || approveBlockedOnBreaker)
      ) {
        if (v.note) {
          setNote(v.note)
          setNoteOpen(true)
        }
        if (v.selectedOptionId) {
          setSelectedOptionId(v.selectedOptionId)
        }
        return
      }
      const ok = await submitVerdict(v)
      if (ok) void useAmbientStore.getState().refreshLightCounts()
    },
    [
      submitting,
      loadingPack,
      activeSummary,
      activeGate,
      hasFrictionBanner,
      isCircuitBreaker,
      approveBlockedOnBreaker,
      submitVerdict,
    ],
  )

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!isInboxActive || hasModalOpen) return
      if (e.ctrlKey || e.metaKey || e.altKey) return
      if (isEditableTarget(e.target) || isEditableTarget(document.activeElement)) return
      if (!activeSummary) return

      const key = e.key.toLowerCase()
      if (key === 'j') {
        e.preventDefault()
        void selectRelativeGate(1)
      } else if (key === 'k') {
        e.preventDefault()
        void selectRelativeGate(-1)
      } else if (e.key === ' ') {
        if (packHtml) {
          e.preventDefault()
          setViewMode((v) => (v === 'pack' ? 'summary' : 'pack'))
        }
      } else if (key === 'a') {
        e.preventDefault()
        // Never allow single-keystroke Approve while pack is loading or when friction/circuit-breaker requires explicit confirmation.
        if (loadingPack || !activeGate || hasFrictionBanner || isCircuitBreaker) return
        void handleNativeVerdict('approve')
      } else if (key === 'r') {
        e.preventDefault()
        void handleNativeVerdict('request_changes')
      } else if (key === 's') {
        e.preventDefault()
        void handleNativeVerdict('skip')
      }
    }

    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [
    isInboxActive,
    hasModalOpen,
    activeSummary,
    activeGate,
    loadingPack,
    hasFrictionBanner,
    isCircuitBreaker,
    packHtml,
    selectRelativeGate,
    handleNativeVerdict,
  ])

  return (
    <div className="inbox-panel" data-testid="decision-inbox-panel">
      <div className="inbox-toolbar">
        <div className="row-tight">
          <Inbox size={14} className="muted-icon" />
          <span className="inbox-toolbar-title">Decision Inbox</span>
          <span className="badge badge-muted mono">{gates.length}</span>
        </div>
        <div className="row-tight">
          {batchEligible.length > 0 && (
            <button
              type="button"
              className="primary"
              data-testid="batch-approve-green-btn"
              disabled={batchApproving || submitting}
              title="Approve all verified, zero-risk Tier B/C gates (Tier A, circuit breakers, and risk-flagged gates are excluded)"
              onClick={() => {
                const ids = batchEligible.map((g) => g.gate_id)
                const previewList = batchEligible
                  .slice(0, 5)
                  .map((g) => `• [Tier ${g.app_tier}] ${g.app_id}: ${g.title}`)
                  .join('\n')
                const more =
                  batchEligible.length > 5 ? `\n…and ${batchEligible.length - 5} more` : ''
                const excludedNote =
                  batchSkippedCount > 0
                    ? `\n\n${batchSkippedCount} gate(s) excluded (Tier A, circuit breaker, unverified eval, or critic/risk warning).`
                    : ''
                requestConfirm({
                  title: `Batch-approve ${batchEligible.length} Tier B/C green gate${batchEligible.length === 1 ? '' : 's'}?`,
                  description: `${previewList}${more}${excludedNote}`,
                  confirmLabel: `Approve ${batchEligible.length} green`,
                  onConfirm: async () => {
                    await batchApproveGreen(ids)
                    void useAmbientStore.getState().refreshLightCounts()
                  },
                })
              }}
            >
              {batchApproving ? <Loader2 size={12} className="spin" /> : <Check size={12} />}
              <span>
                Approve {batchEligible.length} Tier B/C green
              </span>
            </button>
          )}
          {activeSummary && packHtml && (
            <div className="inbox-mode-switch" role="group" aria-label="View mode">
              <button
                type="button"
                className={`pill-btn ${viewMode === 'pack' ? 'active' : ''}`}
                onClick={() => setViewMode('pack')}
              >
                Pack
              </button>
              <button
                type="button"
                className={`pill-btn ${viewMode === 'summary' ? 'active' : ''}`}
                onClick={() => setViewMode('summary')}
              >
                Summary
              </button>
            </div>
          )}
          <button
            type="button"
            className="icon-btn"
            onClick={() => void refresh()}
            disabled={loadingList}
            title="Refresh Decision Inbox"
            aria-label="Refresh decision inbox"
          >
            <RefreshCw size={13} className={loadingList ? 'spin' : ''} />
          </button>
        </div>
      </div>

      {error && (
        <div className="error-banner compact">
          <span>{error}</span>
          <button type="button" className="icon-btn" onClick={clearError} aria-label="Dismiss error">
            <XCircle size={12} />
          </button>
        </div>
      )}

      {daemonUnavailable ? (
        <div className="inbox-empty-state">
          <Inbox size={20} className="muted-icon" />
          <div className="inbox-empty-title">Review daemon endpoint not active</div>
          <div className="muted-xs">
            Decision gates will appear here once the daemon exposes <code>review.list</code>.
          </div>
          <button type="button" className="secondary" onClick={() => void refresh()}>
            Retry
          </button>
        </div>
      ) : gates.length === 0 && !loadingList ? (
        <div className="inbox-empty-state">
          <CheckCircle2 size={20} className="muted-icon" />
          <div className="inbox-empty-title">Inbox clear</div>
          <div className="muted-xs">No pending Decision Gates require review right now.</div>
        </div>
      ) : (
        <div className="inbox-body expanded">
          <div className="inbox-queue" role="listbox" aria-label="Pending decision gates">
            {gates.map((gate) => {
              const selected = gate.id === activeGateId
              return (
                <button
                  key={gate.id}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  className={`inbox-gate-row ${selected ? 'active' : ''}`}
                  onClick={() => void selectGate(gate.id)}
                >
                  <div className="inbox-gate-headline">{gate.title}</div>
                  <div className="inbox-gate-meta">
                    <span className="badge badge-accent mono">{gate.app_id}</span>
                    <span className="badge badge-muted mono">{gate.owner_bot}</span>
                    <span className="badge badge-muted">{gate.state}</span>
                    {gate.has_verdict && (
                      <span className="badge badge-green">{gate.decision || 'decided'}</span>
                    )}
                  </div>
                </button>
              )
            })}
          </div>

          <div className="inbox-detail">
            {!activeSummary ? (
              <div className="inbox-empty-state">
                <div className="muted-xs">Select a Decision Gate to review.</div>
              </div>
            ) : loadingPack ? (
              <div className="inbox-empty-state">
                <Loader2 size={16} className="spin" />
                <span className="muted-xs">Loading review pack…</span>
              </div>
            ) : (
              <>
                {viewMode === 'pack' && packHtml ? (
                  <div className="inbox-pack-stage">
                    <ReviewPackFrame
                      gateId={activeSummary.id}
                      packHtml={packHtml}
                      theme={theme}
                      existingVerdict={existingVerdict}
                      onVerdict={(v: ReviewVerdict) => void handleIframeVerdict(v)}
                      onAction={handleIframeAction}
                    />
                  </div>
                ) : (
                  <div className="inbox-summary-stage">
                    <div className="inbox-summary-header">
                      <div className="inbox-summary-title">
                        {activeGate?.summary.headline || activeSummary.title}
                      </div>
                      <div className="inbox-gate-meta">
                        <span className="badge badge-accent mono">{activeSummary.app_id}</span>
                        <span className="badge badge-muted mono">{activeSummary.owner_bot}</span>
                        <span className="badge badge-muted">{activeSummary.state}</span>
                        {activeWorkItem && (
                          <span className="badge badge-muted">{activeWorkItem.app_kind}</span>
                        )}
                        {(() => {
                          const cm =
                            activeWorkItem?.payload &&
                            typeof activeWorkItem.payload === 'object'
                              ? (activeWorkItem.payload as Record<string, unknown>).critic_mode
                              : null
                          if (cm === 'fastpath_verified') {
                            return (
                              <span
                                className="badge badge-green mono"
                                title="Small Tier B/C verified diff — deterministic checks passed; LLM Critic skipped"
                              >
                                Fastpath · Verified
                              </span>
                            )
                          }
                          if (cm === 'light_critic') {
                            return <span className="badge badge-muted mono">Light Critic</span>
                          }
                          if (cm === 'strong_critic') {
                            return <span className="badge badge-accent mono">Strong Critic</span>
                          }
                          return null
                        })()}
                        {activeWorkItem && (activeWorkItem as { lane?: string }).lane === 'ops' && (
                          <span className="badge badge-amber">OPS / HOTFIX</span>
                        )}
                        {activeWorkItem && (activeWorkItem as { wave_id?: string }).wave_id && (
                          <span className="badge badge-accent mono">
                            {(activeWorkItem as { wave_id?: string }).wave_id}
                            {(activeWorkItem as { track?: string }).track
                              ? `:${(activeWorkItem as { track?: string }).track}`
                              : ''}
                          </span>
                        )}
                        {activeSummary && (
                          <button
                            type="button"
                            className="pill-btn"
                            disabled={submitting}
                            title="Re-queue with zero historical memory (Anti-OAS probe)"
                            onClick={() =>
                              void submitVerdict({
                                decision: 'request_changes',
                                selectedOptionId,
                                note: '[amnesic_rerun] Re-derive from raw primary evidence without old memory.',
                                pinnedComments: existingVerdict?.pinnedComments ?? [],
                                saveAsGolden,
                              })
                            }
                          >
                            Amnesic Re-run
                          </button>
                        )}
                      </div>
                    </div>

                    <div className="inbox-blocks">
                      {packUnavailableReason && (
                        <section className="inbox-block inbox-block-counter">
                          <div className="inbox-block-label">
                            <AlertTriangle size={12} /> Interactive Pack Unavailable
                          </div>
                          <div className="inbox-block-body muted-xs">{packUnavailableReason}</div>
                        </section>
                      )}

                      {activeGate ? (
                        <>
                          <section className="inbox-block">
                            <div className="inbox-block-label">Recommendation</div>
                            <div className="inbox-block-body">{activeGate.summary.recommendation}</div>
                          </section>

                          <section className="inbox-block">
                            <div className="inbox-block-label">Rationale</div>
                            <div className="inbox-block-body">{activeGate.summary.rationale}</div>
                          </section>

                          {activeGate.options.length > 0 && (
                            <section className="inbox-block">
                              <div className="inbox-block-label">Options</div>
                              <div className="scorecard-list">
                                {activeGate.options.map((opt) => (
                                  <label key={opt.id} className="checkbox-label">
                                    <input
                                      type="radio"
                                      name={`gate-opt-${activeGate.id}`}
                                      checked={selectedOptionId === opt.id}
                                      onChange={() => setSelectedOptionId(opt.id)}
                                    />
                                    <span>
                                      <strong>{opt.label}</strong>
                                      {opt.recommended && (
                                        <span className="badge badge-green" style={{ marginLeft: 6 }}>
                                          recommended
                                        </span>
                                      )}
                                      {opt.description ? ` — ${opt.description}` : ''}
                                    </span>
                                  </label>
                                ))}
                              </div>
                            </section>
                          )}

                          <section className="inbox-block">
                            <div className="inbox-block-label">Evidence</div>
                            {activeGate.evidence.length === 0 ? (
                              <div className="muted-xs">No evidence items attached.</div>
                            ) : (
                              <ul className="inbox-block-list">
                                {activeGate.evidence.map((ev) => (
                                  <li key={ev.id}>
                                    <span className="badge badge-muted">{ev.kind}</span> {ev.title}
                                    {ev.path ? <span className="mono muted-xs"> ({ev.path})</span> : null}
                                  </li>
                                ))}
                              </ul>
                            )}
                          </section>

                          {activeGate.summary.risks.length > 0 && (
                            <section className="inbox-block inbox-block-counter">
                              <div className="inbox-block-label">
                                <AlertTriangle size={12} /> Risks
                              </div>
                              <ul className="inbox-block-list">
                                {activeGate.summary.risks.map((risk, i) => (
                                  <li key={i}>{risk}</li>
                                ))}
                              </ul>
                            </section>
                          )}
                        </>
                      ) : (
                        <section className="inbox-block">
                          <div className="inbox-block-label">Gate Summary</div>
                          <div className="inbox-block-body">{activeSummary.title}</div>
                        </section>
                      )}
                    </div>
                  </div>
                )}

                <div className="inbox-verdict-bar">
                  {activeGate &&
                    (activeGate.summary.likely_failure_point ||
                      activeGate.summary.strongest_counter_argument) && (
                      <div className="gov-risk" data-testid="approve-friction-banner">
                        <strong>30s Approve Check</strong>
                        {activeGate.summary.likely_failure_point && (
                          <span>
                            {' '}— Likely failure point: {activeGate.summary.likely_failure_point}
                          </span>
                        )}
                        {activeGate.summary.strongest_counter_argument && (
                          <span>
                            {' '}· Strongest counter-argument:{' '}
                            {activeGate.summary.strongest_counter_argument}
                          </span>
                        )}
                      </div>
                    )}
                  {activeGate &&
                    activeGate.options.some((opt) => opt.id === 'escape_hatch') && (
                      <div className="row-tight" style={{ marginBottom: 6 }}>
                        <button
                          type="button"
                          className="primary"
                          data-testid="circuit-escape-hatch-btn"
                          disabled={submitting}
                          onClick={async () => {
                            await workItemEscapeHatch({
                              work_item_id: activeGate.work_item_id,
                            })
                            await refresh()
                          }}
                        >
                          Escape Hatch (Zero-History Reset)
                        </button>
                      </div>
                    )}
                  {noteOpen && (
                    <textarea
                      className="inbox-note-input"
                      rows={2}
                      placeholder="Add review note or requested changes…"
                      value={note}
                      onChange={(e) => setNote(e.target.value)}
                    />
                  )}

                  <div className="inbox-verdict-actions">
                    <label className="checkbox-label">
                      <input
                        type="checkbox"
                        checked={saveAsGolden}
                        onChange={(e) => setSaveAsGolden(e.target.checked)}
                      />
                      <Sparkles size={12} />
                      Save as Golden Case
                    </label>

                    <div className="row-tight">
                      <button
                        type="button"
                        className="primary"
                        disabled={submitting || loadingPack || !activeGate || approveBlockedOnBreaker}
                        onClick={() => void handleNativeVerdict('approve')}
                        title={
                          approveBlockedOnBreaker
                            ? 'Select the override option to approve a tripped circuit-breaker gate'
                            : hasFrictionBanner
                              ? 'Review the 30s Approve Check banner and click to confirm'
                              : 'Approve (A)'
                        }
                      >
                        {theme === 'sanguo' ? (
                          <img src={SANGUO_ASSETS.sealApprove} alt="" className="sanguo-inline-emblem" />
                        ) : (
                          <Check size={13} />
                        )}
                        {theme === 'sanguo' ? '准奏 · Approve' : 'Approve'}
                      </button>
                      <button
                        type="button"
                        className="secondary"
                        disabled={submitting || loadingPack || !activeGate || approveBlockedOnBreaker}
                        onClick={() => {
                          if (!noteOpen) {
                            setNoteOpen(true)
                          } else {
                            void handleNativeVerdict('approve_with_note')
                          }
                        }}
                      >
                        {noteOpen ? 'Submit + Note' : 'Approve + Note'}
                      </button>
                      <button
                        type="button"
                        className="secondary"
                        disabled={submitting}
                        onClick={() => void handleNativeVerdict('request_changes')}
                        title="Request Changes (R)"
                      >
                        Request Changes
                      </button>
                      <button
                        type="button"
                        className="secondary"
                        disabled={submitting}
                        onClick={() => void handleNativeVerdict('skip')}
                        title="Skip (S)"
                      >
                        <SkipForward size={12} />
                        Skip
                      </button>
                      <button
                        type="button"
                        className="secondary inbox-reject-btn"
                        disabled={submitting}
                        onClick={() => void handleNativeVerdict('reject')}
                      >
                        <XCircle size={12} />
                        Reject
                      </button>
                    </div>
                  </div>
                </div>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  )
}
