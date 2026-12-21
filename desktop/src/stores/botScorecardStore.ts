import { create } from 'zustand'
import { eventBus, TOPIC_WORK_ITEM_CHANGED } from '../events/eventBus'
import { appList, botList, botMetrics, campaignList, evalReport, evalRun } from '../rpc'
import { useLayoutStore } from './layoutStore'
import type {
  AppCard,
  BotMetrics,
  BotSummary,
  CampaignSummary,
  GoldenEvalCase,
  GoldenEvalSummary,
} from '../types/workbench'

interface BotScorecardState {
  bots: BotSummary[]
  metrics: BotMetrics[]
  apps: AppCard[]
  campaigns: CampaignSummary[]
  evalSummary: GoldenEvalSummary | null
  evalCases: GoldenEvalCase[]
  loading: boolean
  runningEval: boolean
  daemonUnavailable: boolean
  error: string | null
  clearError: () => void
  refresh: () => Promise<void>
  runGoldenEval: () => Promise<void>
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

export const useBotScorecardStore = create<BotScorecardState>((set, get) => ({
  bots: [],
  metrics: [],
  apps: [],
  campaigns: [],
  evalSummary: null,
  evalCases: [],
  loading: false,
  runningEval: false,
  daemonUnavailable: false,
  error: null,

  clearError: () => set({ error: null }),

  refresh: async () => {
    set({ loading: true, error: null })
    try {
      const [bots, metrics, apps, campaigns, evalRes] = await Promise.all([
        botList(),
        botMetrics(),
        appList(),
        campaignList(),
        evalReport().catch(() => null),
      ])
      set({
        bots: Array.isArray(bots) ? bots : [],
        metrics: Array.isArray(metrics) ? metrics : [],
        apps: Array.isArray(apps) ? apps : [],
        campaigns: Array.isArray(campaigns) ? campaigns : [],
        evalSummary: evalRes?.summary ?? null,
        evalCases: Array.isArray(evalRes?.cases) ? evalRes.cases : [],
        loading: false,
        daemonUnavailable: false,
      })
    } catch (err) {
      if (isMethodUnavailableError(err)) {
        set({
          bots: [],
          metrics: [],
          apps: [],
          campaigns: [],
          evalSummary: null,
          evalCases: [],
          loading: false,
          daemonUnavailable: true,
          error: null,
        })
      } else {
        set({
          loading: false,
          daemonUnavailable: false,
          error: err instanceof Error ? err.message : String(err),
        })
      }
    }
  },

  runGoldenEval: async () => {
    set({ runningEval: true, error: null })
    try {
      const res = await evalRun()
      set({
        evalSummary: res?.summary ?? null,
        evalCases: Array.isArray(res?.cases) ? res.cases : [],
        runningEval: false,
      })
      await get().refresh()
    } catch (err) {
      set({
        runningEval: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
  },
}))

export function initBotScorecardSync(): () => void {
  const refreshIfVisible = () => {
    if (useLayoutStore.getState().activeWorkspace === 'fleet') {
      void useBotScorecardStore.getState().refresh()
    }
  }
  const unsubWorkItem = eventBus.subscribe(TOPIC_WORK_ITEM_CHANGED, refreshIfVisible)
  const unsubBridge = eventBus.subscribe('bridge.status', (ev) => {
    if (ev.state === 'connected') refreshIfVisible()
  })
  return () => {
    unsubWorkItem()
    unsubBridge()
  }
}
