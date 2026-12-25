import { lazy } from 'react'

// Lazy-loaded feature chunks for progressive loading (Stage 2)
export const loadDiffPanel = () => import('../diff/DiffPanel')
export const loadFileEditorPanel = () => import('../editor/FileEditorPanel')
export const loadBotHomeChatPanel = () => import('../bots/BotHomeChatPanel')
export const loadVisibleTerminalPanel = () => import('../VisibleTerminalPanel')
export const loadTriageWorkspace = () => import('../workspaces/TriageWorkspace')
export const loadFleetWorkspace = () => import('../workspaces/FleetWorkspace')
export const loadMemoryWorkspace = () => import('../workspaces/MemoryWorkspace')
export const loadCommandPalette = () => import('./CommandPalette')
export const loadSettingsModal = () => import('../settings/SettingsModal')
export const loadHandoffDispatchModal = () => import('../acp/HandoffDispatchModal')
export const loadWorktreeCreateDialog = () => import('./WorktreeCreateDialog')

export const LazyDiffPanel = lazy(async () => ({
  default: (await loadDiffPanel()).DiffPanel,
}))

export const LazyFileEditorPanel = lazy(async () => ({
  default: (await loadFileEditorPanel()).FileEditorPanel,
}))

export const LazyBotHomeChatPanel = lazy(async () => ({
  default: (await loadBotHomeChatPanel()).BotHomeChatPanel,
}))

export const LazyVisibleTerminalPanel = lazy(async () => ({
  default: (await loadVisibleTerminalPanel()).VisibleTerminalPanel,
}))

export const LazyTriageWorkspace = lazy(async () => ({
  default: (await loadTriageWorkspace()).TriageWorkspace,
}))

export const LazyFleetWorkspace = lazy(async () => ({
  default: (await loadFleetWorkspace()).FleetWorkspace,
}))

export const LazyMemoryWorkspace = lazy(async () => ({
  default: (await loadMemoryWorkspace()).MemoryWorkspace,
}))

export const LazyCommandPalette = lazy(async () => ({
  default: (await loadCommandPalette()).CommandPalette,
}))

export const LazySettingsModal = lazy(async () => ({
  default: (await loadSettingsModal()).SettingsModal,
}))

export const LazyHandoffDispatchModal = lazy(async () => ({
  default: (await loadHandoffDispatchModal()).HandoffDispatchModal,
}))

export const LazyWorktreeCreateDialog = lazy(async () => ({
  default: (await loadWorktreeCreateDialog()).WorktreeCreateDialog,
}))

const prefetched = new Set<string>()

export function prefetchChunk(key: string, loader: () => Promise<unknown>): void {
  if (prefetched.has(key)) return
  prefetched.add(key)
  void loader().catch(() => {
    prefetched.delete(key)
  })
}

export function scheduleIdlePrefetch(): () => void {
  if (typeof window === 'undefined') return () => {}
  const run = () => {
    prefetchChunk('palette', loadCommandPalette)
    prefetchChunk('diff', loadDiffPanel)
  }
  const win = window as Window & {
    requestIdleCallback?: (cb: () => void, opts?: { timeout: number }) => number
    cancelIdleCallback?: (id: number) => void
  }
  if (typeof win.requestIdleCallback === 'function') {
    const id = win.requestIdleCallback(run, { timeout: 1800 })
    return () => win.cancelIdleCallback?.(id)
  }
  const timer = window.setTimeout(run, 700)
  return () => window.clearTimeout(timer)
}
