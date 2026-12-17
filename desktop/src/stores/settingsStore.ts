import { create } from 'zustand'
import {
  daemonRpc,
  type HookRunResult,
  type HookTrustStatus,
  type McpServerConfig,
  type ProjectConfig,
  type ProjectRecord,
} from '../rpc'
import type { McpServerListItem } from '../types/workbench'
import { useWorkspaceStore } from './workspaceStore'

interface SettingsState {
  mcpServers: McpServerListItem[]
  loadingMcp: boolean
  hookStatus: HookTrustStatus | null
  hookWorktreeId: string | null
  loadingHooks: boolean
  runningHook: string | null
  lastHookRun: HookRunResult | null
  savingConfig: boolean
  error: string | null
  clearError: () => void
  saveProjectConfig: (projectId: string, config: ProjectConfig) => Promise<ProjectRecord | null>
  loadMcpServers: (projectId?: string | null) => Promise<void>
  upsertMcpServer: (server: McpServerConfig, projectId?: string | null) => Promise<boolean>
  removeMcpServer: (id: string, projectId?: string | null) => Promise<void>
  restartMcpServer: (id: string, projectId?: string | null) => Promise<void>
  loadHookStatus: (worktreeId: string) => Promise<void>
  setHookTrust: (projectId: string, worktreeId: string, trustSha256: string | null, trusted: boolean) => Promise<void>
  runHook: (worktreeId: string, hook: string) => Promise<HookRunResult | null>
}

export const useSettingsStore = create<SettingsState>((set, get) => ({
  mcpServers: [],
  loadingMcp: false,
  hookStatus: null,
  hookWorktreeId: null,
  loadingHooks: false,
  runningHook: null,
  lastHookRun: null,
  savingConfig: false,
  error: null,

  clearError: () => set({ error: null }),

  saveProjectConfig: async (projectId, config) => {
    set({ savingConfig: true, error: null })
    try {
      const updated = await useWorkspaceStore.getState().updateProjectConfig(projectId, config)
      set({ savingConfig: false })
      return updated
    } catch (err) {
      set({
        savingConfig: false,
        error: err instanceof Error ? err.message : String(err),
      })
      return null
    }
  },

  loadMcpServers: async (projectId) => {
    set({ loadingMcp: true, error: null })
    try {
      const items = await daemonRpc<McpServerListItem[]>('mcp.list', {
        project_id: projectId ?? undefined,
      })
      set({ mcpServers: items, loadingMcp: false })
    } catch (err) {
      set({
        loadingMcp: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },

  upsertMcpServer: async (server, projectId) => {
    set({ error: null })
    try {
      await daemonRpc('mcp.upsert', { server })
      await get().loadMcpServers(projectId)
      return true
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return false
    }
  },

  removeMcpServer: async (id, projectId) => {
    set({ error: null })
    try {
      await daemonRpc('mcp.remove', { id })
      await get().loadMcpServers(projectId)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  restartMcpServer: async (id, projectId) => {
    set({ error: null })
    try {
      await daemonRpc('mcp.restart', { id })
      await get().loadMcpServers(projectId)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  loadHookStatus: async (worktreeId) => {
    const changed = get().hookWorktreeId !== worktreeId
    set({
      loadingHooks: true,
      hookWorktreeId: worktreeId,
      lastHookRun: changed ? null : get().lastHookRun,
      error: null,
    })
    try {
      const hookStatus = await daemonRpc<HookTrustStatus>('hooks.status', {
        worktree_id: worktreeId,
      })
      if (get().hookWorktreeId !== worktreeId) return
      set({ hookStatus, loadingHooks: false })
    } catch (err) {
      if (get().hookWorktreeId !== worktreeId) return
      set({
        loadingHooks: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },

  setHookTrust: async (projectId, worktreeId, trustSha256, trusted) => {
    set({ error: null })
    try {
      await daemonRpc('hooks.trust', {
        project_id: projectId,
        trusted,
        trust_sha256: trusted ? trustSha256 : undefined,
      })
      await get().loadHookStatus(worktreeId)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  runHook: async (worktreeId, hook) => {
    set({ runningHook: hook, error: null })
    try {
      const res = await daemonRpc<HookRunResult>('hooks.run', {
        worktree_id: worktreeId,
        hook,
      })
      set({ runningHook: null, lastHookRun: res })
      return res
    } catch (err) {
      set({
        runningHook: null,
        error: err instanceof Error ? err.message : String(err),
      })
      return null
    }
  },
}))
