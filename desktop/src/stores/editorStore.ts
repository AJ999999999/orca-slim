import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import {
  daemonRpc,
  type FormatResult,
  type FsEntry,
  type FsReadResult,
  type FsWriteResult,
  type GitBlameLine,
} from '../rpc'

export interface EditorTab {
  path: string
  content: string
  savedContent: string
  diskSha256: string
  mtimeMs: number
  dirty: boolean
  saving: boolean
  truncated: boolean
  externalChange: boolean
  diskContent: string | null
  diskPendingSha256: string | null
  markdownPreview: boolean
  error: string | null
}

export interface RevealTarget {
  path: string
  line: number
  col?: number
  nonce: number
}

interface EditorState {
  worktreeId: string | null
  tabs: EditorTab[]
  activePath: string | null
  explorerOpen: boolean
  treeByDir: Record<string, FsEntry[]>
  expandedDirs: Record<string, boolean>
  blameEnabled: boolean
  blameByPath: Record<string, GitBlameLine[]>
  compareOpen: boolean
  revealTarget: RevealTarget | null
  error: string | null
  setWorktreeId: (worktreeId: string | null) => void
  setExplorerOpen: (open: boolean) => void
  toggleExplorer: () => void
  toggleBlame: () => void
  setCompareOpen: (open: boolean) => void
  loadDir: (worktreeId: string, dir?: string) => Promise<void>
  toggleDir: (worktreeId: string, dir: string) => Promise<void>
  openFile: (worktreeId: string, relPath: string, revealLine?: number) => Promise<void>
  selectTab: (path: string) => void
  closeTab: (path: string) => void
  updateContent: (path: string, content: string) => void
  toggleMarkdownPreview: (path: string) => void
  saveFile: (
    path: string,
    opts?: { force?: boolean; formatOnSave?: boolean },
  ) => Promise<boolean>
  formatFile: (path: string) => Promise<void>
  reloadFromDisk: (path: string) => Promise<void>
  keepLocalContent: (path: string) => Promise<void>
  loadBlame: (path: string) => Promise<void>
  clearReveal: () => void
  subscribeFsChanged: (worktreeId: string) => () => void
}

let revealNonce = 1

