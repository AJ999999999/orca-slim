import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
  type WheelEvent as ReactWheelEvent,
} from 'react'
import {
  Check,
  GitBranch,
  Layers,
  ListTree,
  Lock,
  Maximize2,
  MessageSquare,
  Minus,
  Network,
  Plus,
  RefreshCw,
  RotateCcw,
  Send,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useMindTreeStore } from '../../stores/mindTreeStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { MindNodeRecord, MindNodeRole, V2Difficulty } from '../../types/v2'
import { computeMindTreeLayout, findAdjacentMindNode } from '../../utils/mindTreeLayout.mjs'

const ROLE_LABELS: Record<MindNodeRole, string> = {
  root: 'Root',
  explore: 'Explore',
  decision: 'Decision',
  implement: 'Implement',
}

const STATUS_LABELS: Record<string, string> = {
  todo: 'Todo',
  queued: 'Queued',
  running: 'Running',
  waiting: 'Waiting',
  decided: 'Decided',
  rejected: 'Rejected',
}

const BOT_CHOICES: Array<{ id: string; label: string }> = [
  { id: 'lead', label: '@lead' },
  { id: 'worker', label: '@worker' },
  { id: 'ea', label: '@ea' },
]

const DIFF_CHOICES: Array<{ id: V2Difficulty; label: string }> = [
  { id: 'easy', label: 'Easy' },
  { id: 'medium', label: 'Med' },
  { id: 'difficult', label: 'Hard' },
]

type SubDialog = 'none' | 'new_tree' | 'split_options' | 'merge_main'

interface OutlineRow {
  node: MindNodeRecord
  depth: number
}

function buildOutlineRows(nodes: MindNodeRecord[], rootId: string): OutlineRow[] {
  const byParent = new Map<string | null, MindNodeRecord[]>()
  for (const n of nodes) {
    const key = n.parent_id ?? null
    const list = byParent.get(key) ?? []
    list.push(n)
    byParent.set(key, list)
  }
  for (const list of byParent.values()) {
    list.sort((a, b) => a.sort_order - b.sort_order || a.created_at.localeCompare(b.created_at))
  }
  const out: OutlineRow[] = []
  const seen = new Set<string>()
  const walk = (id: string, depth: number) => {
    if (seen.has(id)) return
    const node = nodes.find((n) => n.id === id)
    if (!node) return
    seen.add(id)
    out.push({ node, depth })
    for (const child of byParent.get(id) ?? []) {
      walk(child.id, depth + 1)
    }
  }
  walk(rootId, 0)
  return out
}

