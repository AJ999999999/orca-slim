import { Component, type ErrorInfo, type ReactNode } from 'react'

interface Props {
  label?: string
  children: ReactNode
}

interface State {
  error: Error | null
}

/**
 * Isolates render/lifecycle crashes in one panel so the rest of the workbench
 * stays usable instead of React unmounting the entire root tree (blank window).
 */
export class PanelErrorBoundary extends Component<Props, State> {
  state: State = { error: null }

  static getDerivedStateFromError(error: Error): State {
    return { error }
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error(`[PanelErrorBoundary${this.props.label ? `:${this.props.label}` : ''}]`, error, info)
  }

  private reset = () => this.setState({ error: null })

  render(): ReactNode {
    const { error } = this.state
    if (!error) return this.props.children
    return (
      <div className="panel-error-fallback" role="alert">
        <div className="panel-error-title">
          {this.props.label ? `${this.props.label} crashed` : 'Panel crashed'}
        </div>
        <div className="panel-error-message mono">{error.message || String(error)}</div>
        <button className="secondary" onClick={this.reset}>
          Try again
        </button>
      </div>
    )
  }
}
