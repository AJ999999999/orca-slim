import { create } from 'zustand'
import {
  botGetFiles,
  botSaveFile,
  botScheduleList,
  botScheduleRun,
  botScheduleUpsert,
  daemonRpc,
  type BotFilesResult,
  type BotScheduleEntry,
} from '../rpc'
import type { ChatTurnItem } from '../types/acp'
import type { BotId } from '../types/workbench'

export const GROUP_CHAT_ID = 'group:war-room'

export interface QueuedMessage {
  id: string
  text: string
  createdAt: number
}

export interface BotChatMessage extends ChatTurnItem {
  authorBot?: BotId | 'group' | 'user' | 'system'
  mentions?: string[]
  handoffWorkItemId?: string | null
}

export interface BotChatSearchHit {
  chatId: string
  label: string
  role: string
  snippet: string
  timestamp: number
  source: 'chat' | 'insight'
}

const STORAGE_KEY = 'orca.bot.chats.v1'

interface PersistedBotChats {
  threads: Record<string, BotChatMessage[]>
  queues: Record<string, QueuedMessage[]>
  groupMembers: BotId[]
}

function loadPersisted(): PersistedBotChats {
  const defaults: PersistedBotChats = {
    threads: {},
    queues: {},
    groupMembers: ['cos', 'sre', 'cicd', 'triage', 'app', 'etl'],
  }
  if (typeof window === 'undefined') return defaults
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY)
    if (!raw) return defaults
    const parsed = JSON.parse(raw) as Partial<PersistedBotChats>
    return {
      threads: parsed.threads && typeof parsed.threads === 'object' ? parsed.threads : {},
      queues: parsed.queues && typeof parsed.queues === 'object' ? parsed.queues : {},
      groupMembers:
        Array.isArray(parsed.groupMembers) && parsed.groupMembers.length > 0
          ? parsed.groupMembers
          : defaults.groupMembers,
    }
  } catch {
    return defaults
  }
}

function savePersisted(next: PersistedBotChats): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next))
  } catch {
    // Ignore storage quota errors
  }
}

export function extractMentions(text: string): string[] {
  const out = new Set<string>()
  const re = /(?:^|\s)@([a-z0-9_.:/-]+)/gi
  let m: RegExpExecArray | null
  while ((m = re.exec(text)) !== null) {
    out.add(m[1].toLowerCase())
  }
  return Array.from(out)
}

const BOT_IDS: BotId[] = ['cos', 'sre', 'cicd', 'triage', 'app', 'etl']

interface BotChatState {
  threads: Record<string, BotChatMessage[]>
  queues: Record<string, QueuedMessage[]>
  groupMembers: BotId[]
  filesByBot: Partial<Record<BotId, BotFilesResult>>
  schedules: BotScheduleEntry[]
  busyByChat: Record<string, boolean>
  searchResults: BotChatSearchHit[]
  error: string | null
  appendMessage: (chatId: string, msg: Omit<BotChatMessage, 'id' | 'createdAt' | 'epoch' | 'turnId' | 'thinking' | 'tools' | 'childAgents'> & { createdAt?: number; turnId?: string | null }) => BotChatMessage
  editAndResend: (chatId: string, messageId: string, newText: string, onDispatch?: (text: string) => void) => void
  rewindToMessage: (chatId: string, messageId: string) => void
  forkFromMessage: (chatId: string, messageId: string) => string
  enqueueMessage: (chatId: string, text: string) => void
  updateQueuedMessage: (chatId: string, id: string, text: string) => void
  moveQueuedMessage: (chatId: string, id: string, dir: -1 | 1) => void
  removeQueuedMessage: (chatId: string, id: string) => void
  popNextQueuedMessage: (chatId: string) => QueuedMessage | null
  setChatBusy: (chatId: string, busy: boolean) => void
  setGroupMembers: (members: BotId[]) => void
  dispatchToBot: (chatId: string, targetBot: BotId, text: string, parentWorkItemId?: string | null) => Promise<void>
  loadBotFiles: (botId: BotId) => Promise<void>
  saveBotFile: (botId: BotId, file: 'SOUL.md' | 'MEMORY.md', content: string) => Promise<boolean>
  loadSchedules: () => Promise<void>
  upsertSchedule: (params: { id?: string; bot_id: BotId; label: string; interval_mins: number; action?: string; enabled?: boolean }) => Promise<void>
  runScheduleNow: (id: string) => Promise<void>
  searchAll: (query: string) => Promise<void>
  clearError: () => void
}

const initial = loadPersisted()

function persist(s: BotChatState): void {
  savePersisted({
    threads: s.threads,
    queues: s.queues,
    groupMembers: s.groupMembers,
  })
}

