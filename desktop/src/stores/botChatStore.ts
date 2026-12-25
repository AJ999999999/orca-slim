import { create } from 'zustand'
import {
  eventBus,
  TOPIC_WORK_ITEM_CHANGED,
  TOPIC_WORK_ITEM_PROGRESS,
} from '../events/eventBus'
import {
  botChatAppendMessage,
  botChatForkThread,
  botChatImportLegacy,
  botChatListMessages,
  botChatListThreads,
  botChatSearch,
  botChatTruncateMessages,
  botGetFiles,
  botSaveFile,
  botScheduleList,
  botScheduleRun,
  botScheduleUpsert,
  daemonRpc,
  questionAnswer,
  questionList,
  type BotChatMessageRecord,
  type BotFilesResult,
  type BotScheduleEntry,
  type WorkItemProgressNotification,
} from '../rpc'
import type { ChatTurnItem } from '../types/acp'
import type { BotId, PendingQuestionRecord } from '../types/workbench'
import { useWorkspaceStore } from './workspaceStore'

export const GROUP_CHAT_ID = 'group:war-room'

export interface AcpImageAttachment {
  mime_type: string
  data: string
  name?: string
}

export interface QueuedMessage {
  id: string
  text: string
  images?: AcpImageAttachment[]
  createdAt: number
}

export interface BotChatMessage extends ChatTurnItem {
  authorBot?: BotId | 'group' | 'user' | 'system'
  mentions?: string[]
  handoffWorkItemId?: string | null
  gateId?: string | null
  outboxId?: string | null
  meta?: Record<string, unknown> | null
}

export interface BotChatSearchHit {
  chatId: string
  label: string
  role: string
  snippet: string
  timestamp: number
  source: 'chat' | 'insight'
}

export interface LiveBotProgress {
  workItemId: string
  ownerBot: BotId
  phase: string
  summary: string
  toolName?: string | null
  updatedAt: number
}

const LEGACY_STORAGE_KEY = 'orca.bot.chats.v1'
const LEGACY_MIGRATED_KEY = 'orca.bot.chats.migrated.v1'
const QUEUES_STORAGE_KEY = 'orca.bot.queues.v1'

interface PersistedLegacyBotChats {
  threads?: Record<string, BotChatMessage[]>
  queues?: Record<string, QueuedMessage[]>
  groupMembers?: BotId[]
}

interface PersistedQueuesAndMembers {
  queues: Record<string, QueuedMessage[]>
  groupMembers: BotId[]
}

const DEFAULT_GROUP_MEMBERS: BotId[] = ['lead', 'worker', 'ea']
const BOT_IDS: BotId[] = ['lead', 'worker', 'ea']

function sanitizeGroupMembers(raw: unknown): BotId[] {
  if (!Array.isArray(raw)) return DEFAULT_GROUP_MEMBERS
  const valid = raw.filter((x): x is BotId => typeof x === 'string' && BOT_IDS.includes(x as BotId))
  return valid.length > 0 ? Array.from(new Set(valid)) : DEFAULT_GROUP_MEMBERS
}

function loadQueuesAndMembers(): PersistedQueuesAndMembers {
  const defaults: PersistedQueuesAndMembers = {
    queues: {},
    groupMembers: DEFAULT_GROUP_MEMBERS,
  }
  if (typeof window === 'undefined') return defaults
  try {
    const raw =
      window.localStorage.getItem(QUEUES_STORAGE_KEY) ??
      window.localStorage.getItem(LEGACY_STORAGE_KEY)
    if (!raw) return defaults
    const parsed = JSON.parse(raw) as Partial<PersistedLegacyBotChats>
    return {
      queues: parsed.queues && typeof parsed.queues === 'object' ? parsed.queues : {},
      groupMembers: sanitizeGroupMembers(parsed.groupMembers),
    }
  } catch {
    return defaults
  }
}

function saveQueuesAndMembers(next: PersistedQueuesAndMembers): void {
  if (typeof window === 'undefined') return
  try {
    // Strip base64 image payloads before writing to localStorage to stay within quota.
    const sanitizedQueues: Record<string, QueuedMessage[]> = {}
    for (const [k, list] of Object.entries(next.queues)) {
      sanitizedQueues[k] = list.map(({ id, text, createdAt }) => ({ id, text, createdAt }))
    }
    window.localStorage.setItem(
      QUEUES_STORAGE_KEY,
      JSON.stringify({ queues: sanitizedQueues, groupMembers: next.groupMembers }),
    )
  } catch {
    // Ignore storage quota errors
  }
}

