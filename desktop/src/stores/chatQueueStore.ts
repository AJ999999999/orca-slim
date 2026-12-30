import { create } from 'zustand'
import type { AcpImageAttachment, QueuedMessage } from '../types/acp'

const QUEUES_STORAGE_KEY = 'orca.chat.queues.v1'

function loadQueues(): Record<string, QueuedMessage[]> {
  if (typeof window === 'undefined') return {}
  try {
    const raw =
      window.localStorage.getItem(QUEUES_STORAGE_KEY) ??
      window.localStorage.getItem('orca.bot.queues.v1')
    if (!raw) return {}
    const parsed = JSON.parse(raw) as { queues?: Record<string, QueuedMessage[]> }
    return parsed.queues && typeof parsed.queues === 'object' ? parsed.queues : {}
  } catch {
    return {}
  }
}

function saveQueues(queues: Record<string, QueuedMessage[]>): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(QUEUES_STORAGE_KEY, JSON.stringify({ queues }))
  } catch {
    // ignore storage quota errors
  }
}

interface ChatQueueState {
  queues: Record<string, QueuedMessage[]>
  enqueueMessage: (queueKey: string, text: string, images?: AcpImageAttachment[]) => void
  updateQueuedMessage: (queueKey: string, id: string, text: string) => void
  moveQueuedMessage: (queueKey: string, id: string, direction: 'up' | 'down' | 1 | -1) => void
  removeQueuedMessage: (queueKey: string, id: string) => void
  popNextQueuedMessage: (queueKey: string) => QueuedMessage | null
}

export const useChatQueueStore = create<ChatQueueState>((set, get) => ({
  queues: loadQueues(),

  enqueueMessage: (queueKey, text, images) => {
    const trimmed = text.trim()
    if (!trimmed && (!images || images.length === 0)) return
    const item: QueuedMessage = {
      id: `q-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      text: trimmed,
      images: images && images.length > 0 ? images : undefined,
      createdAt: Date.now(),
    }
    const prev = get().queues
    const next = { ...prev, [queueKey]: [...(prev[queueKey] ?? []), item] }
    saveQueues(next)
    set({ queues: next })
  },

  updateQueuedMessage: (queueKey, id, text) => {
    const prev = get().queues
    const list = prev[queueKey]
    if (!list) return
    const next = {
      ...prev,
      [queueKey]: list.map((q) => (q.id === id ? { ...q, text } : q)),
    }
    saveQueues(next)
    set({ queues: next })
  },

  moveQueuedMessage: (queueKey, id, direction) => {
    const prev = get().queues
    const list = [...(prev[queueKey] ?? [])]
    const idx = list.findIndex((q) => q.id === id)
    if (idx === -1) return
    const delta = direction === 'up' || direction === -1 ? -1 : 1
    const swapIdx = idx + delta
    if (swapIdx < 0 || swapIdx >= list.length) return
    ;[list[idx], list[swapIdx]] = [list[swapIdx], list[idx]]
    const next = { ...prev, [queueKey]: list }
    saveQueues(next)
    set({ queues: next })
  },

  removeQueuedMessage: (queueKey, id) => {
    const prev = get().queues
    const list = prev[queueKey]
    if (!list) return
    const next = { ...prev, [queueKey]: list.filter((q) => q.id !== id) }
    saveQueues(next)
    set({ queues: next })
  },

  popNextQueuedMessage: (queueKey) => {
    const prev = get().queues
    const list = prev[queueKey]
    if (!list || list.length === 0) return null
    const [head, ...rest] = list
    const next = { ...prev, [queueKey]: rest }
    saveQueues(next)
    set({ queues: next })
    return head
  },
}))
