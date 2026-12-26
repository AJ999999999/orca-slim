import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  ArrowLeft,
  Bot,
  CalendarClock,
  FileText,
  HelpCircle,
  Loader2,
  Play,
  Plus,
  Save,
  Search,
  Send,
  Shield,
  Sparkles,
  Star,
  Users,
  X,
} from 'lucide-react'
import { useShallow } from 'zustand/react/shallow'
import { skillList } from '../../rpc'
import {
  extractMentions,
  GROUP_CHAT_ID,
  isBotId,
  useBotChatStore,
} from '../../stores/botChatStore'
import { useBotScorecardStore } from '../../stores/botScorecardStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useReviewInboxStore } from '../../stores/reviewInboxStore'
import type { BotId, SkillRecord } from '../../types/workbench'
import { MessageList } from '../acp/MessageList'
import { PromptComposer, type MentionItem } from '../acp/PromptComposer'

type InnerTab = 'chat' | 'soul' | 'memory' | 'schedules'

const ALL_BOTS: BotId[] = ['lead', 'worker', 'ea']
const EMPTY_MESSAGES: ReturnType<typeof useBotChatStore.getState>['threads'][string] = []
const EMPTY_QUEUE: ReturnType<typeof useBotChatStore.getState>['queues'][string] = []

