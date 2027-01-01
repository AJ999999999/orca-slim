import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import {
  v2MindTreeArchive,
  v2MindTreeCreate,
  v2MindTreeForkFromCard,
  v2MindTreeGet,
  v2MindTreeList,
  v2MindTreeMergeToMain,
  v2MindTreeNodeAdd,
  v2MindTreeNodeAdoptPending,
  v2MindTreeNodeContinue,
  v2MindTreeNodeDelete,
  v2MindTreeNodeDismissPending,
  v2MindTreeNodeDispatch,
  v2MindTreeNodeFinalize,
  v2MindTreeNodeRedestill,
  v2MindTreeNodeReparent,
  v2MindTreeNodeReset,
  v2MindTreeNodeSplitOptions,
  v2MindTreeNodeUpdate,
  v2MindTreePromoteCampaign,
  v2MindTreeUpdate,
} from '../rpc'
import type {
  MindNodeRecord,
  MindNodeRole,
  MindTreeLinkedCardSummary,
  MindTreeRecord,
  MindTreeSnapshot,
  V2CardRecord,
  V2Difficulty,
} from '../types/v2'

function hasElectronBridge(): boolean {
  return typeof window !== 'undefined' && Boolean((window as unknown as { orca?: unknown }).orca)
}

// Seeded fixture strictly for standalone browser preview / visual-check.mjs (never mixed into live Electron daemon state).
const SEED_MINDTREE_SNAPSHOT: MindTreeSnapshot = {
  tree: {
    id: 'mt-seed-epipe',
    project_id: 'orca-slim',
    campaign_id: null,
    title: 'Windows EPIPE reconnect strategy',
    root_node_id: 'mn-root',
    main_plan_md:
      '# Reconnect Resilience Plan\n\nEliminate burst `ERROR_PIPE_BUSY` reconnect collisions when `orca-daemon` restarts on Windows without diverging Unix socket paths.',
    main_plan_summary: 'Eliminate burst ERROR_PIPE_BUSY reconnect collisions on Windows daemon restart.',
    main_session_id: null,
    status: 'active',
    created_at: '2026-12-30T09:00:00Z',
    updated_at: '2026-12-30T09:45:00Z',
  },
  nodes: [
    {
      id: 'mn-root',
      tree_id: 'mt-seed-epipe',
      parent_id: null,
      sort_order: 0,
      role: 'root',
      status: 'waiting',
      title: 'Windows EPIPE reconnect strategy',
      prompt: 'Choose and implement a safe cross-platform reconnect strategy for daemon restarts.',
      bot_id: 'lead',
      difficulty: 'medium',
      conclusion: '[✓ Trace callers] 3 reconnect loops share pipe handle · [✗ OS wait FFI] Diverges Unix path',
      conclusion_edited_by_user: false,
      pending_auto_conclusion: null,
      reject_reason: '',
      ref_node_ids: [],
      run_id: null,
      card_id: null,
      session_id: null,
      worktree_id: null,
      dispatch_count: 0,
      created_at: '2026-12-30T09:00:00Z',
      updated_at: '2026-12-30T09:45:00Z',
    },
    {
      id: 'mn-exp-callers',
      tree_id: 'mt-seed-epipe',
      parent_id: 'mn-root',
      sort_order: 0,
      role: 'explore',
      status: 'decided',
      title: 'Trace reconnect callers',
      prompt: 'Audit all named-pipe reconnect loops across orca-acp and Electron bridge.',
      bot_id: 'ea',
      difficulty: 'easy',
      conclusion: '3 reconnect loops race inside transport.rs:214 without a shared mutex.',
      conclusion_edited_by_user: false,
      pending_auto_conclusion: null,
      reject_reason: '',
      ref_node_ids: [],
      run_id: 'run-seed-1',
      card_id: 'card-seed-brief',
      session_id: 'sess-seed-1',
      worktree_id: null,
      dispatch_count: 1,
      created_at: '2026-12-30T09:05:00Z',
      updated_at: '2026-12-30T09:12:00Z',
    },
    {
      id: 'mn-dec-backoff',
      tree_id: 'mt-seed-epipe',
      parent_id: 'mn-root',
      sort_order: 1,
      role: 'decision',
      status: 'waiting',
      title: 'Compare backoff strategies',
      prompt: 'Compare jittered exponential + mutex vs fixed 250ms retry vs OS wait-named-pipe.',
      bot_id: 'lead',
      difficulty: 'medium',
      conclusion: 'Prefer jittered exponential backoff with shared reconnect mutex (2s cap).',
      conclusion_edited_by_user: true,
      pending_auto_conclusion: 'Two concurrent reconnect loops hit ERROR_PIPE_BUSY under burst load.',
      reject_reason: '',
      ref_node_ids: ['mn-exp-callers'],
      run_id: 'run-fork-1',
      card_id: 'card-fork-retry',
      session_id: 'sess-seed-2',
      worktree_id: null,
      dispatch_count: 2,
      created_at: '2026-12-30T09:15:00Z',
      updated_at: '2026-12-30T09:32:00Z',
    },
    {
      id: 'mn-imp-mutex',
      tree_id: 'mt-seed-epipe',
      parent_id: 'mn-dec-backoff',
      sort_order: 0,
      role: 'implement',
      status: 'running',
      title: 'Implement jittered mutex loop',
      prompt: 'Wrap reconnect in AsyncMutex with jittered exponential cap (2s max) and unit test.',
      bot_id: 'worker',
      difficulty: 'medium',
      conclusion: '',
      conclusion_edited_by_user: false,
      pending_auto_conclusion: null,
      reject_reason: '',
      ref_node_ids: ['mn-exp-callers', 'mn-dec-backoff'],
      run_id: 'run-seed-3',
      card_id: null,
      session_id: 'sess-seed-3',
      worktree_id: 'wt-seed-3',
      dispatch_count: 1,
      created_at: '2026-12-30T09:34:00Z',
      updated_at: '2026-12-30T09:45:00Z',
    },
    {
      id: 'mn-rej-ffi',
      tree_id: 'mt-seed-epipe',
      parent_id: 'mn-dec-backoff',
      sort_order: 1,
      role: 'explore',
      status: 'rejected',
      title: 'OS wait-named-pipe FFI',
      prompt: 'Evaluate WaitNamedPipeW syscall instead of cross-platform backoff.',
      bot_id: 'lead',
      difficulty: 'easy',
      conclusion: 'Windows-only FFI diverges Unix socket reconnect path.',
      conclusion_edited_by_user: false,
      pending_auto_conclusion: null,
      reject_reason: 'Diverges Unix socket transport; unnecessary FFI risk.',
      ref_node_ids: [],
      run_id: null,
      card_id: null,
      session_id: null,
      worktree_id: null,
      dispatch_count: 1,
      created_at: '2026-12-30T09:20:00Z',
      updated_at: '2026-12-30T09:28:00Z',
    },
  ],
  linked_cards: {
    'card-fork-retry': {
      id: 'card-fork-retry',
      title: 'Choose pipe reconnect backoff strategy on Windows EPIPE',
      kind: 'decision_fork',
      status: 'needs_you',
      card_status: 'inbox',
      isolated_worktree: true,
      task_branch: 'helm/run-fork-1',
      done: 'Paused before editing reconnect loop; 3 strategies framed with exact trade-offs.',
      proof: 'Anchored at crates/orca-acp/src/transport.rs:214',
      can_quick_approve: true,
      session_id: 'sess-seed-2',
      worktree_id: null,
    },
    'card-seed-brief': {
      id: 'card-seed-brief',
      title: 'Reconnect caller audit across orca-acp',
      kind: 'briefing',
      status: 'merged',
      card_status: 'approved',
      isolated_worktree: false,
      task_branch: null,
      done: '3 reconnect loops race inside transport.rs:214 without a shared mutex.',
      proof: 'Read-only static audit · 0 files modified',
      can_quick_approve: true,
      session_id: 'sess-seed-1',
      worktree_id: null,
    },
  },
}

