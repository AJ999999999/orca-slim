export interface MindTreeNodeLike {
  id: string
  parent_id?: string | null
  sort_order: number
  status?: string
  created_at?: string
}

export interface MindTreeNodePosition {
  id: string
  x: number
  y: number
  width: number
  height: number
  depth: number
}

export interface MindTreeEdgePath {
  id: string
  fromId: string
  toId: string
  d: string
  status?: string
}

export interface MindTreeLayoutResult {
  positions: MindTreeNodePosition[]
  edges: MindTreeEdgePath[]
  boundsWidth: number
  boundsHeight: number
}

export const NODE_WIDTH: number
export const NODE_HEIGHT: number
export const LEVEL_GAP_X: number
export const SIBLING_GAP_Y: number
export const CANVAS_PAD: number

export function computeMindTreeLayout(
  nodes: MindTreeNodeLike[],
  rootId: string,
): MindTreeLayoutResult

export function findAdjacentMindNode(
  nodes: MindTreeNodeLike[],
  currentId: string,
  dir: 'left' | 'right' | 'up' | 'down',
): string | null
