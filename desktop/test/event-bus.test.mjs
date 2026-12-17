import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { OrcaEventBus } = await import('../src/events/eventBus.ts')

function createMockWindow() {
  const rpcCalls = []
  let bridgeListener = null
  const mockWin = {
    orca: {
      rpc: async (method, params = {}) => {
        rpcCalls.push({ method, params })
        return { ok: true }
      },
      onEvent: (cb) => {
        bridgeListener = cb
        return () => {
          bridgeListener = null
        }
      },
    },
  }
  return {
    mockWin,
    rpcCalls,
    emit: (ev) => bridgeListener?.(ev),
  }
}

describe('OrcaEventBus ref-counted subscriptions & reconnect re-subscribe', () => {
  it('merges filters across subscribers, narrows on partial unsubscribe, and unsubscribes on last removal', async () => {
    const { mockWin, rpcCalls, emit } = createMockWindow()
    const prevWindow = globalThis.window
    globalThis.window = mockWin

    const bus = new OrcaEventBus()
    try {
      const receivedA = []
      const receivedB = []

      const unsubA = bus.subscribe('pty.output', (ev) => receivedA.push(ev.pty_id), {
        pty_ids: ['pty-1'],
      })
      const unsubB = bus.subscribe('pty.output', (ev) => receivedB.push(ev.pty_id), {
        pty_ids: ['pty-2'],
      })

      assert.equal(rpcCalls.length, 2)
      assert.equal(rpcCalls[0].method, 'rpc.subscribe')
      assert.deepEqual(rpcCalls[0].params.filters, { pty_ids: ['pty-1'] })
      assert.equal(rpcCalls[1].method, 'rpc.subscribe')
      assert.deepEqual(rpcCalls[1].params.filters, { pty_ids: ['pty-1', 'pty-2'] })

      // Emit events and verify local filter routing
      emit({
        method: 'pty.output',
        params: { pty_id: 'pty-1', seq: 1, data_b64: '', cols: 80, rows: 24, exited: false },
      })
      emit({
        method: 'pty.output',
        params: { pty_id: 'pty-2', seq: 2, data_b64: '', cols: 80, rows: 24, exited: false },
      })
      assert.deepEqual(receivedA, ['pty-1'])
      assert.deepEqual(receivedB, ['pty-2'])

      // Unsubscribe A -> should NOT unsubscribe topic, should narrow filter to pty-2
      unsubA()
      assert.equal(rpcCalls.length, 3)
      assert.equal(rpcCalls[2].method, 'rpc.subscribe')
      assert.deepEqual(rpcCalls[2].params.filters, { pty_ids: ['pty-2'] })

      // Unsubscribe B -> last subscriber removed -> sends rpc.unsubscribe
      unsubB()
      assert.equal(rpcCalls.length, 4)
      assert.equal(rpcCalls[3].method, 'rpc.unsubscribe')
      assert.deepEqual(rpcCalls[3].params, { topics: ['pty.output'] })
    } finally {
      bus.dispose()
      globalThis.window = prevWindow
    }
  })

  it('automatically re-subscribes all active daemon topics on bridge reconnect', async () => {
    const { mockWin, rpcCalls, emit } = createMockWindow()
    const prevWindow = globalThis.window
    globalThis.window = mockWin

    const bus = new OrcaEventBus()
    try {
      const unsubGit = bus.subscribe('git.changed', () => {}, { worktree_ids: ['wt-1'] })
      const unsubAcp = bus.subscribe('acp.event', () => {}, { session_ids: ['sess-1'] })
      rpcCalls.length = 0

      // Simulate disconnect then reconnect
      emit({ method: 'bridge.status', params: { state: 'reconnecting' } })
      assert.equal(bus.getBridgeStatus(), 'reconnecting')
      assert.equal(rpcCalls.length, 0)

      emit({ method: 'bridge.status', params: { state: 'connected' } })
      assert.equal(bus.getBridgeStatus(), 'connected')
      assert.equal(rpcCalls.length, 1)
      assert.equal(rpcCalls[0].method, 'rpc.subscribe')
      assert.deepEqual(rpcCalls[0].params.topics.slice().sort(), ['acp.event', 'git.changed'])
      assert.deepEqual(rpcCalls[0].params.filters, {
        session_ids: ['sess-1'],
        worktree_ids: ['wt-1'],
      })

      unsubGit()
      unsubAcp()
    } finally {
      bus.dispose()
      globalThis.window = prevWindow
    }
  })
})
