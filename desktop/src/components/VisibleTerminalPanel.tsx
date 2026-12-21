import { useEffect, useRef } from 'react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import '@xterm/xterm/css/xterm.css'
import { Maximize2, Minimize2, Plus, TerminalSquare, Trash2, X } from 'lucide-react'
import { useLayoutStore } from '../stores/layoutStore'
import { useTerminalStore } from '../stores/terminalStore'

function terminalThemeFor(mode: 'dark' | 'light') {
  return mode === 'light'
    ? {
        background: '#fafafa',
        foreground: '#18181b',
        cursor: '#18181b',
        selectionBackground: 'rgba(24, 24, 27, 0.16)',
      }
    : {
        background: '#0a0a0a',
        foreground: '#f0f0f0',
        cursor: '#e5e5e5',
        selectionBackground: 'rgba(255, 255, 255, 0.18)',
      }
}

interface Props {
  worktreeId: string | null
  worktreePath: string | null
  maximized?: boolean
  onToggleMaximize?: () => void
  onClose?: () => void
}

/**
 * Push-driven visible-only terminal:
 * Mounts xterm.js + FitAddon + WebLinksAddon ONLY when the bottom pane is visible.
 * Rehydrates once via pty.snapshot and streams live chunks via eventBus('pty.output').
 * Unmounting unsubscribes and disposes xterm cleanly — zero polling, zero hidden WebGL.
 */
