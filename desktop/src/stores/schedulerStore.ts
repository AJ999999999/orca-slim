import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import {
  daemonRpc,
  type PendingPromptRecord,
  type ReviewQueueResponse,
  type ReviewQueueTask,
  type SchedulerMetricsResponse,
  type SchedulerStateNotification,
} from '../rpc'

interface SchedulerStoreState {
  liveState: SchedulerStateNotification | null
  blockingPrompts: PendingPromptRecord[]
  deliverables: ReviewQueueTask[]
  metrics: SchedulerMetricsResponse | null
  loading: boolean
  error: string | null
  refreshQueue: () => Promise<void>
  refreshMetrics: (windowMinutes?: number) => Promise<void>
  startReview: (taskId: string) => Promise<void>
  resolveReview: (taskId: string, outcome: 'approved' | 'rework' | 'cancelled') => Promise<void>
}

export const useSchedulerStore = create<SchedulerStoreState>((set, get) => ({
  liveState: null,
  blockingPrompts: [],
  deliverables: [],
  metrics: null,
  loading: false,
  error: null,

  refreshQueue: async () => {
    set({ loading: true, error: null })
    try {
      const res = await daemonRpc<ReviewQueueResponse>('review.queue')
      set({
        blockingPrompts: res.blocking_prompts,
        deliverables: res.deliverables,
        loading: false,
      })
    } catch (err) {
      set({
        loading: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },

  refreshMetrics: async (windowMinutes = 60) => {
    try {
      const metrics = await daemonRpc<SchedulerMetricsResponse>('scheduler.metrics', {
        window_minutes: windowMinutes,
      })
      set({
        metrics,
        liveState: {
          active_agents: metrics.counts.active_agents,
          review_wip: metrics.review_wip,
          queued_count: metrics.counts.queued,
          pending_bg_jobs: metrics.counts.pending_bg_jobs,
          paused_reason: metrics.paused_reason,
          estimated_rho: metrics.rho,
          timestamp: Date.now(),
        },
      })
    } catch {
      // Daemon may be temporarily disconnected.
    }
  },

  startReview: async (taskId: string) => {
    await daemonRpc('review.start', { task_id: taskId })
    await Promise.all([get().refreshQueue(), get().refreshMetrics()])
  },

  resolveReview: async (taskId: string, outcome: 'approved' | 'rework' | 'cancelled') => {
    await daemonRpc('review.resolve', { task_id: taskId, outcome })
    await Promise.all([get().refreshQueue(), get().refreshMetrics()])
  },
}))

export function initSchedulerEventSync(): () => void {
  const stopScheduler = eventBus.subscribe('scheduler.state', (state) => {
    useSchedulerStore.setState({ liveState: state })
    void useSchedulerStore.getState().refreshQueue()
  })
  const stopPrompt = eventBus.subscribe('acp.prompt_request', () => {
    void useSchedulerStore.getState().refreshQueue()
  })
  return () => {
    stopScheduler()
    stopPrompt()
  }
}
