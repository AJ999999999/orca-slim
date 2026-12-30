import { useEffect, useState, type ReactNode } from 'react'
import { AlertTriangle, Check, Copy, GitBranch, MessageSquare, X } from 'lucide-react'
import type { FlowCard } from '../../types/v2'
import { MarkdownView } from '../acp/MarkdownView'

export type DrilldownTab = 'proof' | 'diff' | 'risk' | 'raw'

export interface DrilldownState {
  tab: DrilldownTab
  proofIndex?: number
  filePath?: string
}

interface Props {
  open: boolean
  state: DrilldownState
  card: FlowCard
  diffSectionsFull: Map<string, string>
  onChangeState: (next: DrilldownState) => void
  onClose: () => void
  onOpenLiveChat: () => void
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

export function FlowDrilldownDrawer({
  open,
  state,
  card,
  diffSectionsFull,
  onChangeState,
  onClose,
  onOpenLiveChat,
}: Props) {
  const [copiedKey, setCopiedKey] = useState<string | null>(null)

  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        onClose()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, onClose])

  if (!open) return null

  const proofPills = card.hydrated.proofPills ?? []
  const touched = card.hydrated.touchedFiles ?? []
  const activeProofIdx = Math.min(
    Math.max(0, state.proofIndex ?? 0),
    Math.max(0, proofPills.length - 1),
  )
  const activeProof = proofPills[activeProofIdx]

  const normSelectedFile = state.filePath?.replace(/\\/g, '/') ?? null
  const activeFile =
    (normSelectedFile && diffSectionsFull.has(normSelectedFile) ? normSelectedFile : null) ??
    touched.map((f) => f.path.replace(/\\/g, '/')).find((p) => diffSectionsFull.has(p)) ??
    touched[0]?.path.replace(/\\/g, '/') ??
    null
  const activeDiffText =
    (activeFile && diffSectionsFull.get(activeFile)) || card.hydrated.diffPeek || ''

  const riskRadar = card.hydrated.riskRadar
  const telemetry = card.hydrated.telemetry

  const copyText = (key: string, text: string) => {
    if (!text) return
    void navigator.clipboard?.writeText(text).catch(() => {})
    setCopiedKey(key)
    window.setTimeout(() => setCopiedKey((cur) => (cur === key ? null : cur)), 1400)
  }

  return (
    <div className="fd-drawer-backdrop" onClick={onClose}>
      <aside
        className="fd-drilldown-drawer lg-glass-overlay"
        data-testid="fd-drilldown-drawer"
        role="dialog"
        aria-modal="true"
        aria-label={`${card.taskKey} forensic drill-down`}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="fd-drawer-header">
          <div style={{ minWidth: 0, display: 'flex', flexDirection: 'column', gap: 'var(--space-0-5)' }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
              <span className="fd-eyebrow lg-tabular">{card.taskKey}</span>
              <span className="fd-card-subtitle truncate">{card.projectName}</span>
            </div>
            <h2 className="fd-drawer-title truncate">{card.title}</h2>
          </div>
          <button type="button" className="icon-btn" onClick={onClose} aria-label="Close drill-down drawer">
            <X size={15} />
          </button>
        </div>

        {/* Matte Segmented Tabs (Zero Glass-on-Glass) */}
        <div className="fd-drawer-tabs" role="tablist" aria-label="Drill-down sections">
          {(
            [
              ['proof', `Proof Logs (${proofPills.length})`],
              ['diff', `Full Diff (${touched.length})`],
              ['risk', 'Risk Audit'],
              ['raw', 'Session Context'],
            ] as Array<[DrilldownTab, string]>
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={state.tab === id}
              className={`fd-drawer-tab ${state.tab === id ? 'active' : ''}`}
              onClick={() => onChangeState({ ...state, tab: id })}
            >
              {label}
            </button>
          ))}
        </div>

        {/* Drawer Body */}
        <div className="fd-drawer-body">
          {state.tab === 'proof' && (
            <>
              {proofPills.length === 0 ? (
                <div className="lg-inset-card fd-card-subtitle">
                  No verification checks were recorded for this card.
                </div>
              ) : (
                <>
                  <div className="fd-proof-strip">
                    {proofPills.map((p, idx) => (
                      <button
                        key={`drawer-proof-${p.label}-${idx}`}
                        type="button"
                        className={`fd-proof-pill ${p.status} ${activeProofIdx === idx ? 'active' : ''}`}
                        style={{ cursor: 'pointer' }}
                        onClick={() => onChangeState({ ...state, tab: 'proof', proofIndex: idx })}
                      >
                        {p.status === 'passed' ? <Check size={11} /> : <AlertTriangle size={11} />}
                        <span>{p.label}</span>
                      </button>
                    ))}
                  </div>

                  {activeProof && (
                    <div className="fd-drawer-proof-card lg-inset-card">
                      <div className="fd-card-head-row">
                        <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
                          <span className={`fd-proof-pill ${activeProof.status}`}>
                            {activeProof.status === 'passed' ? 'PASSED' : activeProof.status.toUpperCase()}
                          </span>
                          <span className="fd-drawer-section-title">{activeProof.label}</span>
                        </div>
                        {activeProof.command && (
                          <button
                            type="button"
                            className="fd-filter-chip"
                            onClick={() => copyText('cmd', activeProof.command ?? '')}
                          >
                            <Copy size={11} />
                            <span>{copiedKey === 'cmd' ? 'Copied' : 'Copy Command'}</span>
                          </button>
                        )}
                      </div>

                      {activeProof.command && (
                        <code className="fd-inline-code fd-drawer-cmd">{activeProof.command}</code>
                      )}
                      {activeProof.summary && (
                        <div className="fd-drawer-summary">{activeProof.summary}</div>
                      )}

                      <div className="fd-eyebrow" style={{ marginTop: 'var(--space-1)' }}>
                        Command Output
                      </div>
                      {activeProof.rawOutput ? (
                        <pre className="fd-code-snippet fd-drawer-pre">{activeProof.rawOutput}</pre>
                      ) : (
                        <div className="fd-drawer-empty-log">
                          No terminal stdout excerpt was captured for this check.
                        </div>
                      )}
                    </div>
                  )}
                </>
              )}
            </>
          )}

          {state.tab === 'diff' && (
            <div className="fd-drawer-diff-split">
              <div className="fd-drawer-file-list lg-inset-card">
                <div className="fd-eyebrow">Changed Files ({touched.length})</div>
                {touched.length === 0 ? (
                  <div className="fd-card-subtitle">No file changes recorded.</div>
                ) : (
                  touched.map((f) => {
                    const norm = f.path.replace(/\\/g, '/')
                    const active = activeFile === norm
                    const slashIdx = norm.lastIndexOf('/')
                    const baseName = slashIdx >= 0 ? norm.slice(slashIdx + 1) : norm
                    const dirName = slashIdx >= 0 ? norm.slice(0, slashIdx) : ''
                    return (
                      <button
                        key={f.path}
                        type="button"
                        className={`fd-file-row fd-file-btn ${active ? 'active' : ''}`}
                        onClick={() => onChangeState({ ...state, tab: 'diff', filePath: norm })}
                        title={f.path}
                      >
                        <span style={{ display: 'flex', flexDirection: 'column', minWidth: 0 }}>
                          <span className="truncate" style={{ fontWeight: active ? 600 : 500 }}>
                            {baseName}
                          </span>
                          {dirName && (
                            <span
                              className="truncate"
                              style={{ fontSize: 'var(--text-3xs)', color: 'var(--muted-foreground)' }}
                            >
                              {dirName}
                            </span>
                          )}
                        </span>
                        <span className="lg-tabular" style={{ whiteSpace: 'nowrap', flexShrink: 0 }}>
                          <span style={{ color: 'var(--diff-added)' }}>+{f.added}</span>{' '}
                          <span style={{ color: 'var(--diff-removed)' }}>−{f.removed}</span>
                        </span>
                      </button>
                    )
                  })
                )}
              </div>

              <div className="fd-drawer-diff-viewer lg-inset-card">
                <div className="fd-card-head-row">
                  <span className="fd-eyebrow truncate">{activeFile ?? 'Diff Preview'}</span>
                  {activeDiffText && (
                    <button
                      type="button"
                      className="fd-filter-chip"
                      onClick={() => copyText('diff', activeDiffText)}
                    >
                      <Copy size={11} />
                      <span>{copiedKey === 'diff' ? 'Copied' : 'Copy Diff'}</span>
                    </button>
                  )}
                </div>
                {activeDiffText ? (
                  <pre className="fd-code-snippet fd-drawer-pre">{renderTintedDiff(activeDiffText)}</pre>
                ) : (
                  <div className="fd-drawer-empty-log">No diff hunk available for this file.</div>
                )}
              </div>
            </div>
          )}

          {state.tab === 'risk' && (
            <div className="fd-drawer-risk-stack">
              {riskRadar ? (
                <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-3)' }}>
                  <div className="fd-card-head-row">
                    <span className="fd-eyebrow">7-Axis Risk Breakdown</span>
                    <span className="fd-proof-pill lg-tabular">
                      {riskRadar.level.toUpperCase()} · {riskRadar.score}/{riskRadar.axes.length * 3}
                    </span>
                  </div>
                  {riskRadar.axes.map((ax) => (
                    <div key={ax.axis} className="fd-drawer-risk-row">
                      <div className="fd-card-head-row">
                        <span className="fd-drawer-section-title">{ax.axis}</span>
                        <div className="fd-risk-meter-wrap">
                          <div className="fd-risk-meter" aria-label={`${ax.score} out of 3`}>
                            {[1, 2, 3].map((lvl) => (
                              <span
                                key={lvl}
                                className={`fd-risk-seg ${ax.score >= lvl ? (ax.score >= 3 ? 'high' : ax.score === 2 ? 'med' : 'low') : ''}`}
                              />
                            ))}
                          </div>
                          <span className="fd-card-subtitle lg-tabular">{ax.score}/3</span>
                        </div>
                      </div>
                      <div className="fd-drawer-summary">{ax.reason}</div>
                    </div>
                  ))}
                </div>
              ) : (
                <div className="lg-inset-card fd-card-subtitle">No risk radar metadata available.</div>
              )}

              {telemetry && (
                <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
                  <div className="fd-eyebrow">Execution Telemetry</div>
                  <div className="fd-telemetry-grid">
                    <div>
                      <div className="fd-eyebrow">Work Time</div>
                      <div className="fd-drawer-section-title lg-tabular">{formatDuration(telemetry.workSec)}</div>
                    </div>
                    <div>
                      <div className="fd-eyebrow">Checks Time</div>
                      <div className="fd-drawer-section-title lg-tabular">{formatDuration(telemetry.checksSec)}</div>
                    </div>
                    <div>
                      <div className="fd-eyebrow">Credits</div>
                      <div className="fd-drawer-section-title lg-tabular">{telemetry.credits.toFixed(1)}</div>
                    </div>
                    <div>
                      <div className="fd-eyebrow">Reviewer</div>
                      <div className="fd-card-subtitle truncate">{telemetry.criticBadge ?? 'orthogonal'}</div>
                    </div>
                  </div>
                </div>
              )}
            </div>
          )}

          {state.tab === 'raw' && (
            <div className="fd-drawer-risk-stack">
              {card.hydrated.fullReportMd && (
                <div className="lg-inset-card fd-report-body">
                  <div className="fd-eyebrow" style={{ marginBottom: 'var(--space-2)' }}>Full Worker Report</div>
                  <MarkdownView content={card.hydrated.fullReportMd} />
                </div>
              )}

              <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-2)' }}>
                <div className="fd-eyebrow">Session &amp; Worktree Reference</div>
                {card.branch && (
                  <div className="fd-drawer-meta-row">
                    <GitBranch size={12} />
                    <code className="fd-inline-code">{card.branch}</code>
                  </div>
                )}
                {card.worktreeId && (
                  <div className="fd-drawer-meta-row">
                    <span className="fd-eyebrow">Worktree</span>
                    <code className="fd-inline-code truncate">{card.worktreeId}</code>
                  </div>
                )}
                {card.hydrated.rawLogRef && (
                  <div className="fd-drawer-meta-row">
                    <span className="fd-eyebrow">Log Ref</span>
                    <code className="fd-inline-code truncate">{card.hydrated.rawLogRef}</code>
                  </div>
                )}
                <div className="fd-eyebrow" style={{ marginTop: 'var(--space-1)' }}>Card Capsule JSON</div>
                <pre className="fd-code-snippet">{JSON.stringify(card.capsule, null, 2)}</pre>
              </div>

              {card.thread.length > 0 && (
                <div className="lg-inset-card" style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
                  <div className="fd-eyebrow">Revision Thread ({card.thread.length})</div>
                  {card.thread.map((msg, i) => (
                    <div key={i} className="fd-drawer-summary">
                      <strong>{msg.role}:</strong> {msg.text}
                    </div>
                  ))}
                </div>
              )}

              <div>
                <button type="button" className="fd-btn-indigo" onClick={onOpenLiveChat}>
                  <MessageSquare size={13} />
                  <span>Open in Focus Workbench Live Chat</span>
                </button>
              </div>
            </div>
          )}
        </div>
      </aside>
    </div>
  )
}
