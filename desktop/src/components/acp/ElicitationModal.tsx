import { useMemo, useState, type FormEvent } from 'react'
import { HelpCircle, Send, XCircle } from 'lucide-react'
import type { PromptQueueItem } from '../../types/acp'

interface ElicitationField {
  key: string
  label: string
  kind: 'text' | 'select' | 'multiselect' | 'boolean'
  options: string[]
  required?: boolean
  defaultValue?: unknown
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function parseElicitationFields(params: unknown): {
  title: string
  message: string | null
  fields: ElicitationField[]
} {
  if (!isRecord(params)) {
    return {
      title: 'Agent Question',
      message: typeof params === 'string' ? params : null,
      fields: [{ key: 'answer', label: 'Your Response', kind: 'text', options: [] }],
    }
  }

  const title =
    (typeof params.title === 'string' && params.title) ||
    (typeof params.header === 'string' && params.header) ||
    'Agent Elicitation'

  const message =
    (typeof params.message === 'string' && params.message) ||
    (typeof params.question === 'string' && params.question) ||
    (typeof params.prompt === 'string' && params.prompt) ||
    null

  const fields: ElicitationField[] = []

  // Shape 1: questions[] (ask_question style)
  if (Array.isArray(params.questions)) {
    params.questions.forEach((q, idx) => {
      if (!isRecord(q)) return
      const key =
        (typeof q.id === 'string' && q.id) ||
        (typeof q.name === 'string' && q.name) ||
        `q_${idx}`
      const label =
        (typeof q.question === 'string' && q.question) ||
        (typeof q.label === 'string' && q.label) ||
        `Question ${idx + 1}`
      const rawOptions = Array.isArray(q.options) ? q.options : []
      const options = rawOptions
        .map((opt) =>
          typeof opt === 'string'
            ? opt
            : isRecord(opt) && typeof opt.label === 'string'
              ? opt.label
              : isRecord(opt) && typeof opt.value === 'string'
                ? opt.value
                : null,
        )
        .filter((v): v is string => Boolean(v))

      const isMulti = Boolean(q.is_multi_select || q.multiSelect || q.multiple)
      fields.push({
        key,
        label,
        kind: options.length > 0 ? (isMulti ? 'multiselect' : 'select') : 'text',
        options,
        required: Boolean(q.required),
      })
    })
  }

  // Shape 2: requestedSchema (MCP elicitation JSON Schema)
  if (fields.length === 0 && isRecord(params.requestedSchema)) {
    const props = isRecord(params.requestedSchema.properties)
      ? params.requestedSchema.properties
      : {}
    const requiredSet = new Set(
      Array.isArray(params.requestedSchema.required)
        ? params.requestedSchema.required.filter((x): x is string => typeof x === 'string')
        : [],
    )

    for (const [key, rawSchema] of Object.entries(props)) {
      if (!isRecord(rawSchema)) continue
      const label =
        (typeof rawSchema.title === 'string' && rawSchema.title) ||
        (typeof rawSchema.description === 'string' && rawSchema.description) ||
        key
      const enumVals = Array.isArray(rawSchema.enum)
        ? rawSchema.enum.map((v) => String(v))
        : []
      const schemaType = typeof rawSchema.type === 'string' ? rawSchema.type : 'string'

      if (schemaType === 'boolean') {
        fields.push({
          key,
          label,
          kind: 'boolean',
          options: [],
          required: requiredSet.has(key),
          defaultValue: Boolean(rawSchema.default),
        })
      } else if (enumVals.length > 0) {
        fields.push({
          key,
          label,
          kind: 'select',
          options: enumVals,
          required: requiredSet.has(key),
          defaultValue: rawSchema.default ?? enumVals[0],
        })
      } else if (schemaType === 'array' && isRecord(rawSchema.items) && Array.isArray(rawSchema.items.enum)) {
        fields.push({
          key,
          label,
          kind: 'multiselect',
          options: rawSchema.items.enum.map((v) => String(v)),
          required: requiredSet.has(key),
          defaultValue: [],
        })
      } else {
        fields.push({
          key,
          label,
          kind: 'text',
          options: [],
          required: requiredSet.has(key),
          defaultValue: rawSchema.default ?? '',
        })
      }
    }
  }

  // Shape 3: single question with top-level options[]
  if (fields.length === 0 && Array.isArray(params.options)) {
    const options = params.options
      .map((opt) => (typeof opt === 'string' ? opt : isRecord(opt) && typeof opt.label === 'string' ? opt.label : null))
      .filter((v): v is string => Boolean(v))
    if (options.length > 0) {
      fields.push({
        key: 'selection',
        label: message ?? 'Select an option',
        kind: params.multiSelect ? 'multiselect' : 'select',
        options,
      })
    }
  }

  if (fields.length === 0) {
    fields.push({
      key: 'answer',
      label: 'Response',
      kind: 'text',
      options: [],
    })
  }

  return { title, message, fields }
}

interface Props {
  item: PromptQueueItem
  queueLength: number
  submitting: boolean
  error: string | null
  onSubmit: (formValues: Record<string, unknown>) => void
  onDeny: () => void
}

export function ElicitationModal({
  item,
  queueLength,
  submitting,
  error,
  onSubmit,
  onDeny,
}: Props) {
  const { record } = item
  const parsed = useMemo(() => parseElicitationFields(record.params), [record.params])

  const [values, setValues] = useState<Record<string, unknown>>(() => {
    const init: Record<string, unknown> = {}
    for (const f of parsed.fields) {
      if (f.defaultValue !== undefined) {
        init[f.key] = f.defaultValue
      } else if (f.kind === 'select') {
        init[f.key] = f.options[0] ?? ''
      } else if (f.kind === 'multiselect') {
        init[f.key] = []
      } else if (f.kind === 'boolean') {
        init[f.key] = false
      } else {
        init[f.key] = ''
      }
    }
    return init
  })
  const [notes, setNotes] = useState('')

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault()
    const payload: Record<string, unknown> = { ...values }
    if (notes.trim()) payload.notes = notes.trim()
    onSubmit(payload)
  }

