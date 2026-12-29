import { useEffect, useState } from 'react'
import { ChevronLeft, ChevronRight, Maximize2, Minimize2, X } from 'lucide-react'

export interface LightboxItem {
  label: string
  relPath: string
  dataUrl?: string
}

interface Props {
  items: LightboxItem[]
  activeIndex: number | null
  onSelectIndex: (idx: number) => void
  onClose: () => void
}

export function VisualProofLightbox({ items, activeIndex, onSelectIndex, onClose }: Props) {
  const [zoomed, setZoomed] = useState(false)

  useEffect(() => {
    setZoomed(false)
  }, [activeIndex])

  useEffect(() => {
    if (activeIndex === null || items.length === 0) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        onClose()
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault()
        onSelectIndex((activeIndex - 1 + items.length) % items.length)
      } else if (e.key === 'ArrowRight') {
        e.preventDefault()
        onSelectIndex((activeIndex + 1) % items.length)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [activeIndex, items.length, onClose, onSelectIndex])

  if (activeIndex === null || items.length === 0) return null
  const clampedIdx = Math.min(Math.max(0, activeIndex), items.length - 1)
  const current = items[clampedIdx]

  return (
    <div className="fd-lightbox-backdrop" onClick={onClose}>
      <div
        className="fd-lightbox-dialog lg-glass-overlay"
        data-testid="fd-visual-lightbox"
        role="dialog"
        aria-modal="true"
        aria-label={`Screenshot preview: ${current.label}`}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="fd-drawer-header">
          <div style={{ minWidth: 0, display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
            <span className="fd-proof-pill lg-tabular">
              {clampedIdx + 1} / {items.length}
            </span>
            <div style={{ minWidth: 0 }}>
              <div className="fd-drawer-section-title truncate">{current.label}</div>
              <div className="fd-card-subtitle truncate">{current.relPath}</div>
            </div>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)', flexShrink: 0 }}>
            <button
              type="button"
              className="fd-btn-ghost"
              onClick={() => setZoomed((z) => !z)}
              aria-label={zoomed ? 'Fit screenshot to frame' : 'Zoom screenshot to 100%'}
            >
              {zoomed ? <Minimize2 size={13} /> : <Maximize2 size={13} />}
              <span>{zoomed ? 'Fit' : '100%'}</span>
            </button>
            <button type="button" className="icon-btn" onClick={onClose} aria-label="Close lightbox">
              <X size={15} />
            </button>
          </div>
        </div>

        {/* Main Stage */}
        <div className="fd-lightbox-stage lg-inset-card">
          {items.length > 1 && (
            <button
              type="button"
              className="fd-lightbox-nav prev"
              onClick={() => onSelectIndex((clampedIdx - 1 + items.length) % items.length)}
              aria-label="Previous screenshot"
            >
              <ChevronLeft size={16} />
            </button>
          )}
          <div className={`fd-lightbox-img-wrap ${zoomed ? 'zoomed' : ''}`}>
            {current.dataUrl ? (
              <img
                src={current.dataUrl}
                alt={current.label}
                className={`fd-lightbox-img ${zoomed ? 'zoomed' : ''}`}
              />
            ) : (
              <div className="fd-card-subtitle">{current.relPath}</div>
            )}
          </div>
          {items.length > 1 && (
            <button
              type="button"
              className="fd-lightbox-nav next"
              onClick={() => onSelectIndex((clampedIdx + 1) % items.length)}
              aria-label="Next screenshot"
            >
              <ChevronRight size={16} />
            </button>
          )}
        </div>

        {/* Bottom Filmstrip */}
        {items.length > 1 && (
          <div className="fd-lightbox-filmstrip">
            {items.map((it, idx) => (
              <button
                key={it.relPath}
                type="button"
                className={`fd-lightbox-thumb ${idx === clampedIdx ? 'active' : ''}`}
                onClick={() => onSelectIndex(idx)}
                title={it.label}
              >
                {it.dataUrl ? (
                  <img src={it.dataUrl} alt={it.label} className="fd-lightbox-thumb-img" />
                ) : (
                  <span className="fd-card-subtitle truncate">{it.label}</span>
                )}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}
