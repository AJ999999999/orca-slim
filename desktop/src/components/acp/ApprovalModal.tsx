import { useState } from 'react'
import { ChevronDown, ChevronRight, ShieldAlert, ShieldCheck, ShieldOff } from 'lucide-react'
import type { ApprovalDecision, PromptQueueItem } from '../../types/acp'

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function extractSummary(params: unknown): {
  toolName: string | null
  commandOrPath: string | null
  description: string | null
} {
  if (!isRecord(params)) {
    return { toolName: null, commandOrPath: null, description: null }
  }
  const toolName =
    (typeof params.tool === 'string' && params.tool) ||
    (typeof params.toolName === 'string' && params.toolName) ||
    (typeof params.name === 'string' && params.name) ||
    (isRecord(params.toolCall) && typeof params.toolCall.title === 'string'
      ? params.toolCall.title
      : null) ||
    null

  const commandOrPath =
    (typeof params.command === 'string' && params.command) ||
    (typeof params.path === 'string' && params.path) ||
    (typeof params.filePath === 'string' && params.filePath) ||
    (isRecord(params.input) && typeof params.input.command === 'string'
      ? params.input.command
      : null) ||
    (isRecord(params.input) && typeof params.input.path === 'string'
      ? params.input.path
      : null) ||
    null

  const description =
    (typeof params.message === 'string' && params.message) ||
    (typeof params.description === 'string' && params.description) ||
    (typeof params.reason === 'string' && params.reason) ||
    null

  return { toolName, commandOrPath, description }
}

interface Props {
  item: PromptQueueItem
  queueLength: number
  submitting: boolean
  error: string | null
  onDecision: (decision: ApprovalDecision) => void
}

export function ApprovalModal({
  item,
  queueLength,
  submitting,
  error,
  onDecision,
}: Props) {
  const { record } = item
  const { toolName, commandOrPath, description } = extractSummary(record.params)
  const [showRawPayload, setShowRawPayload] = useState(false)

  return (
    <div className="acp-modal-backdrop" role="dialog" aria-modal="true" aria-label="Approval Request">
      <div className="acp-modal">
        <div className="acp-modal-header">
          <div className="acp-modal-title">
            <ShieldAlert size={17} style={{ color: 'var(--amber)' }} />
            <span>Permission Request</span>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)' }}>
            <span className="acp-pill">session {record.session_id.slice(0, 8)}</span>
            {queueLength > 1 && <span className="acp-pill amber">1 of {queueLength}</span>}
          </div>
        </div>

        <div className="acp-modal-body">
          {error && <div className="acp-error-banner">{error}</div>}

          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 'var(--space-1-5)', alignItems: 'center' }}>
            <span className="acp-pill cyan">{record.method}</span>
            {toolName && <span className="acp-pill">{toolName}</span>}
          </div>

          {description && <div style={{ color: 'var(--text)' }}>{description}</div>}

          {commandOrPath && (
            <div className="acp-field">
              <div className="acp-field-label">Target / Command</div>
              <pre className="acp-tool-pre">{commandOrPath}</pre>
            </div>
          )}

          <div className="acp-field">
            <button
              type="button"
              className="disclosure-toggle"
              aria-expanded={showRawPayload}
              onClick={() => setShowRawPayload((v) => !v)}
            >
              {showRawPayload ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
              <span>Inspect raw JSON payload</span>
            </button>
            {showRawPayload && (
              <pre className="acp-tool-pre">{JSON.stringify(record.params, null, 2)}</pre>
            )}
          </div>
        </div>

        <div className="acp-modal-footer">
          <button
            type="button"
            className="acp-btn acp-btn-danger"
            disabled={submitting}
            onClick={() => onDecision('deny')}
          >
            <ShieldOff size={14} />
            <span>Deny</span>
          </button>
          <button
            type="button"
            className="acp-btn"
            disabled={submitting}
            onClick={() => onDecision('allow_once')}
          >
            <ShieldCheck size={14} />
            <span>Allow Once</span>
          </button>
          <button
            type="button"
            className="acp-btn acp-btn-success"
            disabled={submitting}
            onClick={() => onDecision('allow_session')}
          >
            <ShieldCheck size={14} />
            <span>Allow Session</span>
          </button>
        </div>
      </div>
    </div>
  )
}
