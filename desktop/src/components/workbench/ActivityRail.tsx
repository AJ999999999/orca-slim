import { BookOpen, Bot, Inbox, Layers, Moon, Settings, Sun } from 'lucide-react'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useReviewInboxStore } from '../../stores/reviewInboxStore'
import { useSchedulerStore } from '../../stores/schedulerStore'
import type { WorkspaceMode } from '../../types/workbench'
import {
  loadFleetWorkspace,
  loadMemoryWorkspace,
  loadSettingsModal,
  loadTriageWorkspace,
  prefetchChunk,
} from './lazyChunks'
import { SANGUO_ASSETS } from './sanguoAssets'

const isMac = typeof navigator !== 'undefined' && navigator.userAgent.includes('Mac')
const modKey = isMac ? '⌘' : 'Ctrl+'

export function ActivityRail() {
  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const theme = useLayoutStore((s) => s.theme)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const toggleTheme = useLayoutStore((s) => s.toggleTheme)
  const openSettings = useLayoutStore((s) => s.openSettings)

  const pendingGatesCount = useReviewInboxStore((s) => s.gates.length)
  const reviewWip = useSchedulerStore(
    (s) => s.liveState?.review_wip ?? s.blockingPrompts.length + s.deliverables.length,
  )
  const pendingOutboxCount = useAmbientStore((s) => s.pendingOutboxCount)
  const activeBotsCount = useAmbientStore((s) => s.activeBotsCount)
  const readyBotGatesCount = useAmbientStore((s) => s.readyBotGatesCount)
  const watchdogStatus = useAmbientStore((s) => s.watchdogStatus)
  const unreadBriefingsCount = useAmbientStore((s) => s.unreadBriefingsCount)

  const triageAttentionCount = pendingGatesCount + pendingOutboxCount + reviewWip
  const fleetActive = activeBotsCount > 0 || readyBotGatesCount > 0
  const memoryAlert =
    watchdogStatus === 'alert'
      ? 'alert'
      : watchdogStatus === 'warn' || unreadBriefingsCount > 0
        ? 'warn'
        : null

  const items: Array<{
    id: WorkspaceMode
    label: string
    sanguoLabel: string
    sanguoIcon: string
    shortcut: string
    icon: typeof Layers
    badge?: number
    dotTone?: 'active' | 'warn' | 'alert' | null
    onHover?: () => void
  }> = [
    {
      id: 'build',
      label: 'Build',
      sanguoLabel: '营盘 · Build',
      sanguoIcon: SANGUO_ASSETS.build,
      shortcut: `${modKey}1`,
      icon: Layers,
    },
    {
      id: 'triage',
      label: 'Triage',
      sanguoLabel: '虎符 · Triage',
      sanguoIcon: SANGUO_ASSETS.triage,
      shortcut: `${modKey}2`,
      icon: Inbox,
      badge: triageAttentionCount > 0 ? triageAttentionCount : undefined,
      onHover: () => prefetchChunk('triage', loadTriageWorkspace),
    },
    {
      id: 'fleet',
      label: 'Fleet',
      sanguoLabel: '将台 · Fleet',
      sanguoIcon: SANGUO_ASSETS.fleet,
      shortcut: `${modKey}3`,
      icon: Bot,
      dotTone: fleetActive ? 'active' : null,
      onHover: () => prefetchChunk('fleet', loadFleetWorkspace),
    },
    {
      id: 'memory',
      label: 'Memory',
      sanguoLabel: '兵书 · Memory',
      sanguoIcon: SANGUO_ASSETS.memory,
      shortcut: `${modKey}4`,
      icon: BookOpen,
      dotTone: memoryAlert,
      onHover: () => prefetchChunk('memory', loadMemoryWorkspace),
    },
  ]

  const isSanguo = theme === 'sanguo'

  return (
    <nav className="wb-rail" aria-label="Workspaces" data-testid="workbench-rail">
      <div className="wb-rail-group">
        {items.map((item) => {
          const Icon = item.icon
          const active = activeWorkspace === item.id
          const displayLabel = isSanguo ? item.sanguoLabel : item.label
          return (
            <button
              key={item.id}
              type="button"
              className={`wb-rail-btn ${active ? 'active' : ''}`}
              aria-current={active ? 'page' : undefined}
              aria-label={`${displayLabel} (${item.shortcut})`}
              title={`${displayLabel} (${item.shortcut})`}
              data-testid={`rail-${item.id}`}
              onMouseEnter={item.onHover}
              onClick={() => setActiveWorkspace(item.id)}
            >
              {isSanguo ? (
                <img src={item.sanguoIcon} alt="" className="sanguo-rail-emblem" />
              ) : (
                <Icon size={17} strokeWidth={active ? 2 : 1.75} />
              )}
              {item.badge !== undefined && (
                <span className="wb-rail-badge mono" aria-label={`${item.badge} pending`}>
                  {item.badge > 99 ? '99+' : item.badge}
                </span>
              )}
              {item.badge === undefined && item.dotTone && (
                <span className={`wb-rail-dot tone-${item.dotTone}`} aria-hidden="true" />
              )}
            </button>
          )
        })}
      </div>

      <div className="wb-rail-group wb-rail-bottom">
        <button
          type="button"
          className="wb-rail-btn"
          onClick={toggleTheme}
          title={theme === 'light' ? 'Switch to dark theme' : 'Switch to light theme'}
          aria-label={theme === 'light' ? 'Switch to dark theme' : 'Switch to light theme'}
        >
          {theme === 'light' ? <Moon size={16} /> : <Sun size={16} />}
        </button>
        <button
          type="button"
          className="wb-rail-btn"
          onMouseEnter={() => prefetchChunk('settings', loadSettingsModal)}
          onClick={() => openSettings()}
          title={`Workspace Settings (${modKey},)`}
          aria-label="Open workspace settings"
        >
          <Settings size={16} />
        </button>
      </div>
    </nav>
  )
}
