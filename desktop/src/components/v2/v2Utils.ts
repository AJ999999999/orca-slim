import type { V2DagNode } from '../../types/v2'

export function formatRelativeTime(iso: string): string {
  const ts = Date.parse(iso)
  if (!Number.isFinite(ts)) return ''
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000))
  if (diffSec < 60) return 'just now'
  const diffMin = Math.floor(diffSec / 60)
  if (diffMin < 60) return `${diffMin}m ago`
  const diffHr = Math.floor(diffMin / 60)
  if (diffHr < 24) return `${diffHr}h ago`
  const diffDay = Math.floor(diffHr / 24)
  return `${diffDay}d ago`
}

export function getTimeGreeting(): string {
  const hr = new Date().getHours()
  if (hr < 12) return 'Good morning'
  if (hr < 18) return 'Good afternoon'
  return 'Good evening'
}

export function countDiffLines(diff: string): { added: number; removed: number } {
  if (!diff) return { added: 0, removed: 0 }
  let added = 0
  let removed = 0
  for (const line of diff.split(/\r?\n/)) {
    if (line.startsWith('+++') || line.startsWith('---') || line.startsWith('@@')) continue
    if (line.startsWith('+')) added += 1
    else if (line.startsWith('-')) removed += 1
  }
  return { added, removed }
}

const PHASE_LABELS: Record<string, string> = {
  explore: 'Explore',
  edit: 'Edit',
  verify: 'Verify',
  review: 'Review',
  stage: 'Review',
  guard: 'Guard',
}

export function formatMilestone(phase: string, label: string): { prefix: string; body: string } {
  const key = phase.trim().toLowerCase()
  const prefix = PHASE_LABELS[key] ?? (phase ? phase.charAt(0).toUpperCase() + phase.slice(1) : 'Step')
  const cleaned = label.replace(new RegExp(`^${prefix}\\s*[:\\-–—]\\s*`, 'i'), '').trim()
  return { prefix, body: cleaned || label }
}

export interface PositionedDagNode {
  node: V2DagNode
  col: number
  x: number
  y: number
  w: number
  h: number
}

export interface DagEdgePath {
  id: string
  fromId: string
  toId: string
  d: string
  isCritical: boolean
  isBlocked: boolean
}

export interface DagLayoutResult {
  width: number
  height: number
  colCount: number
  columns: V2DagNode[][]
  nodes: PositionedDagNode[]
  edges: DagEdgePath[]
}

const DAG_COL_WIDTH = 148
const DAG_COL_GAP = 18
const DAG_NODE_HEIGHT = 96
const DAG_ROW_GAP = 18
const DAG_PAD = 14

export function computeDagLayout(nodes: V2DagNode[]): DagLayoutResult {
  if (nodes.length === 0) {
    return { width: 0, height: 0, colCount: 0, columns: [], nodes: [], edges: [] }
  }

  const byId = new Map<string, V2DagNode>(nodes.map((n) => [n.id, n]))
  const levelCache = new Map<string, number>()
  const visiting = new Set<string>()

  const getLevel = (id: string): number => {
    const cached = levelCache.get(id)
    if (cached !== undefined) return cached
    if (visiting.has(id)) return 0
    visiting.add(id)
    const node = byId.get(id)
    let level = 0
    if (node && node.depends_on.length > 0) {
      let maxParent = -1
      for (const dep of node.depends_on) {
        if (byId.has(dep)) {
          maxParent = Math.max(maxParent, getLevel(dep))
        }
      }
      level = maxParent + 1
    }
    visiting.delete(id)
    levelCache.set(id, level)
    return level
  }

  const columns = new Map<number, V2DagNode[]>()
  let maxCol = 0
  for (const n of nodes) {
    const col = getLevel(n.id)
    maxCol = Math.max(maxCol, col)
    const list = columns.get(col)
    if (list) list.push(n)
    else columns.set(col, [n])
  }

  let maxRows = 1
  for (const list of columns.values()) {
    maxRows = Math.max(maxRows, list.length)
  }

  const innerHeight = maxRows * DAG_NODE_HEIGHT + (maxRows - 1) * DAG_ROW_GAP
  const height = innerHeight + DAG_PAD * 2
  const width = (maxCol + 1) * DAG_COL_WIDTH + maxCol * DAG_COL_GAP + DAG_PAD * 2

  const orderedColumns: V2DagNode[][] = []
  const positioned: PositionedDagNode[] = []
  const posById = new Map<string, PositionedDagNode>()

  for (let col = 0; col <= maxCol; col++) {
    const list = columns.get(col) ?? []
    orderedColumns.push(list)
    const colHeight = list.length * DAG_NODE_HEIGHT + Math.max(0, list.length - 1) * DAG_ROW_GAP
    const startY = DAG_PAD + (innerHeight - colHeight) / 2
    const x = DAG_PAD + col * (DAG_COL_WIDTH + DAG_COL_GAP)
    list.forEach((node, idx) => {
      const y = startY + idx * (DAG_NODE_HEIGHT + DAG_ROW_GAP)
      const p: PositionedDagNode = { node, col, x, y, w: DAG_COL_WIDTH, h: DAG_NODE_HEIGHT }
      positioned.push(p)
      posById.set(node.id, p)
    })
  }

  const edges: DagEdgePath[] = []
  for (const target of positioned) {
    for (const depId of target.node.depends_on) {
      const source = posById.get(depId)
      if (!source) continue
      const x1 = source.x + source.w
      const y1 = source.y + source.h / 2
      const x2 = target.x
      const y2 = target.y + target.h / 2
      const dx = Math.max(10, (x2 - x1) * 0.5)
      const d = `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`
      edges.push({
        id: `${source.node.id}->${target.node.id}`,
        fromId: source.node.id,
        toId: target.node.id,
        d,
        isCritical: source.node.is_critical_path && target.node.is_critical_path,
        isBlocked: source.node.status === 'blocked' || target.node.status === 'blocked',
      })
    }
  }

  return { width, height, colCount: maxCol + 1, columns: orderedColumns, nodes: positioned, edges }
}

export function compactModelName(model: string): string {
  const parts = model.split('/')
  const base = parts[parts.length - 1] || model
  return base.replace(/^claude-/, '').replace(/-codex$/, '')
}
