import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import {
  daemonRpc,
  pathBasename,
  pickDirectory,
  type DaemonHealth,
  type GitChangedNotification,
  type ProjectConfig,
  type ProjectRecord,
  type TaskFolderMemberInput,
  type WorktreeRecord,
} from '../rpc'
import type { WorktreeGitSummary } from '../types/workbench'

interface WorkspaceState {
  health: DaemonHealth | null
  projects: ProjectRecord[]
  worktrees: WorktreeRecord[]
  activeProjectId: string | null
  activeWorktreeId: string | null
  gitSummaries: Record<string, WorktreeGitSummary>
  loading: boolean
  error: string | null
  clearError: () => void
  refresh: () => Promise<void>
  selectProject: (projectId: string) => Promise<void>
  selectWorktree: (worktreeId: string) => void
  registerProject: (name: string, rootPath: string) => Promise<void>
  pickAndRegisterProject: () => Promise<void>
  deleteProject: (id: string) => Promise<void>
  createWorktree: (projectId: string, branch: string, checkoutPath: string, baseRef?: string) => Promise<void>
  createTaskFolder: (
    projectId: string,
    name: string,
    taskRoot: string,
    members: TaskFolderMemberInput[],
  ) => Promise<void>
  archiveWorktree: (id: string) => Promise<void>
  removeWorktree: (id: string, force?: boolean) => Promise<void>
  applyProjectUpdate: (project: ProjectRecord) => void
  updateProjectConfig: (projectId: string, config: ProjectConfig) => Promise<ProjectRecord>
  applyGitChanged: (ev: GitChangedNotification) => void
}

export const useWorkspaceStore = create<WorkspaceState>((set, get) => ({
  health: null,
  projects: [],
  worktrees: [],
  activeProjectId: null,
  activeWorktreeId: null,
  gitSummaries: {},
  loading: false,
  error: null,

  clearError: () => set({ error: null }),

  refresh: async () => {
    set({ loading: true })
    try {
      const [health, projects] = await Promise.all([
        daemonRpc<DaemonHealth>('daemon.health'),
        daemonRpc<ProjectRecord[]>('project.list'),
      ])
      const prevProjectId = get().activeProjectId
      const activeProjectId =
        prevProjectId && projects.some((p) => p.id === prevProjectId)
          ? prevProjectId
          : (projects[0]?.id ?? null)
      const worktrees = activeProjectId
        ? await daemonRpc<WorktreeRecord[]>('worktree.list', { project_id: activeProjectId })
        : []
      const prevWorktreeId = get().activeWorktreeId
      const activeWorktreeId =
        prevWorktreeId && worktrees.some((w) => w.id === prevWorktreeId)
          ? prevWorktreeId
          : (worktrees.find((w) => !w.archived_at)?.id ?? worktrees[0]?.id ?? null)
      set({ health, projects, worktrees, activeProjectId, activeWorktreeId, error: null, loading: false })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err), loading: false })
    }
  },

  selectProject: async (projectId) => {
    try {
      const worktrees = await daemonRpc<WorktreeRecord[]>('worktree.list', { project_id: projectId })
      set({
        activeProjectId: projectId,
        worktrees,
        activeWorktreeId: worktrees.find((w) => !w.archived_at)?.id ?? worktrees[0]?.id ?? null,
        error: null,
      })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  selectWorktree: (worktreeId) => set({ activeWorktreeId: worktreeId }),

  registerProject: async (name, rootPath) => {
    try {
      const proj = await daemonRpc<ProjectRecord>('project.register', {
        name,
        root_path: rootPath,
      })
      await get().refresh()
      await get().selectProject(proj.id)
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      throw err
    }
  },

  pickAndRegisterProject: async () => {
    const selected = await pickDirectory({ title: 'Open Project Folder' })
    if (!selected) return
    const name = pathBasename(selected) || 'project'
    await get().registerProject(name, selected)
  },

  deleteProject: async (id) => {
    try {
      await daemonRpc('project.delete', { id })
      await get().refresh()
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  createWorktree: async (projectId, branch, checkoutPath, baseRef) => {
    try {
      const wt = await daemonRpc<WorktreeRecord>('worktree.create', {
        project_id: projectId,
        branch,
        checkout_path: checkoutPath,
        base_ref: baseRef || undefined,
      })
      await get().selectProject(projectId)
      set({ activeWorktreeId: wt.id, error: null })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      throw err
    }
  },

  createTaskFolder: async (projectId, name, taskRoot, members) => {
    try {
      const wt = await daemonRpc<WorktreeRecord>('worktree.create_task_folder', {
        project_id: projectId,
        name,
        task_root: taskRoot,
        members,
      })
      await get().selectProject(projectId)
      set({ activeWorktreeId: wt.id, error: null })
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      throw err
    }
  },

  archiveWorktree: async (id) => {
    try {
      await daemonRpc('worktree.archive', { id })
      await get().refresh()
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  removeWorktree: async (id, force = false) => {
    try {
      await daemonRpc('worktree.remove', { id, force })
      await get().refresh()
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    }
  },

  applyProjectUpdate: (project) => {
    set((state) => ({
      projects: state.projects.map((p) => (p.id === project.id ? project : p)),
    }))
  },

  updateProjectConfig: async (projectId, config) => {
    const updated = await daemonRpc<ProjectRecord>('project.update_config', {
      project_id: projectId,
      config,
    })
    get().applyProjectUpdate(updated)
    return updated
  },

  applyGitChanged: (ev) => {
    set((state) => ({
      gitSummaries: {
        ...state.gitSummaries,
        [ev.worktree_id]: {
          dirtyCount: ev.dirty_count,
          ahead: ev.ahead,
          behind: ev.behind,
          branch: ev.branch ?? state.gitSummaries[ev.worktree_id]?.branch,
          timestamp: ev.timestamp,
        },
      },
    }))
  },
}))

export function initWorkspaceEventSync(): () => void {
  const unsubGit = eventBus.subscribe('git.changed', (ev) => {
    useWorkspaceStore.getState().applyGitChanged(ev)
  })
  const unsubBridge = eventBus.subscribe('bridge.status', (ev) => {
    if (ev.state === 'connected') {
      void useWorkspaceStore.getState().refresh()
    }
  })
  return () => {
    unsubGit()
    unsubBridge()
  }
}
