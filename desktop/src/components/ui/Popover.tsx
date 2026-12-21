import { useEffect, useRef, type ReactNode } from 'react'

interface Props {
  open: boolean
  onClose: () => void
  align?: 'left' | 'right'
  side?: 'top' | 'bottom'
  width?: number
  className?: string
  children: ReactNode
}

export function Popover({
  open,
  onClose,
  align = 'right',
  side = 'bottom',
  width,
  className = '',
  children,
}: Props) {
  const ref = useRef<HTMLDivElement | null>(null)

  useEffect(() => {
    if (!open) return
    const onPointerDown = (e: MouseEvent) => {
      const container = ref.current?.parentElement ?? ref.current
      if (container && !container.contains(e.target as Node)) {
        onClose()
      }
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        onClose()
      }
    }
    document.addEventListener('mousedown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      document.removeEventListener('mousedown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [open, onClose])

  if (!open) return null

  return (
    <div
      ref={ref}
      className={`harmony-popover side-${side} align-${align} ${className}`}
      style={width ? { width } : undefined}
    >
      {children}
    </div>
  )
}
