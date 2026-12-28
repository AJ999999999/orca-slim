import { useState } from 'react'
import { Pause, Send, TerminalSquare } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'

interface Props {
  onShowCards: () => void
}

export function CampaignDagView({ onShowCards }: Props) {
  const dagNodes = useV2Store((s) => s.dagNodes)
  const selectedDagNodeId = useV2Store((s) => s.selectedDagNodeId)
  const selectDagNode = useV2Store((s) => s.selectDagNode)
  const pauseDagNode = useV2Store((s) => s.pauseDagNode)
  const pauseDagDownstream = useV2Store((s) => s.pauseDagDownstream)
  const steerDagNode = useV2Store((s) => s.steerDagNode)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)

  const [steerDraft, setSteerDraft] = useState('')

  const activeNode = dagNodes.find((n) => n.id === selectedDagNodeId) ?? dagNodes[0] ?? null
  const counts = {
    running: dagNodes.filter((n) => n.status === 'running').length,
    sealed: dagNodes.filter((n) => n.status === 'sealed').length,
    blocked: dagNodes.filter((n) => n.status === 'blocked').length,
    paused: dagNodes.filter((n) => n.status === 'paused').length,
    pending: dagNodes.filter((n) => n.status === 'pending' || n.status === 'ready').length,
  }
  const criticalEta = dagNodes.filter((n) => n.is_critical_path).reduce((acc, n) => acc + n.est_minutes, 0)

  const statusPillClass = (status: string) =>
    status === 'sealed'
      ? 'v2-pill-ok'
      : status === 'blocked'
        ? 'v2-pill-danger'
        : status === 'running' || status === 'paused'
          ? 'v2-pill-warn'
          : ''

  return (
    <section className="v2-dag-wrap" data-testid="v2-campaign-dag">
      {/* Tier 1: Overview Metrics */}
      <div className="v2-control-row" style={{ justifyContent: 'space-between' }}>
        <div className="v2-dag-metrics">
          <span className="v2-pill v2-pill-ok">Sealed: {counts.sealed}</span>
          <span className="v2-pill v2-pill-warn">Running: {counts.running}</span>
          <span className="v2-pill v2-pill-danger">Blocked: {counts.blocked}</span>
          <span className="v2-pill">Paused: {counts.paused}</span>
          <span className="v2-pill">Pending: {counts.pending}</span>
          <span className="v2-pill v2-pill-warn">Critical Path ETA: ~{criticalEta}m</span>
        </div>
        <button type="button" className="v2-btn v2-btn-sm" onClick={onShowCards}>
          Campaign Cards
        </button>
      </div>

      <div className="v2-dag-body">
        {/* DAG Node Grid */}
        <div className="v2-dag-grid">
          {dagNodes.map((n) => (
            <button
              key={n.id}
              type="button"
              className={`v2-dag-node ${n.is_critical_path ? 'critical' : ''} ${n.status === 'blocked' ? 'blocked' : ''} ${activeNode?.id === n.id ? 'selected' : ''}`}
              onClick={() => selectDagNode(n.id)}
            >
              <div className="v2-control-row" style={{ justifyContent: 'space-between', width: '100%' }}>
                <strong style={{ fontSize: 'var(--text-sm)' }}>
                  {n.is_critical_path ? '★ ' : ''}
                  {n.id} · {n.label}
                </strong>
                <span className={`v2-pill ${statusPillClass(n.status)}`}>{n.status}</span>
              </div>
              <div style={{ fontSize: 'var(--text-2xs)', color: 'var(--muted-foreground)' }}>
                {n.model} · ~{n.est_minutes}m · deps: {n.depends_on.length ? n.depends_on.join(', ') : 'root'}
              </div>
              <div style={{ fontSize: 'var(--text-xs)' }}>{n.latest_milestone}</div>
            </button>
          ))}
        </div>

        {/* Tier 2 & 3: Node Inspector Drawer + Steering Controls */}
        {activeNode && (
          <aside className="v2-dag-inspector" aria-label="Node Inspector">
            <div className="v2-panel-heading">
              <span>{activeNode.id} · {activeNode.label}</span>
              <span className={`v2-pill ${statusPillClass(activeNode.status)}`}>{activeNode.status}</span>
            </div>

            <div className="v2-badge-row">
              <span className={`v2-pill ${activeNode.kripke === 'true' ? 'v2-pill-ok' : 'v2-pill-danger'}`}>
                Kripke: {activeNode.kripke}
              </span>
              {activeNode.is_critical_path && <span className="v2-pill v2-pill-warn">Critical Path</span>}
              {activeNode.danger_flags.map((f) => (
                <span key={f} className="v2-pill v2-pill-danger">{f}</span>
              ))}
            </div>

            <div style={{ fontSize: 'var(--text-xs)', display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
              <div><strong>Goal:</strong> {activeNode.handoff.goal}</div>
              <div><strong>Completed:</strong> {activeNode.handoff.completed.join(' · ') || 'none'}</div>
              <div><strong>Blockers:</strong> {activeNode.handoff.blockers.join(' · ') || 'none'}</div>
              <div><strong>Next:</strong> {activeNode.handoff.next_step}</div>
            </div>

            <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
              <div className="v2-mb-section-title" style={{ paddingInline: 0 }}>Milestones</div>
              {activeNode.milestones.length === 0 ? (
                <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)' }}>Waiting to run…</div>
              ) : (
                activeNode.milestones.map((m, idx) => (
                  <div key={idx} className="v2-milestone">
                    <span>{m.label}</span>
                    <span className="v2-count-pill">{m.raw_tool_count}</span>
                  </div>
                ))
              )}
            </div>

            {activeNode.steering_notes.length > 0 && (
              <div style={{ fontSize: 'var(--text-xs)' }}>
                <strong>Steering injected:</strong> {activeNode.steering_notes.join(' | ')}
              </div>
            )}

            <div className="v2-control-row" style={{ marginTop: 'auto' }}>
              <button type="button" className="v2-btn v2-btn-sm" onClick={() => pauseDagNode(activeNode.id)}>
                <Pause size={12} />
                <span>Pause Node</span>
              </button>
              <button type="button" className="v2-btn v2-btn-sm v2-btn-danger" onClick={() => pauseDagDownstream(activeNode.id)}>
                <span>Pause Downstream</span>
              </button>
              <button type="button" className="v2-btn v2-btn-sm" onClick={() => setActiveWorkspace('build')}>
                <TerminalSquare size={12} />
                <span>Terminal / Diff</span>
              </button>
            </div>

            <div className="v2-control-row">
              <input
                type="text"
                className="v2-input"
                style={{ flex: 1, minWidth: 0 }}
                placeholder="Steer / inject next-round instruction…"
                value={steerDraft}
                onChange={(e) => setSteerDraft(e.target.value)}
              />
              <button
                type="button"
                className="v2-btn v2-btn-primary v2-btn-sm"
                onClick={() => {
                  steerDagNode(activeNode.id, steerDraft)
                  setSteerDraft('')
                }}
              >
                <Send size={12} />
                <span>Steer</span>
              </button>
            </div>
          </aside>
        )}
      </div>
    </section>
  )
}
