import { create } from 'zustand'
import { daemonRpc, type InsightRecord, type VaultHit, type VaultPage } from '../rpc'

interface VaultState {
  hits: VaultHit[]
  nextCursor: string | null
  totalInSnapshot: number
  insights: InsightRecord[]
  lastQuery: string
  maxTokens: number
  searching: boolean
  loadingInsights: boolean
  distilling: boolean
  error: string | null
  setMaxTokens: (maxTokens: number) => void
  searchVault: (query: string, projectId: string | null, cursor?: string | null) => Promise<void>
  queryInsights: (query: string, projectId: string | null, maxTokens?: number) => Promise<void>
  distillNote: (projectId: string, text: string) => Promise<void>
}

export const useVaultStore = create<VaultState>((set, get) => ({
  hits: [],
  nextCursor: null,
  totalInSnapshot: 0,
  insights: [],
  lastQuery: '',
  maxTokens: 2000,
  searching: false,
  loadingInsights: false,
  distilling: false,
  error: null,

  setMaxTokens: (maxTokens) => set({ maxTokens }),

  searchVault: async (query, projectId, cursor = null) => {
    set({ searching: true, error: null })
    try {
      const page = await daemonRpc<VaultPage>('vault.search', {
        query,
        project_id: projectId,
        limit: 20,
        cursor,
      })
      set({
        hits: cursor ? [...get().hits, ...page.hits] : page.hits,
        nextCursor: page.next_cursor,
        totalInSnapshot: page.total_in_snapshot,
        lastQuery: query,
        searching: false,
      })
    } catch (err) {
      set({
        searching: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },

  queryInsights: async (query, projectId, maxTokens) => {
    set({ loadingInsights: true, error: null })
    try {
      const budget = maxTokens ?? get().maxTokens
      const insights = await daemonRpc<InsightRecord[]>('insights.query', {
        query: query.trim() || null,
        project_id: projectId,
        max_tokens: budget,
      })
      set({ insights, loadingInsights: false })
    } catch (err) {
      set({
        loadingInsights: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },

  distillNote: async (projectId, text) => {
    set({ distilling: true, error: null })
    try {
      await daemonRpc('insights.distill', { project_id: projectId, text })
      set({ distilling: false })
      await get().queryInsights(get().lastQuery, projectId)
    } catch (err) {
      set({
        distilling: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },
}))
