import { useEffect, useState } from 'react'
import {
  ArrowLeft,
  Bot,
  CalendarClock,
  FileText,
  Play,
  Plus,
  Save,
  Search,
  Shield,
  Users,
  X,
} from 'lucide-react'
import {
  extractMentions,
  GROUP_CHAT_ID,
  isBotId,
  useBotChatStore,
} from '../../stores/botChatStore'
import { useBotScorecardStore } from '../../stores/botScorecardStore'
import { useLayoutStore } from '../../stores/layoutStore'
import type { BotId } from '../../types/workbench'
import { MessageList } from '../acp/MessageList'
import { PromptComposer, type MentionItem } from '../acp/PromptComposer'

type InnerTab = 'chat' | 'soul' | 'memory' | 'schedules'

const ALL_BOTS: BotId[] = ['cos', 'sre', 'cicd', 'triage', 'app', 'etl']

export function BotHomeChatPanel() {
  const activeBotChatId = useLayoutStore((s) => s.activeBotChatId)
  const openBotChat = useLayoutStore((s) => s.openBotChat)
  const setFleetSelection = useLayoutStore((s) => s.setFleetSelection)
  const openTriage = useLayoutStore((s) => s.openTriage)
  const openMemory = useLayoutStore((s) => s.openMemory)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)

  const bots = useBotScorecardStore((s) => s.bots)
  const {
    threads,
    queues,
    groupMembers,
    filesByBot,
    schedules,
    busyByChat,
    searchResults,
    error,
    clearError,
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
  } = useBotChatStore()

  const chatId = activeBotChatId ?? GROUP_CHAT_ID
  const isGroup = chatId === GROUP_CHAT_ID
  const isFork = chatId.startsWith('fork:')
  const botSlug = chatId.startsWith('bot:') ? chatId.slice(4) : null
  const botId: BotId | null = botSlug && isBotId(botSlug) ? botSlug : null
  const botSummary = botId ? bots.find((b) => b.bot_id === botId) : null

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

  const files = botId ? filesByBot[botId] : undefined
  const messages = threads[chatId] ?? []
  const queue = queues[chatId] ?? []
  const busy = Boolean(busyByChat[chatId])

  useEffect(() => {
    setTab('chat')
    setSaveStatus(null)
    if (botId) {
      void loadBotFiles(botId)
    }
    void loadSchedules()
  }, [chatId, botId, loadBotFiles, loadSchedules])

  useEffect(() => {
    if (files) {
      setSoulDraft(files.soul_md)
      setMemoryDraft(files.memory_md)
    }
  }, [files])

  const handleSend = async (text: string) => {
    appendMessage(chatId, { role: 'user', authorBot: 'user', text })
    const mentionedBots = extractMentions(text).filter(isBotId)
    const targets: BotId[] =
      mentionedBots.length > 0
        ? mentionedBots
        : botId
          ? [botId]
          : groupMembers.includes('cos')
            ? ['cos']
            : [groupMembers[0] ?? 'cos']

    for (const target of targets) {
      await dispatchToBot(chatId, target, text)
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

  const chatMentions: MentionItem[] = Object.keys(threads)
    .slice(0, 8)
    .map((id) => ({
      id,
      label: id.startsWith('bot:') ? id.slice(4) : id,
      kind: 'chat',
      detail: `${(threads[id] ?? []).length} turns`,
    }))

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
      <div className="acp-header" style={{ flexWrap: 'wrap', gap: 8 }}>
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
          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontWeight: 600, fontSize: 13 }}>
            {isGroup ? <Users size={14} /> : <Bot size={14} />}
            <span>{headerTitle}</span>
          </span>
          {!isGroup && botSummary && (
            <>
              <span className="badge badge-muted">
                <Shield size={10} /> ro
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
            padding: '8px 12px',
            borderBottom: '1px solid var(--border)',
            background: 'var(--card)',
            display: 'flex',
            flexDirection: 'column',
            gap: 6,
          }}
        >
          <div style={{ display: 'flex', gap: 6 }}>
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
            <div style={{ maxHeight: 160, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 4 }}>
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
                    gap: 8,
                    padding: '4px 6px',
                    borderRadius: 'var(--radius-sm)',
                    border: '1px solid var(--border)',
                    background: 'var(--background)',
                    color: 'var(--foreground)',
                    cursor: 'pointer',
                    textAlign: 'left',
                    fontSize: 12,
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
            assistantLabel={isGroup ? 'War Room' : botSummary?.display_name ?? botId ?? 'Bot'}
            onEditResend={(turn, newText) =>
              editAndResend(chatId, turn.id, newText, (t) => {
                const mentioned = extractMentions(t).filter(isBotId)
                const targets = mentioned.length > 0 ? mentioned : botId ? [botId] : ['cos' as BotId]
                for (const target of targets) void dispatchToBot(chatId, target, t)
              })
            }
            onRewindTo={(turn) => rewindToMessage(chatId, turn.id)}
            onForkFrom={(turn) => {
              const fid = forkFromMessage(chatId, turn.id)
              openBotChat(fid)
            }}
            onQuote={(snippet) =>
              setQuoteSnippet({
                nonce: Date.now(),
                text: `${snippet.split(/\r?\n/).map((l) => `> ${l}`).join('\n')}\n\n`,
              })
            }
          />
          <PromptComposer
            disabled={false}
            promptInFlight={busy}
            draftKey={chatId}
            appendSnippet={quoteSnippet}
            placeholder={
              isGroup
                ? 'Message the War Room (@bot, /command, Ctrl+V image)...'
                : `Message @${botId ?? 'bot'} (@other-bot handoff, /command, Ctrl+V image)...`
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
        <div style={{ flex: 1, display: 'flex', flexDirection: 'column', padding: 12, gap: 8, overflow: 'hidden' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            <span className="mono" style={{ fontWeight: 600, fontSize: 12 }}>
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
            style={{ flex: 1, width: '100%', resize: 'none', fontSize: 12, lineHeight: 1.5 }}
            value={tab === 'soul' ? soulDraft : memoryDraft}
            onChange={(e) =>
              tab === 'soul' ? setSoulDraft(e.target.value) : setMemoryDraft(e.target.value)
            }
          />
        </div>
      )}

      {tab === 'schedules' && (
        <div style={{ flex: 1, overflowY: 'auto', padding: 12, display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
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
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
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
