import { useEffect, useRef, useState } from 'react'

export interface TickJumpItem {
  id: string
  label: string
  group: 'section' | 'deck'
  meta?: string
  active?: boolean
  onSelect: () => void
}

interface Props {
  items: TickJumpItem[]
  activeId: string | null
}

export function EdgeTickScrubber({ items, activeId }: Props) {
  const [open, setOpen] = useState(false)
  const [hoveredId, setHoveredId] = useState<string | null>(null)
  const anchorRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (!open) return
    const onPointerDown = (e: MouseEvent) => {
      if (anchorRef.current && !anchorRef.current.contains(e.target as Node)) {
        setOpen(false)
      }
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        setOpen(false)
      }
    }
    window.addEventListener('mousedown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('mousedown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [open])

  if (items.length === 0) return null

  const sectionItems = items.filter((it) => it.group === 'section')
  const deckItems = items.filter((it) => it.group === 'deck')

  const isHighlighted = (it: TickJumpItem) =>
    hoveredId ? hoveredId === it.id : Boolean(it.active || it.id === activeId)

  const handleSelect = (it: TickJumpItem) => {
    it.onSelect()
    setOpen(false)
    setHoveredId(null)
  }

  return (
    <div
      ref={anchorRef}
      className="fd-tick-rail-anchor"
      data-testid="fd-tick-rail"
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => {
        setOpen(false)
        setHoveredId(null)
      }}
      onFocusCapture={() => setOpen(true)}
      onBlurCapture={(e) => {
        if (!anchorRef.current?.contains(e.relatedTarget as Node | null)) {
          setOpen(false)
          setHoveredId(null)
        }
      }}
    >
      <nav className="fd-tick-rail" aria-label="Quick section and deck jump">
        {sectionItems.map((it) => {
          const active = isHighlighted(it)
          return (
            <button
              key={it.id}
              type="button"
              className={`fd-tick-bar-btn ${active ? 'active' : ''}`}
              aria-label={it.label}
              aria-current={it.id === activeId ? 'true' : undefined}
              onMouseEnter={() => setHoveredId(it.id)}
              onClick={() => (open ? handleSelect(it) : setOpen(true))}
            >
              <span className="fd-tick-line" />
            </button>
          )
        })}
        {sectionItems.length > 0 && deckItems.length > 0 && (
          <div className="fd-tick-rail-gap" aria-hidden="true" />
        )}
        {deckItems.map((it) => {
          const active = isHighlighted(it)
          return (
            <button
              key={it.id}
              type="button"
              className={`fd-tick-bar-btn ${active ? 'active' : ''}`}
              aria-label={it.label}
              aria-current={it.active ? 'true' : undefined}
              onMouseEnter={() => setHoveredId(it.id)}
              onClick={() => (open ? handleSelect(it) : setOpen(true))}
            >
              <span className="fd-tick-line" />
            </button>
          )
        })}
      </nav>

      {open && (
        <div
          className="fd-tick-popover lg-glass-overlay"
          data-testid="fd-tick-popover"
          role="menu"
          aria-label="Jump to section or card"
        >
          {sectionItems.length > 0 && (
            <div className="fd-tick-group">
              <div className="fd-tick-group-label">Card Sections</div>
              {sectionItems.map((it) => {
                const active = isHighlighted(it)
                return (
                  <button
                    key={it.id}
                    type="button"
                    role="menuitem"
                    className={`fd-tick-popover-row ${active ? 'active' : ''}`}
                    onMouseEnter={() => setHoveredId(it.id)}
                    onClick={() => handleSelect(it)}
                  >
                    <span className="fd-tick-popover-label truncate">{it.label}</span>
                    {it.meta && <span className="fd-tick-popover-meta lg-tabular">{it.meta}</span>}
                    <span className="fd-tick-line" aria-hidden="true" />
                  </button>
                )
              })}
            </div>
          )}

          {sectionItems.length > 0 && deckItems.length > 0 && (
            <div className="fd-tick-divider" aria-hidden="true" />
          )}

          {deckItems.length > 0 && (
            <div className="fd-tick-group">
              <div className="fd-tick-group-label">Deck Stack</div>
              {deckItems.map((it) => {
                const active = isHighlighted(it)
                return (
                  <button
                    key={it.id}
                    type="button"
                    role="menuitem"
                    className={`fd-tick-popover-row ${active ? 'active' : ''}`}
                    onMouseEnter={() => setHoveredId(it.id)}
                    onClick={() => handleSelect(it)}
                  >
                    <span className="fd-tick-popover-label truncate">{it.label}</span>
                    {it.meta && <span className="fd-tick-popover-meta lg-tabular">{it.meta}</span>}
                    <span className="fd-tick-line" aria-hidden="true" />
                  </button>
                )
              })}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
