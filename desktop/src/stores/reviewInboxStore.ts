import { create } from 'zustand'
import { eventBus, TOPIC_WORK_ITEM_CHANGED } from '../events/eventBus'
import {
  reviewGetPack,
  reviewList,
  verdictBatchApprove,
  verdictSubmit,
  type BatchApproveEligibleGate,
} from '../rpc'
import { useLayoutStore } from './layoutStore'
import type {
  DaemonReviewVerdict,
  DecisionGate,
  DecisionGateSummary,
  ReviewVerdict,
  WorkItem,
} from '../types/workbench'

interface ReviewInboxState {
  gates: DecisionGateSummary[]
  activeGateId: string | null
  activeGate: DecisionGate | null
  activeWorkItem: WorkItem | null
  packHtml: string | null
  existingVerdict: ReviewVerdict | null
  loadingList: boolean
  loadingPack: boolean
  submitting: boolean
  daemonUnavailable: boolean
  packUnavailableReason: string | null
  error: string | null
  batchEligible: BatchApproveEligibleGate[]
  batchSkippedCount: number
  batchApproving: boolean
  clearError: () => void
  refreshListOnly: () => Promise<void>
  refresh: () => Promise<void>
  refreshBatchPreview: () => Promise<void>
  batchApproveGreen: (gateIds?: string[]) => Promise<number>
  selectGate: (gateId: string | null) => Promise<void>
  selectRelativeGate: (delta: -1 | 1) => Promise<void>
  submitVerdict: (verdict: ReviewVerdict) => Promise<boolean>
}

function mapDaemonVerdict(v: DaemonReviewVerdict | null | undefined): ReviewVerdict | null {
  if (!v) return null
  return {
    decision: v.decision,
    selectedOptionId: v.selected_option_id ?? undefined,
    note: v.note ?? undefined,
    pinnedComments: Array.isArray(v.pinned_comments) ? v.pinned_comments : [],
    saveAsGolden: v.save_as_golden,
  }
}

function isMethodUnavailableError(err: unknown): boolean {
  const msg = err instanceof Error ? err.message : String(err)
  return (
    msg.includes('Method not found') ||
    msg.includes('-32601') ||
    msg.includes('Electron bridge is not available') ||
    msg.includes('not connected')
  )
}

