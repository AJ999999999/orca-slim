import assert from 'node:assert/strict'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { describe, it } from 'node:test'
import { DaemonConnection } from '../electron/daemon-connection.mjs'

function uniqueEndpoint(label) {
  const token = `${process.pid}-${Date.now()}-${Math.random().toString(16).slice(2)}`
  if (process.platform === 'win32') {
    return `\\\\.\\pipe\\orca-slim-test-${label}-${token}`
  }
  return path.join(os.tmpdir(), `orca-slim-test-${label}-${token}.sock`)
}

function startMockServer(endpoint, onConnection) {
  return new Promise((resolve, reject) => {
    const server = net.createServer(onConnection)
    server.once('error', reject)
    server.listen(endpoint, () => resolve(server))
  })
}

function closeServer(server) {
  return new Promise((resolve) => server.close(() => resolve()))
}

describe('DaemonConnection duplex NDJSON framing', () => {
  it('multiplexes out-of-order RPC IDs, handles fragmented frames, and routes push notifications', async () => {
    const endpoint = uniqueEndpoint('duplex')
    const events = []
    let serverSock = null

    const server = await startMockServer(endpoint, (sock) => {
      serverSock = sock
      let buf = ''
      const held = []
      sock.on('data', (chunk) => {
        buf += chunk.toString('utf8')
        for (let i = buf.indexOf('\n'); i !== -1; i = buf.indexOf('\n')) {
          const line = buf.slice(0, i).trim()
          buf = buf.slice(i + 1)
          if (!line) continue
          const req = JSON.parse(line)
          if (req.method === 'slow.op') {
            held.push(req)
          } else if (req.method === 'fast.op') {
            // Emit a push notification split across two TCP/pipe chunks
            const push = JSON.stringify({
              jsonrpc: '2.0',
              method: 'acp.event',
              params: { session_id: 's1', seq: 1, event: { type: 'text_delta', text: 'hi' } },
            }) + '\n'
            sock.write(push.slice(0, 18))
            setTimeout(() => {
              sock.write(push.slice(18))
              // Reply to fast.op BEFORE slow.op (out-of-order multiplexed response)
              sock.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result: { fast: true } }) + '\n')
              // Now reply to slow.op
              const slow = held.shift()
              if (slow) {
                sock.write(
                  JSON.stringify({ jsonrpc: '2.0', id: slow.id, result: { slow: slow.params.n } }) + '\n',
                )
              }
            }, 15)
          } else if (req.method === 'fail.op') {
            sock.write(
              JSON.stringify({
                jsonrpc: '2.0',
                id: req.id,
                error: { code: -32602, message: 'bad params' },
              }) + '\n',
            )
          }
        }
      })
    })

    const conn = new DaemonConnection({
      endpoint,
      onEvent: (method, params) => events.push({ method, params }),
    })

    try {
      await conn.connect()
      const pSlow = conn.call('slow.op', { n: 42 }, 5000)
      const pFast = conn.call('fast.op', {}, 5000)

      const [fastRes, slowRes] = await Promise.all([pFast, pSlow])
      assert.deepEqual(fastRes, { fast: true })
      assert.deepEqual(slowRes, { slow: 42 })

      await assert.rejects(() => conn.call('fail.op', {}, 5000), /RPC -32602: bad params/)

      const acpPush = events.find((e) => e.method === 'acp.event')
      assert.ok(acpPush, 'expected push notification to be delivered')
      assert.equal(acpPush.params.session_id, 's1')
      assert.equal(acpPush.params.seq, 1)
    } finally {
      conn.dispose()
      serverSock?.destroy()
      await closeServer(server)
    }
  })

  it('rejects all in-flight RPCs on abrupt disconnect and transitions to reconnecting', async () => {
    const endpoint = uniqueEndpoint('drop')
    const states = []
    let serverSock = null

    const server = await startMockServer(endpoint, (sock) => {
      serverSock = sock
      sock.once('data', () => {
        // Drop the socket immediately without replying
        sock.destroy()
      })
    })

    const conn = new DaemonConnection({
      endpoint,
      onEvent: (method, params) => {
        if (method === 'bridge.status') states.push(params.state)
      },
    })

    try {
      await conn.connect()
      await assert.rejects(() => conn.call('never.replies', {}, 5000), /closed/i)
      assert.ok(states.includes('connected'))
      assert.ok(states.includes('reconnecting'))
    } finally {
      conn.dispose()
      serverSock?.destroy()
      await closeServer(server)
    }
  })

  it('attaches cap_token on outbound frames when provided and omits it when unset', async () => {
    const endpoint = uniqueEndpoint('cap')
    const seen = []
    let serverSock = null

    const server = await startMockServer(endpoint, (sock) => {
      serverSock = sock
      let buf = ''
      sock.on('data', (chunk) => {
        buf += chunk.toString('utf8')
        for (let i = buf.indexOf('\n'); i !== -1; i = buf.indexOf('\n')) {
          const line = buf.slice(0, i).trim()
          buf = buf.slice(i + 1)
          if (!line) continue
          const req = JSON.parse(line)
          seen.push(req)
          sock.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result: { ok: true } }) + '\n')
        }
      })
    })

    const withCap = new DaemonConnection({ endpoint, capToken: 'secret-cap-token-123' })
    const withoutCap = new DaemonConnection({ endpoint })
    try {
      await withCap.connect()
      await withCap.call('system.verify_cap', {}, 5000)
      await withoutCap.connect()
      await withoutCap.call('system.verify_cap', {}, 5000)
      assert.equal(seen[0].cap_token, 'secret-cap-token-123')
      assert.equal('cap_token' in seen[1], false)
    } finally {
      withCap.dispose()
      withoutCap.dispose()
      serverSock?.destroy()
      await closeServer(server)
    }
  })
})
