import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import {
  daemonRpc,
  type DiffCommentRecord,
  type GitDiffResult,
  type GitRefEntry,
  type GitStatusReport,
} from '../rpc'
import type { DiffScope, DiffViewMode } from '../types/workbench'

interface CreateCommentInput {
  worktreeId: string
  filePath: string
  side: 'old' | 'new'
  lineNumber: number
  endLineNumber?: number | null
  body: string
  author?: string
  sessionId?: string | null
}

interface GitState {
  worktreeId: string | null
  status: GitStatusReport | null
  diff: GitDiffResult | null
  comments: DiffCommentRecord[]
  refs: GitRefEntry[]
  selectedFilePath: string | null
  scope: DiffScope
  viewMode: DiffViewMode
  baseRef: string
  loadingStatus: boolean
  loadingDiff: boolean
  error: string | null
  setWorktreeId: (worktreeId: string | null) => void
  setSelectedFilePath: (path: string | null) => void
  selectFileAndScope: (path: string | null, scopeHint?: 'staged' | 'unstaged') => void
  setScope: (scope: DiffScope) => void
  setViewMode: (mode: DiffViewMode) => void
  setBaseRef: (baseRef: string) => void
  loadAll: (worktreeId: string) => Promise<void>
  loadRefs: (worktreeId?: string) => Promise<void>
  refreshStatus: (worktreeId?: string, silent?: boolean) => Promise<void>
  refreshDiff: (worktreeId?: string, pathOverride?: string | null, silent?: boolean) => Promise<void>
  refreshComments: (worktreeId?: string) => Promise<void>
  stageFiles: (worktreeId: string, paths: string[], all?: boolean) => Promise<void>
  unstageFiles: (worktreeId: string, paths: string[], all?: boolean) => Promise<void>
  applyHunk: (worktreeId: string, patch: string, mode: 'stage' | 'unstage' | 'revert') => Promise<void>
  createComment: (input: CreateCommentInput) => Promise<DiffCommentRecord | null>
  resolveComment: (id: string, resolved: boolean) => Promise<void>
  deleteComment: (id: string) => Promise<void>
  subscribeWorktree: (worktreeId: string) => () => void
}

let diffRequestSeq = 0

