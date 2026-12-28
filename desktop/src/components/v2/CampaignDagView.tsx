import { useEffect, useMemo, useState } from 'react'
import {
  AlertTriangle,
  ArrowDown,
  CheckCircle2,
  Circle,
  Download,
  Loader2,
  MessageSquare,
  Pause,
  Play,
  Plus,
  Send,
  Star,
  TerminalSquare,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { compactModelName, computeDagLayout, formatMilestone } from './v2Utils'

interface Props {
  onShowCards: () => void
}

type DagSubTab = 'dag' | 'timeline'

export function CampaignDagView({ onShowCards }: Props) {
  const cards = useV2Store((s) => s.cards)
  const dagNodes = useV2Store((s) => s.dagNodes)
  const selectedCampaignId = useV2Store((s) => s.selectedCampaignId)
  const selectedDagNodeId = useV2Store((s) => s.selectedDagNodeId)
  const selectDagNode = useV2Store((s) => s.selectDagNode)
  const pauseDagNode = useV2Store((s) => s.pauseDagNode)
  const pauseDagDownstream = useV2Store((s) => s.pauseDagDownstream)
  const pauseCampaign = useV2Store((s) => s.pauseCampaign)
  const resumeCampaign = useV2Store((s) => s.resumeCampaign)
  const steerDagNode = useV2Store((s) => s.steerDagNode)
  const setDispatchMode = useV2Store((s) => s.setDispatchMode)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)

  const [steerDraft, setSteerDraft] = useState('')
  const [subTab, setSubTab] = useState<DagSubTab>('dag')
  const [isCompact, setIsCompact] = useState<boolean>(() =>
    typeof window !== 'undefined' ? window.matchMedia('(max-width: 639px)').matches : false,
  )

  useEffect(() => {
    if (typeof window === 'undefined') return
    const mq = window.matchMedia('(max-width: 639px)')
    const onChange = (e: MediaQueryListEvent) => setIsCompact(e.matches)
    setIsCompact(mq.matches)
    mq.addEventListener('change', onChange)
    return () => mq.removeEventListener('change', onChange)
  }, [])

  const activeNode = dagNodes.find((n) => n.id === selectedDagNodeId) ?? dagNodes[0] ?? null
  const layout = useMemo(() => computeDagLayout(dagNodes), [dagNodes])

  const counts = {
    running: dagNodes.filter((n) => n.status === 'running').length,
    sealed: dagNodes.filter((n) => n.status === 'sealed').length,
    blocked: dagNodes.filter((n) => n.status === 'blocked').length,
    paused: dagNodes.filter((n) => n.status === 'paused').length,
    pending: dagNodes.filter((n) => n.status === 'pending' || n.status === 'ready').length,
  }
  const criticalEta = dagNodes
    .filter((n) => n.is_critical_path)
    .reduce((acc, n) => acc + n.est_minutes, 0)
  const campCardsCount = selectedCampaignId
    ? cards.filter((c) => c.campaign_id === selectedCampaignId).length
    : cards.length
  const anyPaused = counts.paused > 0 && counts.running === 0
  const campaignTitle =
    selectedCampaignId === 'camp-blazor'
      ? 'Blazor Migration · Portal & API Suite'
      : selectedCampaignId || 'Active Campaign Pipeline'

  const statusPillClass = (status: string) =>
    status === 'sealed'
      ? 'v2-pill-ok'
      : status === 'blocked'
        ? 'v2-pill-danger'
        : status === 'running'
          ? 'v2-pill-info'
          : status === 'paused'
            ? 'v2-pill-warn'
            : ''

  const statusIcon = (status: string) => {
    if (status === 'sealed') return <CheckCircle2 size={12} className="v2-ms-icon ok" />
    if (status === 'blocked') return <AlertTriangle size={12} className="v2-ms-icon danger" />
    if (status === 'running') return <Loader2 size={12} className="v2-ms-icon info" />
    if (status === 'paused') return <Pause size={12} className="v2-ms-icon warn" />
    return <Circle size={12} className="v2-ms-icon muted" />
  }

  const handleExportTrace = () => {
    const blob = new Blob([JSON.stringify({ campaign_id: selectedCampaignId, nodes: dagNodes }, null, 2)], {
      type: 'application/json',
    })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = `${selectedCampaignId || 'campaign'}-trace.json`
    a.click()
    URL.revokeObjectURL(url)
  }

  const handleSteer = () => {
    if (!activeNode || !steerDraft.trim()) return
    steerDagNode(activeNode.id, steerDraft)
    setSteerDraft('')
  }

  return (
    <section className="v2-dag-wrap" data-testid="v2-campaign-dag">
      {/* Campaign Header */}
      <div className="v2-dag-header">
        <div className="v2-dag-title-row">
          <h2 className="v2-card-title">Campaign: {campaignTitle}</h2>
          <div className="v2-dag-metrics">
            <span className="v2-pill v2-pill-info">Live Pipeline: {counts.running} Running</span>
            <span className="v2-pill v2-pill-ok">{counts.sealed} Done</span>
            <span className="v2-pill v2-pill-danger">{counts.blocked} Blocked</span>
            <span className="v2-pill">{counts.pending + counts.paused} Pending</span>
          </div>
        </div>
        <div className="v2-dag-submeta">
          Critical Path: ~{criticalEta}m · {counts.running} Worktree{counts.running === 1 ? '' : 's'} active
          {counts.paused > 0 ? ` · ${counts.paused} Paused` : ''}
        </div>

        <div className="v2-control-row">
          <button
            type="button"
            className="v2-btn v2-btn-sm"
            onClick={() => (anyPaused ? resumeCampaign() : pauseCampaign())}
          >
            {anyPaused ? <Play size={12} /> : <Pause size={12} />}
            <span>{anyPaused ? 'Resume Campaign' : 'Pause Campaign'}</span>
          </button>
          <button
            type="button"
            className="v2-btn v2-btn-sm"
            onClick={() => {
              setDispatchMode('campaign_pilot')
              setActiveWorkspace('home')
            }}
          >
            <Plus size={12} />
            <span>Add Worker</span>
          </button>
          <button type="button" className="v2-btn v2-btn-sm" onClick={handleExportTrace}>
            <Download size={12} />
            <span>Export Trace</span>
          </button>
        </div>

        <div className="v2-tabs v2-dag-tabs" role="tablist" aria-label="Campaign views">
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'dag'}
            className={`v2-tab-btn ${subTab === 'dag' ? 'active' : ''}`}
            onClick={() => setSubTab('dag')}
          >
            Live Pipeline (DAG)
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={false}
            className="v2-tab-btn"
            onClick={onShowCards}
          >
            Campaign Cards ({campCardsCount})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'timeline'}
            className={`v2-tab-btn ${subTab === 'timeline' ? 'active' : ''}`}
            onClick={() => setSubTab('timeline')}
          >
            Handoff Timeline
          </button>
        </div>
      </div>

      {dagNodes.length === 0 ? (
        <div className="v2-dag-empty">
          <div className="v2-empty-hint">
            No active DAG pipeline yet. Start a Campaign Pilot #1 from Launch Home to visualize worker dependencies.
          </div>
          <button
            type="button"
            className="v2-btn v2-btn-primary v2-btn-sm"
            onClick={() => {
              setDispatchMode('campaign_pilot')
              setActiveWorkspace('home')
            }}
          >
            <Plus size={12} />
            <span>Start Campaign Pilot #1</span>
          </button>
        </div>
      ) : (
        <div className="v2-dag-body">
          {/* Layered SVG DAG Canvas or Handoff Timeline */}
          {subTab === 'timeline' ? (
            <div className="v2-dag-timeline">
              {dagNodes.map((n) => (
                <button
                  key={n.id}
                  type="button"
                  className={`v2-timeline-item ${activeNode?.id === n.id ? 'selected' : ''}`}
                  onClick={() => selectDagNode(n.id)}
                >
                  <div className="v2-timeline-head">
                    <span className="v2-milestone-left">
                      {statusIcon(n.status)}
                      <strong>
                        {n.id}: {n.label}
                      </strong>
                    </span>
                    <span className="v2-pill">v{n.handoff.version}</span>
                  </div>
                  <div className="v2-timeline-body">{n.handoff.goal}</div>
                  <div className="v2-card-row-meta">
                    Next: {n.handoff.next_step} · {compactModelName(n.model)}
                  </div>
                </button>
              ))}
            </div>
          ) : isCompact ? (
            <div className="v2-dag-mobile-stages">
              {layout.columns.map((stageNodes, stageIdx) => (
                <div key={stageIdx} className="v2-dag-stage">
                  <div className="v2-eyebrow">Stage {stageIdx + 1}</div>
                  {stageNodes.map((n) => {
                    const isSelected = activeNode?.id === n.id
                    return (
                      <button
                        key={n.id}
                        type="button"
                        className={`v2-dag-stage-card state-${n.status} ${n.is_critical_path ? 'critical' : ''} ${isSelected ? 'selected' : ''}`}
                        onClick={() => selectDagNode(n.id)}
                      >
                        <div className="v2-dag-card-title truncate">
                          {n.is_critical_path ? '★ ' : ''}
                          {n.id}: {n.label}
                        </div>
                        <div className="v2-dag-card-status truncate">
                          {statusIcon(n.status)}
                          <span className="v2-dag-state-text">
                            {n.status === 'sealed' ? 'Done' : n.status}
                          </span>
                          <span aria-hidden="true">·</span>
                          <span className="truncate">{compactModelName(n.model)}</span>
                        </div>
                        <div className="v2-dag-card-ms truncate">{n.latest_milestone}</div>
                      </button>
                    )
                  })}
                  {stageIdx < layout.columns.length - 1 && (
                    <div className="v2-dag-stage-arrow" aria-hidden="true">
                      <ArrowDown size={13} />
                    </div>
                  )}
                </div>
              ))}
            </div>
          ) : (
            <div className="v2-dag-canvas-viewport">
              <div
                className="v2-dag-canvas"
                style={{ width: layout.width, height: layout.height }}
              >
                <svg
                  className="v2-dag-svg"
                  width={layout.width}
                  height={layout.height}
                  viewBox={`0 0 ${layout.width} ${layout.height}`}
                  aria-hidden="true"
                >
                  <defs>
                    <marker
                      id="dag-arrow"
                      markerWidth="8"
                      markerHeight="8"
                      refX="7"
                      refY="4"
                      orient="auto"
                    >
                      <path d="M 0 1 L 7 4 L 0 7 z" className="v2-dag-arrow-fill" />
                    </marker>
                    <marker
                      id="dag-arrow-critical"
                      markerWidth="8"
                      markerHeight="8"
                      refX="7"
                      refY="4"
                      orient="auto"
                    >
                      <path d="M 0 1 L 7 4 L 0 7 z" className="v2-dag-arrow-fill-critical" />
                    </marker>
                  </defs>
                  {layout.edges.map((edge) => (
                    <path
                      key={edge.id}
                      d={edge.d}
                      className={`v2-dag-edge ${edge.isCritical ? 'critical' : ''} ${edge.isBlocked ? 'blocked' : ''}`}
                      markerEnd={edge.isCritical ? 'url(#dag-arrow-critical)' : 'url(#dag-arrow)'}
                    />
                  ))}
                </svg>

                {layout.nodes.map((pos) => {
                  const n = pos.node
                  const isSelected = activeNode?.id === n.id
                  return (
                    <button
                      key={n.id}
                      type="button"
                      className={`v2-dag-card state-${n.status} ${n.is_critical_path ? 'critical' : ''} ${isSelected ? 'selected' : ''}`}
                      style={{ left: pos.x, top: pos.y, width: pos.w, height: pos.h }}
                      onClick={() => selectDagNode(n.id)}
                    >
                      {n.is_critical_path && (
                        <span className="v2-dag-critical-kicker">
                          <Star size={10} fill="currentColor" />
                          <span>CRITICAL PATH</span>
                        </span>
                      )}
                      <div className="v2-dag-card-title truncate">
                        {n.id}: {n.label}
                      </div>
                      <div className="v2-dag-card-status truncate">
                        {statusIcon(n.status)}
                        <span className="v2-dag-state-text">
                          {n.status === 'sealed' ? 'Done' : n.status}
                        </span>
                        <span aria-hidden="true">·</span>
                        <span className="truncate">{compactModelName(n.model)}</span>
                      </div>
                      <div className="v2-dag-card-ms truncate">{n.latest_milestone}</div>
                    </button>
                  )
                })}
              </div>
            </div>
          )}

          {/* Right Docked Node Inspector Drawer */}
          {activeNode && (
            <aside className="v2-dag-inspector" aria-label="Node Inspector">
              <div className="v2-inspector-head">
                <div className="v2-panel-heading">
                  <span>
                    Node Inspector: {activeNode.id}: {activeNode.label}
                  </span>
                </div>
                <div className="v2-badge-row">
                  {activeNode.is_critical_path && (
                    <span className="v2-pill v2-pill-warn">★ CRITICAL PATH</span>
                  )}
                  <span className={`v2-pill ${statusPillClass(activeNode.status)}`}>
                    {activeNode.status.toUpperCase()}
                  </span>
                </div>
                <div className="v2-card-row-meta">
                  Worker: {activeNode.model} · Role: {activeNode.role} · ~{activeNode.est_minutes}m ·
                  deps: {activeNode.depends_on.length ? activeNode.depends_on.join(', ') : 'root'}
                </div>
                <div className="v2-badge-row">
                  <span
                    className={`v2-pill ${activeNode.kripke === 'true' ? 'v2-pill-ok' : 'v2-pill-danger'}`}
                  >
                    Kripke: {activeNode.kripke.toUpperCase()}
                  </span>
                  {activeNode.kripke === 'true' && (
                    <span className="v2-pill v2-pill-ok">fails-on-base: VERIFIED</span>
                  )}
                  <span
                    className={`v2-pill ${activeNode.danger_flags.length === 0 ? '' : 'v2-pill-danger'}`}
                  >
                    Matzinger: {activeNode.danger_flags.length} Alert
                    {activeNode.danger_flags.length === 1 ? '' : 's'}
                  </span>
                </div>
              </div>

              <div className="v2-inspector-section">
                <div className="v2-eyebrow">LATEST LIVING HANDOFF (v{activeNode.handoff.version})</div>
                <div className="v2-inspector-kv">
                  <div>
                    <strong>Done:</strong>{' '}
                    {activeNode.handoff.completed.join(' · ') || 'Pending execution'}
                  </div>
                  <div>
                    <strong>Goal:</strong> {activeNode.handoff.goal}
                  </div>
                  <div>
                    <strong>Blockers:</strong>{' '}
                    {activeNode.handoff.blockers.join(' · ') || 'none'}
                  </div>
                  <div>
                    <strong>Next:</strong> {activeNode.handoff.next_step}
                  </div>
                </div>
              </div>

              <div className="v2-inspector-section">
                <div className="v2-eyebrow">COMPRESSED MILESTONES</div>
                {activeNode.milestones.length === 0 ? (
                  <div className="v2-empty-hint">Waiting to run…</div>
                ) : (
                  activeNode.milestones.map((m, idx) => {
                    const fmt = formatMilestone(m.phase, m.label)
                    return (
                      <div key={idx} className="v2-milestone-line">
                        {m.status === 'blocked' ? (
                          <AlertTriangle size={13} className="v2-ms-icon danger" />
                        ) : m.status === 'running' ? (
                          <Loader2 size={13} className="v2-ms-icon info" />
                        ) : (
                          <CheckCircle2 size={13} className="v2-ms-icon ok" />
                        )}
                        <span className="v2-milestone-text">
                          <strong>{fmt.prefix}:</strong> {fmt.body}
                        </span>
                      </div>
                    )
                  })
                )}
              </div>

              {activeNode.steering_notes.length > 0 && (
                <div className="v2-inspector-section">
                  <div className="v2-eyebrow">STEERING NOTES</div>
                  <div className="v2-empty-hint">{activeNode.steering_notes.join(' | ')}</div>
                </div>
              )}

              <div className="v2-inspector-footer">
                <div className="v2-control-row">
                  <button
                    type="button"
                    className="v2-btn v2-btn-sm"
                    onClick={() => pauseDagNode(activeNode.id)}
                  >
                    <Pause size={12} />
                    <span>Pause Node</span>
                  </button>
                  <button
                    type="button"
                    className="v2-btn v2-btn-sm v2-btn-danger"
                    onClick={() => pauseDagDownstream(activeNode.id)}
                  >
                    <span>Pause Downstream</span>
                  </button>
                  <button
                    type="button"
                    className="v2-btn v2-btn-sm"
                    onClick={() => setActiveWorkspace('build')}
                  >
                    <TerminalSquare size={12} />
                    <span>Terminal</span>
                  </button>
                </div>

                <div className="v2-steer-row">
                  <MessageSquare size={13} className="v2-ms-icon muted" />
                  <input
                    type="text"
                    className="v2-input v2-steer-input"
                    placeholder={`Steer First Mate on ${activeNode.id}…`}
                    value={steerDraft}
                    onChange={(e) => setSteerDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') handleSteer()
                    }}
                  />
                  <button
                    type="button"
                    className="v2-btn v2-btn-primary v2-btn-sm"
                    onClick={handleSteer}
                  >
                    <Send size={12} />
                    <span>Send</span>
                  </button>
                </div>
              </div>
            </aside>
          )}
        </div>
      )}
    </section>
  )
}
