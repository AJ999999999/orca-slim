import net from 'node:net'

export class DaemonConnection {
  constructor({ endpoint, ensureDaemonRunning = async () => true, onEvent = () => {}, capToken = null }) {
    this.endpoint = endpoint
    this.ensureDaemonRunning = ensureDaemonRunning
    this.onEvent = onEvent
    this.capToken = typeof capToken === 'string' && capToken.trim() ? capToken.trim() : null
    this.sock = null
    this.buf = ''
    this.nextId = 1
    this.pending = new Map()
    this.state = 'disconnected'
    this.backoffMs = 100
    this.reconnectTimer = null
    this.connectPromise = null
    this.shuttingDown = false
  }

  setState(next) {
    if (this.state === next) return
    this.state = next
    this.onEvent('bridge.status', { state: next })
  }

  connect() {
    if (this.sock && !this.sock.destroyed && this.state === 'connected') return Promise.resolve()
    if (this.connectPromise) return this.connectPromise
    this.connectPromise = new Promise((resolve, reject) => {
      const sock = net.createConnection(this.endpoint)
      this.sock = sock
      this.buf = ''
      let opened = false
      let dropped = false

      sock.once('connect', () => {
        opened = true
        this.backoffMs = 100
        this.connectPromise = null
        this.setState('connected')
        resolve()
      })

      sock.on('data', (chunk) => this.handleData(chunk.toString('utf8')))

      const onDrop = (err) => {
        if (dropped) return
        dropped = true
        if (this.sock === sock) this.sock = null
        sock.destroy()
        const dropErr = err || new Error('daemon connection closed')
        this.rejectAll(dropErr)
        if (!opened) {
          this.connectPromise = null
          reject(dropErr)
        }
        if (!this.shuttingDown) this.scheduleReconnect()
        else this.setState('disconnected')
      }

      sock.once('error', onDrop)
      sock.once('close', () => onDrop(new Error('daemon closed connection')))
    })
    return this.connectPromise
  }

  handleData(text) {
    this.buf += text
    for (let idx = this.buf.indexOf('\n'); idx !== -1; idx = this.buf.indexOf('\n')) {
      const line = this.buf.slice(0, idx).trim()
      this.buf = this.buf.slice(idx + 1)
      if (!line) continue
      let msg
      try {
        msg = JSON.parse(line)
      } catch {
        continue
      }
      if (msg.id === undefined && typeof msg.method === 'string') {
        this.onEvent(msg.method, msg.params ?? {})
        continue
      }
      const entry = this.pending.get(msg.id)
      if (!entry) continue
      this.pending.delete(msg.id)
      clearTimeout(entry.timer)
      if (msg.error) entry.reject(new Error(`RPC ${msg.error.code}: ${msg.error.message}`))
      else entry.resolve(msg.result)
    }
  }

  rejectAll(err) {
    for (const entry of this.pending.values()) {
      clearTimeout(entry.timer)
      entry.reject(err)
    }
    this.pending.clear()
  }

  scheduleReconnect() {
    if (this.reconnectTimer || this.shuttingDown) return
    this.setState('reconnecting')
    const delay = this.backoffMs
    this.backoffMs = Math.min(this.backoffMs * 2, 2000)
    this.reconnectTimer = setTimeout(async () => {
      this.reconnectTimer = null
      if (this.shuttingDown) return
      try {
        await this.ensureDaemonRunning()
        await this.connect()
      } catch {
        this.scheduleReconnect()
      }
    }, delay)
  }

  async call(method, params = {}, timeoutMs = 15 * 60_000) {
    if (!this.sock || this.sock.destroyed || this.state !== 'connected') {
      await this.ensureDaemonRunning()
      await this.connect()
    }
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new Error(`RPC timeout: ${method}`))
      }, timeoutMs)
      this.pending.set(id, { resolve, reject, timer })
      try {
        const frame = { jsonrpc: '2.0', id, method, params }
        if (this.capToken) frame.cap_token = this.capToken
        this.sock.write(JSON.stringify(frame) + '\n')
      } catch (err) {
        this.pending.delete(id)
        clearTimeout(timer)
        reject(err)
      }
    })
  }

  dispose() {
    this.shuttingDown = true
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer)
      this.reconnectTimer = null
    }
    this.rejectAll(new Error('bridge shutting down'))
    if (this.sock) {
      this.sock.destroy()
      this.sock = null
    }
    this.setState('disconnected')
  }
}