export function BotHomeChatPanel() {
  const activeBotChatId = useLayoutStore((s) => s.activeBotChatId)
  const openBotChat = useLayoutStore((s) => s.openBotChat)
  const setFleetSelection = useLayoutStore((s) => s.setFleetSelection)
  const openTriage = useLayoutStore((s) => s.openTriage)
  const openMemory = useLayoutStore((s) => s.openMemory)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)

  const chatId = activeBotChatId ?? GROUP_CHAT_ID
  const isGroup = chatId === GROUP_CHAT_ID
  const isFork = chatId.startsWith('fork:')
  const botSlug = chatId.startsWith('bot:') ? chatId.slice(4) : null
  const botId: BotId | null = botSlug && isBotId(botSlug) ? botSlug : null
  const bots = useBotScorecardStore((s) => s.bots)
  const botSummary = botId ? bots.find((b) => b.bot_id === botId) : null

  const messages = useBotChatStore((s) => s.threads[chatId] ?? EMPTY_MESSAGES)
  const queue = useBotChatStore((s) => s.queues[chatId] ?? EMPTY_QUEUE)
  const busy = useBotChatStore((s) => Boolean(s.busyByChat[chatId]))
  const liveProgressMap = useBotChatStore((s) => s.liveProgressByChat[chatId] ?? null)
  const liveProgressList = useMemo(
    () => (liveProgressMap ? Object.values(liveProgressMap) : []),
    [liveProgressMap],
  )
  const files = useBotChatStore((s) => (botId ? s.filesByBot[botId] : undefined))
  const threadKeys = useBotChatStore(
    useShallow((s) => Object.keys(s.threads).slice(0, 8)),
  )
  const {
    groupMembers,
    schedules,
    pendingQuestions,
    answeringQuestionIds,
    searchResults,
    error,
    clearError,
    loadThreadMessages,
    loadPendingQuestions,
    answerQuestion,
    appendMessage,
    editAndResend,
    rewindToMessage,
    forkFromMessage,
    enqueueMessage,
    updateQueuedMessage,
    moveQueuedMessage,
    removeQueuedMessage,
    dispatchToBot,
    loadBotFiles,
    saveBotFile,
    loadSchedules,
    upsertSchedule,
    runScheduleNow,
    searchAll,
  } = useBotChatStore(
    useShallow((s) => ({
      groupMembers: s.groupMembers,
      schedules: s.schedules,
      pendingQuestions: s.pendingQuestions,
      answeringQuestionIds: s.answeringQuestionIds,
      searchResults: s.searchResults,
      error: s.error,
      clearError: s.clearError,
      loadThreadMessages: s.loadThreadMessages,
      loadPendingQuestions: s.loadPendingQuestions,
      answerQuestion: s.answerQuestion,
      appendMessage: s.appendMessage,
      editAndResend: s.editAndResend,
      rewindToMessage: s.rewindToMessage,
      forkFromMessage: s.forkFromMessage,
      enqueueMessage: s.enqueueMessage,
      updateQueuedMessage: s.updateQueuedMessage,
      moveQueuedMessage: s.moveQueuedMessage,
      removeQueuedMessage: s.removeQueuedMessage,
      dispatchToBot: s.dispatchToBot,
      loadBotFiles: s.loadBotFiles,
      saveBotFile: s.saveBotFile,
      loadSchedules: s.loadSchedules,
      upsertSchedule: s.upsertSchedule,
      runScheduleNow: s.runScheduleNow,
      searchAll: s.searchAll,
    })),
  )

  const [tab, setTab] = useState<InnerTab>('chat')
  const [soulDraft, setSoulDraft] = useState('')
  const [memoryDraft, setMemoryDraft] = useState('')
  const [savingFile, setSavingFile] = useState(false)
  const [saveStatus, setSaveStatus] = useState<string | null>(null)
  const [searchOpen, setSearchOpen] = useState(false)
  const [searchQuery, setSearchQuery] = useState('')
  const [newSchedLabel, setNewSchedLabel] = useState('')
  const [newSchedMins, setNewSchedMins] = useState(60)
  const [newSchedAction, setNewSchedAction] = useState('poll_queue')
  const [quoteSnippet, setQuoteSnippet] = useState<{ nonce: number; text: string } | null>(null)
  const [questionDrafts, setQuestionDrafts] = useState<Record<string, string>>({})
  const [availableSkills, setAvailableSkills] = useState<SkillRecord[]>([])
  const [pinnedSkills, setPinnedSkills] = useState<string[]>([])
  const [roleProfile, setRoleProfile] = useState<
    '' | 'readonly-diag' | 'code-builder' | 'data-builder' | 'ci-builder' | 'issue-triage'
  >('')

  useEffect(() => {
    void skillList({ status: 'active', limit: 60 })
      .then(setAvailableSkills)
      .catch(() => {})
  }, [])

  const relevantQuestions = useMemo(
    () =>
      pendingQuestions.filter(
        (q) =>
          q.status === 'open' &&
          (q.chat_id === chatId || isGroup || (!q.chat_id && botId && q.owner_bot === botId)),
      ),
    [pendingQuestions, chatId, isGroup, botId],
  )

  useEffect(() => {
    setTab('chat')
    setSaveStatus(null)
    void loadThreadMessages(chatId)
    void loadPendingQuestions()
    if (botId) {
      void loadBotFiles(botId)
    }
    void loadSchedules()
  }, [chatId, botId, loadThreadMessages, loadPendingQuestions, loadBotFiles, loadSchedules])

  useEffect(() => {
    if (files) {
      setSoulDraft(files.soul_md)
      setMemoryDraft(files.memory_md)
    }
  }, [files])

  const handleSend = async (text: string) => {
    const trimmed = text.trim()
    if (!trimmed) return
    appendMessage(chatId, { role: 'user', authorBot: 'user', text: trimmed })
    const mentionedBots = extractMentions(trimmed).filter(isBotId)
    const targets: BotId[] =
      mentionedBots.length > 0
        ? mentionedBots
        : botId
          ? [botId]
          : groupMembers.includes('lead')
            ? ['lead']
            : [groupMembers[0] ?? 'lead']

    for (const target of targets) {
      await dispatchToBot(chatId, target, trimmed, null, {
        isolateWorktree: true,
        ...(pinnedSkills.length > 0 ? { assignedSkills: pinnedSkills } : {}),
        ...(roleProfile ? { roleProfile } : {}),
      })
    }
  }

  const handleSaveMarkdown = async (file: 'SOUL.md' | 'MEMORY.md') => {
    if (!botId) return
    setSavingFile(true)
    setSaveStatus(null)
    const content = file === 'SOUL.md' ? soulDraft : memoryDraft
    const ok = await saveBotFile(botId, file, content)
    setSavingFile(false)
    setSaveStatus(ok ? `Saved ${file}` : `Failed to save ${file}`)
  }

  const chatMentions: MentionItem[] = useMemo(
    () =>
      threadKeys.map((id) => ({
        id,
        label: id.startsWith('bot:') ? id.slice(4) : id,
        kind: 'chat',
        detail: id === GROUP_CHAT_ID ? 'War Room' : 'thread',
      })),
    [threadKeys],
  )

  const handleOpenGate = useCallback(
    (gateId: string) => {
      openTriage('gates')
      void useReviewInboxStore.getState().selectGate(gateId)
    },
    [openTriage],
  )

  const handleEditResend = useCallback(
    (turn: { id: string }, newText: string) =>
      editAndResend(chatId, turn.id, newText, (t) => {
        const mentioned = extractMentions(t).filter(isBotId)
        const targets = mentioned.length > 0 ? mentioned : botId ? [botId] : ['lead' as BotId]
        for (const target of targets) void dispatchToBot(chatId, target, t)
      }),
    [botId, chatId, dispatchToBot, editAndResend],
  )

  const handleRewindTo = useCallback(
    (turn: { id: string }) => rewindToMessage(chatId, turn.id),
    [chatId, rewindToMessage],
  )

  const handleForkFrom = useCallback(
    (turn: { id: string }) => {
      const fid = forkFromMessage(chatId, turn.id)
      openBotChat(fid)
    },
    [chatId, forkFromMessage, openBotChat],
  )

  const handleQuote = useCallback((snippet: string) => {
    setQuoteSnippet({
      nonce: Date.now(),
      text: `${snippet.split(/\r?\n/).map((l) => `> ${l}`).join('\n')}\n\n`,
    })
  }, [])

  const headerTitle = isGroup
    ? 'Multi-Bot War Room'
    : isFork
      ? 'Forked Thread'
      : botSummary
        ? `${botSummary.display_name} (@${botSummary.bot_id})`
        : botId
          ? `@${botId}`
          : chatId

  const soulLines = soulDraft ? soulDraft.split(/\r?\n/).length : 0
  const memLines = memoryDraft ? memoryDraft.split(/\r?\n/).length : 0
  const maxLines = files?.max_lines ?? 60

  return (
    <div className="acp-panel" data-testid="bot-home-chat-panel">
      <div className="acp-header" style={{ flexWrap: 'wrap', gap: 'var(--space-2)' }}>
        <div className="acp-header-group" style={{ flexWrap: 'wrap' }}>
          <button
            type="button"
            className="acp-btn acp-btn-ghost acp-btn-xs"
            onClick={() => setFleetSelection('overview')}
            title="Back to Fleet Scorecard Overview"
          >
            <ArrowLeft size={13} />
            <span>Overview</span>
          </button>
          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1-5)', fontWeight: 600, fontSize: 'var(--text-sm)' }}>
            {isGroup ? <Users size={14} /> : <Bot size={14} />}
            <span>{headerTitle}</span>
          </span>
          {!isGroup && botSummary && (
            <>
              <span className="badge badge-muted">
                <Shield size={10} /> {botSummary.bot_id === 'worker' ? 'skills' : 'ro'}
              </span>
              {botSummary.review_pair && (
                <span className="badge badge-muted mono">{botSummary.review_pair}</span>
              )}
              {botSummary.review_ready_count > 0 && (
                <button
                  type="button"
                  className="badge badge-accent"
                  style={{ border: 'none', cursor: 'pointer' }}
                  onClick={() => openTriage('gates')}
                >
                  {botSummary.review_ready_count} ready
                </button>
              )}
            </>
          )}
          {isGroup && (
            <span className="badge badge-muted mono">
              {groupMembers.map((m) => `@${m}`).join(' ')}
            </span>
          )}
        </div>

        <div className="acp-header-group">
          <button
            type="button"
            className={`pill-btn ${tab === 'chat' ? 'active' : ''}`}
            onClick={() => setTab('chat')}
          >
            Chat
          </button>
          {botId && (
            <>
              <button
                type="button"
                className={`pill-btn ${tab === 'soul' ? 'active' : ''}`}
                onClick={() => setTab('soul')}
              >
                <FileText size={11} /> SOUL
              </button>
              <button
                type="button"
                className={`pill-btn ${tab === 'memory' ? 'active' : ''}`}
                onClick={() => setTab('memory')}
              >
                <FileText size={11} /> MEMORY
              </button>
            </>
          )}
          <button
            type="button"
            className={`pill-btn ${tab === 'schedules' ? 'active' : ''}`}
            onClick={() => setTab('schedules')}
          >
            <CalendarClock size={11} /> Schedules
          </button>
          <button
            type="button"
            className={`icon-btn ${searchOpen ? 'active' : ''}`}
            title="Search bot chats & memory"
            onClick={() => setSearchOpen((v) => !v)}
          >
            <Search size={13} />
          </button>
        </div>
      </div>

      {error && (
        <div className="acp-error-banner">
          <span>{error}</span>
          <button type="button" className="icon-btn" onClick={clearError} aria-label="Dismiss error">
            <X size={12} />
          </button>
        </div>
      )}

      {searchOpen && (
        <div
          style={{
            padding: 'var(--space-2) var(--space-3)',
            borderBottom: '1px solid var(--border)',
            background: 'var(--card)',
            display: 'flex',
            flexDirection: 'column',
            gap: 'var(--space-1-5)',
          }}
        >
          <div style={{ display: 'flex', gap: 'var(--space-1-5)' }}>
            <input
              className="acp-select"
              style={{ flex: 1 }}
              placeholder="Search across all bot chats, group room & Vault insights..."
              value={searchQuery}
              onChange={(e) => {
                setSearchQuery(e.target.value)
                void searchAll(e.target.value)
              }}
            />
            <button type="button" className="icon-btn" onClick={() => setSearchOpen(false)}>
              <X size={12} />
            </button>
          </div>
          {searchResults.length > 0 && (
            <div style={{ maxHeight: 160, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 'var(--space-1)' }}>
              {searchResults.map((hit, idx) => (
                <button
                  key={`${hit.source}:${hit.chatId}:${idx}`}
                  type="button"
                  onClick={() => {
                    if (hit.source === 'chat') openBotChat(hit.chatId)
                    else openMemory('vault')
                    setSearchOpen(false)
                  }}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: 'var(--space-2)',
                    padding: 'var(--space-1) var(--space-1-5)',
                    borderRadius: 'var(--radius-sm)',
                    border: '1px solid var(--border)',
                    background: 'var(--background)',
                    color: 'var(--foreground)',
                    cursor: 'pointer',
                    textAlign: 'left',
                    fontSize: 'var(--text-xs)',
                  }}
                >
                  <span className="badge badge-muted mono">{hit.label}</span>
                  <span className="truncate" style={{ flex: 1 }}>
                    {hit.snippet}
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
      )}

      {tab === 'chat' && (
        <>
          <MessageList
            turns={messages}
            hasActiveSession
            promptInFlight={busy}
            assistantLabel={isGroup ? 'War Room' : botSummary?.display_name ?? botId ?? 'Bot'}
            onEditResend={handleEditResend}
            onRewindTo={handleRewindTo}
            onForkFrom={handleForkFrom}
            onQuote={handleQuote}
            onOpenGate={handleOpenGate}
          />
          {relevantQuestions.length > 0 && (
            <div
              data-testid="bot-quick-answer-cards"
              style={{
                padding: 'var(--space-2) var(--space-3)',
                borderTop: '1px solid var(--border)',
                background: 'var(--card)',
                display: 'flex',
                flexDirection: 'column',
                gap: 'var(--space-2)',
              }}
            >
              {relevantQuestions.map((q) => {
                const submitting = Boolean(answeringQuestionIds[q.id])
                const draft = questionDrafts[q.id] ?? ''
                return (
                  <div
                    key={q.id}
                    className="scorecard-card"
                    style={{
                      padding: 'var(--space-2) var(--space-2-5)',
                      borderColor: 'var(--amber, #f59e0b)',
                      gap: 'var(--space-1-5)',
                    }}
                  >
                    <div className="row-tight" style={{ gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
                      <HelpCircle size={13} style={{ color: 'var(--amber, #f59e0b)' }} />
                      <span className="badge badge-amber mono">@{q.owner_bot}</span>
                      <span className="muted-xs mono">{q.work_item_id}</span>
                      <span style={{ fontSize: 'var(--text-xs)', fontWeight: 600, flex: 1 }}>
                        {q.question}
                      </span>
                    </div>
                    {q.options.length > 0 && (
                      <div style={{ display: 'flex', gap: 'var(--space-1-5)', flexWrap: 'wrap' }}>
                        {q.options.map((opt) => {
                          const isRec =
                            opt.recommended || q.recommended_option === opt.id
                          return (
                            <button
                              key={opt.id}
                              type="button"
                              className={`acp-btn acp-btn-xs ${isRec ? 'acp-btn-primary' : 'acp-btn-ghost'}`}
                              disabled={submitting}
                              title={opt.description ?? opt.label}
                              onClick={() =>
                                void answerQuestion(q.id, `${opt.label} (${opt.id})`)
                              }
                            >
                              {isRec && <Star size={10} />}
                              <span>{opt.label}</span>
                            </button>
                          )
                        })}
                      </div>
                    )}
                    <div className="row-tight" style={{ gap: 'var(--space-1-5)' }}>
                      <input
                        className="acp-select"
                        style={{ flex: 1, fontSize: 'var(--text-xs)' }}
                        placeholder="Or type a custom answer and press Enter..."
                        value={draft}
                        disabled={submitting}
                        onChange={(e) =>
                          setQuestionDrafts((prev) => ({
                            ...prev,
                            [q.id]: e.target.value,
                          }))
                        }
                        onKeyDown={(e) => {
                          if (e.key === 'Enter' && draft.trim() && !submitting) {
                            e.preventDefault()
                            void answerQuestion(q.id, draft).then((ok) => {
                              if (ok) {
                                setQuestionDrafts((prev) => {
                                  const next = { ...prev }
                                  delete next[q.id]
                                  return next
                                })
                              }
                            })
                          }
                        }}
                      />
                      <button
                        type="button"
                        className="acp-btn acp-btn-primary acp-btn-xs"
                        disabled={submitting || !draft.trim()}
                        onClick={() =>
                          void answerQuestion(q.id, draft).then((ok) => {
                            if (ok) {
                              setQuestionDrafts((prev) => {
                                const next = { ...prev }
                                delete next[q.id]
                                return next
                              })
                            }
                          })
                        }
                      >
                        <Send size={11} />
                        <span>{submitting ? 'Sending…' : 'Answer'}</span>
                      </button>
                    </div>
                  </div>
                )
              })}
            </div>
          )}
          {liveProgressList.length > 0 && (
            <div
              data-testid="bot-live-progress"
              style={{
                padding: 'var(--space-1-5) var(--space-3)',
                borderTop: '1px solid var(--border)',
                background: 'var(--card)',
                fontSize: 'var(--text-xs)',
                display: 'flex',
                flexDirection: 'column',
                gap: 'var(--space-1)',
              }}
            >
              {liveProgressList.map((prog) => (
                <div key={prog.workItemId} className="row-tight" style={{ gap: 'var(--space-2)' }}>
                  <Loader2 size={12} className="spin" />
                  <span className="badge badge-accent mono">@{prog.ownerBot}</span>
                  <span className="badge badge-muted mono">{prog.phase}</span>
                  <span className="truncate muted-xs" style={{ flex: 1 }}>
                    {prog.summary}
                  </span>
                </div>
              ))}
            </div>
          )}
          {availableSkills.length > 0 && (
            <div
              data-testid="bot-skill-chips"
              style={{
                padding: 'var(--space-1) var(--space-3)',
                borderTop: '1px solid var(--border)',
                background: 'var(--card)',
                display: 'flex',
                alignItems: 'center',
                gap: 'var(--space-1-5)',
                flexWrap: 'wrap',
                fontSize: 'var(--text-2xs)',
              }}
            >
              {(isGroup || botId === 'worker') && (
                <select
                  className="acp-select"
                  style={{ fontSize: 'var(--text-2xs)', padding: '1px var(--space-1)', maxWidth: 140 }}
                  value={roleProfile}
                  aria-label="Worker execution profile"
                  title="Optional daemon-enforced execution profile for worker"
                  onChange={(e) =>
                    setRoleProfile(
                      e.target.value as
                        | ''
                        | 'readonly-diag'
                        | 'code-builder'
                        | 'data-builder'
                        | 'ci-builder'
                        | 'issue-triage',
                    )
                  }
                >
                  <option value="">Profile: Auto</option>
                  <option value="code-builder">code-builder</option>
                  <option value="data-builder">data-builder</option>
                  <option value="ci-builder">ci-builder</option>
                  <option value="readonly-diag">readonly-diag (ro)</option>
                  <option value="issue-triage">issue-triage (ro)</option>
                </select>
              )}
              <span className="muted-xs row-tight" style={{ gap: 'var(--space-1)' }}>
                <Sparkles size={11} />
                <span>Skills ({pinnedSkills.length}/3):</span>
              </span>
              {pinnedSkills.map((sid) => (
                <button
                  key={sid}
                  type="button"
                  className="badge badge-accent mono"
                  style={{ border: 'none', cursor: 'pointer', display: 'inline-flex', alignItems: 'center', gap: 'var(--space-1)' }}
                  title="Unpin skill"
                  onClick={() => setPinnedSkills((prev) => prev.filter((x) => x !== sid))}
                >
                  <span>{sid}</span>
                  <X size={9} />
                </button>
              ))}
              {pinnedSkills.length < 3 && (
                <select
                  className="acp-select"
                  style={{ fontSize: 'var(--text-2xs)', padding: '1px var(--space-1)', maxWidth: 160 }}
                  value=""
                  aria-label="Pin skill for next bot dispatch"
                  onChange={(e) => {
                    const val = e.target.value
                    if (val && !pinnedSkills.includes(val) && pinnedSkills.length < 3) {
                      setPinnedSkills((prev) => [...prev, val])
                    }
                  }}
                >
                  <option value="">+ Pin skill…</option>
                  {availableSkills
                    .filter((s) => !pinnedSkills.includes(s.id))
                    .map((s) => (
                      <option key={s.id} value={s.id}>
                        {s.id} — {s.name}
                      </option>
                    ))}
                </select>
              )}
            </div>
          )}
          <PromptComposer
            disabled={false}
            promptInFlight={busy}
            draftKey={chatId}
            allowImages={false}
            appendSnippet={quoteSnippet}
            placeholder={
              isGroup
                ? 'Message the War Room (@bot, /command)...'
                : `Message @${botId ?? 'bot'} (@other-bot handoff, /command)...`
            }
            mentionItems={chatMentions}
            queuedMessages={queue}
            onSend={(t) => void handleSend(t)}
            onQueue={(t) => enqueueMessage(chatId, t)}
            onCancel={() => undefined}
            onSlashCommand={(cmd) => {
              if (cmd === 'inbox') {
                openTriage('gates')
                return true
              }
              if (cmd === 'bots') {
                setFleetSelection('overview')
                return true
              }
              if (cmd === 'review') {
                openBuildInspector('diff')
                return true
              }
              if (cmd === 'warroom') {
                openBotChat(GROUP_CHAT_ID)
                return true
              }
              return false
            }}
            onEditQueued={(id, t) => updateQueuedMessage(chatId, id, t)}
            onMoveQueued={(id, dir) => moveQueuedMessage(chatId, id, dir)}
            onRemoveQueued={(id) => removeQueuedMessage(chatId, id)}
            onSendQueuedNow={(q) => {
              removeQueuedMessage(chatId, q.id)
              void handleSend(q.text)
            }}
          />
        </>
      )}

      {(tab === 'soul' || tab === 'memory') && botId && (
        <div style={{ flex: 1, display: 'flex', flexDirection: 'column', padding: 'var(--space-3)', gap: 'var(--space-2)', overflow: 'hidden' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)', flexWrap: 'wrap' }}>
            <span className="mono" style={{ fontWeight: 600, fontSize: 'var(--text-xs)' }}>
              bots/{botId}/{tab === 'soul' ? 'SOUL.md' : 'MEMORY.md'}
            </span>
            <span
              className={`badge ${(tab === 'soul' ? soulLines : memLines) > maxLines ? 'badge-red' : 'badge-green'} mono`}
            >
              {tab === 'soul' ? soulLines : memLines} / {maxLines} lines
            </span>
            {(tab === 'soul' ? files?.soul_sha256 : files?.memory_sha256) && (
              <span className="mono muted-xs">
                sha256:{(tab === 'soul' ? files?.soul_sha256 : files?.memory_sha256)?.slice(0, 12)}
              </span>
            )}
            <button
              type="button"
              className="acp-btn acp-btn-primary acp-btn-xs"
              style={{ marginLeft: 'auto' }}
              disabled={savingFile}
              onClick={() => void handleSaveMarkdown(tab === 'soul' ? 'SOUL.md' : 'MEMORY.md')}
            >
              <Save size={12} />
              <span>{savingFile ? 'Saving…' : 'Save'}</span>
            </button>
          </div>
          {saveStatus && <div className="muted-xs">{saveStatus}</div>}
          <textarea
            className="acp-composer-input mono"
            style={{ flex: 1, width: '100%', resize: 'none', fontSize: 'var(--text-xs)', lineHeight: 1.5 }}
            value={tab === 'soul' ? soulDraft : memoryDraft}
            onChange={(e) =>
              tab === 'soul' ? setSoulDraft(e.target.value) : setMemoryDraft(e.target.value)
            }
          />
        </div>
      )}

      {tab === 'schedules' && (
        <div style={{ flex: 1, overflowY: 'auto', padding: 'var(--space-3)', display: 'flex', flexDirection: 'column', gap: 'var(--space-2-5)' }}>
          <div style={{ display: 'flex', gap: 'var(--space-1-5)', flexWrap: 'wrap', alignItems: 'center' }}>
            <input
              className="acp-select"
              style={{ flex: 1, minWidth: 160 }}
              placeholder="Schedule label (e.g. Poll Jira queue)"
              value={newSchedLabel}
              onChange={(e) => setNewSchedLabel(e.target.value)}
            />
            <input
              type="number"
              className="acp-select"
              style={{ width: 84 }}
              min={1}
              value={newSchedMins}
              onChange={(e) => setNewSchedMins(Math.max(1, Number(e.target.value) || 60))}
              title="Interval minutes"
            />
            <select
              className="acp-select"
              value={newSchedAction}
              onChange={(e) => setNewSchedAction(e.target.value)}
            >
              <option value="poll_queue">poll_queue</option>
              <option value="sleep_consolidate">sleep_consolidate (45d)</option>
              <option value="golden_eval">golden_eval</option>
              <option value="model_catalog_check">model_catalog_check</option>
            </select>
            <button
              type="button"
              className="acp-btn acp-btn-primary acp-btn-xs"
              disabled={!newSchedLabel.trim()}
              onClick={() => {
                void upsertSchedule({
                  bot_id: botId ?? ALL_BOTS[0],
                  label: newSchedLabel.trim(),
                  interval_mins: newSchedMins,
                  action: newSchedAction,
                  enabled: true,
                })
                setNewSchedLabel('')
              }}
            >
              <Plus size={12} /> Add
            </button>
          </div>

          {schedules.length === 0 ? (
            <div className="empty-hint">No local schedules configured yet.</div>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-1-5)' }}>
              {schedules.map((s) => (
                <div key={s.id} className="scorecard-card">
                  <div className="scorecard-card-header">
                    <div className="row-tight">
                      <span className="scorecard-card-title">{s.label}</span>
                      <span className="badge badge-muted mono">@{s.bot_id}</span>
                      <span className="badge badge-muted mono">{s.action}</span>
                      <span className="badge badge-muted">every {s.interval_mins}m</span>
                    </div>
                    <button
                      type="button"
                      className="pill-btn"
                      onClick={() => void runScheduleNow(s.id)}
                    >
                      <Play size={11} /> Run now
                    </button>
                  </div>
                  {s.last_run_at && (
                    <div className="muted-xs mono">
                      Last run: {new Date(s.last_run_at).toLocaleString()}
                    </div>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
