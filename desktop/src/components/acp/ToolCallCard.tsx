import { useState } from 'react'
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Loader2,
  ShieldAlert,
  Wrench,
  XCircle,
} from 'lucide-react'
import type { ToolCallItem } from '../../types/acp'

function formatPayload(value: unknown): string {
  if (typeof value === 'string') return value
  try {
    return JSON.stringify(value, null, 2)
  } catch {
    return String(value)
  }
}

function formatDuration(startMs: number, endMs: number): string | null {
  const diff = endMs - startMs
  if (diff <= 0) return null
  if (diff < 1000) return `${diff}ms`
  return `${(diff / 1000).toFixed(1)}s`
}

interface Props {
  tool: ToolCallItem
}

export function ToolCallCard({ tool }: Props) {
  const [expanded, setExpanded] = useState(tool.status === 'failed' || Boolean(tool.diff))
  const duration = formatDuration(tool.startedAt, tool.updatedAt)

  const badgeClass =
    tool.status === 'completed'
      ? 'green'
      : tool.status === 'failed'
        ? 'red'
        : tool.status === 'denied'
          ? 'amber'
          : 'cyan'

  const StatusIcon =
    tool.status === 'completed'
      ? CheckCircle2
      : tool.status === 'failed'
        ? XCircle
        : tool.status === 'denied'
          ? ShieldAlert
          : Loader2

  return (
    <div className="acp-tool-card">
      <button
        type="button"
        className="acp-tool-header"
        onClick={() => setExpanded((v) => !v)}
        aria-expanded={expanded}
      >
        <span className="acp-tool-title">
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          <Wrench size={12} />
          <strong>{tool.name}</strong>
          {tool.childAgentId && (
            <span className="acp-pill purple">child:{tool.childAgentId.slice(0, 8)}</span>
          )}
        </span>
        <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
          {duration && <span style={{ color: 'var(--muted)', fontSize: 11 }}>{duration}</span>}
          <span className={`acp-pill ${badgeClass}`}>
            <StatusIcon size={11} className={tool.status === 'running' ? 'acp-spin' : undefined} />
            <span>{tool.status}</span>
          </span>
        </span>
      </button>

      {expanded && (
        <div className="acp-tool-body">
          {tool.input !== undefined && (
            <div>
              <div className="acp-tool-section-label">Input</div>
              <pre className="acp-tool-pre">{formatPayload(tool.input)}</pre>
            </div>
          )}
          {tool.diff && (
            <div>
              <div className="acp-tool-section-label">Diff</div>
              <pre className="acp-tool-pre">{tool.diff}</pre>
            </div>
          )}
          {tool.output !== undefined && (
            <div>
              <div className="acp-tool-section-label">Output</div>
              <pre className="acp-tool-pre">{formatPayload(tool.output)}</pre>
            </div>
          )}
          {tool.input === undefined && tool.output === undefined && !tool.diff && (
            <div style={{ color: 'var(--muted)', fontSize: 11 }}>
              Waiting for tool output (call_id: {tool.callId})...
            </div>
          )}
        </div>
      )}
    </div>
  )
}
