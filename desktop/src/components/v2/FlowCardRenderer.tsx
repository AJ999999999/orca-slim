import { useEffect, useState, type MouseEvent } from 'react'
import {
  AlertTriangle,
  Check,
  Clock,
  GitBranch,
  MessageSquare,
  PanelRightOpen,
  Play,
  RefreshCw,
  RotateCcw,
  Send,
  ShieldAlert,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react'
import type { FlowCard, PinnedAnnotation } from '../../types/v2'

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
  onReply: (text: string) => void
  onOpenLiveChat: () => void
  onInspectDag: () => void
  onEscapeHatch: () => void
  selectedOptionIndex: number
  onSelectOptionIndex: (idx: number) => void
}

function formatDuration(sec: number): string {
  if (!sec) return '0s'
  const m = Math.floor(sec / 60)
  const s = sec % 60
  return m > 0 ? `${m}m ${s}s` : `${s}s`
}

const KIND_LABELS: Record<FlowCard['kind'], string> = {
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
  onReply,
  onOpenLiveChat,
  onInspectDag,
  onEscapeHatch,
  selectedOptionIndex,
  onSelectOptionIndex,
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

  useEffect(() => {
    setReplyDraft(card.putAside?.draftReply ?? '')
    setForkCustom('')
    setOutboxCmd(card.capsule.kind === 'outbox_action' ? (card.capsule.command ?? '') : '')
    setOutboxMsg(card.capsule.kind === 'outbox_action' ? (card.capsule.message_md ?? '') : '')
    setOutboxEdited(false)
    setActiveViewportIdx(0)
    setPins(card.pinnedAnnotations ?? [])
  }, [card.id])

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
  const touched = card.hydrated.touchedFiles ?? []
  const proofPills = card.hydrated.proofPills ?? []
  const telemetry = card.hydrated.telemetry

  return (
    <div className="fd-stage-split" data-testid={`flow-card-${card.kind}`}>
      {/* Primary 62% Decision Stage (matte single-layer inset) */}
      <article className="fd-primary-pane lg-inset-pane">
        <div className="fd-card-head">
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
            </div>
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
          <h1 className="fd-card-title">{card.title}</h1>
          {card.subtitle && <div className="fd-card-subtitle">{card.subtitle}</div>}
        </div>

        {/* Status receipt when resolved */}
        {card.resolution && (
          <div className="lg-inset-card" style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
            <Check size={14} style={{ color: 'var(--lg-accent-emerald)' }} />
            <span style={{ fontSize: 'var(--text-xs)' }}>
              {card.resolution.action}
              {card.resolution.commitSha ? ` · ${card.resolution.commitSha.slice(0, 7)}` : ''}
              {card.resolution.payloadSha256 ? ` · sha ${card.resolution.payloadSha256.slice(0, 10)}` : ''}
              {card.resolution.error ? ` · ${card.resolution.error}` : ''}
            </span>
          </div>
        )}

        {/* Glance proof strip */}
        {proofPills.length > 0 && (
          <div className="fd-proof-strip">
            {proofPills.map((p) => (
              <span key={p.label} className={`fd-proof-pill ${p.status}`}>
                {p.status === 'passed' ? <Check size={11} /> : <AlertTriangle size={11} />}
                <span>{p.label}</span>
              </span>
            ))}
          </div>
        )}

        {/* Polymorphic Template Body */}
        {capsule.kind === 'merge_lite' && (
          <>
            <div className="lg-inset-card">
              <div className="fd-eyebrow">Impact</div>
              <div style={{ fontSize: 'var(--text-sm)', marginTop: 'var(--space-1)' }}>{capsule.impact}</div>
            </div>
            {capsule.silent_decision && (
              <div className="lg-inset-card">
                <div className="fd-eyebrow">Silent Decision</div>
                <div style={{ fontSize: 'var(--text-xs)', marginTop: 'var(--space-1)' }}>
                  {capsule.silent_decision}
                </div>
              </div>
            )}
            {capsule.unchecked && (
              <div className="fd-amber-box">
                <div className="fd-eyebrow">Unchecked Gap</div>
                <div>{capsule.unchecked}</div>
              </div>
            )}
            {capsule.after_merge && (
              <div className="fd-amber-box">
                <div className="fd-eyebrow">After Merging, You Need To…</div>
                <div>{capsule.after_merge}</div>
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
              <div className="fd-eyebrow">Discovery</div>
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
              onChange={(e) => setForkCustom(e.target.value)}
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
                  {t.type}: {t.ref}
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

        {/* Inline Reply Box (hidden on pure Watchdog) */}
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
              onChange={(e) => setReplyDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && replyDraft.trim()) {
                  onReply(replyDraft.trim())
                  setReplyDraft('')
                }
              }}
            />
            <button
              type="button"
              className="fd-btn-ghost"
              disabled={!replyDraft.trim()}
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

        {/* Primary Action Bar */}
        <div className="fd-action-bar">
          {capsule.kind === 'merge_lite' || capsule.kind === 'visual_ui' ? (
            <button type="button" className="fd-btn-emerald" onClick={onApproveMerge}>
              <Check size={14} />
              <span>{card.isolatedWorktree ? 'Approve & Merge' : 'Mark Done'}</span>
            </button>
          ) : capsule.kind === 'decision_fork' ? (
            <button
              type="button"
              className="fd-btn-indigo"
              onClick={() => onAnswerFork(selectedOptionIndex, forkCustom.trim() || undefined)}
            >
              <Play size={13} />
              <span>Confirm #{selectedOptionIndex} &amp; Resume</span>
            </button>
          ) : capsule.kind === 'benchmark_perf' ? (
            <>
              <button type="button" className="fd-btn-emerald" onClick={onApproveMerge}>
                <Check size={14} />
                <span>Approve &amp; Merge</span>
              </button>
              <button type="button" className="fd-btn-ghost" onClick={onRerunBench}>
                <RefreshCw size={13} />
                <span>Re-run Bench</span>
              </button>
            </>
          ) : capsule.kind === 'outbox_action' ? (
            <button
              type="button"
              className="fd-btn-emerald"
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

          {capsule.kind !== 'watchdog' && (
            <button type="button" className="fd-btn-danger" onClick={onDiscard}>
              <Trash2 size={13} />
              <span>Discard</span>
            </button>
          )}
        </div>
      </article>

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

        {/* 7-Axis Risk Summary */}
        {card.hydrated.riskRadar && (
          <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
            <div className="fd-card-head-row">
              <span className="fd-eyebrow">Risk Radar</span>
              <span className="fd-proof-pill lg-tabular">
                {card.hydrated.riskRadar.level.toUpperCase()} · {card.hydrated.riskRadar.score}
              </span>
            </div>
            {card.hydrated.riskRadar.axes.map((ax) => (
              <div key={ax.axis} style={{ display: 'flex', justifyContent: 'space-between', gap: 'var(--space-2)', fontSize: 'var(--text-2xs)' }}>
                <span>{ax.axis}</span>
                <span className="lg-tabular" style={{ color: ax.score >= 2 ? 'var(--lg-accent-amber)' : 'var(--muted-foreground)' }}>
                  {ax.score}/3
                </span>
              </div>
            ))}
          </div>
        )}

        {/* Touched Files & Diff Peek */}
        {touched.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
            <div className="fd-eyebrow">Touched Files ({touched.length})</div>
            {touched.map((f) => (
              <div key={f.path} className="fd-file-row">
                <span className="truncate">{f.path}</span>
                <span className="lg-tabular" style={{ whiteSpace: 'nowrap' }}>
                  <span style={{ color: 'var(--diff-added)' }}>+{f.added}</span>{' '}
                  <span style={{ color: 'var(--diff-removed)' }}>−{f.removed}</span>
                </span>
              </div>
            ))}
          </div>
        )}

        {card.hydrated.diffPeek && (
          <pre className="fd-code-snippet">{card.hydrated.diffPeek}</pre>
        )}

        {/* Telemetry */}
        {telemetry && (
          <div className="lg-inset-card" style={{ display: 'flex', justifyContent: 'space-between', fontSize: 'var(--text-2xs)' }}>
            <span className="lg-tabular">{formatDuration(telemetry.workSec + telemetry.checksSec)}</span>
            <span className="lg-tabular">{telemetry.credits.toFixed(1)} Credits</span>
            {telemetry.criticBadge && <span>{telemetry.criticBadge}</span>}
          </div>
        )}
      </aside>
    </div>
  )
}