function normalizeRel(p: string): string {
  return p.replace(/\\/g, '/').replace(/^\.\//, '')
}

export const useEditorStore = create<EditorState>((set, get) => ({
  worktreeId: null,
  tabs: [],
  activePath: null,
  explorerOpen: true,
  treeByDir: {},
  expandedDirs: { '': true },
  blameEnabled: false,
  blameByPath: {},
  compareOpen: false,
  revealTarget: null,
  error: null,

  setWorktreeId: (worktreeId) => {
    if (get().worktreeId === worktreeId) return
    set({
      worktreeId,
      tabs: [],
      activePath: null,
      treeByDir: {},
      expandedDirs: { '': true },
      blameByPath: {},
      compareOpen: false,
      revealTarget: null,
      error: null,
    })
  },

  setExplorerOpen: (explorerOpen) => set({ explorerOpen }),
  toggleExplorer: () => set((s) => ({ explorerOpen: !s.explorerOpen })),

  toggleBlame: () => {
    const next = !get().blameEnabled
    set({ blameEnabled: next })
    const active = get().activePath
    if (next && active) {
      void get().loadBlame(active)
    }
  },

  setCompareOpen: (compareOpen) => set({ compareOpen }),

  loadDir: async (worktreeId, dir = '') => {
    try {
      const entries = await daemonRpc<FsEntry[]>('fs.list', {
        worktree_id: worktreeId,
        dir,
      })
      if (get().worktreeId !== worktreeId) return
      set((s) => ({ treeByDir: { ...s.treeByDir, [dir]: entries }, error: null }))
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  toggleDir: async (worktreeId, dir) => {
    const expanded = Boolean(get().expandedDirs[dir])
    set((s) => ({ expandedDirs: { ...s.expandedDirs, [dir]: !expanded } }))
    if (!expanded && !get().treeByDir[dir]) {
      await get().loadDir(worktreeId, dir)
    }
  },

  openFile: async (worktreeId, relPath, revealLine) => {
    const norm = normalizeRel(relPath)
    if (get().worktreeId !== worktreeId) {
      get().setWorktreeId(worktreeId)
    }
    const existing = get().tabs.find((t) => t.path === norm)
    if (existing) {
      set({
        activePath: norm,
        revealTarget: revealLine
          ? { path: norm, line: revealLine, nonce: revealNonce++ }
          : get().revealTarget,
      })
      if (get().blameEnabled) void get().loadBlame(norm)
      return
    }

    try {
      const res = await daemonRpc<FsReadResult>('fs.read', {
        worktree_id: worktreeId,
        path: norm,
      })
      const tab: EditorTab = {
        path: res.path,
        content: res.content,
        savedContent: res.content,
        diskSha256: res.sha256,
        mtimeMs: res.mtime_ms,
        dirty: false,
        saving: false,
        truncated: res.truncated,
        externalChange: false,
        diskContent: null,
        diskPendingSha256: null,
        markdownPreview: false,
        error: null,
      }
      set((s) => ({
        tabs: s.tabs.some((t) => t.path === res.path) ? s.tabs : [...s.tabs, tab],
        activePath: res.path,
        error: null,
        revealTarget: revealLine
          ? { path: res.path, line: revealLine, nonce: revealNonce++ }
          : s.revealTarget,
      }))
      if (get().blameEnabled) void get().loadBlame(res.path)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  selectTab: (path) => {
    set({ activePath: path })
    if (get().blameEnabled) void get().loadBlame(path)
  },

  closeTab: (path) => {
    set((s) => {
      const nextTabs = s.tabs.filter((t) => t.path !== path)
      const nextActive =
        s.activePath === path ? (nextTabs[nextTabs.length - 1]?.path ?? null) : s.activePath
      return { tabs: nextTabs, activePath: nextActive, compareOpen: false }
    })
  },

  updateContent: (path, content) => {
    set((s) => ({
      tabs: s.tabs.map((t) =>
        t.path === path ? { ...t, content, dirty: content !== t.savedContent, error: null } : t,
      ),
    }))
  },

  toggleMarkdownPreview: (path) => {
    set((s) => ({
      tabs: s.tabs.map((t) =>
        t.path === path ? { ...t, markdownPreview: !t.markdownPreview } : t,
      ),
    }))
  },

  saveFile: async (path, opts) => {
    const wtId = get().worktreeId
    const tab = get().tabs.find((t) => t.path === path)
    if (!wtId || !tab || tab.saving) return false
    if (tab.truncated && !opts?.force) {
      set((s) => ({
        tabs: s.tabs.map((t) =>
          t.path === path
            ? {
                ...t,
                error: 'File was truncated (>4 MiB) on read. Saving is disabled to prevent data loss.',
              }
            : t,
        ),
      }))
      return false
    }

    set((s) => ({
      tabs: s.tabs.map((t) => (t.path === path ? { ...t, saving: true, error: null } : t)),
    }))
    try {
      const res = await daemonRpc<FsWriteResult>('fs.write', {
        worktree_id: wtId,
        path,
        content: tab.content,
        expected_sha256: opts?.force ? undefined : tab.diskSha256,
        force: Boolean(opts?.force),
        format_on_save: opts?.formatOnSave ?? true,
      })
      const nextContent = typeof res.content === 'string' ? res.content : tab.content
      set((s) => ({
        tabs: s.tabs.map((t) =>
          t.path === path
            ? {
                ...t,
                content: nextContent,
                savedContent: nextContent,
                diskSha256: res.sha256,
                mtimeMs: res.mtime_ms,
                dirty: false,
                saving: false,
                externalChange: false,
                diskContent: null,
                diskPendingSha256: null,
                error: null,
              }
            : t,
        ),
        compareOpen: false,
      }))
      if (get().blameEnabled) void get().loadBlame(path)
      return true
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      const isConflict = msg.includes('-32009') || msg.toLowerCase().includes('conflict')
      if (isConflict) {
        let diskContent: string | null = null
        let diskPendingSha256: string | null = null
        try {
          const latest = await daemonRpc<FsReadResult>('fs.read', {
            worktree_id: wtId,
            path,
          })
          diskContent = latest.content
          diskPendingSha256 = latest.sha256
        } catch {
          // Keep conflict banner visible even if disk read fails.
        }
        set((s) => ({
          tabs: s.tabs.map((t) =>
            t.path === path
              ? {
                  ...t,
                  saving: false,
                  externalChange: true,
                  diskContent,
                  diskPendingSha256,
                  error: 'File changed on disk. Reload, compare, or overwrite.',
                }
              : t,
          ),
        }))
      } else {
        set((s) => ({
          tabs: s.tabs.map((t) => (t.path === path ? { ...t, saving: false, error: msg } : t)),
        }))
      }
      return false
    }
  },

  formatFile: async (path) => {
    const wtId = get().worktreeId
    const tab = get().tabs.find((t) => t.path === path)
    if (!wtId || !tab) return
    try {
      const res = await daemonRpc<FormatResult>('editor.format', {
        worktree_id: wtId,
        path,
        content: tab.content,
      })
      if (res.kind === 'formatted' && res.text !== tab.content) {
        get().updateContent(path, res.text)
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      set((s) => ({
        tabs: s.tabs.map((t) => (t.path === path ? { ...t, error: msg } : t)),
      }))
    }
  },

  reloadFromDisk: async (path) => {
    const wtId = get().worktreeId
    if (!wtId) return
    try {
      const res = await daemonRpc<FsReadResult>('fs.read', {
        worktree_id: wtId,
        path,
      })
      set((s) => ({
        tabs: s.tabs.map((t) =>
          t.path === path
            ? {
                ...t,
                content: res.content,
                savedContent: res.content,
                diskSha256: res.sha256,
                mtimeMs: res.mtime_ms,
                dirty: false,
                truncated: res.truncated,
                externalChange: false,
                diskContent: null,
                diskPendingSha256: null,
                error: null,
              }
            : t,
        ),
        compareOpen: false,
      }))
      if (get().blameEnabled) void get().loadBlame(path)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  keepLocalContent: async (path) => {
    await get().saveFile(path, { force: true, formatOnSave: false })
  },

  loadBlame: async (path) => {
    const wtId = get().worktreeId
    if (!wtId) return
    try {
      const lines = await daemonRpc<GitBlameLine[]>('git.blame', {
        worktree_id: wtId,
        path,
      })
      if (get().worktreeId !== wtId) return
      set((s) => ({ blameByPath: { ...s.blameByPath, [path]: lines } }))
    } catch {
      // Untracked or new files have no blame; ignore quietly.
    }
  },

  clearReveal: () => set({ revealTarget: null }),

  subscribeFsChanged: (worktreeId) => {
    return eventBus.subscribe(
      'fs.changed',
      (ev) => {
        if (ev.worktree_id !== worktreeId) return
        const changed = new Set(ev.paths.map(normalizeRel))
        for (const tab of get().tabs) {
          if (!changed.has(normalizeRel(tab.path))) continue
          if (!tab.dirty) {
            void get().reloadFromDisk(tab.path)
          } else {
            void (async () => {
              try {
                const latest = await daemonRpc<FsReadResult>('fs.read', {
                  worktree_id: worktreeId,
                  path: tab.path,
                })
                if (latest.sha256 === tab.diskSha256) return
                set((s) => ({
                  tabs: s.tabs.map((t) =>
                    t.path === tab.path
                      ? {
                          ...t,
                          externalChange: true,
                          diskContent: latest.content,
                          diskPendingSha256: latest.sha256,
                        }
                      : t,
                  ),
                }))
              } catch {
                // File may have been deleted; mark external change without crashing.
                set((s) => ({
                  tabs: s.tabs.map((t) =>
                    t.path === tab.path ? { ...t, externalChange: true } : t,
                  ),
                }))
              }
            })()
          }
        }
      },
      { worktree_ids: [worktreeId] },
    )
  },
}))
