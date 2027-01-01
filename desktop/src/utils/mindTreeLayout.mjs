// Deterministic horizontal left-to-right tree layout & keyboard navigation helpers.
// Pure ESM module (no DOM or TS-only syntax bugs) so `node --test desktop/test/*.test.mjs` imports cleanly.

export const NODE_WIDTH = 228
export const NODE_HEIGHT = 96
export const LEVEL_GAP_X = 64
export const SIBLING_GAP_Y = 18
export const CANVAS_PAD = 40

/**
 * Computes deterministic non-overlapping coordinates and cubic Bezier SVG paths.
 * @param {Array<{id: string, parent_id?: string | null, sort_order: number, status: string, created_at?: string}>} nodes
 * @param {string} rootId
 */
export function computeMindTreeLayout(nodes, rootId) {
  const byId = new Map()
  const childrenMap = new Map()
  for (const n of nodes) {
    byId.set(n.id, n)
    if (n.parent_id) {
      let arr = childrenMap.get(n.parent_id)
      if (!arr) {
        arr = []
        childrenMap.set(n.parent_id, arr)
      }
      arr.push(n.id)
    }
  }
  for (const arr of childrenMap.values()) {
    arr.sort((a, b) => {
      const na = byId.get(a)
      const nb = byId.get(b)
      if (na.sort_order !== nb.sort_order) return na.sort_order - nb.sort_order
      return String(na.created_at ?? '').localeCompare(String(nb.created_at ?? ''))
    })
  }

  const root = byId.get(rootId) ?? nodes[0]
  if (!root) {
    return { positions: [], edges: [], boundsWidth: 400, boundsHeight: 240 }
  }

  const subtreeHeights = new Map()
  const visited = new Set()
  function measure(id) {
    if (visited.has(id)) return NODE_HEIGHT
    visited.add(id)
    const kids = childrenMap.get(id) ?? []
    if (kids.length === 0) {
      subtreeHeights.set(id, NODE_HEIGHT)
      return NODE_HEIGHT
    }
    let total = 0
    for (let i = 0; i < kids.length; i += 1) {
      total += measure(kids[i])
      if (i > 0) total += SIBLING_GAP_Y
    }
    const h = Math.max(NODE_HEIGHT, total)
    subtreeHeights.set(id, h)
    return h
  }
  measure(root.id)

  const positions = []
  const posById = new Map()
  const placed = new Set()

  function place(id, depth, topY) {
    if (placed.has(id)) return
    placed.add(id)
    const subH = subtreeHeights.get(id) ?? NODE_HEIGHT
    const x = CANVAS_PAD + depth * (NODE_WIDTH + LEVEL_GAP_X)
    const y = topY + (subH - NODE_HEIGHT) / 2
    const entry = { id, x, y, width: NODE_WIDTH, height: NODE_HEIGHT, depth }
    positions.push(entry)
    posById.set(id, entry)

    const kids = childrenMap.get(id) ?? []
    let cursorY = topY
    const totalKidsH = kids.reduce((acc, k, idx) => acc + (subtreeHeights.get(k) ?? NODE_HEIGHT) + (idx > 0 ? SIBLING_GAP_Y : 0), 0)
    if (totalKidsH < subH) {
      cursorY += (subH - totalKidsH) / 2
    }
    for (const k of kids) {
      const kh = subtreeHeights.get(k) ?? NODE_HEIGHT
      place(k, depth + 1, cursorY)
      cursorY += kh + SIBLING_GAP_Y
    }
  }
  place(root.id, 0, CANVAS_PAD)

  const edges = []
  for (const n of nodes) {
    if (!n.parent_id) continue
    const from = posById.get(n.parent_id)
    const to = posById.get(n.id)
    if (!from || !to) continue
    const x1 = from.x + from.width
    const y1 = from.y + from.height / 2
    const x2 = to.x
    const y2 = to.y + to.height / 2
    const cx = x1 + (x2 - x1) * 0.5
    const d = `M ${x1} ${y1} C ${cx} ${y1}, ${cx} ${y2}, ${x2} ${y2}`
    edges.push({ id: `${from.id}->${to.id}`, fromId: from.id, toId: to.id, d, status: n.status })
  }

  let maxX = 400
  let maxY = 240
  for (const p of positions) {
    maxX = Math.max(maxX, p.x + p.width + CANVAS_PAD)
    maxY = Math.max(maxY, p.y + p.height + CANVAS_PAD)
  }

  return { positions, edges, boundsWidth: maxX, boundsHeight: maxY }
}

/**
 * Arrow-key navigation across a MindTree.
 * @param {Array<{id: string, parent_id?: string | null, sort_order: number, created_at?: string}>} nodes
 * @param {string} currentId
 * @param {'left' | 'right' | 'up' | 'down'} dir
 * @returns {string | null}
 */
export function findAdjacentMindNode(nodes, currentId, dir) {
  const byId = new Map(nodes.map((n) => [n.id, n]))
  const current = byId.get(currentId)
  if (!current) return null

  const sortedChildren = (parentId) =>
    nodes
      .filter((n) => n.parent_id === parentId)
      .sort((a, b) => {
        if (a.sort_order !== b.sort_order) return a.sort_order - b.sort_order
        return String(a.created_at ?? '').localeCompare(String(b.created_at ?? ''))
      })

  if (dir === 'left') {
    return current.parent_id ?? null
  }
  if (dir === 'right') {
    const kids = sortedChildren(current.id)
    return kids[0]?.id ?? null
  }
  if (!current.parent_id) return null
  const sibs = sortedChildren(current.parent_id)
  const idx = sibs.findIndex((s) => s.id === current.id)
  if (idx < 0) return null
  if (dir === 'up') return idx > 0 ? sibs[idx - 1].id : sibs[sibs.length - 1].id
  if (dir === 'down') return idx < sibs.length - 1 ? sibs[idx + 1].id : sibs[0].id
  return null
}