export const useBotChatStore = create<BotChatState>((set, get) => ({
  threads: initial.threads,
  queues: initial.queues,
  groupMembers: initial.groupMembers,
  filesByBot: {},
  schedules: [],
  busyByChat: {},
  searchResults: [],
  error: null,

  clearError: () => set({ error: null }),

  appendMessage: (chatId, partial) => {
    const msg: BotChatMessage = {
      id: `bm-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      role: partial.role,
      turnId: partial.turnId ?? null,
      epoch: 1,
      createdAt: partial.createdAt ?? Date.now(),
      text: partial.text,
      thinking: '',
      tools: [],
      childAgents: [],
      authorBot: partial.authorBot,
      mentions: partial.mentions ?? extractMentions(partial.text),
      handoffWorkItemId: partial.handoffWorkItemId ?? null,
    }
    set((s) => {
      const next = {
        ...s,
        threads: {
          ...s.threads,
          [chatId]: [...(s.threads[chatId] ?? []), msg],
        },
      }
      persist(next)
      return { threads: next.threads }
    })
    return msg
  },

  editAndResend: (chatId, messageId, newText, onDispatch) => {
    const trimmed = newText.trim()
    if (!trimmed) return
    set((s) => {
      const list = s.threads[chatId] ?? []
      const idx = list.findIndex((m) => m.id === messageId)
      const truncated = idx >= 0 ? list.slice(0, idx) : list
      const updated: BotChatMessage = {
        id: `bm-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        role: 'user',
        turnId: null,
        epoch: 1,
        createdAt: Date.now(),
        text: trimmed,
        thinking: '',
        tools: [],
        childAgents: [],
        authorBot: 'user',
        mentions: extractMentions(trimmed),
      }
      const nextThreads = { ...s.threads, [chatId]: [...truncated, updated] }
      persist({ ...s, threads: nextThreads })
      return { threads: nextThreads }
    })
    onDispatch?.(trimmed)
  },

  rewindToMessage: (chatId, messageId) => {
    set((s) => {
      const list = s.threads[chatId] ?? []
      const idx = list.findIndex((m) => m.id === messageId)
      if (idx < 0) return s
      const nextThreads = { ...s.threads, [chatId]: list.slice(0, idx + 1) }
      persist({ ...s, threads: nextThreads })
      return { threads: nextThreads }
    })
  },

  forkFromMessage: (chatId, messageId) => {
    const list = get().threads[chatId] ?? []
    const idx = list.findIndex((m) => m.id === messageId)
    const slice = idx >= 0 ? list.slice(0, idx + 1) : list
    const forkId = `fork:${chatId}:${Date.now().toString(36)}`
    const notice: BotChatMessage = {
      id: `bm-fork-${Date.now()}`,
      role: 'system',
      turnId: null,
      epoch: 1,
      createdAt: Date.now(),
      text: `Forked from ${chatId} (${slice.length} turns).`,
      thinking: '',
      tools: [],
      childAgents: [],
      authorBot: 'system',
    }
    set((s) => {
      const nextThreads = { ...s.threads, [forkId]: [...slice, notice] }
      persist({ ...s, threads: nextThreads })
      return { threads: nextThreads }
    })
    return forkId
  },

  enqueueMessage: (chatId, text) => {
    const trimmed = text.trim()
    if (!trimmed) return
    const item: QueuedMessage = {
      id: `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      text: trimmed,
      createdAt: Date.now(),
    }
    set((s) => {
      const nextQueues = {
        ...s.queues,
        [chatId]: [...(s.queues[chatId] ?? []), item],
      }
      persist({ ...s, queues: nextQueues })
      return { queues: nextQueues }
    })
  },

  updateQueuedMessage: (chatId, id, text) => {
    const trimmed = text.trim()
    if (!trimmed) return
    set((s) => {
      const nextQueues = {
        ...s.queues,
        [chatId]: (s.queues[chatId] ?? []).map((q) => (q.id === id ? { ...q, text: trimmed } : q)),
      }
      persist({ ...s, queues: nextQueues })
      return { queues: nextQueues }
    })
  },

  moveQueuedMessage: (chatId, id, dir) => {
    set((s) => {
      const list = (s.queues[chatId] ?? []).slice()
      const idx = list.findIndex((q) => q.id === id)
      const target = idx + dir
      if (idx < 0 || target < 0 || target >= list.length) return s
      const tmp = list[idx]
      list[idx] = list[target]
      list[target] = tmp
      const nextQueues = { ...s.queues, [chatId]: list }
      persist({ ...s, queues: nextQueues })
      return { queues: nextQueues }
    })
  },

  removeQueuedMessage: (chatId, id) => {
    set((s) => {
      const nextQueues = {
        ...s.queues,
        [chatId]: (s.queues[chatId] ?? []).filter((q) => q.id !== id),
      }
      persist({ ...s, queues: nextQueues })
      return { queues: nextQueues }
    })
  },

  popNextQueuedMessage: (chatId) => {
    const list = get().queues[chatId] ?? []
    if (list.length === 0) return null
    const [first, ...rest] = list
    set((s) => {
      const nextQueues = { ...s.queues, [chatId]: rest }
      persist({ ...s, queues: nextQueues })
      return { queues: nextQueues }
    })
    return first
  },

  setChatBusy: (chatId, busy) =>
    set((s) => ({ busyByChat: { ...s.busyByChat, [chatId]: busy } })),

  setGroupMembers: (members) => {
    set((s) => {
      const next = { ...s, groupMembers: members }
      persist(next)
      return { groupMembers: members }
    })
  },

  dispatchToBot: async (chatId, targetBot, text, parentWorkItemId) => {
    get().setChatBusy(chatId, true)
    try {
      const res = await daemonRpc<{ id?: string; state?: string }>('work_item.enqueue', {
        app_id: 'fleet',
        app_kind: targetBot === 'etl' ? 'etl' : 'service',
        owner_bot: targetBot,
        dedupe_key: `chat:${chatId}:${targetBot}:${Date.now()}`,
        title: text.slice(0, 120),
        lane: targetBot === 'sre' || targetBot === 'triage' ? 'ops' : 'campaign',
        payload: { source: 'bot_chat', chat_id: chatId, prompt: text },
        ...(parentWorkItemId ? { parent_work_item_id: parentWorkItemId } : {}),
      })
      get().appendMessage(chatId, {
        role: 'assistant',
        authorBot: targetBot,
        handoffWorkItemId: res.id ?? null,
        text: `Queued for **@${targetBot}** as \`${res.id ?? 'work-item'}\` (state: \`${res.state ?? 'queued'}\`).\n\nI will run with \`@${targetBot}\`'s \`SOUL.md\`, \`MEMORY.md\`, pinned model policy, and mandatory Critic gate.`,
      })
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      get().appendMessage(chatId, {
        role: 'system',
        authorBot: 'system',
        text: `Dispatch to @${targetBot} note: ${msg}`,
      })
      set({ error: msg })
    } finally {
      get().setChatBusy(chatId, false)
    }
  },

  loadBotFiles: async (botId) => {
    try {
      const res = await botGetFiles(botId)
      set((s) => ({ filesByBot: { ...s.filesByBot, [botId]: res }, error: null }))
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  saveBotFile: async (botId, file, content) => {
    try {
      await botSaveFile(botId, file, content)
      await get().loadBotFiles(botId)
      return true
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return false
    }
  },

  loadSchedules: async () => {
    try {
      const schedules = await botScheduleList()
      set({ schedules })
    } catch {
      set({ schedules: [] })
    }
  },

  upsertSchedule: async (params) => {
    try {
      await botScheduleUpsert(params)
      await get().loadSchedules()
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  runScheduleNow: async (id) => {
    try {
      await botScheduleRun(id)
      await get().loadSchedules()
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  searchAll: async (query) => {
    const q = query.trim().toLowerCase()
    if (!q) {
      set({ searchResults: [] })
      return
    }
    const hits: BotChatSearchHit[] = []
    const { threads } = get()
    for (const [chatId, msgs] of Object.entries(threads)) {
      for (const m of msgs) {
        if (m.text.toLowerCase().includes(q)) {
          hits.push({
            chatId,
            label: chatId.startsWith('bot:') ? `@${chatId.slice(4)}` : chatId,
            role: m.role,
            snippet: m.text.slice(0, 140),
            timestamp: m.createdAt,
            source: 'chat',
          })
        }
      }
    }
    try {
      const insights = await daemonRpc<
        Array<{ id: string; summary: string; kind: string; created_at: number }>
      >('insights.query', { query, limit: 15 })
      for (const ins of insights) {
        hits.push({
          chatId: 'vault',
          label: ins.kind,
          role: 'insight',
          snippet: ins.summary.slice(0, 140),
          timestamp: ins.created_at,
          source: 'insight',
        })
      }
    } catch {
      // Daemon insight search optional offline
    }
    hits.sort((a, b) => b.timestamp - a.timestamp)
    set({ searchResults: hits.slice(0, 30) })
  },
}))

export function isBotId(id: string): id is BotId {
  return BOT_IDS.includes(id as BotId)
}
