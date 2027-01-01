import assert from 'node:assert/strict'
import test from 'node:test'
import {
  computeMindTreeLayout,
  findAdjacentMindNode,
} from '../src/utils/mindTreeLayout.mjs'

function sampleNodes() {
  return [
    { id: 'root', parent_id: null, sort_order: 0, status: 'waiting', created_at: '2026-12-30T00:00:00Z' },
    { id: 'a', parent_id: 'root', sort_order: 0, status: 'decided', created_at: '2026-12-30T00:01:00Z' },
    { id: 'b', parent_id: 'root', sort_order: 1, status: 'waiting', created_at: '2026-12-30T00:02:00Z' },
    { id: 'b1', parent_id: 'b', sort_order: 0, status: 'running', created_at: '2026-12-30T00:03:00Z' },
    { id: 'b2', parent_id: 'b', sort_order: 1, status: 'rejected', created_at: '2026-12-30T00:04:00Z' },
  ]
}

test('computeMindTreeLayout produces deterministic non-overlapping boxes and Bezier edges', () => {
  const nodes = sampleNodes()
  const layout = computeMindTreeLayout(nodes, 'root')
  assert.equal(layout.positions.length, 5)
  assert.equal(layout.edges.length, 4)

  // Depth advances strictly left-to-right.
  const byId = new Map(layout.positions.map((p) => [p.id, p]))
  assert.ok(byId.get('root').x < byId.get('a').x)
  assert.ok(byId.get('b').x < byId.get('b1').x)

  // Zero bounding-box overlap between any pair of nodes.
  for (let i = 0; i < layout.positions.length; i += 1) {
    for (let j = i + 1; j < layout.positions.length; j += 1) {
      const p1 = layout.positions[i]
      const p2 = layout.positions[j]
      const overlaps =
        p1.x < p2.x + p2.width &&
        p1.x + p1.width > p2.x &&
        p1.y < p2.y + p2.height &&
        p1.y + p1.height > p2.y
      assert.equal(overlaps, false, `nodes ${p1.id} and ${p2.id} overlap`)
    }
  }

  for (const edge of layout.edges) {
    assert.ok(edge.d.startsWith('M ') && edge.d.includes(' C '))
  }
})

test('findAdjacentMindNode handles arrows across parent, child, and siblings', () => {
  const nodes = sampleNodes()
  assert.equal(findAdjacentMindNode(nodes, 'root', 'right'), 'a')
  assert.equal(findAdjacentMindNode(nodes, 'root', 'left'), null)
  assert.equal(findAdjacentMindNode(nodes, 'a', 'down'), 'b')
  assert.equal(findAdjacentMindNode(nodes, 'a', 'up'), 'b')
  assert.equal(findAdjacentMindNode(nodes, 'b', 'right'), 'b1')
  assert.equal(findAdjacentMindNode(nodes, 'b2', 'left'), 'b')
  assert.equal(findAdjacentMindNode(nodes, 'b2', 'up'), 'b1')
})