interface MindTreeState {
  trees: MindTreeRecord[]
  activeTreeId: string | null
  snapshot: MindTreeSnapshot | null
  selectedNodeId: string | null
  viewMode: 'mindmap' | 'outline'
  loading: boolean
  busyNodeId: string | null
  error: string | null

  setViewMode: (mode: 'mindmap' | 'outline') => void
  setSelectedNodeId: (nodeId: string | null) => void
  clearError: () => void
  refreshList: (projectId?: string) => Promise<void>
  openTree: (treeId: string) => Promise<void>
  createTree: (params: { project_id?: string; title: string; prompt?: string; main_plan_md?: string }) => Promise<void>
  updateTree: (params: { tree_id: string; title?: string; main_plan_md?: string }) => Promise<void>
  archiveTree: (treeId: string) => Promise<void>
  forkFromCard: (card: V2CardRecord) => Promise<void>
  addNode: (params: { parent_id?: string; role: MindNodeRole; title: string; prompt?: string }) => Promise<void>
  splitOptions: (params: { parent_id?: string; role: MindNodeRole; raw_text: string }) => Promise<void>
  updateNode: (params: {
    node_id: string
    title?: string
    prompt?: string
    role?: MindNodeRole
    bot_id?: string
    difficulty?: V2Difficulty
    conclusion?: string
    ref_node_ids?: string[]
  }) => Promise<void>
  reparentNode: (nodeId: string, newParentId: string) => Promise<void>
  deleteNode: (nodeId: string) => Promise<void>
  dispatchNode: (params: { node_id: string; bot_id?: string; difficulty?: V2Difficulty }) => Promise<void>
  continueNode: (params: { node_id: string; message: string; bot_id?: string; difficulty?: V2Difficulty }) => Promise<void>
  finalizeNode: (params: { node_id: string; status: 'decided' | 'rejected'; conclusion?: string; reject_reason?: string }) => Promise<void>
  resetNode: (nodeId: string) => Promise<void>
  adoptPending: (nodeId: string) => Promise<void>
  dismissPending: (nodeId: string) => Promise<void>
  redestillNode: (nodeId: string) => Promise<void>
  mergeToMain: (main_plan_md?: string) => Promise<{ session_id: string; worktree_id: string; project_id: string; markdown: string } | null>
  promoteCampaign: (nodeIds?: string[]) => Promise<void>
  applySeedIfStandalone: () => void
}

