import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import {
  daemonRpc,
  type PendingPromptRecord,
} from '../rpc'
import type {
  ApprovalDecision,
  HandoffModalTab,
  PromptQueueItem,
} from '../types/acp'
import { registerCommands } from './commandRegistry'
import { useSessionStore } from './sessionStore'

export function canonicalPromptKey(sessionId: string, requestId: unknown): string {
  const idPart = typeof requestId === 'string' ? requestId : JSON.stringify(requestId)
  return `${sessionId}::${idPart}`
}

interface ReplyPayload {
  decision?: ApprovalDecision
  formValues?: Record<string, unknown>
  rawResult?: unknown
}

interface AcpModalState {
  promptQueue: PromptQueueItem[]
  submittingKey: string | null
  error: string | null
  handoffModalOpen: boolean
  handoffModalTab: HandoffModalTab
  enqueuePrompt: (record: PendingPromptRecord) => void
  hydratePendingPrompts: (sessionId?: string) => Promise<void>
  replyToPrompt: (item: PromptQueueItem, payload: ReplyPayload) => Promise<boolean>
  dismissPromptLocal: (key: string) => void
  openHandoffModal: (tab?: HandoffModalTab) => void
  closeHandoffModal: () => void
  setHandoffModalTab: (tab: HandoffModalTab) => void
  clearError: () => void
  startListening: () => () => void
}

export const useAcpModalStore = create<AcpModalState>((set, get) => ({
  promptQueue: [],
  submittingKey: null,
  error: null,
  handoffModalOpen: false,
  handoffModalTab: 'handoff',

  clearError: () => set({ error: null }),

  enqueuePrompt: (record) => {
    const key = canonicalPromptKey(record.session_id, record.request_id)
    set((state) => {
      if (state.promptQueue.some((q) => q.key === key)) return state
      return {
        promptQueue: [...state.promptQueue, { key, record }],
      }
    })
  },

  hydratePendingPrompts: async (sessionId) => {
    try {
      const params: Record<string, unknown> = sessionId ? { session_id: sessionId } : {}
      const list = await daemonRpc<PendingPromptRecord[]>('session.pending_prompts', params)
      if (!Array.isArray(list)) return
      const sorted = [...list].sort((a, b) => a.created_at - b.created_at)
      set((state) => {
        const existingKeys = new Set(state.promptQueue.map((q) => q.key))
        const added: PromptQueueItem[] = []
        for (const record of sorted) {
          const key = canonicalPromptKey(record.session_id, record.request_id)
          if (!existingKeys.has(key)) {
            existingKeys.add(key)
            added.push({ key, record })
          }
        }
        return added.length > 0 ? { promptQueue: [...state.promptQueue, ...added] } : state
      })
    } catch {
      // Daemon may not be connected yet; bridge.status will trigger re-hydration.
    }
  },

  replyToPrompt: async (item, payload) => {
    set({ submittingKey: item.key, error: null })
    try {
      const rpcParams: Record<string, unknown> = {
        session_id: item.record.session_id,
        request_id: item.record.request_id,
      }
      if (payload.decision !== undefined) rpcParams.decision = payload.decision
      if (payload.formValues !== undefined) rpcParams.form_values = payload.formValues
      if (payload.rawResult !== undefined) rpcParams.raw_result = payload.rawResult

      await daemonRpc('session.reply', rpcParams)
      set((state) => ({
        promptQueue: state.promptQueue.filter((q) => q.key !== item.key),
        submittingKey: null,
      }))
      return true
    } catch (err) {
      set({
        submittingKey: null,
        error: err instanceof Error ? err.message : String(err),
      })
      return false
    }
  },

  dismissPromptLocal: (key) => {
    set((state) => ({
      promptQueue: state.promptQueue.filter((q) => q.key !== key),
    }))
  },

  openHandoffModal: (tab = 'handoff') =>
    set({ handoffModalOpen: true, handoffModalTab: tab }),

  closeHandoffModal: () => set({ handoffModalOpen: false }),

  setHandoffModalTab: (tab) => set({ handoffModalTab: tab }),

  startListening: () => {
    const unsubPrompt = eventBus.subscribe('acp.prompt_request', (notif) => {
      get().enqueuePrompt(notif)
    })
    const unsubBridge = eventBus.subscribe('bridge.status', (status) => {
      if (status.state === 'connected') {
        void get().hydratePendingPrompts()
      }
    })
    void get().hydratePendingPrompts()
    return () => {
      unsubPrompt()
      unsubBridge()
    }
  },
}))

export function registerAcpCommands(
  getContext: () => { projectId: string | null; worktreeId: string | null },
): () => void {
  return registerCommands([
    {
      id: 'acp.start-copilot',
      title: 'Start Copilot Session',
      subtitle: 'Launch a new GitHub Copilot ACP session in the active worktree',
      category: 'ACP',
      keywords: ['copilot', 'acp', 'agent', 'chat', 'start'],
      when: () => {
        const ctx = getContext()
        return Boolean(ctx.projectId && ctx.worktreeId)
      },
      run: async () => {
        const { projectId, worktreeId } = getContext()
        if (!projectId || !worktreeId) return
        await useSessionStore.getState().startSession(projectId, worktreeId, 'copilot')
      },
    },
    {
      id: 'acp.start-antigravity',
      title: 'Start Antigravity Session',
      subtitle: 'Launch a new Antigravity (AGY) ACP session in the active worktree',
      category: 'ACP',
      keywords: ['antigravity', 'agy', 'acp', 'agent', 'chat', 'start'],
      when: () => {
        const ctx = getContext()
        return Boolean(ctx.projectId && ctx.worktreeId)
      },
      run: async () => {
        const { projectId, worktreeId } = getContext()
        if (!projectId || !worktreeId) return
        await useSessionStore.getState().startSession(projectId, worktreeId, 'antigravity')
      },
    },
    {
      id: 'acp.compact-context',
      title: 'Compact Context',
      subtitle: 'Compact the active ACP session context window now',
      category: 'ACP',
      keywords: ['compact', 'context', 'tokens', 'cache', 'acp'],
      when: () => Boolean(useSessionStore.getState().activeSessionId),
      run: async () => {
        await useSessionStore.getState().compactSession({ force: true })
      },
    },
    {
      id: 'acp.handoff-dispatch',
      title: 'Handoff / Parallel Dispatch',
      subtitle: 'Compile a Copilot <-> AGY handoff packet or dispatch parallel worktree workers',
      category: 'ACP',
      keywords: ['handoff', 'parallel', 'dispatch', 'copilot', 'antigravity', 'mailbox'],
      when: () => {
        const ctx = getContext()
        return Boolean(ctx.projectId && ctx.worktreeId)
      },
      run: () => {
        useAcpModalStore.getState().openHandoffModal('handoff')
      },
    },
  ])
}
