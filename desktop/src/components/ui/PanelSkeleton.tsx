interface Props {
  variant?: 'workspace' | 'inspector' | 'terminal' | 'modal'
  label?: string
}

export function PanelSkeleton({ variant = 'workspace', label }: Props) {
  if (variant === 'modal') {
    return null
  }

  if (variant === 'terminal') {
    return (
      <div className="panel-skeleton panel-skeleton-terminal" aria-busy="true" aria-label={label ?? 'Loading terminal'}>
        <div className="skeleton-bar" style={{ width: '34%', height: 12 }} />
        <div className="skeleton-bar" style={{ width: '58%', height: 10 }} />
      </div>
    )
  }

  return (
    <div
      className={`panel-skeleton panel-skeleton-${variant}`}
      aria-busy="true"
      aria-label={label ?? 'Loading view'}
    >
      <div className="skeleton-header">
        <div className="skeleton-bar" style={{ width: 120, height: 14 }} />
        <div className="skeleton-bar" style={{ width: 64, height: 14 }} />
      </div>
      <div className="skeleton-body">
        <div className="skeleton-bar" style={{ width: '78%', height: 12 }} />
        <div className="skeleton-bar" style={{ width: '56%', height: 12 }} />
        <div className="skeleton-bar" style={{ width: '66%', height: 12 }} />
        {variant === 'workspace' && (
          <div className="skeleton-cards">
            <div className="skeleton-card" />
            <div className="skeleton-card" />
          </div>
        )}
      </div>
    </div>
  )
}
