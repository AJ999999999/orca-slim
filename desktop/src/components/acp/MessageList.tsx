import { useEffect, useMemo, useRef, useState } from 'react'
import {
  ArrowDown,
  ArrowUp,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  GitFork,
  Pencil,
  Quote,
  RotateCcw,
  Search,
  Send,
  Sparkles,
  User,
  X,
} from 'lucide-react'
import type { ChatTurnItem } from '../../types/acp'
import { ChildAgentCard } from './ChildAgentCard'
import { MarkdownView } from './MarkdownView'
import { ToolCallCard } from './ToolCallCard'

function ThinkingBlock({ text, streaming }: { text: string; streaming?: boolean }) {
  const [open, setOpen] = useState(Boolean(streaming))
  if (!text) return null

  return (
    <div className="acp-thinking">
      <button
        type="button"
        className="acp-thinking-toggle"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
      >
        {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        <Sparkles size={11} />
        <span>Thinking ({text.length} chars)</span>
      </button>
      {open && <div className="acp-thinking-body">{text}</div>}
    </div>
  )
}

const FILE_LINE_RE = /((?:[A-Za-z0-9_.-]+[\\/])+[A-Za-z0-9_.-]+\.[A-Za-z0-9]+):(\d+)/g

function extractFileLinks(text: string): Array<{ raw: string; path: string; line: number }> {
  const seen = new Set<string>()
  const out: Array<{ raw: string; path: string; line: number }> = []
  let m: RegExpExecArray | null
  FILE_LINE_RE.lastIndex = 0
  while ((m = FILE_LINE_RE.exec(text)) !== null) {
    const raw = m[0]
    if (seen.has(raw)) continue
    seen.add(raw)
    out.push({ raw, path: m[1].replace(/\\/g, '/'), line: Number(m[2]) })
    if (out.length >= 6) break
  }
  return out
}

function renderHighlightedText(text: string, query: string) {
  const parts = text.split(/((?:^|\s)@[a-zA-Z0-9_.:/-]+)/g)
  const q = query.trim().toLowerCase()
  return (
    <div style={{ whiteSpace: 'pre-wrap', lineHeight: 1.55 }}>
      {parts.map((part, i) => {
        const trimmed = part.trimStart()
        if (trimmed.startsWith('@') && trimmed.length > 1) {
          const lead = part.slice(0, part.length - trimmed.length)
          return (
            <span key={i}>
              {lead}
              <span
                className="badge badge-accent mono"
                style={{ fontSize: 11, padding: '1px 5px', verticalAlign: 'baseline' }}
              >
                {trimmed}
              </span>
            </span>
          )
        }
        if (q && part.toLowerCase().includes(q)) {
          const idx = part.toLowerCase().indexOf(q)
          return (
            <span key={i}>
              {part.slice(0, idx)}
              <mark style={{ background: 'var(--status-warning-bg, #f59e0b44)', color: 'inherit' }}>
                {part.slice(idx, idx + q.length)}
              </mark>
              {part.slice(idx + q.length)}
            </span>
          )
        }
        return <span key={i}>{part}</span>
      })}
    </div>
  )
}

interface Props {
  turns: ChatTurnItem[]
  hasActiveSession: boolean
  agentKind?: string | null
  assistantLabel?: string
  onEditResend?: (turn: ChatTurnItem, newText: string) => void
  onRewindTo?: (turn: ChatTurnItem) => void
  onForkFrom?: (turn: ChatTurnItem) => void
  onQuote?: (snippet: string) => void
  onOpenFileLine?: (path: string, line: number) => void
}

export function MessageList({
  turns,
  hasActiveSession,
  agentKind,
  assistantLabel,
  onEditResend,
  onRewindTo,
  onForkFrom,
  onQuote,
  onOpenFileLine,
}: Props) {
  const scrollRef = useRef<HTMLDivElement | null>(null)
  const turnRefs = useRef<Record<string, HTMLDivElement | null>>({})
  const stickToBottomRef = useRef(true)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [editDraft, setEditDraft] = useState('')
  const [copiedId, setCopiedId] = useState<string | null>(null)
  const [confirmRewindId, setConfirmRewindId] = useState<string | null>(null)
  const [findOpen, setFindOpen] = useState(false)
  const [findQuery, setFindQuery] = useState('')
  const [findMatchIdx, setFindMatchIdx] = useState(0)
  const [selectedQuote, setSelectedQuote] = useState<string | null>(null)

  const handleScroll = () => {
    const el = scrollRef.current
    if (!el) return
    const distance = el.scrollHeight - el.scrollTop - el.clientHeight
    stickToBottomRef.current = distance < 72
  }

  useEffect(() => {
    const el = scrollRef.current
    if (!el || !stickToBottomRef.current) return
    el.scrollTop = el.scrollHeight
  }, [turns])

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
        const container = scrollRef.current
        if (!container) return
        if (
          container.contains(document.activeElement) ||
          container.matches(':hover') ||
          findOpen
        ) {
          e.preventDefault()
          setFindOpen(true)
        }
      } else if (e.key === 'Escape' && findOpen) {
        setFindOpen(false)
        setFindQuery('')
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [findOpen])

  const matchTurnIds = useMemo(() => {
    const q = findQuery.trim().toLowerCase()
    if (!q) return []
    return turns.filter((t) => t.text.toLowerCase().includes(q)).map((t) => t.id)
  }, [turns, findQuery])

  const jumpToMatch = (idx: number) => {
    if (matchTurnIds.length === 0) return
    const wrapped = (idx + matchTurnIds.length) % matchTurnIds.length
    setFindMatchIdx(wrapped)
    turnRefs.current[matchTurnIds[wrapped]]?.scrollIntoView({ block: 'center', behavior: 'smooth' })
  }

  const handleCopy = (id: string, text: string) => {
    void navigator.clipboard?.writeText(text)
    setCopiedId(id)
    setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1200)
  }

  const handleMouseUp = () => {
    if (!onQuote) return
    const sel = window.getSelection()?.toString().trim() ?? ''
    setSelectedQuote(sel.length >= 2 && sel.length <= 2000 ? sel : null)
  }

  if (turns.length === 0) {
    return (
      <div className="acp-messages">
        <div className="acp-empty-state">
          <div className="acp-empty-icon">
            <Bot size={20} />
          </div>
          <div className="acp-empty-title">
            {hasActiveSession ? 'Ready when you are' : 'No active session'}
          </div>
          <div>
            {hasActiveSession
              ? 'Send a prompt below (@ mention, / command, Ctrl+V image). Select text to quote, click file:line links, or press Ctrl+F to search.'
              : 'Start a GitHub Copilot or Antigravity session above to begin working in this workspace.'}
          </div>
        </div>
      </div>
    )
  }

  return (
    <div style={{ position: 'relative', flex: 1, minHeight: 0, display: 'flex', flexDirection: 'column' }}>
      {findOpen && (
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 6,
            padding: '6px 12px',
            borderBottom: '1px solid var(--border)',
            background: 'var(--card)',
          }}
        >
          <Search size={12} className="muted-icon" />
          <input
            className="acp-select"
            style={{ flex: 1 }}
            autoFocus
            placeholder="Find in conversation..."
            value={findQuery}
            onChange={(e) => {
              setFindQuery(e.target.value)
              setFindMatchIdx(0)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') jumpToMatch(e.shiftKey ? findMatchIdx - 1 : findMatchIdx + 1)
            }}
          />
          <span className="mono muted-xs">
            {matchTurnIds.length > 0 ? `${findMatchIdx + 1}/${matchTurnIds.length}` : '0'}
          </span>
          <button type="button" className="icon-btn" onClick={() => jumpToMatch(findMatchIdx - 1)}>
            <ArrowUp size={12} />
          </button>
          <button type="button" className="icon-btn" onClick={() => jumpToMatch(findMatchIdx + 1)}>
            <ArrowDown size={12} />
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={() => {
              setFindOpen(false)
              setFindQuery('')
            }}
          >
            <X size={12} />
          </button>
        </div>
      )}

      {selectedQuote && onQuote && (
        <button
          type="button"
          className="acp-btn acp-btn-primary acp-btn-xs"
          style={{ position: 'absolute', top: 8, right: 16, zIndex: 20 }}
          onMouseDown={(e) => {
            e.preventDefault()
            onQuote(selectedQuote)
            setSelectedQuote(null)
            window.getSelection()?.removeAllRanges()
          }}
        >
          <Quote size={11} /> Quote selection
        </button>
      )}

      <div
        ref={scrollRef}
        className="acp-messages"
        onScroll={handleScroll}
        onMouseUp={handleMouseUp}
        tabIndex={-1}
      >
        <div className="acp-messages-inner">
          {turns.map((turn) => {
            if (turn.role === 'system') {
              return (
                <div
                  key={turn.id}
                  ref={(el) => {
                    turnRefs.current[turn.id] = el
                  }}
                  className="acp-turn system"
                >
                  {turn.text}
                </div>
              )
            }

            const isUser = turn.role === 'user'
            const isEditing = editingId === turn.id
            const isFindMatch = matchTurnIds[findMatchIdx] === turn.id
            const timeStr = new Date(turn.createdAt).toLocaleTimeString([], {
              hour: '2-digit',
              minute: '2-digit',
            })
            const fileLinks = onOpenFileLine && turn.text ? extractFileLinks(turn.text) : []

            return (
              <div
                key={turn.id}
                ref={(el) => {
                  turnRefs.current[turn.id] = el
                }}
                className={`acp-turn ${turn.role}`}
                style={
                  isFindMatch
                    ? { outline: '1px solid var(--ring)', borderRadius: 'var(--radius-md)' }
                    : undefined
                }
              >
                <div className="acp-turn-meta">
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                    {isUser ? <User size={12} /> : <Bot size={12} />}
                    <span className="acp-turn-role">
                      {isUser
                        ? 'You'
                        : assistantLabel || (agentKind === 'antigravity' ? 'Antigravity' : 'Copilot')}
                    </span>
                    {turn.streaming && <span className="acp-streaming-dot" title="Streaming" />}
                  </span>
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                    <span style={{ marginRight: 4 }}>
                      epoch {turn.epoch} · {timeStr}
                    </span>
                    {onQuote && turn.text && (
                      <button
                        type="button"
                        className="icon-btn"
                        style={{ width: 20, height: 20 }}
                        title="Quote message into composer"
                        aria-label="Quote message"
                        onClick={() => onQuote(turn.text.slice(0, 600))}
                      >
                        <Quote size={11} />
                      </button>
                    )}
                    {turn.text && (
                      <button
                        type="button"
                        className="icon-btn"
                        style={{ width: 20, height: 20 }}
                        title="Copy message"
                        aria-label="Copy message"
                        onClick={() => handleCopy(turn.id, turn.text)}
                      >
                        {copiedId === turn.id ? <Check size={11} /> : <Copy size={11} />}
                      </button>
                    )}
                    {isUser && onEditResend && !isEditing && (
                      <button
                        type="button"
                        className="icon-btn"
                        style={{ width: 20, height: 20 }}
                        title="Edit and resend"
                        aria-label="Edit and resend"
                        onClick={() => {
                          setEditingId(turn.id)
                          setEditDraft(turn.text)
                        }}
                      >
                        <Pencil size={11} />
                      </button>
                    )}
                    {isUser && onRewindTo && !isEditing && (
                      <button
                        type="button"
                        className="icon-btn"
                        style={{ width: 20, height: 20 }}
                        title="Rewind to this turn"
                        aria-label="Rewind to this turn"
                        onClick={() => setConfirmRewindId(turn.id)}
                      >
                        <RotateCcw size={11} />
                      </button>
                    )}
                    {onForkFrom && !isEditing && (
                      <button
                        type="button"
                        className="icon-btn"
                        style={{ width: 20, height: 20 }}
                        title="Fork conversation from here"
                        aria-label="Fork conversation from here"
                        onClick={() => onForkFrom(turn)}
                      >
                        <GitFork size={11} />
                      </button>
                    )}
                  </span>
                </div>

                {confirmRewindId === turn.id && onRewindTo && (
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 8,
                      padding: '6px 8px',
                      marginBottom: 6,
                      borderRadius: 'var(--radius-sm)',
                      border: '1px solid var(--status-warning, #f59e0b)',
                      background: 'var(--card)',
                      fontSize: 12,
                    }}
                  >
                    <span>Rewind workspace/thread to this turn?</span>
                    <div style={{ display: 'flex', gap: 6 }}>
                      <button
                        type="button"
                        className="acp-btn acp-btn-xs"
                        onClick={() => setConfirmRewindId(null)}
                      >
                        Cancel
                      </button>
                      <button
                        type="button"
                        className="acp-btn acp-btn-primary acp-btn-xs"
                        onClick={() => {
                          setConfirmRewindId(null)
                          onRewindTo(turn)
                        }}
                      >
                        Confirm Rewind
                      </button>
                    </div>
                  </div>
                )}

                {!isUser && turn.thinking && (
                  <ThinkingBlock text={turn.thinking} streaming={turn.streaming} />
                )}

                {isEditing ? (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    <textarea
                      className="acp-composer-input"
                      rows={3}
                      value={editDraft}
                      autoFocus
                      onChange={(e) => setEditDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
                          e.preventDefault()
                          if (editDraft.trim()) {
                            onEditResend?.(turn, editDraft.trim())
                            setEditingId(null)
                          }
                        } else if (e.key === 'Escape') {
                          setEditingId(null)
                        }
                      }}
                    />
                    <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end' }}>
                      <button
                        type="button"
                        className="acp-btn acp-btn-xs"
                        onClick={() => setEditingId(null)}
                      >
                        <X size={11} /> Cancel
                      </button>
                      <button
                        type="button"
                        className="acp-btn acp-btn-primary acp-btn-xs"
                        disabled={!editDraft.trim()}
                        onClick={() => {
                          onEditResend?.(turn, editDraft.trim())
                          setEditingId(null)
                        }}
                      >
                        <Send size={11} /> Resend
                      </button>
                    </div>
                  </div>
                ) : isUser && turn.text ? (
                  renderHighlightedText(turn.text, findQuery)
                ) : (
                  turn.text && <MarkdownView content={turn.text} />
                )}

                {fileLinks.length > 0 && onOpenFileLine && (
                  <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4, marginTop: 6 }}>
                    {fileLinks.map((fl) => (
                      <button
                        key={fl.raw}
                        type="button"
                        className="badge badge-muted mono"
                        style={{ border: 'none', cursor: 'pointer', fontSize: 11 }}
                        title={`Open ${fl.path} at line ${fl.line}`}
                        onClick={() => onOpenFileLine(fl.path, fl.line)}
                      >
                        {fl.raw}
                      </button>
                    ))}
                  </div>
                )}

                {turn.tools.length > 0 && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    {turn.tools.map((tool) => (
                      <ToolCallCard key={tool.callId} tool={tool} />
                    ))}
                  </div>
                )}

                {turn.childAgents.length > 0 && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    {turn.childAgents.map((child) => (
                      <ChildAgentCard key={child.childId} child={child} />
                    ))}
                  </div>
                )}
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
