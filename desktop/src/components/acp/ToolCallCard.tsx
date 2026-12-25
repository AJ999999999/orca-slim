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

function extractExitCode(output: unknown): number | null {
  if (output && typeof output === 'object') {
    const rec = output as Record<string, unknown>
    for (const key of ['exitCode', 'exit_code', 'code', 'statusCode']) {
      if (typeof rec[key] === 'number' && Number.isFinite(rec[key])) {
        return rec[key] as number
      }
    }
  }
  if (typeof output === 'string') {
    const m = /exit(?:ed with)?(?: code)?[:\s]+(-?\d+)/i.exec(output)
    if (m) return Number(m[1])
  }
  return null
}

function InlineDiffPreview({ diff }: { diff: string }) {
  const lines = diff.split(/\r?\n/).slice(0, 120)
  return (
    <pre className="acp-tool-pre" style={{ padding: 'var(--space-1-5) 0', overflowX: 'auto' }}>
      {lines.map((line, i) => {
        const isAdd = line.startsWith('+') && !line.startsWith('+++')
        const isDel = line.startsWith('-') && !line.startsWith('---')
        const isHunk = line.startsWith('@@')
        return (
          <div
            key={i}
            style={{
              padding: '0 var(--space-2)',
              background: isAdd
                ? 'var(--diff-add-bg, rgba(34,197,94,0.12))'
                : isDel
                  ? 'var(--diff-del-bg, rgba(239,68,68,0.12))'
                  : 'transparent',
              color: isAdd
                ? 'var(--status-success, #4ade80)'
                : isDel
                  ? 'var(--destructive, #f87171)'
                  : isHunk
                    ? 'var(--muted-foreground)'
                    : 'inherit',
            }}
          >
            {line || ' '}
          </div>
        )
      })}
      {diff.split(/\r?\n/).length > 120 && (
        <div className="muted-xs" style={{ padding: 'var(--space-1) var(--space-2)' }}>
          … truncated (open Diff tab for full file)
        </div>
      )}
    </pre>
  )
}

interface Props {
  tool: ToolCallItem
}

export function ToolCallCard({ tool }: Props) {
  const [expanded, setExpanded] = useState(tool.status === 'failed' || Boolean(tool.diff))
  const duration = formatDuration(tool.startedAt, tool.updatedAt)
  const exitCode = extractExitCode(tool.output)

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
        <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1-5)' }}>
          {exitCode !== null && (
            <span
              className={`acp-pill ${exitCode === 0 ? 'green' : 'red'} mono`}
              title={`Exit code ${exitCode}`}
            >
              exit {exitCode}
            </span>
          )}
          {duration && (
            <span className="mono" style={{ color: 'var(--muted-foreground)', fontSize: 'var(--text-2xs)' }}>
              {duration}
            </span>
          )}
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
              <InlineDiffPreview diff={tool.diff} />
            </div>
          )}
          {tool.output !== undefined && (
            <div>
              <div className="acp-tool-section-label">Output</div>
              <pre className="acp-tool-pre">{formatPayload(tool.output)}</pre>
            </div>
          )}
          {tool.input === undefined && tool.output === undefined && !tool.diff && (
            <div style={{ color: 'var(--muted-foreground)', fontSize: 'var(--text-2xs)' }}>
              Waiting for tool output (call_id: {tool.callId})...
            </div>
          )}
        </div>
      )}
    </div>
  )
}
