import { memo, useEffect, useRef, useState } from 'react'
import { Bot, CheckCircle2, ChevronDown, ChevronRight, Loader2, Sparkles, User, Wrench, XCircle } from 'lucide-react'
import type { ChatTurnItem, ToolCallItem } from '../../types/acp'
import { ChildAgentCard } from './ChildAgentCard'
import { MarkdownView } from './MarkdownView'
import { ToolCallCard } from './ToolCallCard'

function formatTotalDuration(tools: ToolCallItem[]): string | null {
  const totalMs = tools.reduce((acc, t) => acc + Math.max(0, t.updatedAt - t.startedAt), 0)
  if (totalMs <= 0) return null
  if (totalMs < 1000) return `${totalMs}ms`
  return `${(totalMs / 1000).toFixed(1)}s`
}

function ToolCallGroup({ tools }: { tools: ToolCallItem[] }) {
  const hasRunning = tools.some((t) => t.status === 'running')
  const failedCount = tools.filter((t) => t.status === 'failed' || t.status === 'denied').length
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null)
  const expanded = userExpanded ?? (hasRunning || failedCount > 0)

  if (tools.length === 0) return null
  if (tools.length === 1 && !expanded && tools[0].status !== 'completed') {
    return <ToolCallCard tool={tools[0]} />
  }

  const totalDuration = formatTotalDuration(tools)
  const label = tools.length === 1 ? 'Used 1 tool' : `Used ${tools.length} tools`

  const StatusIcon = hasRunning ? Loader2 : failedCount > 0 ? XCircle : CheckCircle2
  const badgeClass = hasRunning ? 'cyan' : failedCount > 0 ? 'red' : 'green'
  const statusLabel = hasRunning
    ? 'running'
    : failedCount > 0
      ? `${failedCount} failed`
      : 'completed'

  return (
    <div className="acp-tool-group" style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
      <button
        type="button"
        className="acp-tool-header"
        onClick={() => setUserExpanded(!expanded)}
        aria-expanded={expanded}
        style={{
          border: '1px solid var(--border, rgba(255,255,255,0.08))',
          borderRadius: 6,
          padding: '5px 10px',
          background: 'rgba(255,255,255,0.02)',
        }}
      >
        <span className="acp-tool-title">
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          <Wrench size={12} />
          <span>{label}</span>
        </span>
        <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
          {totalDuration && <span style={{ color: 'var(--muted)', fontSize: 11 }}>{totalDuration}</span>}
          <span className={`acp-pill ${badgeClass}`}>
            <StatusIcon size={11} className={hasRunning ? 'acp-spin' : undefined} />
            <span>{statusLabel}</span>
          </span>
        </span>
      </button>

      {expanded && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6, paddingLeft: 10 }}>
          {tools.map((tool) => (
            <ToolCallCard key={tool.callId} tool={tool} />
          ))}
        </div>
      )}
    </div>
  )
}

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

const MessageTurnRow = memo(function MessageTurnRow({
  turn,
  agentKind,
}: {
  turn: ChatTurnItem
  agentKind?: string | null
}) {
  if (turn.role === 'system') {
    return <div className="acp-turn system">{turn.text}</div>
  }

  const isUser = turn.role === 'user'
  const timeStr = new Date(turn.createdAt).toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
  })

  return (
    <div className={`acp-turn ${turn.role}`}>
      <div className="acp-turn-meta">
        <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
          {isUser ? <User size={12} /> : <Bot size={12} />}
          <span className="acp-turn-role">
            {isUser ? 'You' : agentKind === 'antigravity' ? 'Antigravity' : 'Copilot'}
          </span>
          {turn.streaming && <span className="acp-streaming-dot" title="Streaming" />}
        </span>
        <span>
          epoch {turn.epoch} · {timeStr}
        </span>
      </div>

      {!isUser && turn.thinking && (
        <ThinkingBlock text={turn.thinking} streaming={turn.streaming} />
      )}

      {!isUser && turn.tools.length > 0 && <ToolCallGroup tools={turn.tools} />}

      {turn.text && <MarkdownView content={turn.text} />}

      {isUser && turn.tools.length > 0 && <ToolCallGroup tools={turn.tools} />}

      {turn.childAgents.length > 0 && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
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
  agentKind?: string | null
}

export function MessageList({ turns, hasActiveSession, agentKind }: Props) {
  const scrollRef = useRef<HTMLDivElement | null>(null)
  const stickToBottomRef = useRef(true)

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

  if (turns.length === 0) {
    return (
      <div className="acp-messages">
        <div className="acp-empty-state">
          <Bot size={28} style={{ color: 'var(--accent)' }} />
          <div className="acp-empty-title">
            {hasActiveSession ? 'Session Ready' : 'No Active ACP Session'}
          </div>
          <div>
            {hasActiveSession
              ? 'Send a prompt below to stream live Markdown, tool calls, child-agent events, and per-turn git rewind checkpoints.'
              : 'Start a GitHub Copilot or Antigravity (AGY) ACP session above to begin.'}
          </div>
        </div>
      </div>
    )
  }

  return (
    <div ref={scrollRef} className="acp-messages" onScroll={handleScroll}>
      {turns.map((turn) => (
        <MessageTurnRow key={turn.id} turn={turn} agentKind={agentKind} />
      ))}
    </div>
  )
}