export function MindTreeOverlay() {
  const setMindTreeOverlayOpen = useLayoutStore((s) => s.setMindTreeOverlayOpen)
  const setReturnContext = useLayoutStore((s) => s.setReturnContext)
  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const projects = useWorkspaceStore((s) => s.projects)
  const openFlowCard = useV2Store((s) => s.openFlowCard)
  const actOnCard = useV2Store((s) => s.actOnCard)
  const openSessionInLiveChat = useV2Store((s) => s.openSessionInLiveChat)

  const trees = useMindTreeStore((s) => s.trees)
  const snapshot = useMindTreeStore((s) => s.snapshot)
  const selectedNodeId = useMindTreeStore((s) => s.selectedNodeId)
  const viewMode = useMindTreeStore((s) => s.viewMode)
  const busyNodeId = useMindTreeStore((s) => s.busyNodeId)
  const error = useMindTreeStore((s) => s.error)
  const clearError = useMindTreeStore((s) => s.clearError)
  const setViewMode = useMindTreeStore((s) => s.setViewMode)
  const setSelectedNodeId = useMindTreeStore((s) => s.setSelectedNodeId)
  const refreshList = useMindTreeStore((s) => s.refreshList)
  const openTree = useMindTreeStore((s) => s.openTree)
  const createTree = useMindTreeStore((s) => s.createTree)
  const updateTree = useMindTreeStore((s) => s.updateTree)
  const addNode = useMindTreeStore((s) => s.addNode)
  const splitOptions = useMindTreeStore((s) => s.splitOptions)
  const updateNode = useMindTreeStore((s) => s.updateNode)
  const deleteNode = useMindTreeStore((s) => s.deleteNode)
  const dispatchNode = useMindTreeStore((s) => s.dispatchNode)
  const continueNode = useMindTreeStore((s) => s.continueNode)
  const finalizeNode = useMindTreeStore((s) => s.finalizeNode)
  const resetNode = useMindTreeStore((s) => s.resetNode)
  const adoptPending = useMindTreeStore((s) => s.adoptPending)
  const dismissPending = useMindTreeStore((s) => s.dismissPending)
  const redestillNode = useMindTreeStore((s) => s.redestillNode)
  const mergeToMain = useMindTreeStore((s) => s.mergeToMain)
  const promoteCampaign = useMindTreeStore((s) => s.promoteCampaign)

  // Pan & zoom state — preserved across node additions, updates, and deletions.
  const [pan, setPan] = useState({ x: 24, y: 24 })
  const [zoom, setZoom] = useState(1)
  const dragStateRef = useRef<{ active: boolean; startX: number; startY: number; origX: number; origY: number }>({
    active: false,
    startX: 0,
    startY: 0,
    origX: 0,
    origY: 0,
  })
  const spaceDownRef = useRef(false)
  const [mobilePane, setMobilePane] = useState<'canvas' | 'inspector'>('canvas')
  const [subDialog, setSubDialog] = useState<SubDialog>('none')

  // Local inspector drafts synced to active node.
  const [titleDraft, setTitleDraft] = useState('')
  const [promptDraft, setPromptDraft] = useState('')
  const [conclusionDraft, setConclusionDraft] = useState('')
  const [continueDraft, setContinueDraft] = useState('')
  const [rejectOpen, setRejectOpen] = useState(false)
  const [rejectReason, setRejectReason] = useState('')
  const [refsOpen, setRefsOpen] = useState(false)

  // Dialog drafts.
  const [newTreeTitle, setNewTreeTitle] = useState('')
  const [newTreePrompt, setNewTreePrompt] = useState('')
  const [splitText, setSplitText] = useState('')
  const [splitRole, setSplitRole] = useState<MindNodeRole>('decision')
  const [mergePlanDraft, setMergePlanDraft] = useState('')
  const [mergeNotice, setMergeNotice] = useState<string | null>(null)

  useEffect(() => {
    void refreshList()
  }, [refreshList])

  const tree = snapshot?.tree ?? null
  const nodes = snapshot?.nodes ?? []
  const linkedCards = snapshot?.linked_cards ?? {}

  const selectedNode = useMemo(
    () => nodes.find((n) => n.id === selectedNodeId) ?? (tree ? nodes.find((n) => n.id === tree.root_node_id) ?? null : null),
    [nodes, selectedNodeId, tree],
  )

  useEffect(() => {
    if (!selectedNode) return
    setTitleDraft(selectedNode.title)
    setPromptDraft(selectedNode.prompt)
    setConclusionDraft(selectedNode.conclusion)
    setContinueDraft('')
    setRejectOpen(false)
    setRejectReason(selectedNode.reject_reason || '')
  }, [selectedNode?.id, selectedNode?.title, selectedNode?.prompt, selectedNode?.conclusion, selectedNode?.reject_reason])

  useEffect(() => {
    if (tree && subDialog === 'merge_main') {
      setMergePlanDraft(tree.main_plan_md)
      setMergeNotice(null)
    }
  }, [tree, subDialog])

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.code === 'Space' && !(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement)) {
        spaceDownRef.current = true
      }
      if (e.key === 'Escape') {
        if (subDialog !== 'none') {
          e.preventDefault()
          setSubDialog('none')
        } else {
          e.preventDefault()
          setMindTreeOverlayOpen(false)
        }
        return
      }
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLTextAreaElement ||
        e.target instanceof HTMLSelectElement
      ) {
        return
      }
      if (!selectedNode || nodes.length === 0) return
      const dirMap: Record<string, 'left' | 'right' | 'up' | 'down'> = {
        ArrowLeft: 'left',
        ArrowRight: 'right',
        ArrowUp: 'up',
        ArrowDown: 'down',
      }
      const dir = dirMap[e.key]
      if (dir) {
        const nextId = findAdjacentMindNode(nodes, selectedNode.id, dir)
        if (nextId) {
          e.preventDefault()
          setSelectedNodeId(nextId)
        }
      }
    }
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === 'Space') spaceDownRef.current = false
    }
    window.addEventListener('keydown', onKeyDown)
    window.addEventListener('keyup', onKeyUp)
    return () => {
      window.removeEventListener('keydown', onKeyDown)
      window.removeEventListener('keyup', onKeyUp)
    }
  }, [nodes, selectedNode, subDialog, setMindTreeOverlayOpen, setSelectedNodeId])

  const layout = useMemo(() => {
    if (!tree || nodes.length === 0) {
      return { positions: [], edges: [], boundsWidth: 400, boundsHeight: 240 }
    }
    return computeMindTreeLayout(nodes, tree.root_node_id)
  }, [nodes, tree])

  const posById = useMemo(() => new Map(layout.positions.map((p) => [p.id, p])), [layout.positions])
  const outlineRows = useMemo(
    () => (tree ? buildOutlineRows(nodes, tree.root_node_id) : []),
    [nodes, tree],
  )

  const eligibleImplementCount = useMemo(
    () => nodes.filter((n) => n.role === 'implement' && n.status !== 'running' && n.status !== 'rejected').length,
    [nodes],
  )

  const decidedCount = useMemo(
    () => nodes.filter((n) => n.id !== tree?.root_node_id && n.status === 'decided').length,
    [nodes, tree?.root_node_id],
  )
  const rejectedCount = useMemo(
    () => nodes.filter((n) => n.id !== tree?.root_node_id && n.status === 'rejected').length,
    [nodes, tree?.root_node_id],
  )

  const linkedCard = selectedNode?.card_id ? linkedCards[selectedNode.card_id] ?? null : null
  const isBusy = Boolean(selectedNode && busyNodeId === selectedNode.id)
  const isRoot = Boolean(tree && selectedNode && selectedNode.id === tree.root_node_id)
  const isTerminal = selectedNode?.status === 'decided' || selectedNode?.status === 'rejected'

  const handleCanvasPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement
    if (target.closest('.mt-node-card') && !spaceDownRef.current) return
    dragStateRef.current = {
      active: true,
      startX: e.clientX,
      startY: e.clientY,
      origX: pan.x,
      origY: pan.y,
    }
    e.currentTarget.setPointerCapture(e.pointerId)
  }

  const handleCanvasPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragStateRef.current.active) return
    setPan({
      x: dragStateRef.current.origX + (e.clientX - dragStateRef.current.startX),
      y: dragStateRef.current.origY + (e.clientY - dragStateRef.current.startY),
    })
  }

  const handleCanvasPointerUp = () => {
    dragStateRef.current.active = false
  }

  const handleCanvasWheel = (e: ReactWheelEvent<HTMLDivElement>) => {
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault()
      const factor = e.deltaY < 0 ? 1.1 : 0.9
      setZoom((z) => Math.max(0.45, Math.min(1.8, Number((z * factor).toFixed(2)))))
    }
  }

  const handleSaveTitle = () => {
    if (!selectedNode) return
    const trimmed = titleDraft.trim()
    if (trimmed && trimmed !== selectedNode.title) {
      void updateNode({ node_id: selectedNode.id, title: trimmed })
    }
  }

  const handleSavePrompt = () => {
    if (!selectedNode) return
    if (promptDraft !== selectedNode.prompt) {
      void updateNode({ node_id: selectedNode.id, prompt: promptDraft })
    }
  }

  const handleSaveConclusion = () => {
    if (!selectedNode) return
    if (conclusionDraft.trim() !== selectedNode.conclusion.trim()) {
      void updateNode({ node_id: selectedNode.id, conclusion: conclusionDraft.trim() })
    }
  }

  const toggleRefNode = (refId: string) => {
    if (!selectedNode) return
    const cur = selectedNode.ref_node_ids ?? []
    const next = cur.includes(refId)
      ? cur.filter((id) => id !== refId)
      : cur.length < 8
        ? [...cur, refId]
        : cur
    void updateNode({ node_id: selectedNode.id, ref_node_ids: next })
  }

  const handleOpenLiveChat = () => {
    if (!tree || !selectedNode) return
    const ctx = {
      from: 'mindtree' as const,
      treeId: tree.id,
      nodeId: selectedNode.id,
      title: selectedNode.title,
    }
    setReturnContext(ctx)
    setMindTreeOverlayOpen(false)
    void openSessionInLiveChat(
      tree.project_id,
      selectedNode.worktree_id ?? null,
      selectedNode.session_id ?? null,
      ctx,
    )
  }

  const handleCreateTreeSubmit = async () => {
    const title = newTreeTitle.trim()
    if (!title) return
    await createTree({
      project_id: activeProjectId ?? projects[0]?.id,
      title,
      prompt: newTreePrompt.trim() || undefined,
    })
    setNewTreeTitle('')
    setNewTreePrompt('')
    setSubDialog('none')
  }

  const handleSplitSubmit = async () => {
    if (!selectedNode || !splitText.trim()) return
    await splitOptions({ parent_id: selectedNode.id, role: splitRole, raw_text: splitText })
    setSplitText('')
    setSubDialog('none')
  }

  const handleMergeSubmit = async () => {
    if (!tree) return
    await updateTree({ tree_id: tree.id, main_plan_md: mergePlanDraft })
    const res = await mergeToMain(mergePlanDraft)
    if (res) {
      setMergeNotice(`Sent convergence brief to Main Loop session ${res.session_id.slice(0, 8)}`)
    }
  }

  return (
    <div
      className="mt-backdrop"
      data-testid="mindtree-overlay-backdrop"
      onClick={() => setMindTreeOverlayOpen(false)}
    >
      <div
        className="mt-overlay lg-glass-overlay"
        data-testid="mindtree-overlay"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Top Toolbar (calm single row, zero nested blur) */}
        <header className="mt-toolbar">
          <div className="mt-toolbar-left">
            <span className="mt-brand mt-hide-sm">
              <GitBranch size={14} />
              <span>MindTree</span>
            </span>
            {trees.length > 0 && (
              <select
                className="mt-tree-select"
                aria-label="Select MindTree"
                value={tree?.id ?? ''}
                onChange={(e) => {
                  if (e.target.value) void openTree(e.target.value)
                }}
              >
                {trees.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.title}
                  </option>
                ))}
              </select>
            )}
            <button
              type="button"
              className="fd-btn-ghost"
              onClick={() => setSubDialog('new_tree')}
              title="New MindTree"
            >
              <Plus size={13} />
              <span className="mt-hide-sm">New</span>
            </button>
          </div>

          <div className="mt-toolbar-center">
            <div className="mt-seg-track" role="tablist" aria-label="MindTree view mode">
              <button
                type="button"
                role="tab"
                aria-selected={viewMode === 'mindmap'}
                className={`mt-seg-btn ${viewMode === 'mindmap' ? 'active' : ''}`}
                onClick={() => setViewMode('mindmap')}
              >
                <Network size={12} />
                <span>MindMap</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={viewMode === 'outline'}
                className={`mt-seg-btn ${viewMode === 'outline' ? 'active' : ''}`}
                onClick={() => setViewMode('outline')}
              >
                <ListTree size={12} />
                <span>Outline</span>
              </button>
            </div>
          </div>

          <div className="mt-toolbar-right">
            {eligibleImplementCount > 0 && (
              <button
                type="button"
                className="fd-btn-ghost mt-hide-sm"
                onClick={() => void promoteCampaign()}
                title="Dispatch eligible implement leaves in parallel isolated worktrees"
              >
                <Layers size={13} />
                <span className="lg-tabular">Promote ({eligibleImplementCount})</span>
              </button>
            )}
            {tree && (
              <button
                type="button"
                className="fd-btn-ghost mt-hide-sm"
                onClick={() => setSubDialog('merge_main')}
              >
                <Sparkles size={13} />
                <span>Merge to Main</span>
              </button>
            )}
            <button
              type="button"
              className="icon-btn"
              onClick={() => setMindTreeOverlayOpen(false)}
              aria-label="Close MindTree"
            >
              <X size={16} />
            </button>
          </div>
        </header>

        {error && (
          <div className="mt-error-strip" role="alert">
            <span>{error}</span>
            <button type="button" className="icon-btn" onClick={clearError} aria-label="Dismiss error">
              <X size={12} />
            </button>
          </div>
        )}

        {/* Mobile View Switcher (<= 768px) */}
        <div className="mt-mobile-bar">
          <div className="mt-seg-track">
            <button
              type="button"
              className={`mt-seg-btn ${mobilePane === 'canvas' ? 'active' : ''}`}
              onClick={() => setMobilePane('canvas')}
            >
              <span>Map ({nodes.length})</span>
            </button>
            <button
              type="button"
              className={`mt-seg-btn ${mobilePane === 'inspector' ? 'active' : ''}`}
              onClick={() => setMobilePane('inspector')}
            >
              <span>Inspector</span>
            </button>
          </div>
          <div className="mt-seg-track">
            <button
              type="button"
              className={`mt-seg-btn ${viewMode === 'mindmap' ? 'active' : ''}`}
              onClick={() => setViewMode('mindmap')}
              aria-label="MindMap view"
            >
              <Network size={12} />
            </button>
            <button
              type="button"
              className={`mt-seg-btn ${viewMode === 'outline' ? 'active' : ''}`}
              onClick={() => setViewMode('outline')}
              aria-label="Outline view"
            >
              <ListTree size={12} />
            </button>
          </div>
        </div>

        {/* Main Split: Matte Graph/Outline + Slim Right Node Inspector */}
        {!tree ? (
          <div className="mt-empty">
            <GitBranch size={22} />
            <span>No MindTree yet — break a complex decision into Explore, Decision, and Implement branches.</span>
            <button
              type="button"
              className="mt-primary-cta"
              onClick={() => setSubDialog('new_tree')}
            >
              <Plus size={14} />
              <span>Create First MindTree</span>
            </button>
          </div>
        ) : (
          <div className={`mt-body mobile-${mobilePane}`}>
            <div className="mt-stage-pane">
              {viewMode === 'mindmap' ? (
                <div
                  className="mt-canvas"
                  data-testid="mindtree-canvas"
                  onPointerDown={handleCanvasPointerDown}
                  onPointerMove={handleCanvasPointerMove}
                  onPointerUp={handleCanvasPointerUp}
                  onPointerCancel={handleCanvasPointerUp}
                  onWheel={handleCanvasWheel}
                >
                  <div
                    className="mt-canvas-world"
                    style={{
                      width: `${layout.boundsWidth}px`,
                      height: `${layout.boundsHeight}px`,
                      transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                      transformOrigin: '0 0',
                    }}
                  >
                    <svg
                      className="mt-edges-svg"
                      width={layout.boundsWidth}
                      height={layout.boundsHeight}
                      aria-hidden="true"
                    >
                      {layout.edges.map((edge) => (
                        <path
                          key={edge.id}
                          d={edge.d}
                          className={`mt-edge mt-edge-${edge.status}`}
                        />
                      ))}
                    </svg>

                    {nodes.map((node) => {
                      const pos = posById.get(node.id)
                      if (!pos) return null
                      const isSel = selectedNode?.id === node.id
                      return (
                        <button
                          key={node.id}
                          type="button"
                          className={`mt-node-card mt-status-${node.status} ${isSel ? 'selected' : ''}`}
                          style={{
                            left: `${pos.x}px`,
                            top: `${pos.y}px`,
                            width: `${pos.width}px`,
                            height: `${pos.height}px`,
                          }}
                          onClick={() => {
                            setSelectedNodeId(node.id)
                            setMobilePane('inspector')
                          }}
                        >
                          <div className="mt-node-top">
                            <span className={`mt-role-pill mt-role-${node.role}`}>
                              {ROLE_LABELS[node.role] ?? node.role}
                            </span>
                            <span className="mt-node-flags">
                              {node.pending_auto_conclusion && (
                                <span className="mt-dot-pending" title="Pending auto-conclusion" />
                              )}
                              {node.card_id && (
                                <span className="mt-dot-card" title="Linked Flow Card" />
                              )}
                              <span className={`mt-status-dot mt-dot-${node.status}`} />
                            </span>
                          </div>
                          <div className="mt-node-title truncate">{node.title}</div>
                          <div className="mt-node-conclusion truncate">
                            {node.status === 'rejected' && node.reject_reason
                              ? `Dead end: ${node.reject_reason}`
                              : node.conclusion || (node.status === 'running' ? 'Running worker…' : STATUS_LABELS[node.status] ?? node.status)}
                          </div>
                        </button>
                      )
                    })}
                  </div>

                  {/* Matte Zoom Controls (no blur inside overlay) */}
                  <div className="mt-zoom-pill">
                    <button
                      type="button"
                      className="mt-zoom-btn"
                      onClick={() => setZoom((z) => Math.max(0.45, Number((z - 0.1).toFixed(2))))}
                      aria-label="Zoom out"
                    >
                      <Minus size={12} />
                    </button>
                    <span className="mt-zoom-readout lg-tabular">{Math.round(zoom * 100)}%</span>
                    <button
                      type="button"
                      className="mt-zoom-btn"
                      onClick={() => setZoom((z) => Math.min(1.8, Number((z + 0.1).toFixed(2))))}
                      aria-label="Zoom in"
                    >
                      <Plus size={12} />
                    </button>
                    <button
                      type="button"
                      className="mt-zoom-btn"
                      onClick={() => {
                        setPan({ x: 24, y: 24 })
                        setZoom(1)
                      }}
                      aria-label="Reset zoom"
                    >
                      <Maximize2 size={11} />
                    </button>
                  </div>
                </div>
              ) : (
                <div className="mt-outline" data-testid="mindtree-outline">
                  {outlineRows.map(({ node, depth }) => (
                    <div
                      key={node.id}
                      className={`mt-outline-row ${selectedNode?.id === node.id ? 'selected' : ''}`}
                      style={{ paddingLeft: `calc(var(--space-3) + ${depth} * var(--space-5))` }}
                      onClick={() => {
                        setSelectedNodeId(node.id)
                        setMobilePane('inspector')
                      }}
                    >
                      <span className={`mt-status-dot mt-dot-${node.status}`} />
                      <span className={`mt-role-pill mt-role-${node.role}`}>
                        {ROLE_LABELS[node.role] ?? node.role}
                      </span>
                      <span className="mt-outline-title truncate">{node.title}</span>
                      <span className="mt-outline-summary truncate">
                        {node.status === 'rejected' && node.reject_reason
                          ? node.reject_reason
                          : node.conclusion || STATUS_LABELS[node.status]}
                      </span>
                      <button
                        type="button"
                        className="mt-outline-add"
                        title="Add child branch"
                        onClick={(e) => {
                          e.stopPropagation()
                          void addNode({ parent_id: node.id, role: 'explore', title: 'New branch' })
                        }}
                      >
                        <Plus size={12} />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Slim Right Node Inspector (matte single layer) */}
            {selectedNode && (
              <aside className="mt-inspector" data-testid="mindtree-inspector">
                <div className="mt-insp-head">
                  {isRoot ? (
                    <span className="mt-role-pill mt-role-root">Root</span>
                  ) : (
                    <select
                      className="mt-role-select"
                      aria-label="Branch role"
                      value={selectedNode.role}
                      onChange={(e) =>
                        void updateNode({ node_id: selectedNode.id, role: e.target.value as MindNodeRole })
                      }
                    >
                      <option value="explore">Explore (read-only)</option>
                      <option value="decision">Decision (fork)</option>
                      <option value="implement">Implement (worktree)</option>
                    </select>
                  )}
                  <span className={`mt-status-pill mt-st-${selectedNode.status}`}>
                    {STATUS_LABELS[selectedNode.status] ?? selectedNode.status}
                  </span>
                  <span className="mt-dispatch-count lg-tabular" title="Dispatch count">
                    #{selectedNode.dispatch_count}
                  </span>
                </div>

                <label className="mt-field">
                  <span className="mt-label">Title</span>
                  <input
                    className="mt-input"
                    value={titleDraft}
                    onChange={(e) => setTitleDraft(e.target.value)}
                    onBlur={handleSaveTitle}
                  />
                </label>

                <label className="mt-field">
                  <span className="mt-label">Prompt / Scope</span>
                  <textarea
                    className="mt-textarea"
                    rows={2}
                    value={promptDraft}
                    placeholder="What should this branch explore, decide, or build?"
                    onChange={(e) => setPromptDraft(e.target.value)}
                    onBlur={handleSavePrompt}
                  />
                </label>

                <div className="mt-field">
                  <div className="mt-label-row">
                    <span className="mt-label">1-Line Conclusion</span>
                    {selectedNode.conclusion_edited_by_user && (
                      <span className="mt-edited-chip">Human-edited</span>
                    )}
                  </div>
                  <textarea
                    className="mt-textarea"
                    rows={2}
                    value={conclusionDraft}
                    placeholder="Auto-distilled from Flow Card (or type your own)…"
                    onChange={(e) => setConclusionDraft(e.target.value)}
                    onBlur={handleSaveConclusion}
                    onKeyDown={(e) => {
                      if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') handleSaveConclusion()
                    }}
                  />
                  {selectedNode.pending_auto_conclusion && (
                    <div className="mt-pending-strip" data-testid="mindtree-pending-conclusion">
                      <div className="mt-pending-text">{selectedNode.pending_auto_conclusion}</div>
                      <div className="mt-pending-actions">
                        <button
                          type="button"
                          className="fd-btn-ghost"
                          onClick={() => void adoptPending(selectedNode.id)}
                        >
                          <Check size={11} />
                          <span>Adopt</span>
                        </button>
                        <button
                          type="button"
                          className="fd-btn-ghost"
                          onClick={() => void dismissPending(selectedNode.id)}
                        >
                          <X size={11} />
                          <span>Dismiss</span>
                        </button>
                      </div>
                    </div>
                  )}
                </div>

                {/* Visible @bot + Easy | Med | Hard + Ref nodes */}
                <div className="mt-exec-box">
                  <div className="mt-exec-row">
                    <div className="mt-mini-seg" aria-label="Target bot">
                      {BOT_CHOICES.map((b) => (
                        <button
                          key={b.id}
                          type="button"
                          className={`mt-mini-btn ${(selectedNode.bot_id ?? (selectedNode.role === 'implement' ? 'worker' : 'lead')) === b.id ? 'active' : ''}`}
                          onClick={() => void updateNode({ node_id: selectedNode.id, bot_id: b.id })}
                        >
                          {b.label}
                        </button>
                      ))}
                    </div>
                    <div className="mt-mini-seg" aria-label="Difficulty tier">
                      {DIFF_CHOICES.map((d) => (
                        <button
                          key={d.id}
                          type="button"
                          className={`mt-mini-btn ${selectedNode.difficulty === d.id ? 'active' : ''}`}
                          onClick={() => void updateNode({ node_id: selectedNode.id, difficulty: d.id })}
                        >
                          {d.label}
                        </button>
                      ))}
                    </div>
                  </div>

                  {selectedNode.dispatch_count > 0 && (
                    <input
                      className="mt-input"
                      placeholder="Follow-up instruction to continue in same session…"
                      value={continueDraft}
                      onChange={(e) => setContinueDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' && continueDraft.trim()) {
                          void continueNode({
                            node_id: selectedNode.id,
                            message: continueDraft.trim(),
                            bot_id: selectedNode.bot_id ?? undefined,
                            difficulty: selectedNode.difficulty,
                          })
                          setContinueDraft('')
                        }
                      }}
                    />
                  )}

                  <div className="mt-exec-actions">
                    <button
                      type="button"
                      className="mt-primary-cta"
                      disabled={isBusy}
                      onClick={() => {
                        if (selectedNode.dispatch_count > 0 && continueDraft.trim()) {
                          void continueNode({
                            node_id: selectedNode.id,
                            message: continueDraft.trim(),
                            bot_id: selectedNode.bot_id ?? undefined,
                            difficulty: selectedNode.difficulty,
                          })
                          setContinueDraft('')
                        } else {
                          void dispatchNode({
                            node_id: selectedNode.id,
                            bot_id: selectedNode.bot_id ?? undefined,
                            difficulty: selectedNode.difficulty,
                          })
                        }
                      }}
                    >
                      <Send size={13} />
                      <span>
                        {isBusy
                          ? 'Working…'
                          : selectedNode.dispatch_count > 0
                            ? 'Continue'
                            : 'Dispatch'}
                      </span>
                    </button>
                    <button
                      type="button"
                      className="fd-btn-ghost"
                      onClick={() => setRefsOpen((v) => !v)}
                    >
                      <span className="lg-tabular">Refs ({selectedNode.ref_node_ids?.length ?? 0})</span>
                    </button>
                  </div>

                  {refsOpen && (
                    <div className="mt-refs-list">
                      {nodes
                        .filter((n) => n.id !== selectedNode.id)
                        .map((n) => {
                          const checked = selectedNode.ref_node_ids?.includes(n.id) ?? false
                          return (
                            <label key={n.id} className="mt-ref-item">
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={() => toggleRefNode(n.id)}
                              />
                              <span className="truncate">{n.title}</span>
                            </label>
                          )
                        })}
                    </div>
                  )}
                </div>

                {/* Linked Flow Card Summary */}
                {linkedCard && (
                  <div className="mt-card-box">
                    <div className="mt-card-box-top">
                      <span className="mt-role-pill mt-role-decision">{linkedCard.kind.replace('_', ' ')}</span>
                      <span className="mt-label">{linkedCard.status}</span>
                    </div>
                    <div className="mt-card-box-done">{linkedCard.done}</div>
                    {linkedCard.proof && (
                      <div className="mt-card-box-proof">{linkedCard.proof}</div>
                    )}
                    <div className="mt-card-box-actions">
                      {linkedCard.isolated_worktree &&
                        linkedCard.card_status === 'inbox' &&
                        linkedCard.can_quick_approve &&
                        linkedCard.kind !== 'decision_fork' &&
                        linkedCard.kind !== 'briefing' && (
                          <button
                            type="button"
                            className="fd-btn-emerald"
                            onClick={() => actOnCard(linkedCard.id, 'approve')}
                          >
                            <Check size={12} />
                            <span>Approve &amp; Merge</span>
                          </button>
                        )}
                      <button
                        type="button"
                        className="fd-btn-ghost"
                        onClick={() => {
                          setMindTreeOverlayOpen(false)
                          openFlowCard(linkedCard.id)
                        }}
                      >
                        <span>Open Card</span>
                      </button>
                      <button
                        type="button"
                        className="fd-btn-ghost"
                        title="Re-extract 1-line conclusion"
                        onClick={() => void redestillNode(selectedNode.id)}
                      >
                        <RefreshCw size={12} />
                        <span>Re-distill</span>
                      </button>
                    </div>
                  </div>
                )}

                {/* Branch Lifecycle Controls */}
                <div className="mt-lifecycle">
                  <div className="mt-lifecycle-row">
                    <button
                      type="button"
                      className="fd-btn-ghost"
                      onClick={() =>
                        void addNode({
                          parent_id: selectedNode.id,
                          role: selectedNode.role === 'decision' ? 'implement' : 'explore',
                          title: 'New branch',
                        })
                      }
                    >
                      <Plus size={12} />
                      <span>Child</span>
                    </button>
                    <button
                      type="button"
                      className="fd-btn-ghost"
                      onClick={() => setSubDialog('split_options')}
                    >
                      <GitBranch size={12} />
                      <span>Split Options</span>
                    </button>
                    <button type="button" className="fd-btn-ghost" onClick={handleOpenLiveChat}>
                      <MessageSquare size={12} />
                      <span>Live Chat</span>
                    </button>
                  </div>

                  <div className="mt-lifecycle-row">
                    {isTerminal ? (
                      <button
                        type="button"
                        className="fd-btn-ghost"
                        onClick={() => void resetNode(selectedNode.id)}
                      >
                        <RotateCcw size={12} />
                        <span>Unlock</span>
                      </button>
                    ) : (
                      <>
                        <button
                          type="button"
                          className="fd-btn-emerald"
                          onClick={() =>
                            void finalizeNode({
                              node_id: selectedNode.id,
                              status: 'decided',
                              conclusion: conclusionDraft.trim() || undefined,
                            })
                          }
                        >
                          <Lock size={12} />
                          <span>Lock</span>
                        </button>
                        <button
                          type="button"
                          className="fd-btn-danger"
                          onClick={() => setRejectOpen((v) => !v)}
                        >
                          <X size={12} />
                          <span>Reject</span>
                        </button>
                      </>
                    )}
                    {!isRoot && (
                      <button
                        type="button"
                        className="fd-btn-danger"
                        title="Delete branch subtree"
                        onClick={() => void deleteNode(selectedNode.id)}
                      >
                        <Trash2 size={12} />
                        <span>Delete</span>
                      </button>
                    )}
                  </div>

                  {rejectOpen && !isTerminal && (
                    <div className="mt-reject-box">
                      <input
                        className="mt-input"
                        placeholder="Why reject? Stored as dead_end anti-pattern…"
                        value={rejectReason}
                        onChange={(e) => setRejectReason(e.target.value)}
                      />
                      <button
                        type="button"
                        className="fd-btn-danger"
                        onClick={() => {
                          void finalizeNode({
                            node_id: selectedNode.id,
                            status: 'rejected',
                            reject_reason: rejectReason.trim() || 'Rejected approach',
                          })
                          setRejectOpen(false)
                        }}
                      >
                        <span>Confirm Reject</span>
                      </button>
                    </div>
                  )}
                </div>
              </aside>
            )}
          </div>
        )}

        {/* Matte Sub-Dialogs (zero nested blur) */}
        {subDialog !== 'none' && (
          <div className="mt-submodal-backdrop" onClick={() => setSubDialog('none')}>
            <div className="mt-submodal" onClick={(e) => e.stopPropagation()}>
              {subDialog === 'new_tree' && (
                <>
                  <div className="mt-submodal-head">
                    <h3>New MindTree</h3>
                    <button type="button" className="icon-btn" onClick={() => setSubDialog('none')} aria-label="Close">
                      <X size={14} />
                    </button>
                  </div>
                  <label className="mt-field">
                    <span className="mt-label">Topic</span>
                    <input
                      className="mt-input"
                      autoFocus
                      placeholder="e.g. Auth session refresh architecture"
                      value={newTreeTitle}
                      onChange={(e) => setNewTreeTitle(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') void handleCreateTreeSubmit()
                      }}
                    />
                  </label>
                  <label className="mt-field">
                    <span className="mt-label">Initial context (optional)</span>
                    <textarea
                      className="mt-textarea"
                      rows={3}
                      value={newTreePrompt}
                      onChange={(e) => setNewTreePrompt(e.target.value)}
                    />
                  </label>
                  <div className="mt-submodal-actions">
                    <button type="button" className="fd-btn-ghost" onClick={() => setSubDialog('none')}>
                      <span>Cancel</span>
                    </button>
                    <button
                      type="button"
                      className="mt-primary-cta"
                      disabled={!newTreeTitle.trim()}
                      onClick={() => void handleCreateTreeSubmit()}
                    >
                      <span>Create</span>
                    </button>
                  </div>
                </>
              )}

              {subDialog === 'split_options' && (
                <>
                  <div className="mt-submodal-head">
                    <h3>Split Options into Branches</h3>
                    <button type="button" className="icon-btn" onClick={() => setSubDialog('none')} aria-label="Close">
                      <X size={14} />
                    </button>
                  </div>
                  <label className="mt-field">
                    <span className="mt-label">Branch role</span>
                    <select
                      className="mt-role-select"
                      value={splitRole}
                      onChange={(e) => setSplitRole(e.target.value as MindNodeRole)}
                    >
                      <option value="explore">Explore</option>
                      <option value="decision">Decision</option>
                      <option value="implement">Implement</option>
                    </select>
                  </label>
                  <label className="mt-field">
                    <span className="mt-label">Paste bullets or numbered options</span>
                    <textarea
                      className="mt-textarea"
                      rows={5}
                      autoFocus
                      placeholder={'1. Option A: Fast minimal change\n2. Option B: Full refactor'}
                      value={splitText}
                      onChange={(e) => setSplitText(e.target.value)}
                    />
                  </label>
                  <div className="mt-submodal-actions">
                    <button type="button" className="fd-btn-ghost" onClick={() => setSubDialog('none')}>
                      <span>Cancel</span>
                    </button>
                    <button
                      type="button"
                      className="mt-primary-cta"
                      disabled={!splitText.trim()}
                      onClick={() => void handleSplitSubmit()}
                    >
                      <span>Create Branches</span>
                    </button>
                  </div>
                </>
              )}

              {subDialog === 'merge_main' && tree && (
                <>
                  <div className="mt-submodal-head">
                    <h3>Merge to Project Main Loop</h3>
                    <button type="button" className="icon-btn" onClick={() => setSubDialog('none')} aria-label="Close">
                      <X size={14} />
                    </button>
                  </div>
                  <div className="mt-merge-stats lg-tabular">
                    <span>{decidedCount} decided outcome(s)</span>
                    <span>{rejectedCount} dead-end guardrail(s)</span>
                  </div>
                  <label className="mt-field">
                    <span className="mt-label">Main plan summary (sent with locked outcomes)</span>
                    <textarea
                      className="mt-textarea"
                      rows={5}
                      value={mergePlanDraft}
                      onChange={(e) => setMergePlanDraft(e.target.value)}
                    />
                  </label>
                  {mergeNotice && <div className="mt-merge-notice">{mergeNotice}</div>}
                  <div className="mt-submodal-actions">
                    <button type="button" className="fd-btn-ghost" onClick={() => setSubDialog('none')}>
                      <span>Close</span>
                    </button>
                    <button
                      type="button"
                      className="mt-primary-cta"
                      onClick={() => void handleMergeSubmit()}
                    >
                      <Send size={13} />
                      <span>Send to Main Loop</span>
                    </button>
                  </div>
                </>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
