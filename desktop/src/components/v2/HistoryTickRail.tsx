import { useEffect, useMemo, useRef, useState } from 'react'
import {
  buildHistoryTickNodes,
  formatTickDate,
  formatTickRange,
  formatTickTime,
  type HistoryTickEntry,
  type HistoryTickNode,
} from '../../utils/tickRailBuckets'

export interface TickSectionItem {
  id: string
  label: string
  meta?: string
  active?: boolean
  onSelect: () => void
}

interface Props {
  historyItems: HistoryTickEntry[]
  activeHistoryId: string | null
  sectionItems?: TickSectionItem[]
  activeSectionId?: string | null
  ariaLabel?: string
}

type HoverTarget =
  | { kind: 'sections' }
  | { kind: 'node'; key: string }
  | null

export function HistoryTickRail({
  historyItems,
  activeHistoryId,
  sectionItems = [],
  activeSectionId = null,
  ariaLabel = 'History and section quick jump',
}: Props) {
  const [hoverTarget, setHoverTarget] = useState<HoverTarget>(null)
  const anchorRef = useRef<HTMLDivElement>(null)

  const historyNodes = useMemo(
    () => buildHistoryTickNodes(historyItems, activeHistoryId),
    [historyItems, activeHistoryId],
  )

  useEffect(() => {
    if (!hoverTarget) return
    const onPointerDown = (e: MouseEvent) => {
      if (anchorRef.current && !anchorRef.current.contains(e.target as Node)) {
        setHoverTarget(null)
      }
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        setHoverTarget(null)
      }
    }
    window.addEventListener('mousedown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('mousedown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [hoverTarget])

  if (historyNodes.length === 0 && sectionItems.length === 0) return null

  const hoveredNode: HistoryTickNode | null =
    hoverTarget?.kind === 'node'
      ? historyNodes.find((n) => n.key === hoverTarget.key) ?? null
      : null

  const handleSelectEntry = (entry: HistoryTickEntry) => {
    entry.onSelect()
    setHoverTarget(null)
  }

  const handleSelectSection = (sec: TickSectionItem) => {
    sec.onSelect()
    setHoverTarget(null)
  }

  const totalCount = historyItems.length

  return (
    <div
      ref={anchorRef}
      className="htr-anchor"
      data-testid="history-tick-rail"
      onMouseLeave={() => setHoverTarget(null)}
      onBlurCapture={(e) => {
        if (!anchorRef.current?.contains(e.relatedTarget as Node | null)) {
          setHoverTarget(null)
        }
      }}
    >
      <nav className="htr-rail" aria-label={ariaLabel}>
        {sectionItems.map((sec) => {
          const active = Boolean(sec.active || sec.id === activeSectionId)
          return (
            <button
              key={sec.id}
              type="button"
              className={`htr-btn ${active ? 'active' : ''}`}
              aria-label={sec.label}
              aria-current={sec.id === activeSectionId ? 'true' : undefined}
              onMouseEnter={() => setHoverTarget({ kind: 'sections' })}
              onFocus={() => setHoverTarget({ kind: 'sections' })}
              onClick={() => handleSelectSection(sec)}
            >
              <span className="htr-sec-bar" />
            </button>
          )
        })}

        {sectionItems.length > 0 && historyNodes.length > 0 && (
          <div className="htr-gap" aria-hidden="true" />
        )}

        {historyNodes.map((node) => {
          const isHovered = hoverTarget?.kind === 'node' && hoverTarget.key === node.key
          if (node.kind === 'dot') {
            const toneClass = node.item.tone ? `tone-${node.item.tone}` : 'tone-default'
            return (
              <button
                key={node.key}
                type="button"
                className={`htr-btn htr-btn-dot ${node.isActive ? 'active' : ''} ${isHovered ? 'hovered' : ''}`}
                aria-label={`${node.item.title} (${node.index + 1} of ${totalCount})`}
                aria-current={node.isActive ? 'true' : undefined}
                onMouseEnter={() => setHoverTarget({ kind: 'node', key: node.key })}
                onFocus={() => setHoverTarget({ kind: 'node', key: node.key })}
                onClick={() => handleSelectEntry(node.item)}
              >
                <span className={`htr-dot ${toneClass}`} />
              </button>
            )
          }

          if (node.kind === 'anchor') {
            return (
              <button
                key={node.key}
                type="button"
                className={`htr-btn htr-btn-pill ${node.isActive ? 'active' : ''} ${isHovered ? 'hovered' : ''}`}
                aria-label={`First item: ${node.item.title}`}
                aria-current={node.isActive ? 'true' : undefined}
                onMouseEnter={() => setHoverTarget({ kind: 'node', key: node.key })}
                onFocus={() => setHoverTarget({ kind: 'node', key: node.key })}
                onClick={() => handleSelectEntry(node.item)}
              >
                <span className="htr-pill" />
              </button>
            )
          }

          return (
            <button
              key={node.key}
              type="button"
              className={`htr-btn htr-btn-pill ${node.containsActive ? 'active' : ''} ${isHovered ? 'hovered' : ''}`}
              aria-label={`Items ${node.startIndex + 1} to ${node.endIndex + 1} (${node.items.length} turns)`}
              onMouseEnter={() => setHoverTarget({ kind: 'node', key: node.key })}
              onFocus={() => setHoverTarget({ kind: 'node', key: node.key })}
              onClick={() => handleSelectEntry(node.items[0])}
            >
              <span className="htr-pill" />
            </button>
          )
        })}
      </nav>

      {hoverTarget?.kind === 'sections' && sectionItems.length > 0 && (
        <div
          className="htr-popover lg-glass-overlay"
          data-testid="history-tick-popover"
          role="menu"
          aria-label="Card sections"
        >
          <div className="htr-chapter-meta">Card Sections</div>
          <div className="htr-chapter-list">
            {sectionItems.map((sec) => {
              const active = Boolean(sec.active || sec.id === activeSectionId)
              return (
                <button
                  key={sec.id}
                  type="button"
                  role="menuitem"
                  className={`htr-chapter-row ${active ? 'active' : ''}`}
                  onClick={() => handleSelectSection(sec)}
                >
                  <span className="htr-chapter-row-title truncate">{sec.label}</span>
                  {sec.meta && <span className="htr-chapter-row-time lg-tabular">{sec.meta}</span>}
                </button>
              )
            })}
          </div>
        </div>
      )}

      {hoveredNode?.kind === 'dot' && (
        <div
          className="htr-popover htr-preview-card lg-glass-overlay"
          data-testid="history-tick-popover"
          role="tooltip"
          onClick={() => handleSelectEntry(hoveredNode.item)}
        >
          <div className="htr-preview-title">{hoveredNode.item.title}</div>
          {hoveredNode.item.summary && (
            <div className="htr-preview-summary">{hoveredNode.item.summary}</div>
          )}
          <div className="htr-preview-footer lg-tabular">
            <span>
              {hoveredNode.index + 1} of {totalCount}
              {hoveredNode.item.meta ? ` · ${hoveredNode.item.meta}` : ''}
            </span>
            <span>{formatTickTime(hoveredNode.item.timestamp)}</span>
          </div>
        </div>
      )}

      {hoveredNode?.kind === 'anchor' && (
        <div
          className="htr-popover htr-chapter-card lg-glass-overlay"
          data-testid="history-tick-popover"
          role="menu"
          aria-label="First item"
        >
          <div className="htr-chapter-title truncate">{hoveredNode.item.title}</div>
          <div className="htr-chapter-meta lg-tabular">
            {[
              formatTickDate(hoveredNode.item.timestamp),
              formatTickTime(hoveredNode.item.timestamp),
              '1 turn',
            ]
              .filter(Boolean)
              .join(' · ')}
          </div>
          <div className="htr-chapter-list">
            <button
              type="button"
              role="menuitem"
              className={`htr-chapter-row ${hoveredNode.isActive ? 'active' : ''}`}
              onClick={() => handleSelectEntry(hoveredNode.item)}
            >
              <span className="htr-chapter-row-time lg-tabular">
                {formatTickTime(hoveredNode.item.timestamp) || '#1'}
              </span>
              <span className="htr-chapter-row-title truncate">{hoveredNode.item.title}</span>
            </button>
          </div>
        </div>
      )}

      {hoveredNode?.kind === 'bucket' && (
        <div
          className="htr-popover htr-chapter-card lg-glass-overlay"
          data-testid="history-tick-popover"
          role="menu"
          aria-label={`Items ${hoveredNode.startIndex + 1} to ${hoveredNode.endIndex + 1}`}
        >
          <div className="htr-chapter-title truncate">
            {hoveredNode.items[0]?.title ?? `Tasks ${hoveredNode.startIndex + 1}–${hoveredNode.endIndex + 1}`}
          </div>
          <div className="htr-chapter-meta lg-tabular">
            {[
              formatTickRange(
                hoveredNode.items[0]?.timestamp,
                hoveredNode.items[hoveredNode.items.length - 1]?.timestamp,
              ),
              `${hoveredNode.items.length} turns`,
            ]
              .filter(Boolean)
              .join(' · ')}
          </div>
          <div className="htr-chapter-list">
            {hoveredNode.items.map((entry, offset) => {
              const rowActive = entry.id === activeHistoryId
              return (
                <button
                  key={entry.id}
                  type="button"
                  role="menuitem"
                  className={`htr-chapter-row ${rowActive ? 'active' : ''}`}
                  onClick={() => handleSelectEntry(entry)}
                >
                  <span className="htr-chapter-row-time lg-tabular">
                    {formatTickTime(entry.timestamp) || `#${hoveredNode.startIndex + offset + 1}`}
                  </span>
                  <span className="htr-chapter-row-title truncate">{entry.title}</span>
                  {entry.tone && entry.tone !== 'default' && (
                    <span className={`htr-row-dot tone-${entry.tone}`} aria-hidden="true" />
                  )}
                </button>
              )
            })}
          </div>
        </div>
      )}
    </div>
  )
}