export function VisibleTerminalPanel({
  worktreeId,
  worktreePath,
  maximized = false,
  onToggleMaximize,
  onClose,
}: Props) {
  const {
    ptys,
    activePtyId,
    error,
    refresh,
    spawn,
    selectPty,
    fetchSnapshot,
    writeInput,
    resizePty,
    killPty,
    subscribePtyOutput,
  } = useTerminalStore()

  const theme = useLayoutStore((s) => s.theme)
  const hostRef = useRef<HTMLDivElement | null>(null)
  const termRef = useRef<Terminal | null>(null)
  const fitRef = useRef<FitAddon | null>(null)

  useEffect(() => {
    if (termRef.current) {
      termRef.current.options.theme = terminalThemeFor(theme)
    }
  }, [theme])

  useEffect(() => {
    const id = window.requestAnimationFrame(() => {
      try {
        fitRef.current?.fit()
      } catch {
        // Ignore fit while resizing.
      }
    })
    return () => window.cancelAnimationFrame(id)
  }, [maximized])

  useEffect(() => {
    void refresh()
  }, [refresh])

  useEffect(() => {
    const host = hostRef.current
    if (!host || !activePtyId) return

    let disposed = false
    const term = new Terminal({
      cols: 120,
      rows: 24,
      fontSize: 12.5,
      lineHeight: 1.25,
      fontFamily: "var(--font-mono), 'Cascadia Code', 'Fira Code', Consolas, monospace",
      theme: terminalThemeFor(useLayoutStore.getState().theme),
      cursorBlink: true,
      scrollback: 5000,
    })

    const fitAddon = new FitAddon()
    const linksAddon = new WebLinksAddon((_ev, uri) => {
      void window.orca?.openExternal(uri)
    })
    term.loadAddon(fitAddon)
    term.loadAddon(linksAddon)
    term.open(host)

    termRef.current = term
    fitRef.current = fitAddon

    const syncFitAndResize = () => {
      if (disposed) return
      try {
        fitAddon.fit()
        if (term.cols > 1 && term.rows > 1) {
          void resizePty(activePtyId, term.cols, term.rows)
        }
      } catch {
        // Ignore fit before layout is measured.
      }
    }

    const rafId = window.requestAnimationFrame(syncFitAndResize)

    let resizeTimer: ReturnType<typeof setTimeout> | null = null
    const resizeObserver = new ResizeObserver(() => {
      if (resizeTimer) clearTimeout(resizeTimer)
      resizeTimer = setTimeout(syncFitAndResize, 80)
    })
    resizeObserver.observe(host)

    const inputDisposable = term.onData((data) => {
      void writeInput(data, activePtyId)
    })

    // Queue live chunks arriving before the initial 1-shot snapshot settles.
    let hydrated = false
    const pendingChunks: Uint8Array[] = []
    const unsubOutput = subscribePtyOutput(activePtyId, (chunk) => {
      if (disposed || chunk.length === 0) return
      if (!hydrated) {
        pendingChunks.push(chunk)
      } else {
        term.write(chunk)
      }
    })

    void fetchSnapshot(activePtyId).then((snap) => {
      if (disposed) return
      hydrated = true
      if (snap?.screen_text) {
        term.write(snap.screen_text.replace(/\r?\n/g, '\r\n'))
      }
      for (const chunk of pendingChunks) {
        term.write(chunk)
      }
      pendingChunks.length = 0
    })

    return () => {
      disposed = true
      window.cancelAnimationFrame(rafId)
      if (resizeTimer) clearTimeout(resizeTimer)
      resizeObserver.disconnect()
      unsubOutput()
      inputDisposable.dispose()
      term.dispose()
      termRef.current = null
      fitRef.current = null
    }
  }, [activePtyId, fetchSnapshot, resizePty, subscribePtyOutput, writeInput])

  const handleSpawn = () => {
    if (!worktreePath) return
    const cols = termRef.current?.cols ?? 120
    const rows = termRef.current?.rows ?? 24
    void spawn(worktreePath, worktreeId, cols, rows)
  }

  return (
    <div className="terminal-pane" data-testid="visible-terminal-panel">
      <div className="terminal-header">
        <div className="terminal-tabs">
          <span className="terminal-title">
            <TerminalSquare size={14} />
            Terminal
          </span>
          {ptys.map((p) => {
            const shellName = p.shell.split(/[\\/]/).pop() || 'shell'
            const isActive = p.id === activePtyId
            return (
              <button
                key={p.id}
                className={`terminal-tab ${isActive ? 'active' : ''}`}
                onClick={() => selectPty(p.id)}
                title={`${p.shell} (${p.cwd})`}
              >
                <span>{shellName}</span>
                <span className="mono muted-xs">{p.id.slice(0, 6)}</span>
                {p.exited && <span className="badge badge-muted">exited</span>}
              </button>
            )
          })}
          <button
            className="icon-btn"
            disabled={!worktreePath}
            onClick={handleSpawn}
            title={worktreePath ? `New terminal in ${worktreePath}` : 'Select a worktree first'}
          >
            <Plus size={14} />
          </button>
        </div>

        <div className="terminal-actions">
          {activePtyId && (
            <button
              type="button"
              className="icon-btn danger"
              onClick={() => void killPty(activePtyId)}
              title="Kill active PTY"
            >
              <Trash2 size={14} />
            </button>
          )}
          {onToggleMaximize && (
            <button
              type="button"
              className="icon-btn"
              onClick={onToggleMaximize}
              title={maximized ? 'Restore split height' : 'Maximize terminal'}
              aria-label={maximized ? 'Restore split height' : 'Maximize terminal'}
            >
              {maximized ? <Minimize2 size={13} /> : <Maximize2 size={13} />}
            </button>
          )}
          {onClose && (
            <button type="button" className="icon-btn" onClick={onClose} title="Hide terminal (Ctrl+`)">
              <X size={14} />
            </button>
          )}
        </div>
      </div>

      {error && <div className="error-banner compact">{error}</div>}

      {activePtyId ? (
        <div className="xterm-host" ref={hostRef} />
      ) : (
        <div className="terminal-empty">
          <p className="muted-text">
            No active terminal session. Spawn a persistent daemon PTY in the active worktree.
          </p>
          <button className="primary" disabled={!worktreePath} onClick={handleSpawn}>
            <Plus size={14} /> New Terminal
          </button>
        </div>
      )}
    </div>
  )
}