function makePreviewId(prefix: string): string {
  return `${prefix}-${Math.random().toString(36).slice(2, 8)}`
}

export const useMindTreeStore = create<MindTreeState>((set, get) => {
  const applySnapshot = (snap: MindTreeSnapshot, preferNodeId?: string | null) => {
    set((s) => {
      const existsInTrees = s.trees.some((t) => t.id === snap.tree.id)
      const nextTrees = existsInTrees
        ? s.trees.map((t) => (t.id === snap.tree.id ? snap.tree : t))
        : [snap.tree, ...s.trees]
      const keepSelected =
        preferNodeId && snap.nodes.some((n) => n.id === preferNodeId)
          ? preferNodeId
          : s.selectedNodeId && snap.nodes.some((n) => n.id === s.selectedNodeId)
            ? s.selectedNodeId
            : snap.tree.root_node_id
      return {
        trees: nextTrees,
        activeTreeId: snap.tree.id,
        snapshot: snap,
        selectedNodeId: keepSelected,
        error: null,
      }
    })
  }

  const withBusy = async (nodeId: string | null, fn: () => Promise<void>) => {
    set({ busyNodeId: nodeId, error: null })
    try {
      await fn()
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
    } finally {
      set({ busyNodeId: null })
    }
  }

  return {
    trees: [],
    activeTreeId: null,
    snapshot: null,
    selectedNodeId: null,
    viewMode: 'mindmap',
    loading: false,
    busyNodeId: null,
    error: null,

    setViewMode: (viewMode) => set({ viewMode }),
    setSelectedNodeId: (selectedNodeId) => set({ selectedNodeId }),
    clearError: () => set({ error: null }),

    applySeedIfStandalone: () => {
      if (hasElectronBridge() || get().snapshot) return
      set({
        trees: [SEED_MINDTREE_SNAPSHOT.tree],
        activeTreeId: SEED_MINDTREE_SNAPSHOT.tree.id,
        snapshot: SEED_MINDTREE_SNAPSHOT,
        selectedNodeId: 'mn-dec-backoff',
      })
    },

    refreshList: async (projectId) => {
      if (!hasElectronBridge()) {
        get().applySeedIfStandalone()
        return
      }
      set({ loading: true, error: null })
      try {
        const res = await v2MindTreeList({ project_id: projectId })
        set({ trees: res.trees })
        const curId = get().activeTreeId
        if (!curId && res.trees.length > 0) {
          await get().openTree(res.trees[0].id)
        } else if (curId && res.trees.some((t) => t.id === curId)) {
          await get().openTree(curId)
        }
      } catch (err) {
        set({ error: err instanceof Error ? err.message : String(err) })
      } finally {
        set({ loading: false })
      }
    },

    openTree: async (treeId) => {
      if (!hasElectronBridge()) {
        get().applySeedIfStandalone()
        return
      }
      set({ loading: true, error: null })
      try {
        const snap = await v2MindTreeGet(treeId)
        applySnapshot(snap)
      } catch (err) {
        set({ error: err instanceof Error ? err.message : String(err) })
      } finally {
        set({ loading: false })
      }
    },

    createTree: async (params) => {
      if (!hasElectronBridge()) {
        const now = new Date().toISOString()
        const treeId = makePreviewId('mt')
        const rootId = makePreviewId('mn')
        const snap: MindTreeSnapshot = {
          tree: {
            id: treeId,
            project_id: params.project_id ?? 'orca-slim',
            title: params.title,
            root_node_id: rootId,
            main_plan_md: params.main_plan_md ?? '',
            main_plan_summary: (params.main_plan_md ?? '').slice(0, 120),
            status: 'active',
            created_at: now,
            updated_at: now,
          },
          nodes: [
            {
              id: rootId,
              tree_id: treeId,
              parent_id: null,
              sort_order: 0,
              role: 'root',
              status: 'todo',
              title: params.title,
              prompt: params.prompt ?? '',
              bot_id: 'lead',
              difficulty: 'medium',
              conclusion: '',
              conclusion_edited_by_user: false,
              reject_reason: '',
              ref_node_ids: [],
              dispatch_count: 0,
              created_at: now,
              updated_at: now,
            },
          ],
          linked_cards: {},
        }
        applySnapshot(snap, rootId)
        return
      }
      await withBusy(null, async () => {
        const snap = await v2MindTreeCreate(params)
        applySnapshot(snap, snap.tree.root_node_id)
      })
    },

    updateTree: async (params) => {
      if (!hasElectronBridge()) {
        const snap = get().snapshot
        if (!snap || snap.tree.id !== params.tree_id) return
        applySnapshot({
          ...snap,
          tree: {
            ...snap.tree,
            title: params.title ?? snap.tree.title,
            main_plan_md: params.main_plan_md ?? snap.tree.main_plan_md,
            main_plan_summary: (params.main_plan_md ?? snap.tree.main_plan_md).slice(0, 160),
          },
        })
        return
      }
      await withBusy(null, async () => {
        const snap = await v2MindTreeUpdate(params)
        applySnapshot(snap)
      })
    },

    archiveTree: async (treeId) => {
      if (!hasElectronBridge()) {
        set((s) => ({
          trees: s.trees.filter((t) => t.id !== treeId),
          activeTreeId: s.activeTreeId === treeId ? null : s.activeTreeId,
          snapshot: s.activeTreeId === treeId ? null : s.snapshot,
        }))
        return
      }
      await withBusy(null, async () => {
        await v2MindTreeArchive(treeId, true)
        const res = await v2MindTreeList()
        set({ trees: res.trees })
        if (res.trees.length > 0) await get().openTree(res.trees[0].id)
        else set({ activeTreeId: null, snapshot: null, selectedNodeId: null })
      })
    },

    forkFromCard: async (card) => {
      if (!hasElectronBridge()) {
        const now = new Date().toISOString()
        const treeId = makePreviewId('mt')
        const rootId = makePreviewId('mn')
        const opts =
          card.flow_card?.capsule.kind === 'decision_fork'
            ? card.flow_card.capsule.options.map((o, i): MindNodeRecord => ({
                id: makePreviewId('mn'),
                tree_id: treeId,
                parent_id: rootId,
                sort_order: i,
                role: 'decision',
                status: 'todo',
                title: o.title,
                prompt: `${o.title}\nGets: ${o.gets}\nTrade-off: ${o.trade_off}`,
                bot_id: 'lead',
                difficulty: 'medium',
                conclusion: '',
                conclusion_edited_by_user: false,
                reject_reason: '',
                ref_node_ids: [],
                dispatch_count: 0,
                created_at: now,
                updated_at: now,
              }))
            : []
        const snap: MindTreeSnapshot = {
          tree: {
            id: treeId,
            project_id: card.project_id,
            title: card.title,
            root_node_id: rootId,
            main_plan_md: `# ${card.title}\n\n${card.summary.ten_second_box.done}`,
            main_plan_summary: card.summary.ten_second_box.done,
            status: 'active',
            created_at: now,
            updated_at: now,
          },
          nodes: [
            {
              id: rootId,
              tree_id: treeId,
              parent_id: null,
              sort_order: 0,
              role: 'root',
              status: 'waiting',
              title: card.title,
              prompt: card.summary.ten_second_box.done,
              bot_id: 'lead',
              difficulty: 'medium',
              conclusion: card.summary.ten_second_box.done,
              conclusion_edited_by_user: false,
              reject_reason: '',
              ref_node_ids: [],
              card_id: card.id,
              dispatch_count: 1,
              created_at: now,
              updated_at: now,
            },
            ...opts,
          ],
          linked_cards: {},
        }
        applySnapshot(snap, rootId)
        return
      }
      await withBusy(null, async () => {
        const snap = await v2MindTreeForkFromCard(card.id)
        applySnapshot(snap, snap.tree.root_node_id)
      })
    },

    addNode: async ({ parent_id, role, title, prompt }) => {
      const snap = get().snapshot
      if (!snap) return
      const targetParent = parent_id ?? get().selectedNodeId ?? snap.tree.root_node_id
      if (!hasElectronBridge()) {
        const now = new Date().toISOString()
        const id = makePreviewId('mn')
        const nextNode: MindNodeRecord = {
          id,
          tree_id: snap.tree.id,
          parent_id: targetParent,
          sort_order: snap.nodes.filter((n) => n.parent_id === targetParent).length,
          role,
          status: 'todo',
          title,
          prompt: prompt ?? '',
          bot_id: role === 'implement' ? 'worker' : 'lead',
          difficulty: 'medium',
          conclusion: '',
          conclusion_edited_by_user: false,
          reject_reason: '',
          ref_node_ids: [],
          dispatch_count: 0,
          created_at: now,
          updated_at: now,
        }
        applySnapshot({ ...snap, nodes: [...snap.nodes, nextNode] }, id)
        return
      }
      await withBusy(targetParent, async () => {
        const next = await v2MindTreeNodeAdd({
          tree_id: snap.tree.id,
          parent_id: targetParent,
          role,
          title,
          prompt,
        })
        const added = next.nodes.find((n) => !snap.nodes.some((old) => old.id === n.id))
        applySnapshot(next, added?.id ?? null)
      })
    },

    splitOptions: async ({ parent_id, role, raw_text }) => {
      const snap = get().snapshot
      if (!snap) return
      const targetParent = parent_id ?? get().selectedNodeId ?? snap.tree.root_node_id
      if (!hasElectronBridge()) {
        const lines = raw_text
          .split(/\r?\n/)
          .map((l) => l.replace(/^[-*]\s+|\d+[.)]\s+/, '').trim())
          .filter(Boolean)
        const now = new Date().toISOString()
        const extra: MindNodeRecord[] = lines.slice(0, 8).map((line, i) => ({
          id: makePreviewId('mn'),
          tree_id: snap.tree.id,
          parent_id: targetParent,
          sort_order: snap.nodes.filter((n) => n.parent_id === targetParent).length + i,
          role,
          status: 'todo',
          title: line.slice(0, 64),
          prompt: line,
          bot_id: role === 'implement' ? 'worker' : 'lead',
          difficulty: 'medium',
          conclusion: '',
          conclusion_edited_by_user: false,
          reject_reason: '',
          ref_node_ids: [],
          dispatch_count: 0,
          created_at: now,
          updated_at: now,
        }))
        applySnapshot({ ...snap, nodes: [...snap.nodes, ...extra] })
        return
      }
      await withBusy(targetParent, async () => {
        const next = await v2MindTreeNodeSplitOptions({
          tree_id: snap.tree.id,
          parent_id: targetParent,
          role,
          raw_text,
        })
        applySnapshot(next)
      })
    },

    updateNode: async (params) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        applySnapshot({
          ...snap,
          nodes: snap.nodes.map((n) =>
            n.id === params.node_id
              ? {
                  ...n,
                  ...params,
                  conclusion_edited_by_user:
                    params.conclusion !== undefined ? true : n.conclusion_edited_by_user,
                  pending_auto_conclusion:
                    params.conclusion !== undefined ? null : n.pending_auto_conclusion,
                }
              : n,
          ),
        })
        return
      }
      await withBusy(params.node_id, async () => {
        const next = await v2MindTreeNodeUpdate({ tree_id: snap.tree.id, ...params })
        applySnapshot(next, params.node_id)
      })
    },

    reparentNode: async (nodeId, newParentId) => {
      const snap = get().snapshot
      if (!snap) return
      await withBusy(nodeId, async () => {
        const next = await v2MindTreeNodeReparent({
          tree_id: snap.tree.id,
          node_id: nodeId,
          new_parent_id: newParentId,
        })
        applySnapshot(next, nodeId)
      })
    },

    deleteNode: async (nodeId) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        const rm = new Set([nodeId])
        let changed = true
        while (changed) {
          changed = false
          for (const n of snap.nodes) {
            if (n.parent_id && rm.has(n.parent_id) && !rm.has(n.id)) {
              rm.add(n.id)
              changed = true
            }
          }
        }
        applySnapshot(
          { ...snap, nodes: snap.nodes.filter((n) => !rm.has(n.id)) },
          snap.tree.root_node_id,
        )
        return
      }
      await withBusy(nodeId, async () => {
        const next = await v2MindTreeNodeDelete(snap.tree.id, nodeId)
        applySnapshot(next, next.tree.root_node_id)
      })
    },

    dispatchNode: async (params) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        applySnapshot({
          ...snap,
          nodes: snap.nodes.map((n) =>
            n.id === params.node_id
              ? { ...n, status: 'running', dispatch_count: n.dispatch_count + 1 }
              : n,
          ),
        })
        return
      }
      await withBusy(params.node_id, async () => {
        const next = await v2MindTreeNodeDispatch({ tree_id: snap.tree.id, ...params })
        applySnapshot(next, params.node_id)
      })
    },

    continueNode: async (params) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        applySnapshot({
          ...snap,
          nodes: snap.nodes.map((n) =>
            n.id === params.node_id
              ? { ...n, status: 'running', dispatch_count: n.dispatch_count + 1 }
              : n,
          ),
        })
        return
      }
      await withBusy(params.node_id, async () => {
        const next = await v2MindTreeNodeContinue({ tree_id: snap.tree.id, ...params })
        applySnapshot(next, params.node_id)
      })
    },

    finalizeNode: async (params) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        applySnapshot({
          ...snap,
          nodes: snap.nodes.map((n) =>
            n.id === params.node_id
              ? {
                  ...n,
                  status: params.status,
                  conclusion: params.conclusion ?? n.conclusion,
                  reject_reason: params.reject_reason ?? n.reject_reason,
                }
              : n,
          ),
        })
        return
      }
      await withBusy(params.node_id, async () => {
        const next = await v2MindTreeNodeFinalize({ tree_id: snap.tree.id, ...params })
        applySnapshot(next, params.node_id)
      })
    },

    resetNode: async (nodeId) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        applySnapshot({
          ...snap,
          nodes: snap.nodes.map((n) => (n.id === nodeId ? { ...n, status: 'waiting' } : n)),
        })
        return
      }
      await withBusy(nodeId, async () => {
        const next = await v2MindTreeNodeReset(snap.tree.id, nodeId)
        applySnapshot(next, nodeId)
      })
    },

    adoptPending: async (nodeId) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        applySnapshot({
          ...snap,
          nodes: snap.nodes.map((n) =>
            n.id === nodeId && n.pending_auto_conclusion
              ? {
                  ...n,
                  conclusion: n.pending_auto_conclusion,
                  pending_auto_conclusion: null,
                  conclusion_edited_by_user: false,
                }
              : n,
          ),
        })
        return
      }
      await withBusy(nodeId, async () => {
        const next = await v2MindTreeNodeAdoptPending(snap.tree.id, nodeId)
        applySnapshot(next, nodeId)
      })
    },

    dismissPending: async (nodeId) => {
      const snap = get().snapshot
      if (!snap) return
      if (!hasElectronBridge()) {
        applySnapshot({
          ...snap,
          nodes: snap.nodes.map((n) =>
            n.id === nodeId ? { ...n, pending_auto_conclusion: null } : n,
          ),
        })
        return
      }
      await withBusy(nodeId, async () => {
        const next = await v2MindTreeNodeDismissPending(snap.tree.id, nodeId)
        applySnapshot(next, nodeId)
      })
    },

    redestillNode: async (nodeId) => {
      const snap = get().snapshot
      if (!snap || !hasElectronBridge()) return
      await withBusy(nodeId, async () => {
        const next = await v2MindTreeNodeRedestill(snap.tree.id, nodeId)
        applySnapshot(next, nodeId)
      })
    },

    mergeToMain: async (main_plan_md) => {
      const snap = get().snapshot
      if (!snap) return null
      if (!hasElectronBridge()) {
        return {
          session_id: 'sess-main-preview',
          worktree_id: 'wt-main-preview',
          project_id: snap.tree.project_id,
          markdown: `# MindTree Convergence — ${snap.tree.title}`,
        }
      }
      let result: { session_id: string; worktree_id: string; project_id: string; markdown: string } | null = null
      await withBusy(null, async () => {
        result = await v2MindTreeMergeToMain({
          tree_id: snap.tree.id,
          main_plan_md,
          send_to_session: true,
        })
        await get().openTree(snap.tree.id)
      })
      return result
    },

    promoteCampaign: async (nodeIds) => {
      const snap = get().snapshot
      if (!snap || !hasElectronBridge()) return
      await withBusy(null, async () => {
        const res = await v2MindTreePromoteCampaign(snap.tree.id, nodeIds)
        applySnapshot(res.snapshot)
      })
    },
  }
})

export function initMindTreeEventSync(): () => void {
  return eventBus.subscribe('v2.mindtree.updated', (ev) => {
    const st = useMindTreeStore.getState()
    if (st.activeTreeId === ev.tree_id) {
      void st.openTree(ev.tree_id)
    } else if (ev.reason === 'created' || ev.reason === 'forked_from_card') {
      void st.refreshList()
    }
  })
}
