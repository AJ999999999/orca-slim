import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import type { BridgeStatusState } from '../rpc'
import type { RightPaneTab, SettingsTab } from '../types/workbench'

const STORAGE_KEY = 'orca.workbench.layout.v1'

export type ThemeMode = 'dark' | 'light'

interface PersistedLayout {
  sidebarOpen: boolean
  rightPaneOpen: boolean
  bottomPaneOpen: boolean
  rightPaneTab: RightPaneTab
  inboxExpanded: boolean
  theme: ThemeMode
}

export function applyThemeClass(theme: ThemeMode): void {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  root.classList.remove('dark', 'light')
  root.classList.add(theme)
}

function loadPersistedLayout(): PersistedLayout {
  const defaults: PersistedLayout = {
    sidebarOpen: true,
    rightPaneOpen: false,
    bottomPaneOpen: false,
    rightPaneTab: 'diff',
    inboxExpanded: false,
    theme: 'dark',
  }
  if (typeof window === 'undefined') return defaults
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY)
    if (!raw) return defaults
    const parsed = JSON.parse(raw) as Partial<PersistedLayout>
    return {
      sidebarOpen: typeof parsed.sidebarOpen === 'boolean' ? parsed.sidebarOpen : defaults.sidebarOpen,
      rightPaneOpen: typeof parsed.rightPaneOpen === 'boolean' ? parsed.rightPaneOpen : defaults.rightPaneOpen,
      bottomPaneOpen: typeof parsed.bottomPaneOpen === 'boolean' ? parsed.bottomPaneOpen : defaults.bottomPaneOpen,
      rightPaneTab:
        parsed.rightPaneTab === 'vault' ||
        parsed.rightPaneTab === 'diff' ||
        parsed.rightPaneTab === 'editor' ||
        parsed.rightPaneTab === 'inbox' ||
        parsed.rightPaneTab === 'scorecard' ||
        parsed.rightPaneTab === 'review' ||
        parsed.rightPaneTab === 'outbox' ||
        parsed.rightPaneTab === 'memory'
          ? parsed.rightPaneTab
          : defaults.rightPaneTab,
      inboxExpanded: typeof parsed.inboxExpanded === 'boolean' ? parsed.inboxExpanded : defaults.inboxExpanded,
      theme: parsed.theme === 'light' || parsed.theme === 'dark' ? parsed.theme : defaults.theme,
    }
  } catch {
    return defaults
  }
}

function savePersistedLayout(next: PersistedLayout): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next))
  } catch {
    // Ignore quota / storage errors.
  }
}

interface LayoutState extends PersistedLayout {
  activeBotChatId: string | null
  commandPaletteOpen: boolean
  settingsOpen: boolean
  settingsTab: SettingsTab
  bridgeStatus: BridgeStatusState
  openBotChat: (chatId: string) => void
  closeBotChat: () => void
  setSidebarOpen: (open: boolean) => void
  toggleSidebar: () => void
  setRightPaneOpen: (open: boolean) => void
  toggleRightPane: (tab?: RightPaneTab) => void
  setRightPaneTab: (tab: RightPaneTab) => void
  setInboxExpanded: (expanded: boolean) => void
  toggleInboxExpanded: () => void
  setBottomPaneOpen: (open: boolean) => void
  toggleBottomPane: () => void
  setCommandPaletteOpen: (open: boolean) => void
  toggleCommandPalette: () => void
  openSettings: (tab?: SettingsTab) => void
  setSettingsOpen: (open: boolean) => void
  setSettingsTab: (tab: SettingsTab) => void
  setBridgeStatus: (status: BridgeStatusState) => void
  setTheme: (theme: ThemeMode) => void
  toggleTheme: () => void
}

const initial = loadPersistedLayout()
applyThemeClass(initial.theme)

function persistFromState(s: LayoutState): void {
  savePersistedLayout({
    sidebarOpen: s.sidebarOpen,
    rightPaneOpen: s.rightPaneOpen,
    bottomPaneOpen: s.bottomPaneOpen,
    rightPaneTab: s.rightPaneTab,
    inboxExpanded: s.inboxExpanded,
    theme: s.theme,
  })
}

export const useLayoutStore = create<LayoutState>((set, get) => ({
  ...initial,
  activeBotChatId: null,
  commandPaletteOpen: false,
  settingsOpen: false,
  settingsTab: 'project',
  bridgeStatus: eventBus.getBridgeStatus(),

  openBotChat: (chatId) => set({ activeBotChatId: chatId, inboxExpanded: false }),
  closeBotChat: () => set({ activeBotChatId: null }),

  setSidebarOpen: (open) => {
    set({ sidebarOpen: open })
    persistFromState(get())
  },

  toggleSidebar: () => {
    set((s) => ({ sidebarOpen: !s.sidebarOpen }))
    persistFromState(get())
  },

  setRightPaneOpen: (open) => {
    set({ rightPaneOpen: open })
    persistFromState(get())
  },

  toggleRightPane: (tab) => {
    const state = get()
    if (tab) {
      if (state.rightPaneOpen && state.rightPaneTab === tab) {
        set({ rightPaneOpen: false })
      } else {
        set({ rightPaneOpen: true, rightPaneTab: tab })
      }
    } else {
      set({ rightPaneOpen: !state.rightPaneOpen })
    }
    persistFromState(get())
  },

  setRightPaneTab: (tab) => {
    set({ rightPaneTab: tab, rightPaneOpen: true })
    persistFromState(get())
  },

  setInboxExpanded: (expanded) => {
    set({ inboxExpanded: expanded })
    persistFromState(get())
  },

  toggleInboxExpanded: () => {
    set((s) => ({ inboxExpanded: !s.inboxExpanded }))
    persistFromState(get())
  },

  setBottomPaneOpen: (open) => {
    set({ bottomPaneOpen: open })
    persistFromState(get())
  },

  toggleBottomPane: () => {
    set((s) => ({ bottomPaneOpen: !s.bottomPaneOpen }))
    persistFromState(get())
  },

  setCommandPaletteOpen: (open) => set({ commandPaletteOpen: open }),
  toggleCommandPalette: () => set((s) => ({ commandPaletteOpen: !s.commandPaletteOpen })),

  openSettings: (tab) =>
    set((s) => ({
      settingsOpen: true,
      settingsTab: tab ?? s.settingsTab,
    })),

  setSettingsOpen: (open) => set({ settingsOpen: open }),
  setSettingsTab: (tab) => set({ settingsTab: tab }),
  setBridgeStatus: (bridgeStatus) => set({ bridgeStatus }),
  setTheme: (theme) => {
    applyThemeClass(theme)
    set({ theme })
    persistFromState(get())
  },
  toggleTheme: () => {
    const next: ThemeMode = get().theme === 'dark' ? 'light' : 'dark'
    applyThemeClass(next)
    set({ theme: next })
    persistFromState(get())
  },
}))

export function initLayoutBridgeSync(): () => void {
  return eventBus.subscribe('bridge.status', (ev) => {
    useLayoutStore.getState().setBridgeStatus(ev.state)
  })
}
