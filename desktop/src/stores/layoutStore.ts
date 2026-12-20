import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import type { BridgeStatusState } from '../rpc'
import type { RightPaneTab, SettingsTab } from '../types/workbench'

const STORAGE_KEY = 'orca.workbench.layout.v1'

interface PersistedLayout {
  sidebarOpen: boolean
  rightPaneOpen: boolean
  bottomPaneOpen: boolean
  rightPaneTab: RightPaneTab
}

function loadPersistedLayout(): PersistedLayout {
  const defaults: PersistedLayout = {
    sidebarOpen: true,
    rightPaneOpen: false,
    bottomPaneOpen: false,
    rightPaneTab: 'diff',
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
        parsed.rightPaneTab === 'vault' || parsed.rightPaneTab === 'diff' || parsed.rightPaneTab === 'review'
          ? parsed.rightPaneTab
          : defaults.rightPaneTab,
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
  commandPaletteOpen: boolean
  settingsOpen: boolean
  settingsTab: SettingsTab
  bridgeStatus: BridgeStatusState
  setSidebarOpen: (open: boolean) => void
  toggleSidebar: () => void
  setRightPaneOpen: (open: boolean) => void
  toggleRightPane: (tab?: RightPaneTab) => void
  setRightPaneTab: (tab: RightPaneTab) => void
  setBottomPaneOpen: (open: boolean) => void
  toggleBottomPane: () => void
  setCommandPaletteOpen: (open: boolean) => void
  toggleCommandPalette: () => void
  openSettings: (tab?: SettingsTab) => void
  setSettingsOpen: (open: boolean) => void
  setSettingsTab: (tab: SettingsTab) => void
  setBridgeStatus: (status: BridgeStatusState) => void
}

const initial = loadPersistedLayout()

function persistFromState(s: LayoutState): void {
  savePersistedLayout({
    sidebarOpen: s.sidebarOpen,
    rightPaneOpen: s.rightPaneOpen,
    bottomPaneOpen: s.bottomPaneOpen,
    rightPaneTab: s.rightPaneTab,
  })
}

export const useLayoutStore = create<LayoutState>((set, get) => ({
  ...initial,
  commandPaletteOpen: false,
  settingsOpen: false,
  settingsTab: 'project',
  bridgeStatus: eventBus.getBridgeStatus(),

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
}))

export function initLayoutBridgeSync(): () => void {
  return eventBus.subscribe('bridge.status', (ev) => {
    useLayoutStore.getState().setBridgeStatus(ev.state)
  })
}