  const toggleMulti = (key: string, opt: string) => {
    setValues((prev) => {
      const current = Array.isArray(prev[key]) ? (prev[key] as string[]) : []
      const next = current.includes(opt)
        ? current.filter((v) => v !== opt)
        : [...current, opt]
      return { ...prev, [key]: next }
    })
  }

  return (
    <div className="acp-modal-backdrop" role="dialog" aria-modal="true" aria-label="Agent Elicitation">
      <form className="acp-modal" onSubmit={handleSubmit}>
        <div className="acp-modal-header">
          <div className="acp-modal-title">
            <HelpCircle size={17} style={{ color: 'var(--muted-foreground)' }} />
            <span>{parsed.title}</span>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)' }}>
            <span className="acp-pill">session {record.session_id.slice(0, 8)}</span>
            {queueLength > 1 && <span className="acp-pill amber">1 of {queueLength}</span>}
          </div>
        </div>

        <div className="acp-modal-body">
          {error && <div className="acp-error-banner">{error}</div>}
          {parsed.message && <div style={{ color: 'var(--text)' }}>{parsed.message}</div>}

          {parsed.fields.map((field) => (
            <div key={field.key} className="acp-field">
              <label className="acp-field-label">
                {field.label}
                {field.required ? ' *' : ''}
              </label>

              {field.kind === 'select' && (
                <select
                  className="acp-select"
                  value={String(values[field.key] ?? '')}
                  onChange={(e) => setValues((p) => ({ ...p, [field.key]: e.target.value }))}
                >
                  {field.options.map((opt) => (
                    <option key={opt} value={opt}>
                      {opt}
                    </option>
                  ))}
                </select>
              )}

              {field.kind === 'multiselect' && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
                  {field.options.map((opt) => {
                    const selected =
                      Array.isArray(values[field.key]) &&
                      (values[field.key] as string[]).includes(opt)
                    return (
                      <label
                        key={opt}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: 'var(--space-2)',
                          fontSize: 'var(--text-sm)',
                          cursor: 'pointer',
                        }}
                      >
                        <input
                          type="checkbox"
                          checked={selected}
                          onChange={() => toggleMulti(field.key, opt)}
                        />
                        <span>{opt}</span>
                      </label>
                    )
                  })}
                </div>
              )}

              {field.kind === 'boolean' && (
                <label
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: 'var(--space-2)',
                    fontSize: 'var(--text-sm)',
                    cursor: 'pointer',
                  }}
                >
                  <input
                    type="checkbox"
                    checked={Boolean(values[field.key])}
                    onChange={(e) => setValues((p) => ({ ...p, [field.key]: e.target.checked }))}
                  />
                  <span>Yes</span>
                </label>
              )}

              {field.kind === 'text' && (
                <textarea
                  className="acp-textarea"
                  rows={2}
                  required={field.required}
                  value={String(values[field.key] ?? '')}
                  onChange={(e) => setValues((p) => ({ ...p, [field.key]: e.target.value }))}
                  placeholder="Enter response..."
                />
              )}
            </div>
          ))}

          <div className="acp-field">
            <label className="acp-field-label">Additional Notes (optional)</label>
            <input
              className="acp-input"
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
              placeholder="Optional context or constraints..."
            />
          </div>
        </div>

        <div className="acp-modal-footer">
          <button
            type="button"
            className="acp-btn acp-btn-danger"
            disabled={submitting}
            onClick={onDeny}
          >
            <XCircle size={14} />
            <span>Dismiss / Deny</span>
          </button>
          <button type="submit" className="acp-btn acp-btn-primary" disabled={submitting}>
            <Send size={14} />
            <span>Submit Reply</span>
          </button>
        </div>
      </form>
    </div>
  )
}
