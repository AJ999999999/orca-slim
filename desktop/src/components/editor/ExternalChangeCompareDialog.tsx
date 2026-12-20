import { useEffect, useRef } from 'react'
import { MergeView } from '@codemirror/merge'
import { EditorState } from '@codemirror/state'
import { EditorView, lineNumbers } from '@codemirror/view'
import { AlertTriangle, RotateCcw, Save, X } from 'lucide-react'

interface Props {
  filePath: string
  diskContent: string
  localContent: string
  onReloadDisk: () => void
  onKeepLocal: () => void
  onClose: () => void
}

export function ExternalChangeCompareDialog({
  filePath,
  diskContent,
  localContent,
  onReloadDisk,
  onKeepLocal,
  onClose,
}: Props) {
  const hostRef = useRef<HTMLDivElement | null>(null)

  useEffect(() => {
    const host = hostRef.current
    if (!host) return
    host.innerHTML = ''
    const theme = EditorView.theme({
      '&': {
        backgroundColor: 'var(--editor-surface)',
        color: 'var(--foreground)',
        fontSize: '12px',
        fontFamily: 'var(--font-mono)',
      },
      '.cm-gutters': {
        backgroundColor: 'var(--background)',
        color: 'var(--muted-foreground)',
        borderRight: '1px solid var(--border)',
      },
      '.cm-changedLine': { backgroundColor: 'var(--diff-hunk-bg)' },
      '.cm-deletedChunk': { backgroundColor: 'var(--diff-del-bg)' },
      '.cm-insertedLine': { backgroundColor: 'var(--diff-add-bg)' },
    })

    const view = new MergeView({
      parent: host,
      a: {
        doc: diskContent,
        extensions: [lineNumbers(), theme, EditorState.readOnly.of(true), EditorView.editable.of(false)],
      },
      b: {
        doc: localContent,
        extensions: [lineNumbers(), theme, EditorState.readOnly.of(true), EditorView.editable.of(false)],
      },
      gutter: true,
    })

    return () => {
      view.destroy()
      host.innerHTML = ''
    }
  }, [diskContent, localContent])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        onClose()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  return (
    <div className="acp-modal-backdrop" role="dialog" aria-modal="true" onClick={onClose}>
      <div className="acp-modal wide" onClick={(e) => e.stopPropagation()}>
        <div className="acp-modal-header">
          <div className="acp-modal-title">
            <AlertTriangle size={16} style={{ color: 'var(--status-warning-text)' }} />
            <span>Compare external change</span>
            <span className="badge badge-muted mono">{filePath}</span>
          </div>
          <button className="icon-btn" onClick={onClose} title="Close">
            <X size={15} />
          </button>
        </div>

        <div className="acp-modal-body" style={{ padding: 0 }}>
          <div className="compare-legend">
            <span>Left: Disk version (latest external edit)</span>
            <span>Right: Your unsaved editor buffer</span>
          </div>
          <div ref={hostRef} className="cm-merge-host" style={{ maxHeight: '58vh', overflow: 'auto' }} />
        </div>

        <div className="acp-modal-footer">
          <button type="button" className="acp-btn acp-btn-ghost" onClick={onClose}>
            Close
          </button>
          <button type="button" className="acp-btn" onClick={onReloadDisk}>
            <RotateCcw size={13} />
            <span>Reload from disk</span>
          </button>
          <button type="button" className="acp-btn acp-btn-primary" onClick={onKeepLocal}>
            <Save size={13} />
            <span>Overwrite disk with mine</span>
          </button>
        </div>
      </div>
    </div>
  )
}
