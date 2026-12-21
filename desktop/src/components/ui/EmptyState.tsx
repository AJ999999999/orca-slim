import type { ReactNode } from 'react'

interface Props {
  icon?: ReactNode
  title: string
  description?: ReactNode
  action?: ReactNode
  compact?: boolean
}

export function EmptyState({ icon, title, description, action, compact = false }: Props) {
  return (
    <div className={`harmony-empty ${compact ? 'compact' : ''}`}>
      {icon && <div className="harmony-empty-icon">{icon}</div>}
      <div className="harmony-empty-title">{title}</div>
      {description && <div className="harmony-empty-desc">{description}</div>}
      {action && <div className="harmony-empty-action">{action}</div>}
    </div>
  )
}
