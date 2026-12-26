import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ArrowDown,
  ArrowUp,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  GitFork,
  Inbox,
  Loader2,
  Pencil,
  Quote,
  RotateCcw,
  RotateCw,
  Search,
  Send,
  Sparkles,
  User,
  X,
} from 'lucide-react'
import type { ChatTurnItem, ToolCallItem } from '../../types/acp'
import { ChildAgentCard } from './ChildAgentCard'
import { MarkdownView } from './MarkdownView'
import { ToolActivityRun } from './ToolActivityRun'

function ThinkingBlock({ text, streaming }: { text: string; streaming?: boolean }) {
  const [userToggled, setUserToggled] = useState<boolean | null>(null)
  const open = userToggled !== null ? userToggled : Boolean(streaming)
  if (!text) return null

  return (
    <div className="acp-thinking">
      <button
        type="button"
        className="acp-thinking-toggle"
        onClick={() => setUserToggled(!open)}
        aria-expanded={open}
      >
        {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        <Sparkles size={11} />
        <span>
          {streaming ? 'Thinking…' : 'Thought'} ({text.length.toLocaleString()} chars)
        </span>
      </button>
      {open && <div className="acp-thinking-body">{text}</div>}
    </div>
  )
}

type RenderBlock =
  | { kind: 'text'; key: string; text: string }
  | { kind: 'tool_run'; key: string; tools: ToolCallItem[] }

function buildTurnBlocks(turn: ChatTurnItem): RenderBlock[] {
  if (!turn.segments || turn.segments.length === 0) {
    const out: RenderBlock[] = []
    if (turn.text) out.push({ kind: 'text', key: 'text-0', text: turn.text })
    if (turn.tools.length > 0) out.push({ kind: 'tool_run', key: 'tools-0', tools: turn.tools })
    return out
  }

  const toolsById = new Map(turn.tools.map((t) => [t.callId, t]))
  const renderedToolIds = new Set<string>()
  const blocks: RenderBlock[] = []
  let pendingTools: ToolCallItem[] = []
  let idx = 0

  const flushTools = () => {
    if (pendingTools.length > 0) {
      blocks.push({ kind: 'tool_run', key: `run-${idx++}`, tools: pendingTools })
      pendingTools = []
    }
  }

  for (const seg of turn.segments) {
    if (seg.kind === 'tool') {
      const tool = toolsById.get(seg.callId)
      if (tool && !renderedToolIds.has(tool.callId)) {
        renderedToolIds.add(tool.callId)
        pendingTools.push(tool)
      }
    } else if (seg.text) {
      flushTools()
      blocks.push({ kind: 'text', key: `text-${idx++}`, text: seg.text })
    }
  }
  for (const tool of turn.tools) {
    if (!renderedToolIds.has(tool.callId)) {
      pendingTools.push(tool)
    }
  }
  flushTools()
  return blocks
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
                style={{ fontSize: 'var(--text-2xs)', padding: '1px var(--space-1-5)', verticalAlign: 'baseline' }}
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

interface TurnRowProps {
  turn: ChatTurnItem
  isLatestTurn?: boolean
  isLastUserTurn?: boolean
  promptInFlight?: boolean
  agentKind?: string | null
  assistantLabel?: string
  findQuery: string
  isFindMatch: boolean
  isEditing: boolean
  editDraft: string
  isCopied: boolean
  isConfirmingRewind: boolean
  setTurnRef: (id: string, el: HTMLDivElement | null) => void
  onStartEdit: (turn: ChatTurnItem) => void
  onChangeEditDraft: (val: string) => void
  onCancelEdit: () => void
  onSubmitEdit: (turn: ChatTurnItem) => void
  onResend?: (turn: ChatTurnItem) => void
  onCopy: (id: string, text: string) => void
  onRequestRewind: (id: string) => void
  onCancelRewind: () => void
  onConfirmRewind: (turn: ChatTurnItem) => void
  onForkFrom?: (turn: ChatTurnItem) => void
  onQuote?: (snippet: string) => void
  onOpenFileLine?: (path: string, line: number) => void
  onOpenGate?: (gateId: string) => void
  hasEditResend: boolean
  hasResend: boolean
  hasRewind: boolean
}

const TurnRow = memo(function TurnRow({
  turn,
  isLatestTurn = false,
  isLastUserTurn = false,
  promptInFlight = false,
  agentKind,
  assistantLabel,
  findQuery,
  isFindMatch,
  isEditing,
  editDraft,
  isCopied,
  isConfirmingRewind,
  setTurnRef,
  onStartEdit,
  onChangeEditDraft,
  onCancelEdit,
  onSubmitEdit,
  onResend,
  onCopy,
  onRequestRewind,
  onCancelRewind,
  onConfirmRewind,
  onForkFrom,
  onQuote,
  onOpenFileLine,
  onOpenGate,
  hasEditResend,
  hasResend,
  hasRewind,
}: TurnRowProps) {
  const extTurn = turn as ChatTurnItem & {
    authorBot?: string
    gateId?: string | null
    handoffWorkItemId?: string | null
    meta?: {
      artifact_card?: {
        kind: string
        title: string
        tldr?: string
        work_item_id?: string
        gate_id?: string
        coverage_pct?: number | null
      }
    } | null
  }
  const artifactCard = extTurn.meta?.artifact_card ?? null
  const fileLinks = useMemo(
    () => (onOpenFileLine && turn.text ? extractFileLinks(turn.text) : []),
    [onOpenFileLine, turn.text],
  )

  if (turn.role === 'system') {
    return (
      <div
        ref={(el) => setTurnRef(turn.id, el)}
        className="acp-turn system"
      >
        {turn.text}
      </div>
    )
  }

  const isUser = turn.role === 'user'
  const timeStr = new Date(turn.createdAt).toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
  })
  const resolvedLabel = isUser
    ? 'You'
    : extTurn.authorBot && extTurn.authorBot !== 'user' && extTurn.authorBot !== 'system'
      ? `@${extTurn.authorBot}`
      : assistantLabel || (agentKind === 'antigravity' ? 'Antigravity' : 'Copilot')

  return (
    <div
      ref={(el) => setTurnRef(turn.id, el)}
      className={`acp-turn ${turn.role}`}
      style={
        isFindMatch
          ? { outline: '1px solid var(--ring)', borderRadius: 'var(--radius-md)' }
          : undefined
      }
    >
      <div className="acp-turn-meta">
        <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1-5)' }}>
          {isUser ? <User size={12} /> : <Bot size={12} />}
          <span className="acp-turn-role">{resolvedLabel}</span>
          {turn.streaming && <span className="acp-streaming-dot" title="Streaming" />}
        </span>
        <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1)' }}>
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
              onClick={() => onCopy(turn.id, turn.text)}
            >
              {isCopied ? <Check size={11} /> : <Copy size={11} />}
            </button>
          )}
          {isUser && isLastUserTurn && hasEditResend && !isEditing && (
            <button
              type="button"
              className="icon-btn"
              style={{ width: 20, height: 20 }}
              title="Edit and resend"
              aria-label="Edit and resend"
              onClick={() => onStartEdit(turn)}
            >
              <Pencil size={11} />
            </button>
          )}
          {isUser && isLastUserTurn && hasResend && !isEditing && (
            <button
              type="button"
              className="icon-btn"
              style={{ width: 20, height: 20 }}
              title="Resend message"
              aria-label="Resend message"
              onClick={() => onResend?.(turn)}
            >
              <RotateCw size={11} />
            </button>
          )}
          {isUser && hasRewind && !isEditing && (
            <button
              type="button"
              className="icon-btn"
              style={{ width: 20, height: 20 }}
              title="Rewind to this turn"
              aria-label="Rewind to this turn"
              onClick={() => onRequestRewind(turn.id)}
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

      {isConfirmingRewind && hasRewind && (
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 'var(--space-2)',
            padding: 'var(--space-1-5) var(--space-2)',
            marginBottom: 6,
            borderRadius: 'var(--radius-sm)',
            border: '1px solid var(--status-warning, #f59e0b)',
            background: 'var(--card)',
            fontSize: 'var(--text-xs)',
          }}
        >
          <span>Rewind workspace/thread to this turn?</span>
          <div style={{ display: 'flex', gap: 'var(--space-1-5)' }}>
            <button
              type="button"
              className="acp-btn acp-btn-xs"
              onClick={onCancelRewind}
            >
              Cancel
            </button>
            <button
              type="button"
              className="acp-btn acp-btn-primary acp-btn-xs"
              onClick={() => onConfirmRewind(turn)}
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
        <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
          <textarea
            className="acp-composer-input"
            rows={4}
            value={editDraft}
            autoFocus
            onChange={(e) => onChangeEditDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
                e.preventDefault()
                onSubmitEdit(turn)
              } else if (e.key === 'Escape') {
                onCancelEdit()
              }
            }}
          />
          <div style={{ display: 'flex', gap: 'var(--space-1-5)', justifyContent: 'flex-end' }}>
            <button
              type="button"
              className="acp-btn acp-btn-xs"
              onClick={onCancelEdit}
            >
              <X size={11} /> Cancel
            </button>
            <button
              type="button"
              className="acp-btn acp-btn-primary acp-btn-xs"
              disabled={!editDraft.trim()}
              onClick={() => onSubmitEdit(turn)}
            >
              <Send size={11} /> Resend
            </button>
          </div>
        </div>
      ) : isUser && turn.text ? (
        <>
          {renderHighlightedText(turn.text, findQuery)}
          {isLastUserTurn &&
            (hasEditResend || hasResend) &&
            (isLatestTurn || turn.text.length > 240 || turn.text.includes('\n\n')) && (
              <div className="acp-turn-footer" data-testid="last-user-turn-actions">
                <span className="acp-turn-footer-status">
                  {isLatestTurn ? (
                    promptInFlight ? (
                      <>
                        <Loader2 size={11} className="acp-spin acp-tone-running" />
                        <span>Waiting for response…</span>
                      </>
                    ) : (
                      <span>No response yet</span>
                    )
                  ) : null}
                </span>
                <span className="acp-turn-footer-btns">
                  {hasEditResend && (
                    <button
                      type="button"
                      className="acp-btn acp-btn-ghost acp-btn-xs"
                      onClick={() => onStartEdit(turn)}
                      title="Edit this message and resend"
                    >
                      <Pencil size={11} />
                      <span>Edit</span>
                    </button>
                  )}
                  {hasResend && (
                    <button
                      type="button"
                      className={`acp-btn acp-btn-xs ${isLatestTurn ? 'acp-btn-primary' : 'acp-btn-ghost'}`}
                      onClick={() => onResend?.(turn)}
                      title={
                        isLatestTurn && promptInFlight
                          ? 'Cancel hung request and resend this message'
                          : 'Resend this message'
                      }
                    >
                      <RotateCw size={11} />
                      <span>{isLatestTurn && promptInFlight ? 'Cancel & Resend' : 'Resend'}</span>
                    </button>
                  )}
                </span>
              </div>
            )}
        </>
      ) : (
        buildTurnBlocks(turn).map((block) =>
          block.kind === 'text' ? (
            <MarkdownView key={block.key} content={block.text} />
          ) : (
            <ToolActivityRun
              key={block.key}
              tools={block.tools}
              turnStreaming={Boolean(turn.streaming || (isLatestTurn && promptInFlight))}
              onOpenFileLine={onOpenFileLine}
            />
          ),
        )
      )}

      {artifactCard ? (
        <div
          data-testid="chat-artifact-card"
          style={{
            marginTop: 'var(--space-2)',
            padding: 'var(--space-2-5) var(--space-3)',
            border: 'var(--stroke-thin) solid var(--border)',
            borderRadius: 'var(--radius-lg)',
            background: 'var(--card)',
            display: 'flex',
            flexDirection: 'column',
            gap: 'var(--space-1-5)',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 'var(--space-2)', flexWrap: 'wrap' }}>
            <div className="row-tight" style={{ gap: 'var(--space-1-5)' }}>
              <span className="badge badge-accent mono">{artifactCard.kind}</span>
              <span style={{ fontWeight: 600, fontSize: 'var(--text-xs)' }}>{artifactCard.title}</span>
            </div>
            {typeof artifactCard.coverage_pct === 'number' && (
              <span className={`badge mono ${artifactCard.coverage_pct < 100 ? 'badge-amber' : 'badge-green'}`}>
                {artifactCard.coverage_pct}% diff coverage
              </span>
            )}
          </div>
          {artifactCard.tldr && (
            <div className="muted-xs" style={{ lineHeight: 'var(--leading-snug)' }}>
              {artifactCard.tldr}
            </div>
          )}
          {(artifactCard.gate_id || extTurn.gateId) && onOpenGate && (
            <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)' }}>
              <button
                type="button"
                className="acp-btn acp-btn-primary acp-btn-xs"
                onClick={() => onOpenGate((artifactCard.gate_id || extTurn.gateId)!)}
              >
                <Inbox size={11} />
                <span>Inspect Interactive Pack</span>
              </button>
            </div>
          )}
        </div>
      ) : (
        extTurn.gateId &&
        onOpenGate && (
          <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)', marginTop: 'var(--space-2)' }}>
            <button
              type="button"
              className="acp-btn acp-btn-primary acp-btn-xs"
              onClick={() => onOpenGate(extTurn.gateId!)}
            >
              <Inbox size={11} />
              <span>Review Gate ({extTurn.gateId})</span>
            </button>
          </div>
        )
      )}

      {fileLinks.length > 0 && onOpenFileLine && (
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 'var(--space-1)', marginTop: 6 }}>
          {fileLinks.map((fl) => (
            <button
              key={fl.raw}
              type="button"
              className="badge badge-muted mono"
              style={{ border: 'none', cursor: 'pointer', fontSize: 'var(--text-2xs)' }}
              title={`Open ${fl.path} at line ${fl.line}`}
              onClick={() => onOpenFileLine(fl.path, fl.line)}
            >
              {fl.raw}
            </button>
          ))}
        </div>
      )}

      {isUser && turn.tools.length > 0 && (
        <ToolActivityRun
          tools={turn.tools}
          turnStreaming={turn.streaming}
          onOpenFileLine={onOpenFileLine}
        />
      )}

      {turn.childAgents.length > 0 && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
          {turn.childAgents.map((child) => (
            <ChildAgentCard key={child.childId} child={child} />
          ))}
        </div>
      )}
    </div>
  )
})

