import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  ArrowLeftRight,
  Bot,
  CheckCircle2,
  GitBranch,
  HelpCircle,
  Loader2,
  Send,
  X,
} from 'lucide-react'
import { eventBus, TOPIC_WORK_ITEM_CHANGED } from '../../events/eventBus'
import { workItemList } from '../../rpc'
import { GROUP_CHAT_ID, isBotId, useBotChatStore } from '../../stores/botChatStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { BotId, WorkItem } from '../../types/workbench'

const ACTIVE_STATES = new Set([
  'queued',
  'leased',
  'executing',
  'waiting_for_answer',
  'eval_running',
  'critic_review',
  'review_ready',
])

interface Props {
  projectId: string | null
  worktreeId: string | null
}

function getPayloadString(payload: unknown, key: string): string | null {
  if (!payload || typeof payload !== 'object') return null
  const val = (payload as Record<string, unknown>)[key]
  return typeof val === 'string' && val.trim() ? val.trim() : null
}

function extractBotFromBranch(branch?: string | null): BotId | null {
  if (!branch || !branch.startsWith('bot/')) return null
  const slug = branch.split('/')[1]
  return slug && isBotId(slug) ? slug : null
}

export function BuildWorkerStrip({ projectId, worktreeId }: Props) {
  const [items, setItems] = useState<WorkItem[]>([])
  const [handBackOpen, setHandBackOpen] = useState(false)
  const [handBackNote, setHandBackNote] = useState('')
  const [handingBack, setHandingBack] = useState(false)

  const worktrees = useWorkspaceStore((s) => s.worktrees)
  const selectWorktree = useWorkspaceStore((s) => s.selectWorktree)
  const refreshWorkspace = useWorkspaceStore((s) => s.refresh)

  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const openTriage = useLayoutStore((s) => s.openTriage)
  const openBotChat = useLayoutStore((s) => s.openBotChat)
  const dispatchToBot = useBotChatStore((s) => s.dispatchToBot)
  const appendBotMessage = useBotChatStore((s) => s.appendMessage)

  const activeWorktree = useMemo(
    () => worktrees.find((w) => w.id === worktreeId) ?? null,
    [worktrees, worktreeId],
  )
  const currentBotOwner = extractBotFromBranch(activeWorktree?.branch)

  const loadWorkers = useCallback(async () => {
    try {
      const list = await workItemList({ limit: 40 })
      const filtered = list.filter((w) => {
        if (!ACTIVE_STATES.has(w.state)) return false
        if (!projectId) return true
        const itemProj = getPayloadString(w.payload, 'project_id')
        const itemWt = getPayloadString(w.payload, 'worktree_id')
        return itemProj === projectId || Boolean(worktreeId && itemWt === worktreeId)
      })
      setItems(filtered.slice(0, 6))
    } catch {
      // Daemon may be offline
    }
  }, [projectId, worktreeId])

  useEffect(() => {
    void loadWorkers()
    return eventBus.subscribe(TOPIC_WORK_ITEM_CHANGED, () => {
      void loadWorkers()
    })
  }, [loadWorkers])

  const currentWorktreeRunning = useMemo(
    () =>
      Boolean(
        worktreeId &&
          items.some(
            (w) =>
              getPayloadString(w.payload, 'worktree_id') === worktreeId &&
              (w.state === 'queued' ||
                w.state === 'leased' ||
                w.state === 'executing' ||
                w.state === 'eval_running' ||
                w.state === 'critic_review'),
          ),
      ),
    [items, worktreeId],
  )

  if (items.length === 0 && !currentBotOwner) return null

  const handleTakeOver = async (wtId: string) => {
    await refreshWorkspace()
    selectWorktree(wtId)
    openBuildInspector('diff')
  }

  const handleHandBack = async () => {
    if (!currentBotOwner || !worktreeId || handingBack) return
    const text =
      handBackNote.trim() ||
      'Human edits completed on this bot worktree. Please review the updated diff, re-run verification checks, and continue.'
    setHandingBack(true)
    try {
      const chatId = `bot:${currentBotOwner}`
      appendBotMessage(chatId, { role: 'user', authorBot: 'user', text })
      await dispatchToBot(chatId, currentBotOwner, text, null, {
        isolateWorktree: false,
        worktreeId,
      })
      setHandBackNote('')
      setHandBackOpen(false)
      await loadWorkers()
    } finally {
      setHandingBack(false)
    }
  }

  return (
    <div
      data-testid="build-worker-strip"
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: 'var(--space-1-5)',
        padding: 'var(--space-1-5) var(--space-3)',
        borderBottom: '1px solid var(--border)',
        background: 'var(--card)',
        fontSize: 'var(--text-xs)',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
        <span className="muted-xs row-tight" style={{ gap: 'var(--space-1)', fontWeight: 600 }}>
          <Bot size={12} />
          <span>Workers</span>
        </span>

        {currentBotOwner && (
          <button
            type="button"
            className="acp-btn acp-btn-primary acp-btn-xs"
            data-testid="hand-back-btn"
            disabled={currentWorktreeRunning}
            onClick={() => setHandBackOpen((v) => !v)}
            title={
              currentWorktreeRunning
                ? 'Wait for the active bot run on this worktree to finish before handing back'
                : `Hand this bot/${currentBotOwner} worktree back to @${currentBotOwner}`
            }
          >
            <ArrowLeftRight size={11} />
            <span>Hand Back to @{currentBotOwner}</span>
          </button>
        )}

        {items.map((w) => {
          const wtId = getPayloadString(w.payload, 'worktree_id')
          const branch = getPayloadString(w.payload, 'branch')
          const canTakeOver = Boolean(wtId && wtId !== worktreeId)
          const isRunning =
            w.state === 'queued' ||
            w.state === 'leased' ||
            w.state === 'executing' ||
            w.state === 'eval_running' ||
            w.state === 'critic_review'

          return (
            <div
              key={w.id}
              className="row-tight"
              style={{
                gap: 'var(--space-1-5)',
                padding: 'var(--space-0-5) var(--space-2)',
                borderRadius: 'var(--radius-md)',
                border: '1px solid var(--border)',
                background: 'var(--muted)',
              }}
              title={`${w.id}: ${w.title}`}
            >
              {isRunning ? (
                <Loader2 size={11} className="spin" />
              ) : w.state === 'waiting_for_answer' ? (
                <HelpCircle size={11} style={{ color: 'var(--amber, #f59e0b)' }} />
              ) : (
                <CheckCircle2 size={11} style={{ color: 'var(--green, #22c55e)' }} />
              )}
              <span className="mono" style={{ fontWeight: 600 }}>
                @{w.owner_bot}
              </span>
              <span className="muted-xs mono">{w.state}</span>
              {(() => {
                const cm = getPayloadString(w.payload, 'critic_mode')
                if (cm === 'fastpath_verified') {
                  return <span className="badge badge-green mono">fastpath</span>
                }
                if (cm === 'strong_critic') {
                  return <span className="badge badge-accent mono">critic</span>
                }
                return null
              })()}
              {branch && (
                <span className="muted-xs mono row-tight" style={{ gap: 'var(--space-0-5)' }}>
                  <GitBranch size={10} />
                  <span>{branch.slice(0, 18)}</span>
                </span>
              )}
              {canTakeOver && wtId && (
                <button
                  type="button"
                  className="pill-btn"
                  data-testid={`take-over-${w.id}`}
                  disabled={
                    w.state === 'executing' ||
                    w.state === 'eval_running' ||
                    w.state === 'critic_review'
                  }
                  onClick={() => void handleTakeOver(wtId)}
                  title={
                    w.state === 'executing' ||
                    w.state === 'eval_running' ||
                    w.state === 'critic_review'
                      ? 'Wait for this bot turn to finish or pause before taking over its worktree'
                      : "Switch Build to this bot's isolated worktree & inspect diff"
                  }
                >
                  Take Over
                </button>
              )}
              {w.state === 'waiting_for_answer' && (
                <button
                  type="button"
                  className="pill-btn"
                  onClick={() => {
                    useLayoutStore.setState({ activeBotChatId: GROUP_CHAT_ID })
                    openBuildInspector('war-room')
                  }}
                >
                  Answer
                </button>
              )}
              {w.state === 'review_ready' && (
                <button
                  type="button"
                  className="pill-btn"
                  onClick={() => openTriage('gates')}
                >
                  Review
                </button>
              )}
              {!canTakeOver && w.state !== 'waiting_for_answer' && w.state !== 'review_ready' && (
                <button
                  type="button"
                  className="pill-btn"
                  onClick={() => openBotChat(`bot:${w.owner_bot}`)}
                >
                  Open
                </button>
              )}
            </div>
          )
        })}
      </div>

      {handBackOpen && currentBotOwner && (
        <div className="row-tight" style={{ gap: 'var(--space-1-5)' }}>
          <input
            className="acp-select"
            style={{ flex: 1, fontSize: 'var(--text-xs)' }}
            placeholder={`Optional guidance for @${currentBotOwner} on ${activeWorktree?.branch ?? 'this worktree'}…`}
            value={handBackNote}
            disabled={handingBack}
            onChange={(e) => setHandBackNote(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault()
                void handleHandBack()
              } else if (e.key === 'Escape') {
                setHandBackOpen(false)
              }
            }}
          />
          <button
            type="button"
            className="acp-btn acp-btn-primary acp-btn-xs"
            disabled={handingBack}
            onClick={() => void handleHandBack()}
          >
            <Send size={11} />
            <span>{handingBack ? 'Handing back…' : 'Send'}</span>
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setHandBackOpen(false)}
            aria-label="Cancel hand back"
          >
            <X size={11} />
          </button>
        </div>
      )}
    </div>
  )
}
