import { create } from 'zustand'
import { eventBus, TOPIC_WORK_ITEM_CHANGED } from '../events/eventBus'
import { botList, briefingList, outboxList, watchdogListRuns } from '../rpc'
import type { WatchdogRunRecord } from '../types/workbench'

interface AmbientState {
  pendingOutboxCount: number
  unreadBriefingsCount: number
  watchdogStatus: WatchdogRunRecord['overall_status'] | null
  activeBotsCount: number
  readyBotGatesCount: number
  lastRefreshedAt: number | null
  refreshLightCounts: () => Promise<void>
}

export const useAmbientStore = create<AmbientState>((set) => ({
  pendingOutboxCount: 0,
  unreadBriefingsCount: 0,
  watchdogStatus: null,
  activeBotsCount: 0,
  readyBotGatesCount: 0,
  lastRefreshedAt: null,

  refreshLightCounts: async () => {
    const [outboxRes, briefingRes, watchdogRes, botsRes] = await Promise.all([
      outboxList({ status: 'pending', limit: 50 }).catch(() => null),
      briefingList(5).catch(() => null),
      watchdogListRuns(1).catch(() => null),
      botList().catch(() => null),
    ])

    set((prev) => ({
      pendingOutboxCount: Array.isArray(outboxRes) ? outboxRes.length : prev.pendingOutboxCount,
      unreadBriefingsCount: Array.isArray(briefingRes)
        ? briefingRes.filter((b) => b.status !== 'quiet' && !b.acknowledged_at).length
        : prev.unreadBriefingsCount,
      watchdogStatus:
        Array.isArray(watchdogRes) && watchdogRes.length > 0
          ? watchdogRes[0].overall_status
          : prev.watchdogStatus,
      activeBotsCount: Array.isArray(botsRes)
        ? botsRes.filter((b) => b.active_items > 0).length
        : prev.activeBotsCount,
      readyBotGatesCount: Array.isArray(botsRes)
        ? botsRes.reduce((sum, b) => sum + (b.review_ready_count || 0), 0)
        : prev.readyBotGatesCount,
      lastRefreshedAt: Date.now(),
    }))
  },
}))

export function initAmbientSync(): () => void {
  const unsubWork = eventBus.subscribe(TOPIC_WORK_ITEM_CHANGED, () => {
    void useAmbientStore.getState().refreshLightCounts()
  })
  const unsubBridge = eventBus.subscribe('bridge.status', (ev) => {
    if (ev.state === 'connected') {
      void useAmbientStore.getState().refreshLightCounts()
    }
  })
  return () => {
    unsubWork()
    unsubBridge()
  }
}
