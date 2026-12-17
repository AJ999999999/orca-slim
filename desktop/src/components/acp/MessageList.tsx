import { useEffect, useRef, useState } from 'react'
import { Bot, ChevronDown, ChevronRight, Sparkles, User } from 'lucide-react'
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
      {turns.map((turn) => {
        if (turn.role === 'system') {
          return (
            <div key={turn.id} className="acp-turn system">
              {turn.text}
            </div>
          )
        }

        const isUser = turn.role === 'user'
        const timeStr = new Date(turn.createdAt).toLocaleTimeString([], {
          hour: '2-digit',
          minute: '2-digit',
        })

        return (
          <div key={turn.id} className={`acp-turn ${turn.role}`}>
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

            {turn.text && <MarkdownView content={turn.text} />}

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
  )
}
