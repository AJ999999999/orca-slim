import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from 'react'
import {
  ArrowDown,
  ArrowUp,
  Bot,
  Check,
  FileCode2,
  Image as ImageIcon,
  MessageSquare,
  Paperclip,
  Pencil,
  Plus,
  Send,
  Slash,
  Sparkles,
  Square,
  Trash2,
  X,
} from 'lucide-react'
import type { AcpImageAttachment, QueuedMessage } from '../../stores/botChatStore'
import {
  MAX_TEXT_FILE_BYTES,
  filesFromDataTransfer,
  isTextLikeFile,
} from '../../utils/attachments'

export type { AcpImageAttachment }

export interface MentionItem {
  id: string
  label: string
  kind: 'bot' | 'skill' | 'file' | 'chat'
  detail?: string
}

export interface SlashCommandItem {
  id: string
  label: string
  detail: string
}

export interface ComposerAttachment {
  id: string
  name: string
  mime: string
  size: number
  previewUrl?: string
  base64Data?: string
  textContent?: string
  loading?: boolean
}

const DEFAULT_MENTIONS: MentionItem[] = [
  { id: 'lead', label: 'lead', kind: 'bot', detail: 'Team Lead · architect, dispatch & overrule' },
  { id: 'worker', label: 'worker', kind: 'bot', detail: 'Universal Worker · dynamic runtime skills' },
  { id: 'ea', label: 'ea', kind: 'bot', detail: 'Executive Assistant · hygiene & briefings (ro)' },
  { id: 'app-engineering', label: 'app-engineering', kind: 'skill', detail: 'Web, API & SQL engineering' },
  { id: 'etl-data-pipeline', label: 'etl-data-pipeline', kind: 'skill', detail: 'Python/SQL ETL & idempotency' },
  { id: 'sre-diagnostics', label: 'sre-diagnostics', kind: 'skill', detail: 'OpenShift read-only diagnostics' },
  { id: 'cicd-pipeline', label: 'cicd-pipeline', kind: 'skill', detail: 'CI/CD triage & release gates' },
  { id: 'issue-triage', label: 'issue-triage', kind: 'skill', detail: 'Ticket classification & intake' },
  { id: 'ui-review-pack', label: 'ui-review-pack', kind: 'skill', detail: 'Before/after slider HTML pack' },
  { id: 'etl-review-pack', label: 'etl-review-pack', kind: 'skill', detail: 'Schema & row/null diff HTML pack' },
  { id: 'api-review-pack', label: 'api-review-pack', kind: 'skill', detail: 'OpenAPI & SQL delta HTML pack' },
]

const DEFAULT_SLASH_COMMANDS: SlashCommandItem[] = [
  { id: 'compact', label: '/compact', detail: 'Compact session context now' },
  { id: 'rewind', label: '/rewind', detail: 'Rewind to latest git checkpoint' },
  { id: 'fork', label: '/fork', detail: 'Fork current conversation into new thread' },
  { id: 'review', label: '/review', detail: 'Open Diff tab for review' },
  { id: 'critic', label: '/critic', detail: 'Request independent 5-lens critic review' },
  { id: 'spec', label: '/spec', detail: 'Draft concise contract/spec first' },
  { id: 'inbox', label: '/inbox', detail: 'Open DecisionGate Inbox' },
  { id: 'bots', label: '/bots', detail: 'Open Bots & Scorecard panel' },
  { id: 'warroom', label: '/warroom', detail: 'Open Multi-Bot War Room' },
  { id: 'split', label: '/split', detail: 'Toggle War Room side-by-side split pane' },
  { id: 'clear', label: '/clear', detail: 'Clear current composer draft' },
]

function loadDraft(key?: string): string {
  if (!key || typeof window === 'undefined') return ''
  try {
    return window.localStorage.getItem(`orca.draft.${key}`) ?? ''
  } catch {
    return ''
  }
}

function saveDraft(key: string | undefined, value: string): void {
  if (!key || typeof window === 'undefined') return
  try {
    if (value) window.localStorage.setItem(`orca.draft.${key}`, value)
    else window.localStorage.removeItem(`orca.draft.${key}`)
  } catch {
    // Ignore storage quota errors
  }
}

