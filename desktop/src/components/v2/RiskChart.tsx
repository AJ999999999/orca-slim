import { useState } from 'react'
import type { V2RiskAxis } from '../../types/v2'

interface Props {
  axes: V2RiskAxis[]
}

const CX = 76
const CY = 68
const MAX_R = 46

function ratingLevel(r: V2RiskAxis['rating']): number {
  if (r === 'high') return 1
  if (r === 'medium') return 0.62
  return 0.28
}

function pointAt(index: number, total: number, radius: number): { x: number; y: number } {
  const angle = -Math.PI / 2 + (index * 2 * Math.PI) / total
  return {
    x: CX + radius * Math.cos(angle),
    y: CY + radius * Math.sin(angle),
  }
}

export function RiskChart({ axes }: Props) {
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const items = axes.slice(0, 7)
  if (items.length === 0) return null

  const highCount = items.filter((a) => a.rating === 'high').length
  const medCount = items.filter((a) => a.rating === 'medium').length
  const activeAxis =
    items.find((a) => a.id === selectedId) ??
    items.find((a) => a.rating === 'high') ??
    items.find((a) => a.rating === 'medium') ??
    items[0]

  const polygonPoints = (factor: number) =>
    items
      .map((_, i) => {
        const p = pointAt(i, items.length, MAX_R * factor)
        return `${p.x.toFixed(1)},${p.y.toFixed(1)}`
      })
      .join(' ')

  const dataPoints = items
    .map((a, i) => {
      const p = pointAt(i, items.length, MAX_R * ratingLevel(a.rating))
      return `${p.x.toFixed(1)},${p.y.toFixed(1)}`
    })
    .join(' ')

  const overallTone = highCount > 0 ? 'high' : medCount > 0 ? 'medium' : 'low'
  const overallLabel = highCount > 0 ? `${highCount} high` : medCount > 0 ? `${medCount} medium` : 'all low'

  return (
    <div className="dc-risk-widget" aria-label="7-axis risk profile">
      <div className="dc-risk-top">
        <div className="dc-risk-meta">
          <div className="dc-risk-heading">
            <span className="v2-eyebrow">RISK PROFILE</span>
            <span className={`dc-risk-summary tone-${overallTone}`}>{overallLabel}</span>
          </div>
          <div className="dc-risk-dots" role="tablist" aria-label="Risk axes">
            {items.map((axis) => {
              const isActive = activeAxis.id === axis.id
              return (
                <button
                  key={axis.id}
                  type="button"
                  role="tab"
                  aria-selected={isActive}
                  className={`dc-risk-chip tone-${axis.rating} ${isActive ? 'active' : ''}`}
                  onMouseEnter={() => setSelectedId(axis.id)}
                  onFocus={() => setSelectedId(axis.id)}
                  onClick={() => setSelectedId(axis.id)}
                >
                  <span className={`dc-risk-dot tone-${axis.rating}`} aria-hidden="true" />
                  <span>{axis.label}</span>
                </button>
              )
            })}
          </div>
        </div>

        <svg
          className="dc-risk-svg"
          width="152"
          height="136"
          viewBox="0 0 152 136"
          aria-hidden="true"
        >
          <polygon points={polygonPoints(1)} className="dc-radar-ring" />
          <polygon points={polygonPoints(0.62)} className="dc-radar-ring inner" />
          <polygon points={polygonPoints(0.28)} className="dc-radar-ring inner" />
          {items.map((_, i) => {
            const p = pointAt(i, items.length, MAX_R)
            return <line key={i} x1={CX} y1={CY} x2={p.x} y2={p.y} className="dc-radar-spoke" />
          })}
          <polygon points={dataPoints} className={`dc-radar-area tone-${overallTone}`} />
          {items.map((axis, i) => {
            const p = pointAt(i, items.length, MAX_R * ratingLevel(axis.rating))
            const isActive = activeAxis.id === axis.id
            return (
              <circle
                key={axis.id}
                cx={p.x}
                cy={p.y}
                r={isActive ? 5 : 3.5}
                className={`dc-radar-dot tone-${axis.rating} ${isActive ? 'active' : ''}`}
                onMouseEnter={() => setSelectedId(axis.id)}
                onClick={() => setSelectedId(axis.id)}
              />
            )
          })}
        </svg>
      </div>

      <div className="dc-risk-detail">
        <span className={`dc-risk-detail-badge tone-${activeAxis.rating}`}>
          {activeAxis.label} · {activeAxis.rating.toUpperCase()}
        </span>
        <span className="dc-risk-detail-reason">{activeAxis.reason}</span>
      </div>
    </div>
  )
}