interface Props {
  turns: ChatTurnItem[]
  hasActiveSession: boolean
  promptInFlight?: boolean
  agentKind?: string | null
  assistantLabel?: string
  onEditResend?: (turn: ChatTurnItem, newText: string) => void
  onResend?: (turn: ChatTurnItem) => void
  onRewindTo?: (turn: ChatTurnItem) => void
  onForkFrom?: (turn: ChatTurnItem) => void
  onQuote?: (snippet: string) => void
  onOpenFileLine?: (path: string, line: number) => void
  onOpenGate?: (gateId: string) => void
}

const INITIAL_VISIBLE_TURNS = 60
const LOAD_MORE_TURNS_STEP = 60

export function MessageList({
  turns,
  hasActiveSession,
  promptInFlight = false,
  agentKind,
  assistantLabel,
  onEditResend,
  onResend,
  onRewindTo,
  onForkFrom,
  onQuote,
  onOpenFileLine,
  onOpenGate,
}: Props) {
  const scrollRef = useRef<HTMLDivElement | null>(null)
  const turnRefs = useRef<Record<string, HTMLDivElement | null>>({})
  const stickToBottomRef = useRef(true)
  const [visibleLimit, setVisibleLimit] = useState(INITIAL_VISIBLE_TURNS)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [editDraft, setEditDraft] = useState('')
  const [copiedId, setCopiedId] = useState<string | null>(null)
  const [confirmRewindId, setConfirmRewindId] = useState<string | null>(null)
  const [findOpen, setFindOpen] = useState(false)
  const [findQuery, setFindQuery] = useState('')
  const [findMatchIdx, setFindMatchIdx] = useState(0)
  const [selectedQuote, setSelectedQuote] = useState<string | null>(null)

  const hiddenCount = Math.max(0, turns.length - visibleLimit)
  const visibleTurns = useMemo(
    () => (hiddenCount > 0 ? turns.slice(hiddenCount) : turns),
    [turns, hiddenCount],
  )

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
    const targetId = matchTurnIds[wrapped]
    const fullIdx = turns.findIndex((t) => t.id === targetId)
    if (fullIdx >= 0 && fullIdx < hiddenCount) {
      setVisibleLimit(turns.length - fullIdx + 10)
      window.requestAnimationFrame(() => {
        turnRefs.current[targetId]?.scrollIntoView({ block: 'center', behavior: 'smooth' })
      })
      return
    }
    turnRefs.current[targetId]?.scrollIntoView({ block: 'center', behavior: 'smooth' })
  }

  const callbacksRef = useRef({ onEditResend, onResend, onRewindTo, onForkFrom, editDraft })
  callbacksRef.current = { onEditResend, onResend, onRewindTo, onForkFrom, editDraft }

  const lastUserTurnId = useMemo(() => {
    for (let i = turns.length - 1; i >= 0; i -= 1) {
      if (turns[i].role === 'user') return turns[i].id
    }
    return null
  }, [turns])

  const handleCopy = useCallback((id: string, text: string) => {
    void navigator.clipboard?.writeText(text)
    setCopiedId(id)
    setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1200)
  }, [])

  const setTurnRef = useCallback((id: string, el: HTMLDivElement | null) => {
    turnRefs.current[id] = el
  }, [])

  const handleStartEdit = useCallback((turn: ChatTurnItem) => {
    setEditingId(turn.id)
    setEditDraft(turn.text)
  }, [])

  const handleCancelEdit = useCallback(() => {
    setEditingId(null)
  }, [])

  const handleSubmitEdit = useCallback((turn: ChatTurnItem) => {
    const draft = callbacksRef.current.editDraft.trim()
    if (draft) {
      callbacksRef.current.onEditResend?.(turn, draft)
      setEditingId(null)
    }
  }, [])

  const handleResendStable = useCallback((turn: ChatTurnItem) => {
    if (callbacksRef.current.onResend) {
      callbacksRef.current.onResend(turn)
    } else if (callbacksRef.current.onEditResend && turn.text.trim()) {
      callbacksRef.current.onEditResend(turn, turn.text)
    }
  }, [])

  const handleRequestRewind = useCallback((id: string) => {
    setConfirmRewindId(id)
  }, [])

  const handleCancelRewind = useCallback(() => {
    setConfirmRewindId(null)
  }, [])

  const handleConfirmRewind = useCallback((turn: ChatTurnItem) => {
    setConfirmRewindId(null)
    callbacksRef.current.onRewindTo?.(turn)
  }, [])

  const handleForkFromStable = useCallback((turn: ChatTurnItem) => {
    callbacksRef.current.onForkFrom?.(turn)
  }, [])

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
            gap: 'var(--space-1-5)',
            padding: 'var(--space-1-5) var(--space-3)',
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
          {hiddenCount > 0 && (
            <div className="acp-earlier-bar" data-testid="load-earlier-turns">
              <span className="muted-xs">
                Showing latest {visibleTurns.length} of {turns.length} turns ({hiddenCount} earlier hidden for speed)
              </span>
              <div className="row-tight">
                <button
                  type="button"
                  className="acp-btn acp-btn-xs"
                  onClick={() => setVisibleLimit((v) => v + LOAD_MORE_TURNS_STEP)}
                >
                  Load {Math.min(LOAD_MORE_TURNS_STEP, hiddenCount)} earlier
                </button>
                <button
                  type="button"
                  className="acp-btn acp-btn-ghost acp-btn-xs"
                  onClick={() => setVisibleLimit(turns.length)}
                >
                  Show all
                </button>
              </div>
            </div>
          )}
          {visibleTurns.map((turn, idx) => (
            <TurnRow
              key={turn.id}
              turn={turn}
              isLatestTurn={idx === visibleTurns.length - 1}
              isLastUserTurn={turn.id === lastUserTurnId}
              promptInFlight={promptInFlight}
              agentKind={agentKind}
              assistantLabel={assistantLabel}
              findQuery={findQuery}
              isFindMatch={matchTurnIds[findMatchIdx] === turn.id}
              isEditing={editingId === turn.id}
              editDraft={editingId === turn.id ? editDraft : ''}
              isCopied={copiedId === turn.id}
              isConfirmingRewind={confirmRewindId === turn.id}
              setTurnRef={setTurnRef}
              onStartEdit={handleStartEdit}
              onChangeEditDraft={setEditDraft}
              onCancelEdit={handleCancelEdit}
              onSubmitEdit={handleSubmitEdit}
              onResend={onResend || onEditResend ? handleResendStable : undefined}
              onCopy={handleCopy}
              onRequestRewind={handleRequestRewind}
              onCancelRewind={handleCancelRewind}
              onConfirmRewind={handleConfirmRewind}
              onForkFrom={onForkFrom ? handleForkFromStable : undefined}
              onQuote={onQuote}
              onOpenFileLine={onOpenFileLine}
              onOpenGate={onOpenGate}
              hasEditResend={Boolean(onEditResend)}
              hasResend={Boolean(onResend || onEditResend)}
              hasRewind={Boolean(onRewindTo)}
            />
          ))}
        </div>
      </div>
    </div>
  )
}