interface Props {
  disabled: boolean
  promptInFlight: boolean
  draftKey?: string
  placeholder?: string
  allowImages?: boolean
  mentionItems?: MentionItem[]
  queuedMessages?: QueuedMessage[]
  onSend: (text: string, images?: AcpImageAttachment[]) => void
  onQueue?: (text: string, images?: AcpImageAttachment[]) => void
  onCancel: () => void
  onSlashCommand?: (commandId: string) => boolean
  onEditQueued?: (id: string, text: string) => void
  onMoveQueued?: (id: string, dir: -1 | 1) => void
  onRemoveQueued?: (id: string) => void
  onSendQueuedNow?: (item: QueuedMessage) => void
  draftOverride?: string | null
  onDraftOverrideConsumed?: () => void
  appendSnippet?: { nonce: number; text: string } | null
  footerLeft?: ReactNode
  footerRight?: ReactNode
}

function MentionIcon({ kind }: { kind: MentionItem['kind'] }) {
  if (kind === 'bot') return <Bot size={11} />
  if (kind === 'skill') return <Sparkles size={11} />
  if (kind === 'file') return <FileCode2 size={11} />
  return <MessageSquare size={11} />
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

export function PromptComposer({
  disabled,
  promptInFlight,
  draftKey,
  placeholder = 'Message, @mention, /command, or paste screenshot...',
  allowImages = true,
  mentionItems,
  queuedMessages = [],
  onSend,
  onQueue,
  onCancel,
  onSlashCommand,
  onEditQueued,
  onMoveQueued,
  onRemoveQueued,
  onSendQueuedNow,
  draftOverride,
  onDraftOverrideConsumed,
  appendSnippet,
  footerLeft,
  footerRight,
}: Props) {
  const [text, setText] = useState(() => loadDraft(draftKey))
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([])
  const [attachWarning, setAttachWarning] = useState<string | null>(null)
  const [dragActive, setDragActive] = useState(false)
  const [mentionQuery, setMentionQuery] = useState<string | null>(null)
  const [mentionIdx, setMentionIdx] = useState(0)
  const [slashQuery, setSlashQuery] = useState<string | null>(null)
  const [slashIdx, setSlashIdx] = useState(0)
  const [editingQueueId, setEditingQueueId] = useState<string | null>(null)
  const [editingQueueText, setEditingQueueText] = useState('')
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const lastSnippetNonceRef = useRef<number>(0)
  const attachmentsRef = useRef<ComposerAttachment[]>([])

  const revokePreviewUrls = (list: ComposerAttachment[]) => {
    for (const a of list) {
      if (a.previewUrl) URL.revokeObjectURL(a.previewUrl)
    }
  }

  useEffect(() => {
    attachmentsRef.current = attachments
  }, [attachments])

  useEffect(() => {
    setText(loadDraft(draftKey))
    setMentionQuery(null)
    setSlashQuery(null)
  }, [draftKey])

  useEffect(() => {
    saveDraft(draftKey, text)
  }, [draftKey, text])

  useEffect(() => {
    if (typeof draftOverride === 'string') {
      setText(draftOverride)
      onDraftOverrideConsumed?.()
      textareaRef.current?.focus()
    }
  }, [draftOverride, onDraftOverrideConsumed])

  useEffect(() => {
    if (!appendSnippet || appendSnippet.nonce === lastSnippetNonceRef.current) return
    lastSnippetNonceRef.current = appendSnippet.nonce
    setText((prev) => {
      const sep = prev && !prev.endsWith('\n') ? '\n' : ''
      return `${prev}${sep}${appendSnippet.text}`
    })
    requestAnimationFrame(() => textareaRef.current?.focus())
  }, [appendSnippet])

  useEffect(() => {
    return () => {
      revokePreviewUrls(attachmentsRef.current)
    }
  }, [])

  const allMentions = useMemo(() => {
    const merged = new Map<string, MentionItem>()
    for (const item of DEFAULT_MENTIONS) merged.set(`${item.kind}:${item.id}`, item)
    for (const item of mentionItems ?? []) merged.set(`${item.kind}:${item.id}`, item)
    return Array.from(merged.values())
  }, [mentionItems])

  const filteredMentions = useMemo(() => {
    if (mentionQuery === null) return []
    const q = mentionQuery.toLowerCase()
    return allMentions
      .filter((m) => m.label.toLowerCase().includes(q) || (m.detail ?? '').toLowerCase().includes(q))
      .slice(0, 8)
  }, [allMentions, mentionQuery])

  const filteredSlash = useMemo(() => {
    if (slashQuery === null) return []
    const q = slashQuery.toLowerCase()
    return DEFAULT_SLASH_COMMANDS.filter(
      (c) => c.id.includes(q) || c.detail.toLowerCase().includes(q),
    ).slice(0, 8)
  }, [slashQuery])

  const detectTriggers = (val: string, caret: number) => {
    const before = val.slice(0, caret)
    const slashMatch = /^\/([a-zA-Z0-9_-]*)$/.exec(before)
    if (slashMatch) {
      setSlashQuery(slashMatch[1])
      setSlashIdx(0)
      setMentionQuery(null)
      return
    }
    setSlashQuery(null)

    const match = /(?:^|\s)@([a-zA-Z0-9_.:/-]*)$/.exec(before)
    if (match) {
      setMentionQuery(match[1])
      setMentionIdx(0)
    } else {
      setMentionQuery(null)
    }
  }

  const insertMention = (item: MentionItem) => {
    const el = textareaRef.current
    const caret = el?.selectionStart ?? text.length
    const before = text.slice(0, caret)
    const after = text.slice(caret)
    const replaced = before.replace(/@([a-zA-Z0-9_.:/-]*)$/, `@${item.id} `)
    setText(replaced + after)
    setMentionQuery(null)
    requestAnimationFrame(() => {
      if (textareaRef.current) {
        textareaRef.current.focus()
        textareaRef.current.setSelectionRange(replaced.length, replaced.length)
      }
    })
  }

  const runSlash = (cmd: SlashCommandItem) => {
    setSlashQuery(null)
    if (cmd.id === 'clear') {
      setText('')
      revokePreviewUrls(attachmentsRef.current)
      setAttachments([])
      setAttachWarning(null)
      return
    }
    if (onSlashCommand?.(cmd.id)) {
      setText('')
      return
    }
    setText(`/${cmd.id} `)
    requestAnimationFrame(() => textareaRef.current?.focus())
  }

  const MAX_IMAGE_BYTES = 8 * 1024 * 1024

  const addFiles = (files: FileList | File[]) => {
    const next: ComposerAttachment[] = []
    const warnings: string[] = []
    for (const file of Array.from(files)) {
      const isImage = file.type.startsWith('image/')
      if (isImage && !allowImages) {
        warnings.push(
          `Image "${file.name || 'screenshot.png'}" skipped: image attachments are supported in Build sessions, not background bot dispatch.`,
        )
        continue
      }
      if (isImage && file.size > MAX_IMAGE_BYTES) {
        warnings.push(
          `Image "${file.name || 'screenshot.png'}" (${formatBytes(file.size)}) exceeds the 8 MB limit and was not attached.`,
        )
        continue
      }
      const id = `att-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`
      const wantsText = !isImage && isTextLikeFile(file) && file.size <= MAX_TEXT_FILE_BYTES
      next.push({
        id,
        name: file.name || (isImage ? 'screenshot.png' : 'attachment'),
        mime: file.type || 'application/octet-stream',
        size: file.size,
        previewUrl: isImage ? URL.createObjectURL(file) : undefined,
        loading: isImage || wantsText,
      })
      if (isImage) {
        const reader = new FileReader()
        reader.onload = () => {
          const raw = typeof reader.result === 'string' ? reader.result : ''
          const comma = raw.indexOf(',')
          const b64 = comma >= 0 ? raw.slice(comma + 1) : ''
          setAttachments((prev) =>
            prev.map((a) =>
              a.id === id ? { ...a, base64Data: b64 || undefined, loading: false } : a,
            ),
          )
        }
        reader.onerror = () => {
          setAttachments((prev) =>
            prev.map((a) => (a.id === id ? { ...a, loading: false } : a)),
          )
        }
        reader.readAsDataURL(file)
      } else if (wantsText) {
        void file
          .text()
          .then((content) => {
            setAttachments((prev) =>
              prev.map((a) => (a.id === id ? { ...a, textContent: content, loading: false } : a)),
            )
          })
          .catch(() => {
            setAttachments((prev) =>
              prev.map((a) => (a.id === id ? { ...a, loading: false } : a)),
            )
          })
      }
    }
    if (warnings.length > 0) {
      setAttachWarning(warnings.join(' '))
    } else if (next.length > 0) {
      setAttachWarning(null)
    }
    if (next.length > 0) {
      setAttachments((prev) => {
        const combined = [...prev, ...next]
        if (combined.length > 6) {
          revokePreviewUrls(combined.slice(6))
          setAttachWarning('At most 6 attachments are allowed per message; extra files were dropped.')
          return combined.slice(0, 6)
        }
        return combined
      })
    }
  }

  const removeAttachment = (id: string) => {
    setAttachments((prev) => {
      const found = prev.find((a) => a.id === id)
      if (found?.previewUrl) URL.revokeObjectURL(found.previewUrl)
      return prev.filter((a) => a.id !== id)
    })
  }

  const handlePaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = filesFromDataTransfer(e.clipboardData)
    if (files.length > 0) {
      e.preventDefault()
      addFiles(files)
    }
  }

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    if (!Array.from(e.dataTransfer?.types ?? []).includes('Files')) return
    e.preventDefault()
    e.dataTransfer.dropEffect = 'copy'
    if (!dragActive) setDragActive(true)
  }

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragActive(false)
  }

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    const files = filesFromDataTransfer(e.dataTransfer)
    setDragActive(false)
    if (files.length === 0) return
    e.preventDefault()
    addFiles(files)
  }

  const submit = () => {
    const trimmed = text.trim()
    if ((!trimmed && attachments.length === 0) || disabled) return
    if (attachments.some((a) => a.loading)) return

    if (trimmed.startsWith('/') && attachments.length === 0) {
      const cmdToken = trimmed.slice(1).split(/\s+/)[0].toLowerCase()
      if (cmdToken === 'clear') {
        setText('')
        revokePreviewUrls(attachmentsRef.current)
        setAttachments([])
        setAttachWarning(null)
        setSlashQuery(null)
        return
      }
      if (onSlashCommand?.(cmdToken)) {
        setText('')
        setSlashQuery(null)
        return
      }
    }

    const imageAttachments: AcpImageAttachment[] = attachments
      .filter((a) => a.mime.startsWith('image/') && Boolean(a.base64Data))
      .map((a) => ({
        mime_type: a.mime,
        data: a.base64Data as string,
        name: a.name,
      }))
    const nonImageAtts = attachments.filter(
      (a) => !(a.mime.startsWith('image/') && Boolean(a.base64Data)),
    )
    const textAtts = nonImageAtts.filter((a) => typeof a.textContent === 'string')
    const noteAtts = nonImageAtts.filter((a) => typeof a.textContent !== 'string')
    const attBlocks = [
      ...textAtts.map((a) => `--- Attached file: ${a.name} ---\n${a.textContent}`),
      ...noteAtts.map((a) => `[Attached: ${a.name} (${a.mime}, ${formatBytes(a.size)})]`),
    ]
    const attSuffix = attBlocks.length > 0 ? `\n\n${attBlocks.join('\n\n')}` : ''
    const payload = `${trimmed}${attSuffix}`.trim()
    const imgsOpt = imageAttachments.length > 0 ? imageAttachments : undefined

    setText('')
    saveDraft(draftKey, '')
    revokePreviewUrls(attachmentsRef.current)
    setAttachments([])
    setAttachWarning(null)
    setMentionQuery(null)
    setSlashQuery(null)

    if (promptInFlight && onQueue) {
      onQueue(payload, imgsOpt)
      return
    }
    if (!promptInFlight) onSend(payload, imgsOpt)
  }

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault()
    submit()
  }

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (slashQuery !== null && filteredSlash.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setSlashIdx((i) => (i + 1) % filteredSlash.length)
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        setSlashIdx((i) => (i - 1 + filteredSlash.length) % filteredSlash.length)
        return
      }
      if (e.key === 'Tab' || e.key === 'Enter') {
        e.preventDefault()
        runSlash(filteredSlash[slashIdx])
        return
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        setSlashQuery(null)
        return
      }
    }
    if (mentionQuery !== null && filteredMentions.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setMentionIdx((i) => (i + 1) % filteredMentions.length)
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        setMentionIdx((i) => (i - 1 + filteredMentions.length) % filteredMentions.length)
        return
      }
      if (e.key === 'Tab' || e.key === 'Enter') {
        e.preventDefault()
        insertMention(filteredMentions[mentionIdx])
        return
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        setMentionQuery(null)
        return
      }
    }
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault()
      submit()
    }
  }

  return (
    <div
      className={`acp-composer-wrap ${dragActive ? 'drag-active' : ''}`}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      <div className="acp-composer-stage">
      {queuedMessages.length > 0 && (
        <div
          className="acp-queue-list"
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: 'var(--space-1)',
            marginBottom: 6,
            padding: 'var(--space-1-5)',
            borderRadius: 'var(--radius-md)',
            border: '1px solid var(--border)',
            background: 'var(--card)',
          }}
        >
          <div className="muted-xs" style={{ fontSize: 'var(--text-2xs)', fontWeight: 500 }}>
            Queued ({queuedMessages.length})
          </div>
          {queuedMessages.map((q, idx) => {
            const isEditing = editingQueueId === q.id
            return (
              <div
                key={q.id}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 'var(--space-1-5)',
                  padding: 'var(--space-1) var(--space-1-5)',
                  borderRadius: 'var(--radius-sm)',
                  background: 'var(--muted)',
                  fontSize: 'var(--text-xs)',
                }}
              >
                {isEditing ? (
                  <>
                    <input
                      className="acp-select"
                      style={{ flex: 1 }}
                      value={editingQueueText}
                      autoFocus
                      onChange={(e) => setEditingQueueText(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') {
                          onEditQueued?.(q.id, editingQueueText)
                          setEditingQueueId(null)
                        } else if (e.key === 'Escape') {
                          setEditingQueueId(null)
                        }
                      }}
                    />
                    <button
                      type="button"
                      className="icon-btn"
                      title="Save"
                      onClick={() => {
                        onEditQueued?.(q.id, editingQueueText)
                        setEditingQueueId(null)
                      }}
                    >
                      <Check size={12} />
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      title="Cancel"
                      onClick={() => setEditingQueueId(null)}
                    >
                      <X size={12} />
                    </button>
                  </>
                ) : (
                  <>
                    <span className="truncate" style={{ flex: 1 }}>
                      {q.text || (q.images?.length ? `[${q.images.length} image(s)]` : '')}
                    </span>
                    {q.images && q.images.length > 0 && (
                      <span className="badge badge-muted mono" title={`${q.images.length} image attachment(s)`}>
                        <ImageIcon size={10} /> {q.images.length}
                      </span>
                    )}
                    <button
                      type="button"
                      className="icon-btn"
                      title="Move up"
                      disabled={idx === 0}
                      onClick={() => onMoveQueued?.(q.id, -1)}
                    >
                      <ArrowUp size={11} />
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      title="Move down"
                      disabled={idx === queuedMessages.length - 1}
                      onClick={() => onMoveQueued?.(q.id, 1)}
                    >
                      <ArrowDown size={11} />
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      title="Edit queued message"
                      onClick={() => {
                        setEditingQueueId(q.id)
                        setEditingQueueText(q.text)
                      }}
                    >
                      <Pencil size={11} />
                    </button>
                    {onSendQueuedNow && !promptInFlight && (
                      <button
                        type="button"
                        className="icon-btn"
                        title="Send now"
                        onClick={() => onSendQueuedNow(q)}
                      >
                        <Send size={11} />
                      </button>
                    )}
                    <button
                      type="button"
                      className="icon-btn"
                      title="Remove"
                      onClick={() => onRemoveQueued?.(q.id)}
                    >
                      <Trash2 size={11} />
                    </button>
                  </>
                )}
              </div>
            )
          })}
        </div>
      )}

      {slashQuery !== null && filteredSlash.length > 0 && (
        <div
          role="listbox"
          aria-label="Slash commands"
          style={{
            position: 'absolute',
            bottom: '100%',
            left: 0,
            right: 0,
            marginBottom: 'var(--space-1)',
            background: 'var(--popover)',
            border: '1px solid var(--border)',
            borderRadius: 'var(--radius-md)',
            boxShadow: 'var(--shadow-md, 0 8px 24px rgba(0,0,0,0.35))',
            zIndex: 40,
            maxHeight: 240,
            overflowY: 'auto',
            padding: 'var(--space-1)',
          }}
        >
          {filteredSlash.map((cmd, idx) => (
            <button
              key={cmd.id}
              type="button"
              role="option"
              aria-selected={idx === slashIdx}
              onMouseDown={(e) => {
                e.preventDefault()
                runSlash(cmd)
              }}
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 'var(--space-2)',
                width: '100%',
                textAlign: 'left',
                padding: 'var(--space-1-5) var(--space-2)',
                borderRadius: 'var(--radius-sm)',
                border: 'none',
                background: idx === slashIdx ? 'var(--secondary)' : 'transparent',
                color: 'var(--foreground)',
                cursor: 'pointer',
                fontSize: 'var(--text-xs)',
              }}
            >
              <Slash size={11} />
              <span className="mono" style={{ fontWeight: 500 }}>
                {cmd.label}
              </span>
              <span className="truncate muted-xs" style={{ marginLeft: 'auto', fontSize: 'var(--text-2xs)' }}>
                {cmd.detail}
              </span>
            </button>
          ))}
        </div>
      )}

      {mentionQuery !== null && filteredMentions.length > 0 && (
        <div
          role="listbox"
          aria-label="Mention suggestions"
          style={{
            position: 'absolute',
            bottom: '100%',
            left: 0,
            right: 0,
            marginBottom: 'var(--space-1)',
            background: 'var(--popover)',
            border: '1px solid var(--border)',
            borderRadius: 'var(--radius-md)',
            boxShadow: 'var(--shadow-md, 0 8px 24px rgba(0,0,0,0.35))',
            zIndex: 40,
            maxHeight: 240,
            overflowY: 'auto',
            padding: 'var(--space-1)',
          }}
        >
          {filteredMentions.map((item, idx) => (
            <button
              key={`${item.kind}:${item.id}`}
              type="button"
              role="option"
              aria-selected={idx === mentionIdx}
              onMouseDown={(e) => {
                e.preventDefault()
                insertMention(item)
              }}
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 'var(--space-2)',
                width: '100%',
                textAlign: 'left',
                padding: 'var(--space-1-5) var(--space-2)',
                borderRadius: 'var(--radius-sm)',
                border: 'none',
                background: idx === mentionIdx ? 'var(--secondary)' : 'transparent',
                color: 'var(--foreground)',
                cursor: 'pointer',
                fontSize: 'var(--text-xs)',
              }}
            >
              <MentionIcon kind={item.kind} />
              <span className="mono" style={{ fontWeight: 500 }}>
                @{item.label}
              </span>
              <span className="badge badge-muted">{item.kind}</span>
              {item.detail && (
                <span className="truncate muted-xs" style={{ marginLeft: 'auto', fontSize: 'var(--text-2xs)' }}>
                  {item.detail}
                </span>
              )}
            </button>
          ))}
        </div>
      )}

      {attachWarning && (
        <div className="warn-banner compact" style={{ marginBottom: 6 }}>
          <span>{attachWarning}</span>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setAttachWarning(null)}
            aria-label="Dismiss attachment warning"
          >
            <X size={11} />
          </button>
        </div>
      )}

      {attachments.length > 0 && (
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 'var(--space-1-5)', marginBottom: 6 }}>
          {attachments.map((att) => (
            <span
              key={att.id}
              className="badge badge-muted"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1-5)', padding: 'var(--space-1) var(--space-1-5)' }}
            >
              {att.previewUrl ? (
                <img
                  src={att.previewUrl}
                  alt={att.name}
                  style={{ width: 16, height: 16, objectFit: 'cover', borderRadius: 'var(--radius-xs)' }}
                />
              ) : att.mime.startsWith('image/') ? (
                <ImageIcon size={11} />
              ) : (
                <Paperclip size={11} />
              )}
              <span className="mono" style={{ maxWidth: 140, overflow: 'hidden', textOverflow: 'ellipsis' }}>
                {att.name}
              </span>
              <span className="muted-xs">{formatBytes(att.size)}</span>
              <button
                type="button"
                className="icon-btn"
                style={{ width: 14, height: 14 }}
                onClick={() => removeAttachment(att.id)}
                aria-label={`Remove ${att.name}`}
              >
                <X size={10} />
              </button>
            </span>
          ))}
        </div>
      )}

      <form className="acp-composer" onSubmit={handleSubmit}>
        <div className="acp-composer-row">
          <input
            ref={fileInputRef}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              if (e.target.files) addFiles(e.target.files)
              e.target.value = ''
            }}
          />
          <button
            type="button"
            className="icon-btn"
            style={{ alignSelf: 'flex-end', marginBottom: 4 }}
            title="Attach file or image (or paste / drop it here)"
            aria-label="Attach file"
            disabled={disabled}
            onClick={() => fileInputRef.current?.click()}
          >
            <Paperclip size={14} />
          </button>
          <textarea
            ref={textareaRef}
            className="acp-composer-input"
            rows={2}
            placeholder={placeholder}
            value={text}
            onChange={(e) => {
              setText(e.target.value)
              detectTriggers(e.target.value, e.target.selectionStart ?? e.target.value.length)
            }}
            onClick={(e) =>
              detectTriggers(text, (e.target as HTMLTextAreaElement).selectionStart ?? text.length)
            }
            onPaste={handlePaste}
            onKeyDown={handleKeyDown}
            disabled={disabled}
          />
          {promptInFlight ? (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
              {onQueue && (text.trim() || attachments.length > 0) && (
                <button
                  type="submit"
                  className="acp-btn acp-btn-primary acp-composer-send"
                  title="Queue follow-up message (Enter)"
                  aria-label="Queue message"
                >
                  <Plus size={12} />
                  <span>Queue</span>
                </button>
              )}
              <button
                type="button"
                className="acp-btn acp-btn-danger acp-composer-send"
                onClick={onCancel}
                title="Cancel active turn"
                aria-label="Cancel active turn"
              >
                <Square size={12} />
                <span>Stop</span>
              </button>
            </div>
          ) : (
            <button
              type="submit"
              className="acp-btn acp-btn-primary acp-composer-send"
              disabled={disabled || (!text.trim() && attachments.length === 0)}
              title="Send prompt (Enter)"
              aria-label="Send prompt"
            >
              <Send size={13} />
            </button>
          )}
        </div>
        <div className="acp-composer-hint">
          {footerLeft || footerRight ? (
            <>
              <div className="acp-composer-controls">{footerLeft}</div>
              <div className="acp-composer-controls">{footerRight}</div>
            </>
          ) : (
            <>
              <span>
                Enter {promptInFlight && onQueue ? 'queue' : 'send'} · @ mention · / command · Ctrl+V
                or drop an image / file
              </span>
              <span>{promptInFlight ? 'Streaming…' : 'Ready'}</span>
            </>
          )}
        </div>
      </form>
      </div>
    </div>
  )
}
