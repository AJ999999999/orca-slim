import { useState } from 'react'
import { Brain, ChevronDown, ChevronRight, FileText, GitCommitHorizontal } from 'lucide-react'
import type { ChildAgentItem } from '../../types/acp'

interface Props {
  child: ChildAgentItem
}

export function ChildAgentCard({ child }: Props) {
  const [expanded, setExpanded] = useState(false)

  return (
    <div className="acp-child-card">
      <button
        type="button"
        className="acp-child-header"
        onClick={() => setExpanded((v) => !v)}
        aria-expanded={expanded}
      >
        <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1-5)', minWidth: 0 }}>
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          <Brain size={13} style={{ color: 'var(--purple)', flexShrink: 0 }} />
          <strong>AGY Brain</strong>
          <span className="acp-pill purple">{child.childId.slice(0, 10)}</span>
          <span
            style={{
              color: 'var(--text-secondary)',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
          >
            {child.lastSummary}
          </span>
        </span>
        <span className="acp-pill">{child.steps.length} events</span>
      </button>

      {expanded && (
        <div className="acp-child-steps">
          {child.steps.map((step, idx) => (
            <div key={`${step.seq}-${idx}`} className="acp-child-step">
              {step.kind === 'artifact' ? (
                <FileText size={11} style={{ color: 'var(--purple)', flexShrink: 0 }} />
              ) : (
                <GitCommitHorizontal size={11} style={{ color: 'var(--muted)', flexShrink: 0 }} />
              )}
              <span className="acp-pill" style={{ padding: '0 var(--space-1-5)', fontSize: 'var(--text-3xs)' }}>
                {step.kind}
              </span>
              {step.path && <span className="acp-child-step-path">{step.path}</span>}
              <span>{step.summary}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