export const useGitStore = create<GitState>((set, get) => ({
  worktreeId: null,
  status: null,
  diff: null,
  comments: [],
  refs: [],
  selectedFilePath: null,
  scope: 'unstaged',
  viewMode: 'unified',
  baseRef: 'main',
  loadingStatus: false,
  loadingDiff: false,
  error: null,

  setWorktreeId: (worktreeId) => {
    if (get().worktreeId === worktreeId) return
    set({
      worktreeId,
      status: null,
      diff: null,
      comments: [],
      refs: [],
      selectedFilePath: null,
      error: null,
    })
  },

  setSelectedFilePath: (path) => {
    set({ selectedFilePath: path })
    const wtId = get().worktreeId
    if (wtId) {
      void get().refreshDiff(wtId, path)
    }
  },

  selectFileAndScope: (path, scopeHint) => {
    const curScope = get().scope
    const nextScope = scopeHint && curScope !== 'branch' ? scopeHint : curScope
    set({ selectedFilePath: path, scope: nextScope })
    const wtId = get().worktreeId
    if (wtId) {
      void get().refreshDiff(wtId, path)
    }
  },

  setScope: (scope) => {
    set({ scope })
    const wtId = get().worktreeId
    if (wtId) {
      void get().refreshDiff(wtId)
    }
  },

  setViewMode: (viewMode) => set({ viewMode }),

  setBaseRef: (baseRef) => set({ baseRef }),

  loadAll: async (worktreeId) => {
    set({ worktreeId, error: null })
    await Promise.all([
      get().refreshStatus(worktreeId),
      get().refreshDiff(worktreeId),
      get().refreshComments(worktreeId),
      get().loadRefs(worktreeId),
    ])
  },

  loadRefs: async (worktreeId) => {
    const wtId = worktreeId ?? get().worktreeId
    if (!wtId) return
    try {
      const refs = await daemonRpc<GitRefEntry[]>('git.list_refs', { worktree_id: wtId })
      if (get().worktreeId !== wtId) return
      set({ refs })
    } catch {
      // Unborn repo may have no refs yet.
    }
  },

  refreshStatus: async (worktreeId, silent = false) => {
    const wtId = worktreeId ?? get().worktreeId
    if (!wtId) return
    if (!silent) set({ loadingStatus: true })
    try {
      const status = await daemonRpc<GitStatusReport>('git.status', { worktree_id: wtId })
      if (get().worktreeId !== wtId) return
      set({ status, loadingStatus: false, error: null })
    } catch (err) {
      if (get().worktreeId !== wtId) return
      set({
        loadingStatus: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },

  refreshDiff: async (worktreeId, pathOverride, silent = false) => {
    const wtId = worktreeId ?? get().worktreeId
    if (!wtId) return
    const reqSeq = ++diffRequestSeq
    const { scope, baseRef, selectedFilePath } = get()
    const targetPath = pathOverride !== undefined ? pathOverride : selectedFilePath
    if (!silent) set({ loadingDiff: true })
    try {
      let diff: GitDiffResult
      if (scope === 'branch') {
        diff = await daemonRpc<GitDiffResult>('git.branch_diff', {
          worktree_id: wtId,
          base_ref: baseRef.trim() || undefined,
          path: targetPath || undefined,
        })
      } else {
        diff = await daemonRpc<GitDiffResult>('git.diff', {
          worktree_id: wtId,
          staged: scope === 'staged',
          path: targetPath || undefined,
        })
      }
      if (get().worktreeId !== wtId || reqSeq !== diffRequestSeq) return
      set({ diff, loadingDiff: false, error: null })
    } catch (err) {
      if (get().worktreeId !== wtId || reqSeq !== diffRequestSeq) return
      set({
        loadingDiff: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },

  refreshComments: async (worktreeId) => {
    const wtId = worktreeId ?? get().worktreeId
    if (!wtId) return
    try {
      const comments = await daemonRpc<DiffCommentRecord[]>('diff_comment.list', {
        worktree_id: wtId,
      })
      if (get().worktreeId !== wtId) return
      set({ comments })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  stageFiles: async (worktreeId, paths, all = false) => {
    try {
      const status = await daemonRpc<GitStatusReport>('git.stage', {
        worktree_id: worktreeId,
        paths,
        all,
      })
      set({ status, error: null })
      await get().refreshDiff(worktreeId)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  unstageFiles: async (worktreeId, paths, all = false) => {
    try {
      const status = await daemonRpc<GitStatusReport>('git.unstage', {
        worktree_id: worktreeId,
        paths,
        all,
      })
      set({ status, error: null })
      await get().refreshDiff(worktreeId)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  applyHunk: async (worktreeId, patch, mode) => {
    const method =
      mode === 'stage'
        ? 'git.stage_hunk'
        : mode === 'unstage'
          ? 'git.unstage_hunk'
          : 'git.revert_hunk'
    try {
      const status = await daemonRpc<GitStatusReport>(method, {
        worktree_id: worktreeId,
        patch,
      })
      set({ status, error: null })
      await get().refreshDiff(worktreeId)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  createComment: async (input) => {
    try {
      const record = await daemonRpc<DiffCommentRecord>('diff_comment.create', {
        worktree_id: input.worktreeId,
        file_path: input.filePath,
        side: input.side,
        line_number: input.lineNumber,
        end_line_number: input.endLineNumber ?? undefined,
        body: input.body,
        author: input.author ?? 'user',
        session_id: input.sessionId ?? undefined,
      })
      set((state) => ({ comments: [...state.comments, record], error: null }))
      return record
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return null
    }
  },

  resolveComment: async (id, resolved) => {
    try {
      await daemonRpc('diff_comment.resolve', { id, resolved })
      set((state) => ({
        comments: state.comments.map((c) => (c.id === id ? { ...c, resolved } : c)),
        error: null,
      }))
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  deleteComment: async (id) => {
    try {
      await daemonRpc('diff_comment.delete', { id })
      set((state) => ({
        comments: state.comments.filter((c) => c.id !== id),
        error: null,
      }))
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  subscribeWorktree: (worktreeId) => {
    return eventBus.subscribe(
      'git.changed',
      (ev) => {
        if (ev.worktree_id !== worktreeId) return
        void get().refreshStatus(worktreeId, true)
        void get().refreshDiff(worktreeId, undefined, true)
      },
      { worktree_ids: [worktreeId] },
    )
  },
}))
