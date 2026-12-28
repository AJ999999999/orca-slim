import { BookOpen, Bot, Home, Layers, Mail, Moon, Settings, Sun } from 'lucide-react'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useReviewInboxStore } from '../../stores/reviewInboxStore'
import { useSchedulerStore } from '../../stores/schedulerStore'
import { useV2Store } from '../../stores/v2Store'
import type { WorkspaceMode } from '../../types/workbench'
import {
  loadMemoryWorkspace,
  loadSettingsModal,
  prefetchChunk,
} from './lazyChunks'
import {
  SanguoBuildIcon,
  SanguoFleetIcon,
  SanguoMemoryIcon,
  SanguoTriageIcon,
} from './SanguoArt'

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
  const v2InboxCount = useV2Store(
    (s) => s.cards.filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox').length,
  )
  const activeBotsCount = useAmbientStore((s) => s.activeBotsCount)
  const readyBotGatesCount = useAmbientStore((s) => s.readyBotGatesCount)
  const watchdogStatus = useAmbientStore((s) => s.watchdogStatus)
  const unreadBriefingsCount = useAmbientStore((s) => s.unreadBriefingsCount)

  const triageAttentionCount = pendingGatesCount + pendingOutboxCount + reviewWip + v2InboxCount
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
    sanguoIcon: typeof SanguoBuildIcon
    shortcut: string
    icon: typeof Layers
    badge?: number
    dotTone?: 'active' | 'warn' | 'alert' | null
    onHover?: () => void
  }> = [
    {
      id: 'home',
      label: 'Home',
      sanguoLabel: '中军 · Home',
      sanguoIcon: SanguoBuildIcon,
      shortcut: `${modKey}1`,
      icon: Home,
    },
    {
      id: 'mailbox',
      label: 'Mailbox',
      sanguoLabel: '驿站 · Mailbox',
      sanguoIcon: SanguoTriageIcon,
      shortcut: `${modKey}2`,
      icon: Mail,
      badge: triageAttentionCount > 0 ? triageAttentionCount : undefined,
    },
    {
      id: 'bots',
      label: 'Bots',
      sanguoLabel: '将台 · Bots',
      sanguoIcon: SanguoFleetIcon,
      shortcut: `${modKey}3`,
      icon: Bot,
      dotTone: fleetActive ? 'active' : null,
    },
    {
      id: 'build',
      label: 'Live',
      sanguoLabel: '营盘 · Live',
      sanguoIcon: SanguoBuildIcon,
      shortcut: `${modKey}4`,
      icon: Layers,
    },
    {
      id: 'memory',
      label: 'Memory',
      sanguoLabel: '兵书 · Memory',
      sanguoIcon: SanguoMemoryIcon,
      shortcut: `${modKey}5`,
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
          const Icon = isSanguo ? item.sanguoIcon : item.icon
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
              <Icon size={isSanguo ? 18 : 17} strokeWidth={active ? 2 : 1.75} />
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
