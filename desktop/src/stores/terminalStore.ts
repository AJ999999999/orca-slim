import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import { daemonRpc, type PtyOutputNotification, type PtySessionInfo, type PtySnapshot } from '../rpc'

export function decodeBase64Bytes(b64: string): Uint8Array {
  const binary = atob(b64)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i)
  }
  return bytes
}

export type PtyChunkListener = (chunk: Uint8Array, ev: PtyOutputNotification) => void

interface TerminalState {
  ptys: PtySessionInfo[]
  activePtyId: string | null
  loading: boolean
  error: string | null
  refresh: () => Promise<void>
  spawn: (cwd: string, worktreeId?: string | null, cols?: number, rows?: number) => Promise<PtySessionInfo | null>
  selectPty: (id: string) => void
  fetchSnapshot: (id: string) => Promise<PtySnapshot | null>
  writeInput: (data: string, ptyId?: string) => Promise<void>
  resizePty: (id: string, cols: number, rows: number) => Promise<void>
  killPty: (id: string) => Promise<void>
  subscribePtyOutput: (ptyId: string, onChunk: PtyChunkListener) => () => void
}

export const useTerminalStore = create<TerminalState>((set, get) => ({
  ptys: [],
  activePtyId: null,
  loading: false,
  error: null,

  refresh: async () => {
    set({ loading: true })
    try {
      const ptys = await daemonRpc<PtySessionInfo[]>('pty.list')
      const prevActive = get().activePtyId
      const activePtyId =
        prevActive && ptys.some((p) => p.id === prevActive) ? prevActive : (ptys[0]?.id ?? null)
      set({ ptys, activePtyId, loading: false, error: null })
    } catch (err) {
      set({ loading: false, error: err instanceof Error ? err.message : String(err) })
    }
  },

  spawn: async (cwd, worktreeId = null, cols = 120, rows = 30) => {
    try {
      const info = await daemonRpc<PtySessionInfo>('pty.spawn', {
        cwd,
        worktree_id: worktreeId,
        cols,
        rows,
      })
      const ptys = await daemonRpc<PtySessionInfo[]>('pty.list')
      set({ ptys, activePtyId: info.id, error: null })
      return info
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    }
  },

  selectPty: (id) => set({ activePtyId: id }),

  fetchSnapshot: async (id) => {
    try {
      return await daemonRpc<PtySnapshot>('pty.snapshot', { id })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    }
  },

  writeInput: async (data, ptyId) => {
    const id = ptyId ?? get().activePtyId
    if (!id) return
    try {
      await daemonRpc('pty.write', { id, data })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  resizePty: async (id, cols, rows) => {
    if (cols < 2 || rows < 2) return
    try {
      await daemonRpc('pty.resize', { id, cols, rows })
    } catch {
      // Ignore transient resize errors while PTY is exiting.
    }
  },

  killPty: async (id) => {
    try {
      await daemonRpc('pty.kill', { id })
      await get().refresh()
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  subscribePtyOutput: (ptyId, onChunk) => {
    return eventBus.subscribe(
      'pty.output',
      (ev) => {
        if (ev.pty_id !== ptyId) return
        if (ev.data_b64) {
          onChunk(decodeBase64Bytes(ev.data_b64), ev)
        } else {
          onChunk(new Uint8Array(0), ev)
        }
        if (ev.exited) {
          set((state) => ({
            ptys: state.ptys.map((p) =>
              p.id === ptyId ? { ...p, exited: true, exit_code: ev.exit_code ?? p.exit_code } : p,
            ),
          }))
        }
      },
      { pty_ids: [ptyId] },
    )
  },
}))
