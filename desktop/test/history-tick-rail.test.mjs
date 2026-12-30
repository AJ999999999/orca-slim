import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { buildHistoryTickNodes } = await import('../src/utils/tickRailBuckets.ts')

function makeItems(count) {
  return Array.from({ length: count }, (_, i) => ({
    id: `item-${i}`,
    title: `Task ${i + 1}`,
    timestamp: 1_700_000_000_000 + i * 60_000,
    onSelect: () => {},
  }))
}

describe('buildHistoryTickNodes (AGY adaptive tick rail)', () => {
  it('handles 0, 1, and 16 items as individual dots without compression', () => {
    assert.deepEqual(buildHistoryTickNodes([], null), [])

    const one = buildHistoryTickNodes(makeItems(1), 'item-0')
    assert.equal(one.length, 1)
    assert.equal(one[0].kind, 'dot')
    assert.equal(one[0].index, 0)
    assert.equal(one[0].isActive, true)

    const sixteen = buildHistoryTickNodes(makeItems(16), 'item-15')
    assert.equal(sixteen.length, 16)
    assert.equal(sixteen.every((n) => n.kind === 'dot'), true)
    assert.equal(sixteen[15].isActive, true)
    assert.equal(sixteen[0].isActive, false)
  })

  it('compresses 17 items into 1 anchor + 1 bucket(1) + 15 dots', () => {
    const nodes = buildHistoryTickNodes(makeItems(17), 'item-1')
    assert.equal(nodes.length, 17)
    assert.equal(nodes[0].kind, 'anchor')
    assert.equal(nodes[0].index, 0)
    assert.equal(nodes[1].kind, 'bucket')
    assert.equal(nodes[1].startIndex, 1)
    assert.equal(nodes[1].endIndex, 1)
    assert.equal(nodes[1].items.length, 1)
    assert.equal(nodes[1].containsActive, true)

    const dots = nodes.slice(2)
    assert.equal(dots.length, 15)
    assert.equal(dots.every((n) => n.kind === 'dot'), true)
    assert.equal(dots[0].index, 2)
    assert.equal(dots[14].index, 16)
  })

  it('compresses 48 items into 1 anchor + 2 buckets(16, 16) + 15 dots', () => {
    const nodes = buildHistoryTickNodes(makeItems(48), 'item-20')
    const anchors = nodes.filter((n) => n.kind === 'anchor')
    const buckets = nodes.filter((n) => n.kind === 'bucket')
    const dots = nodes.filter((n) => n.kind === 'dot')

    assert.equal(anchors.length, 1)
    assert.equal(buckets.length, 2)
    assert.equal(dots.length, 15)

    assert.equal(buckets[0].startIndex, 1)
    assert.equal(buckets[0].endIndex, 16)
    assert.equal(buckets[0].items.length, 16)
    assert.equal(buckets[0].containsActive, false)

    assert.equal(buckets[1].startIndex, 17)
    assert.equal(buckets[1].endIndex, 32)
    assert.equal(buckets[1].items.length, 16)
    assert.equal(buckets[1].containsActive, true)

    assert.equal(dots[0].index, 33)
    assert.equal(dots[14].index, 47)
  })

  it('compresses 100 items into 1 anchor + 6 buckets(84 items) + 15 dots', () => {
    const nodes = buildHistoryTickNodes(makeItems(100), 'item-0')
    assert.equal(nodes[0].kind, 'anchor')
    assert.equal(nodes[0].isActive, true)

    const buckets = nodes.filter((n) => n.kind === 'bucket')
    assert.equal(buckets.length, 6)
    const sizes = buckets.map((b) => b.items.length)
    assert.deepEqual(sizes, [16, 16, 16, 16, 16, 4])
    assert.equal(buckets[5].startIndex, 81)
    assert.equal(buckets[5].endIndex, 84)

    const dots = nodes.filter((n) => n.kind === 'dot')
    assert.equal(dots.length, 15)
    assert.equal(dots[0].index, 85)
    assert.equal(dots[14].index, 99)
  })
})