function loadLegacyThreadsIfUnmigrated(): {
  threads: Record<string, BotChatMessage[]>
  groupMembers: BotId[]
} | null {
  if (typeof window === 'undefined') return null
  try {
    if (window.localStorage.getItem(LEGACY_MIGRATED_KEY) === '1') return null
    const raw = window.localStorage.getItem(LEGACY_STORAGE_KEY)
    if (!raw) return null
    const parsed = JSON.parse(raw) as Partial<PersistedLegacyBotChats>
    const threads = parsed.threads && typeof parsed.threads === 'object' ? parsed.threads : {}
    if (Object.keys(threads).length === 0) return null
    const groupMembers = sanitizeGroupMembers(parsed.groupMembers)
    return { threads, groupMembers }
  } catch {
    return null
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

/** Sanitizes a project name into a valid daemon `validate_slug` (`^[A-Za-z0-9_-]{1,64}$`). */
export function sanitizeAppSlug(raw?: string | null): string {
  if (!raw) return 'fleet'
  const cleaned = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 64)
  return cleaned.length > 0 ? cleaned : 'fleet'
}

function recordToMessage(rec: BotChatMessageRecord): BotChatMessage {
  const author =
    rec.author_bot && (isBotId(rec.author_bot) || rec.author_bot === 'user' || rec.author_bot === 'system' || rec.author_bot === 'group')
      ? (rec.author_bot as BotChatMessage['authorBot'])
      : rec.role === 'user'
        ? 'user'
        : 'system'
  return {
    id: rec.id,
    role: rec.role,
    turnId: null,
    epoch: 1,
    createdAt: rec.created_at,
    text: rec.text,
    thinking: '',
    tools: [],
    childAgents: [],
    authorBot: author,
    mentions: rec.mentions ?? [],
    handoffWorkItemId: rec.work_item_id ?? null,
    gateId: rec.gate_id ?? null,
    outboxId: rec.outbox_id ?? null,
    meta: rec.meta ?? null,
  }
}

interface BotChatState {
  threads: Record<string, BotChatMessage[]>
  queues: Record<string, QueuedMessage[]>
  groupMembers: BotId[]
  filesByBot: Partial<Record<BotId, BotFilesResult>>
  schedules: BotScheduleEntry[]
  pendingQuestions: PendingQuestionRecord[]
  answeringQuestionIds: Record<string, boolean>
  busyByChat: Record<string, boolean>
  liveProgressByChat: Record<string, Record<string, LiveBotProgress>>
  workItemChatMap: Record<string, string>
  searchResults: BotChatSearchHit[]
  hydrated: boolean
  error: string | null
  hydrateFromDaemon: () => Promise<void>
  loadThreadMessages: (chatId: string) => Promise<void>
  loadPendingQuestions: () => Promise<void>
  answerQuestion: (questionId: string, answerText: string) => Promise<boolean>
  appendMessage: (
    chatId: string,
    msg: Omit<
      BotChatMessage,
      'id' | 'createdAt' | 'epoch' | 'turnId' | 'thinking' | 'tools' | 'childAgents'
    > & { createdAt?: number; turnId?: string | null },
  ) => BotChatMessage
  editAndResend: (
    chatId: string,
    messageId: string,
    newText: string,
    onDispatch?: (text: string) => void,
  ) => void
  rewindToMessage: (chatId: string, messageId: string) => void
  forkFromMessage: (chatId: string, messageId: string) => string
  enqueueMessage: (chatId: string, text: string, images?: AcpImageAttachment[]) => void
  updateQueuedMessage: (chatId: string, id: string, text: string) => void
  moveQueuedMessage: (chatId: string, id: string, dir: -1 | 1) => void
  removeQueuedMessage: (chatId: string, id: string) => void
  popNextQueuedMessage: (chatId: string) => QueuedMessage | null
  setChatBusy: (chatId: string, busy: boolean) => void
  setGroupMembers: (members: BotId[]) => void
  handleWorkItemProgress: (ev: WorkItemProgressNotification) => void
  handleWorkItemChanged: (workItemId: string, state: string, ownerBot?: string | null) => void
  dispatchToBot: (
    chatId: string,
    targetBot: BotId,
    text: string,
    parentWorkItemId?: string | null,
    options?: {
      isolateWorktree?: boolean
      worktreeId?: string | null
      plannedFiles?: string[]
      assignedSkills?: string[]
      roleProfile?: 'readonly-diag' | 'code-builder' | 'data-builder' | 'ci-builder' | 'issue-triage'
      requireCritic?: boolean
    },
  ) => Promise<void>
  loadBotFiles: (botId: BotId) => Promise<void>
  saveBotFile: (botId: BotId, file: 'SOUL.md' | 'MEMORY.md', content: string) => Promise<boolean>
  loadSchedules: () => Promise<void>
  upsertSchedule: (params: {
    id?: string
    bot_id: BotId
    label: string
    interval_mins: number
    action?: string
    enabled?: boolean
  }) => Promise<void>
  runScheduleNow: (id: string) => Promise<void>
  searchAll: (query: string) => Promise<void>
  clearError: () => void
}

const initialQueues = loadQueuesAndMembers()

export const useBotChatStore = create<BotChatState>((set, get) => ({
  threads: {},
  queues: initialQueues.queues,
  groupMembers: initialQueues.groupMembers,
  filesByBot: {},
  schedules: [],
  pendingQuestions: [],
  answeringQuestionIds: {},
  busyByChat: {},
  liveProgressByChat: {},
  workItemChatMap: {},
  searchResults: [],
  hydrated: false,
  error: null,

  clearError: () => set({ error: null }),

  hydrateFromDaemon: async () => {
    try {
      const legacy = loadLegacyThreadsIfUnmigrated()
      if (legacy) {
        const flat: Parameters<typeof botChatImportLegacy>[0]['messages'] = []
        for (const [cid, list] of Object.entries(legacy.threads)) {
          for (const m of list) {
            flat.push({
              id: m.id,
              chat_id: cid,
              role: m.role,
              author_bot: m.authorBot ?? null,
              text: m.text,
              mentions: m.mentions ?? [],
              work_item_id: m.handoffWorkItemId ?? null,
              gate_id: m.gateId ?? null,
              outbox_id: m.outboxId ?? null,
              meta: m.meta ?? null,
              created_at: m.createdAt,
            })
          }
        }
        if (flat.length > 0) {
          await botChatImportLegacy({
            messages: flat,
            group_members: legacy.groupMembers,
          })
        }
        try {
          window.localStorage.setItem(LEGACY_MIGRATED_KEY, '1')
          window.localStorage.removeItem(LEGACY_STORAGE_KEY)
        } catch {
          // Ignore storage errors
        }
      }

      const threadMeta = await botChatListThreads()
      const loadedThreads: Record<string, BotChatMessage[]> = { ...get().threads }
      let nextGroupMembers = get().groupMembers

      for (const t of threadMeta) {
        if (t.id === GROUP_CHAT_ID && t.members.length > 0) {
          const valid = t.members.filter(isBotId)
          if (valid.length > 0) nextGroupMembers = valid
        }
        if (!(t.id in loadedThreads)) {
          loadedThreads[t.id] = []
        }
      }

      set({
        threads: loadedThreads,
        groupMembers: nextGroupMembers,
        hydrated: true,
        error: null,
      })
      void get().loadPendingQuestions()
    } catch {
      // Daemon may still be starting; bridge reconnect will re-hydrate.
    }
  },

  loadPendingQuestions: async () => {
    try {
      const pendingQuestions = await questionList({ pending_only: true, limit: 50 })
      set({ pendingQuestions })
    } catch {
      // Ignore transient daemon startup errors
    }
  },

  answerQuestion: async (questionId, answerText) => {
    const trimmed = answerText.trim()
    if (!trimmed) return false
    set((s) => ({
      answeringQuestionIds: { ...s.answeringQuestionIds, [questionId]: true },
      error: null,
    }))
    try {
      const res = await questionAnswer(questionId, trimmed)
      set((s) => {
        const nextAnswering = { ...s.answeringQuestionIds }
        delete nextAnswering[questionId]
        return {
          answeringQuestionIds: nextAnswering,
          pendingQuestions: s.pendingQuestions.filter((q) => q.id !== questionId),
        }
      })
      const targetChat =
        res.question.chat_id ??
        (isBotId(res.question.owner_bot) ? `bot:${res.question.owner_bot}` : null)
      if (targetChat) {
        void get().loadThreadMessages(targetChat)
      }
      return true
    } catch (err) {
      set((s) => {
        const nextAnswering = { ...s.answeringQuestionIds }
        delete nextAnswering[questionId]
        return {
          answeringQuestionIds: nextAnswering,
          error: err instanceof Error ? err.message : String(err),
        }
      })
      return false
    }
  },

  loadThreadMessages: async (chatId) => {
    try {
      const recs = await botChatListMessages(chatId, 500)
      const mapped = recs.map(recordToMessage)
      set((s) => {
        const nextMap = { ...s.workItemChatMap }
        for (const m of mapped) {
          if (m.handoffWorkItemId) nextMap[m.handoffWorkItemId] = chatId
        }
        return {
          threads: { ...s.threads, [chatId]: mapped },
          workItemChatMap: nextMap,
        }
      })
    } catch {
      // Keep current optimistic state when offline.
    }
  },

  appendMessage: (chatId, partial) => {
    const mentions = partial.mentions ?? extractMentions(partial.text)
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
      mentions,
      handoffWorkItemId: partial.handoffWorkItemId ?? null,
      gateId: partial.gateId ?? null,
      outboxId: partial.outboxId ?? null,
      meta: partial.meta ?? null,
    }
    set((s) => {
      const nextMap = msg.handoffWorkItemId
        ? { ...s.workItemChatMap, [msg.handoffWorkItemId]: chatId }
        : s.workItemChatMap
      return {
        threads: {
          ...s.threads,
          [chatId]: [...(s.threads[chatId] ?? []), msg],
        },
        workItemChatMap: nextMap,
      }
    })
    void botChatAppendMessage({
      id: msg.id,
      chat_id: chatId,
      role: msg.role,
      author_bot: msg.authorBot ?? null,
      text: msg.text,
      mentions: msg.mentions,
      work_item_id: msg.handoffWorkItemId ?? null,
      gate_id: msg.gateId ?? null,
      outbox_id: msg.outboxId ?? null,
      meta: msg.meta ?? null,
      created_at: msg.createdAt,
    }).catch(() => {})
    return msg
  },

  editAndResend: (chatId, messageId, newText, onDispatch) => {
    const trimmed = newText.trim()
    if (!trimmed) return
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
    set((s) => {
      const list = s.threads[chatId] ?? []
      const idx = list.findIndex((m) => m.id === messageId)
      const truncated = idx >= 0 ? list.slice(0, idx) : list
      return {
        threads: { ...s.threads, [chatId]: [...truncated, updated] },
      }
    })
    void botChatTruncateMessages(chatId, messageId, false)
      .then(() =>
        botChatAppendMessage({
          id: updated.id,
          chat_id: chatId,
          role: 'user',
          author_bot: 'user',
          text: updated.text,
          mentions: updated.mentions,
          created_at: updated.createdAt,
        }),
      )
      .catch(() => {})
    onDispatch?.(trimmed)
  },

  rewindToMessage: (chatId, messageId) => {
    set((s) => {
      const list = s.threads[chatId] ?? []
      const idx = list.findIndex((m) => m.id === messageId)
      if (idx < 0) return s
      return {
        threads: { ...s.threads, [chatId]: list.slice(0, idx + 1) },
      }
    })
    void botChatTruncateMessages(chatId, messageId, true).catch(() => {})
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
    set((s) => ({
      threads: { ...s.threads, [forkId]: [...slice, notice] },
    }))
    void botChatForkThread({
      source_chat_id: chatId,
      through_message_id: messageId,
      new_chat_id: forkId,
    }).catch(() => {})
    return forkId
  },

  enqueueMessage: (chatId, text, images) => {
    const trimmed = text.trim()
    const validImages = Array.isArray(images) && images.length > 0 ? images : undefined
    if (!trimmed && !validImages) return
    const item: QueuedMessage = {
      id: `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      text: trimmed,
      ...(validImages ? { images: validImages } : {}),
      createdAt: Date.now(),
    }
    set((s) => {
      const nextQueues = {
        ...s.queues,
        [chatId]: [...(s.queues[chatId] ?? []), item],
      }
      saveQueuesAndMembers({ queues: nextQueues, groupMembers: s.groupMembers })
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
      saveQueuesAndMembers({ queues: nextQueues, groupMembers: s.groupMembers })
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
      saveQueuesAndMembers({ queues: nextQueues, groupMembers: s.groupMembers })
      return { queues: nextQueues }
    })
  },

  removeQueuedMessage: (chatId, id) => {
    set((s) => {
      const nextQueues = {
        ...s.queues,
        [chatId]: (s.queues[chatId] ?? []).filter((q) => q.id !== id),
      }
      saveQueuesAndMembers({ queues: nextQueues, groupMembers: s.groupMembers })
      return { queues: nextQueues }
    })
  },

  popNextQueuedMessage: (chatId) => {
    const list = get().queues[chatId] ?? []
    if (list.length === 0) return null
    const [first, ...rest] = list
    set((s) => {
      const nextQueues = { ...s.queues, [chatId]: rest }
      saveQueuesAndMembers({ queues: nextQueues, groupMembers: s.groupMembers })
      return { queues: nextQueues }
    })
    return first
  },

  setChatBusy: (chatId, busy) =>
    set((s) => ({ busyByChat: { ...s.busyByChat, [chatId]: busy } })),

  setGroupMembers: (members) => {
    set((s) => {
      saveQueuesAndMembers({ queues: s.queues, groupMembers: members })
      return { groupMembers: members }
    })
  },

  handleWorkItemProgress: (ev) => {
    const chatId = ev.chat_id || get().workItemChatMap[ev.work_item_id]
    if (!chatId) return
    const terminal = ev.phase === 'review_ready' || ev.phase === 'failed'
    set((s) => {
      const currentForChat = { ...(s.liveProgressByChat[chatId] ?? {}) }
      if (terminal) {
        delete currentForChat[ev.work_item_id]
      } else {
        currentForChat[ev.work_item_id] = {
          workItemId: ev.work_item_id,
          ownerBot: ev.owner_bot,
          phase: ev.phase,
          summary: ev.summary,
          toolName: ev.tool_name ?? null,
          updatedAt: ev.timestamp,
        }
      }
      const nextProgress = { ...s.liveProgressByChat }
      const remainingCount = Object.keys(currentForChat).length
      if (remainingCount === 0) {
        delete nextProgress[chatId]
      } else {
        nextProgress[chatId] = currentForChat
      }
      return {
        liveProgressByChat: nextProgress,
        busyByChat: { ...s.busyByChat, [chatId]: remainingCount > 0 },
        workItemChatMap: { ...s.workItemChatMap, [ev.work_item_id]: chatId },
      }
    })
  },

  handleWorkItemChanged: (workItemId, state, ownerBot) => {
    if (state === 'waiting_for_answer' || state === 'queued') {
      void get().loadPendingQuestions()
    }
    const chatId =
      get().workItemChatMap[workItemId] ??
      (ownerBot && isBotId(ownerBot) ? `bot:${ownerBot}` : undefined)
    if (!chatId) return
    const isSettled =
      state === 'review_ready' ||
      state === 'failed' ||
      state === 'decided' ||
      state === 'distilled' ||
      state === 'waiting_for_answer'
    if (isSettled) {
      set((s) => {
        const currentForChat = { ...(s.liveProgressByChat[chatId] ?? {}) }
        delete currentForChat[workItemId]
        const nextProgress = { ...s.liveProgressByChat }
        const remainingCount = Object.keys(currentForChat).length
        if (remainingCount === 0) {
          delete nextProgress[chatId]
        } else {
          nextProgress[chatId] = currentForChat
        }
        return {
          liveProgressByChat: nextProgress,
          busyByChat: { ...s.busyByChat, [chatId]: remainingCount > 0 },
        }
      })
      void get().loadThreadMessages(chatId)
    }
  },

  dispatchToBot: async (chatId, targetBot, text, parentWorkItemId, options) => {
    get().setChatBusy(chatId, true)
    const ws = useWorkspaceStore.getState()
    const activeProject = ws.projects.find((p) => p.id === ws.activeProjectId) ?? null
    const appId = sanitizeAppSlug(activeProject?.name)
    const targetWorktreeId =
      options?.worktreeId !== undefined ? options.worktreeId : ws.activeWorktreeId
    const isolateWorktree =
      options?.isolateWorktree !== undefined ? options.isolateWorktree : true
    try {
      const res = await daemonRpc<{ id?: string; state?: string }>('work_item.enqueue', {
        app_id: appId,
        app_kind: options?.roleProfile === 'data-builder' ? 'etl' : 'service',
        owner_bot: targetBot,
        dedupe_key: `chat:${chatId}:${targetBot}:${Date.now()}`,
        title: text.slice(0, 120),
        lane:
          targetBot === 'ea' ||
          options?.roleProfile === 'readonly-diag' ||
          options?.roleProfile === 'issue-triage'
            ? 'ops'
            : 'campaign',
        payload: {
          source: 'bot_chat',
          chat_id: chatId,
          prompt: text,
          isolate_worktree: isolateWorktree,
          ...(ws.activeProjectId ? { project_id: ws.activeProjectId } : {}),
          ...(targetWorktreeId ? { worktree_id: targetWorktreeId } : {}),
          ...(options?.plannedFiles && options.plannedFiles.length > 0
            ? { planned_files: options.plannedFiles }
            : {}),
          ...(options?.assignedSkills && options.assignedSkills.length > 0
            ? { assigned_skills: options.assignedSkills.slice(0, 3) }
            : {}),
          ...(options?.roleProfile ? { role_profile: options.roleProfile } : {}),
          ...(options?.requireCritic ? { require_critic: true } : {}),
        },
        ...(parentWorkItemId ? { parent_work_item_id: parentWorkItemId } : {}),
      })
      const wiId = res.id ?? null
      if (wiId) {
        set((s) => ({
          workItemChatMap: { ...s.workItemChatMap, [wiId]: chatId },
          liveProgressByChat: {
            ...s.liveProgressByChat,
            [chatId]: {
              ...(s.liveProgressByChat[chatId] ?? {}),
              [wiId]: {
                workItemId: wiId,
                ownerBot: targetBot,
                phase: 'queued',
                summary: `Queued @${targetBot} on ${appId}`,
                updatedAt: Date.now(),
              },
            },
          },
        }))
      }
      get().appendMessage(chatId, {
        role: 'system',
        authorBot: targetBot,
        handoffWorkItemId: wiId,
        text: `Dispatched to **@${targetBot}** (\`${wiId ?? 'work-item'}\` · app \`${appId}\`). Live progress and review card will stream here.`,
      })
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      get().setChatBusy(chatId, false)
      get().appendMessage(chatId, {
        role: 'system',
        authorBot: 'system',
        text: `Dispatch to @${targetBot} note: ${msg}`,
      })
      set({ error: msg })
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
    try {
      const dbHits = await botChatSearch(query, 30)
      for (const m of dbHits) {
        hits.push({
          chatId: m.chat_id,
          label: m.chat_id.startsWith('bot:') ? `@${m.chat_id.slice(4)}` : m.chat_id,
          role: m.role,
          snippet: m.text.slice(0, 140),
          timestamp: m.created_at,
          source: 'chat',
        })
      }
    } catch {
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

export function initBotChatEventSync(): () => void {
  void useBotChatStore.getState().hydrateFromDaemon()
  const unsubProgress = eventBus.subscribe(TOPIC_WORK_ITEM_PROGRESS, (ev) => {
    useBotChatStore.getState().handleWorkItemProgress(ev)
  })
  const unsubChanged = eventBus.subscribe(TOPIC_WORK_ITEM_CHANGED, (ev) => {
    useBotChatStore.getState().handleWorkItemChanged(ev.work_item_id, ev.state, ev.owner_bot)
  })
  const unsubBridge = eventBus.subscribe('bridge.status', (ev) => {
    if (ev.state === 'connected') {
      void useBotChatStore.getState().hydrateFromDaemon()
    }
  })
  return () => {
    unsubProgress()
    unsubChanged()
    unsubBridge()
  }
}
