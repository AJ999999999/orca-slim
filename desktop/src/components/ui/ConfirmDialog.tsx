import { useEffect, useState } from 'react'
import { AlertTriangle, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'

export function ConfirmDialog() {
  const req = useLayoutStore((s) => s.confirmDialog)
  const close = useLayoutStore((s) => s.closeConfirm)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!req) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !busy) {
        e.preventDefault()
        close()
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [req, busy, close])

  if (!req) return null

  const handleConfirm = async () => {
    if (busy) return
    setBusy(true)
    try {
      await req.onConfirm()
    } finally {
      setBusy(false)
      close()
    }
  }

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={req.title}
      data-testid="confirm-dialog"
      onClick={() => {
        if (!busy) close()
      }}
    >
      <div className="confirm-dialog" onClick={(e) => e.stopPropagation()}>
        <div className="confirm-dialog-header">
          <div className="row-tight">
            {req.destructive && <AlertTriangle size={15} style={{ color: 'var(--destructive)' }} />}
            <h3 className="confirm-dialog-title">{req.title}</h3>
          </div>
          <button
            type="button"
            className="icon-btn"
            disabled={busy}
            onClick={close}
            aria-label="Close confirmation"
          >
            <X size={14} />
          </button>
        </div>

        <p className="confirm-dialog-desc">{req.description}</p>

        <div className="confirm-dialog-footer">
          <button type="button" className="acp-btn acp-btn-ghost" disabled={busy} onClick={close}>
            {req.cancelLabel ?? 'Cancel'}
          </button>
          <button
            type="button"
            className={req.destructive ? 'acp-btn acp-btn-danger' : 'acp-btn acp-btn-primary'}
            disabled={busy}
            autoFocus
            onClick={() => void handleConfirm()}
          >
            {busy ? 'Working…' : (req.confirmLabel ?? 'Confirm')}
          </button>
        </div>
      </div>
    </div>
  )
}