export const useReviewInboxStore = create<ReviewInboxState>((set, get) => ({
  gates: [],
  activeGateId: null,
  activeGate: null,
  activeWorkItem: null,
  packHtml: null,
  existingVerdict: null,
  loadingList: false,
  loadingPack: false,
  submitting: false,
  daemonUnavailable: false,
  packUnavailableReason: null,
  error: null,
  batchEligible: [],
  batchSkippedCount: 0,
  batchApproving: false,

  clearError: () => set({ error: null }),

  refreshListOnly: async () => {
    try {
      const list = await reviewList({ pending_only: true, limit: 100 })
      const gates = Array.isArray(list)
        ? [...list].sort((a, b) => b.created_at - a.created_at)
        : []
      const prevActive = get().activeGateId
      const nextActive =
        prevActive && gates.some((g) => g.id === prevActive) ? prevActive : (gates[0]?.id ?? null)
      set({
        gates,
        activeGateId: nextActive,
        daemonUnavailable: false,
      })
    } catch (err) {
      if (isMethodUnavailableError(err)) {
        set({ gates: [], activeGateId: null, daemonUnavailable: true })
      }
    }
  },

  refresh: async () => {
    set({ loadingList: true, error: null })
    try {
      const list = await reviewList({ pending_only: true, limit: 100 })
      const gates = Array.isArray(list)
        ? [...list].sort((a, b) => b.created_at - a.created_at)
        : []
      const prevActive = get().activeGateId
      const nextActive =
        prevActive && gates.some((g) => g.id === prevActive) ? prevActive : (gates[0]?.id ?? null)

      set({
        gates,
        activeGateId: nextActive,
        loadingList: false,
        daemonUnavailable: false,
      })
      void get().refreshBatchPreview()

      if (nextActive) {
        await get().selectGate(nextActive)
      } else {
        set({
          activeGate: null,
          activeWorkItem: null,
          packHtml: null,
          existingVerdict: null,
          packUnavailableReason: null,
        })
      }
    } catch (err) {
      if (isMethodUnavailableError(err)) {
        set({
          gates: [],
          activeGateId: null,
          activeGate: null,
          activeWorkItem: null,
          packHtml: null,
          existingVerdict: null,
          loadingList: false,
          daemonUnavailable: true,
          packUnavailableReason: null,
          error: null,
        })
      } else {
        set({
          loadingList: false,
          daemonUnavailable: false,
          error: err instanceof Error ? err.message : String(err),
        })
      }
    }
  },

  selectGate: async (gateId) => {
    if (!gateId) {
      set({
        activeGateId: null,
        activeGate: null,
        activeWorkItem: null,
        packHtml: null,
        existingVerdict: null,
        packUnavailableReason: null,
        loadingPack: false,
      })
      return
    }

    set({
      activeGateId: gateId,
      activeGate: null,
      activeWorkItem: null,
      packHtml: null,
      existingVerdict: null,
      packUnavailableReason: null,
      loadingPack: true,
      error: null,
    })

    try {
      const pack = await reviewGetPack(gateId)
      if (get().activeGateId !== gateId) return
      set({
        activeGate: pack.gate ?? null,
        activeWorkItem: pack.work_item ?? null,
        packHtml: pack.html || null,
        existingVerdict: mapDaemonVerdict(pack.gate?.verdict),
        packUnavailableReason: null,
        loadingPack: false,
      })
    } catch (err) {
      if (get().activeGateId !== gateId) return
      const msg = err instanceof Error ? err.message : String(err)
      set({
        activeGate: null,
        activeWorkItem: null,
        packHtml: null,
        existingVerdict: null,
        loadingPack: false,
        packUnavailableReason: isMethodUnavailableError(err) ? null : msg,
      })
    }
  },

  refreshBatchPreview: async () => {
    try {
      const res = await verdictBatchApprove({ dry_run: true })
      set({
        batchEligible: Array.isArray(res.eligible) ? res.eligible : [],
        batchSkippedCount: Array.isArray(res.skipped) ? res.skipped.length : 0,
      })
    } catch {
      set({ batchEligible: [], batchSkippedCount: 0 })
    }
  },

  batchApproveGreen: async (gateIds) => {
    set({ batchApproving: true, error: null })
    try {
      const res = await verdictBatchApprove({ gate_ids: gateIds, dry_run: false })
      await get().refresh()
      return res.approved.length
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) })
      return 0
    } finally {
      set({ batchApproving: false })
    }
  },

  selectRelativeGate: async (delta) => {
    const { gates, activeGateId, selectGate } = get()
    if (gates.length === 0) return
    const idx = activeGateId ? gates.findIndex((g) => g.id === activeGateId) : -1
    const nextIdx =
      idx === -1 ? 0 : Math.max(0, Math.min(gates.length - 1, idx + delta))
    const target = gates[nextIdx]
    if (target && target.id !== activeGateId) {
      await selectGate(target.id)
    }
  },

  submitVerdict: async (verdict) => {
    const { gates, activeGateId } = get()
    if (!activeGateId) return false

    set({ submitting: true, error: null })
    try {
      await verdictSubmit({
        gate_id: activeGateId,
        decision: verdict.decision,
        selected_option_id: verdict.selectedOptionId,
        note: verdict.note,
        pinned_comments: verdict.pinnedComments,
        ...(verdict.lineComments && verdict.lineComments.length > 0
          ? {
              line_comments: verdict.lineComments.map((lc) => ({
                file: lc.file,
                start_line: lc.startLine,
                end_line: lc.endLine,
                ...(lc.chapter !== undefined ? { chapter: lc.chapter } : {}),
                note: lc.note,
              })),
            }
          : {}),
        save_as_golden: verdict.saveAsGolden,
      })

      const remaining =
        verdict.decision === 'skip'
          ? gates
          : gates.filter((g) => g.id !== activeGateId)
      const nextGate = remaining[0] ?? null
      set({
        gates: remaining,
        activeGateId: nextGate?.id ?? null,
        submitting: false,
      })
      void get().refreshBatchPreview()
      if (nextGate) {
        await get().selectGate(nextGate.id)
      } else {
        set({
          activeGate: null,
          activeWorkItem: null,
          packHtml: null,
          existingVerdict: null,
          packUnavailableReason: null,
        })
      }
      return true
    } catch (err) {
      set({
        submitting: false,
        error: err instanceof Error ? err.message : String(err),
      })
      return false
    }
  },
}))

export function initReviewInboxSync(): () => void {
  const syncAppropriate = () => {
    const { activeWorkspace, triageTab } = useLayoutStore.getState()
    if (activeWorkspace === 'triage' && triageTab === 'gates') {
      void useReviewInboxStore.getState().refresh()
    } else {
      void useReviewInboxStore.getState().refreshListOnly()
    }
  }
  const unsubWorkItem = eventBus.subscribe(TOPIC_WORK_ITEM_CHANGED, syncAppropriate)
  const unsubBridge = eventBus.subscribe('bridge.status', (ev) => {
    if (ev.state === 'connected') syncAppropriate()
  })
  return () => {
    unsubWorkItem()
    unsubBridge()
  }
}
