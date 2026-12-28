import { create } from 'zustand'
import { eventBus } from '../events/eventBus'
import type { BridgeStatusState } from '../rpc'
import type {
  BuildInspectorTab,
  FleetOverviewTab,
  MemoryTab,
  RightPaneTab,
  SettingsTab,
  TriageTab,
  WorkspaceMode,
} from '../types/workbench'

export const STORAGE_KEY_V2 = 'orca.workbench.layout.v2'
export const STORAGE_KEY_V1 = 'orca.workbench.layout.v1'

export type ThemeMode = 'dark' | 'light' | 'sanguo'
export type WorktreeDialogMode = 'none' | 'worktree' | 'task_folder'

export interface ConfirmDialogRequest {
  title: string
  description: string
  confirmLabel?: string
  cancelLabel?: string
  destructive?: boolean
  onConfirm: () => void | Promise<void>
}

export interface PersistedLayoutV2 {
  activeWorkspace: WorkspaceMode
  triageTab: TriageTab
  memoryTab: MemoryTab
  fleetOverviewTab: FleetOverviewTab
  sidebarOpen: boolean
  buildInspectorOpen: boolean
  buildInspectorTab: BuildInspectorTab
  terminalDockOpen: boolean
  terminalDockMaximized: boolean
  theme: ThemeMode
}

export const DEFAULT_LAYOUT_V2: PersistedLayoutV2 = {
  activeWorkspace: 'home',
  triageTab: 'gates',
  memoryTab: 'rules',
  fleetOverviewTab: 'bots',
  sidebarOpen: true,
  buildInspectorOpen: false,
  buildInspectorTab: 'diff',
  terminalDockOpen: false,
  terminalDockMaximized: false,
  theme: 'dark',
}

function isWorkspaceMode(v: unknown): v is WorkspaceMode {
  return (
    v === 'home' ||
    v === 'mailbox' ||
    v === 'bots' ||
    v === 'build' ||
    v === 'triage' ||
    v === 'fleet' ||
    v === 'memory'
  )
}

function isTriageTab(v: unknown): v is TriageTab {
  return v === 'gates' || v === 'outbox' || v === 'queue'
}

function isMemoryTab(v: unknown): v is MemoryTab {
  return v === 'rules' || v === 'skills' || v === 'vault' || v === 'briefings' || v === 'health'
}

function isFleetOverviewTab(v: unknown): v is FleetOverviewTab {
  return v === 'bots' || v === 'apps' || v === 'campaigns'
}

function isBuildInspectorTab(v: unknown): v is BuildInspectorTab {
  return v === 'diff' || v === 'editor' || v === 'war-room'
}

function isThemeMode(v: unknown): v is ThemeMode {
  return v === 'dark' || v === 'light' || v === 'sanguo'
}

export function migrateLayoutV1ToV2(v1: Record<string, unknown>): PersistedLayoutV2 {
  const next: PersistedLayoutV2 = {
    ...DEFAULT_LAYOUT_V2,
    sidebarOpen: typeof v1.sidebarOpen === 'boolean' ? v1.sidebarOpen : DEFAULT_LAYOUT_V2.sidebarOpen,
    terminalDockOpen: typeof v1.bottomPaneOpen === 'boolean' ? v1.bottomPaneOpen : false,
    theme: isThemeMode(v1.theme) ? v1.theme : DEFAULT_LAYOUT_V2.theme,
  }

  const rightOpen = v1.rightPaneOpen === true
  const rightTab = v1.rightPaneTab
  const inboxExpanded = v1.inboxExpanded === true

  if (inboxExpanded) {
    next.activeWorkspace = 'triage'
    next.triageTab = 'gates'
    return next
  }

  if (rightOpen) {
    if (rightTab === 'diff' || rightTab === 'editor') {
      next.activeWorkspace = 'build'
      next.buildInspectorOpen = true
      next.buildInspectorTab = rightTab
    } else if (rightTab === 'inbox') {
      next.activeWorkspace = 'triage'
      next.triageTab = 'gates'
    } else if (rightTab === 'outbox') {
      next.activeWorkspace = 'triage'
      next.triageTab = 'outbox'
    } else if (rightTab === 'review') {
      next.activeWorkspace = 'triage'
      next.triageTab = 'queue'
    } else if (rightTab === 'scorecard') {
      next.activeWorkspace = 'fleet'
      next.fleetOverviewTab = 'bots'
    } else if (rightTab === 'memory') {
      next.activeWorkspace = 'memory'
      next.memoryTab = 'rules'
    } else if (rightTab === 'vault') {
      next.activeWorkspace = 'memory'
      next.memoryTab = 'vault'
    }
  } else if (rightTab === 'diff' || rightTab === 'editor') {
    next.buildInspectorTab = rightTab
  }

  return next
}

export function parsePersistedLayoutV2(raw: unknown): PersistedLayoutV2 {
  if (!raw || typeof raw !== 'object') return DEFAULT_LAYOUT_V2
  const p = raw as Record<string, unknown>
  return {
    activeWorkspace: isWorkspaceMode(p.activeWorkspace) ? p.activeWorkspace : DEFAULT_LAYOUT_V2.activeWorkspace,
    triageTab: isTriageTab(p.triageTab) ? p.triageTab : DEFAULT_LAYOUT_V2.triageTab,
    memoryTab: isMemoryTab(p.memoryTab) ? p.memoryTab : DEFAULT_LAYOUT_V2.memoryTab,
    fleetOverviewTab: isFleetOverviewTab(p.fleetOverviewTab) ? p.fleetOverviewTab : DEFAULT_LAYOUT_V2.fleetOverviewTab,
    sidebarOpen: typeof p.sidebarOpen === 'boolean' ? p.sidebarOpen : DEFAULT_LAYOUT_V2.sidebarOpen,
    buildInspectorOpen: typeof p.buildInspectorOpen === 'boolean' ? p.buildInspectorOpen : DEFAULT_LAYOUT_V2.buildInspectorOpen,
    buildInspectorTab: isBuildInspectorTab(p.buildInspectorTab) ? p.buildInspectorTab : DEFAULT_LAYOUT_V2.buildInspectorTab,
    terminalDockOpen: typeof p.terminalDockOpen === 'boolean' ? p.terminalDockOpen : DEFAULT_LAYOUT_V2.terminalDockOpen,
    terminalDockMaximized: typeof p.terminalDockMaximized === 'boolean' ? p.terminalDockMaximized : false,
    theme: isThemeMode(p.theme) ? p.theme : DEFAULT_LAYOUT_V2.theme,
  }
}

export function applyThemeClass(theme: ThemeMode): void {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  root.classList.remove('dark', 'light', 'sanguo')
  root.classList.add(theme)
  root.style.colorScheme = theme === 'light' ? 'light' : 'dark'
}

function loadPersistedLayout(): PersistedLayoutV2 {
  if (typeof window === 'undefined') return DEFAULT_LAYOUT_V2
  try {
    const rawV2 = window.localStorage.getItem(STORAGE_KEY_V2)
    if (rawV2) {
      return parsePersistedLayoutV2(JSON.parse(rawV2))
    }
    const rawV1 = window.localStorage.getItem(STORAGE_KEY_V1)
    if (rawV1) {
      const migrated = migrateLayoutV1ToV2(JSON.parse(rawV1) as Record<string, unknown>)
      savePersistedLayout(migrated)
      return migrated
    }
    return DEFAULT_LAYOUT_V2
  } catch {
    return DEFAULT_LAYOUT_V2
  }
}

function savePersistedLayout(next: PersistedLayoutV2): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(STORAGE_KEY_V2, JSON.stringify(next))
  } catch {
    // Ignore storage quota errors.
  }
}

interface LayoutState extends PersistedLayoutV2 {
  fleetSelection: string
  activeBotChatId: string | null
  commandPaletteOpen: boolean
  sessionsModalOpen: boolean
  settingsOpen: boolean
  settingsTab: SettingsTab
  worktreeDialogMode: WorktreeDialogMode
  confirmDialog: ConfirmDialogRequest | null
  bridgeStatus: BridgeStatusState

  // Derived compatibility aliases for legacy callers
  rightPaneOpen: boolean
  rightPaneTab: RightPaneTab
  bottomPaneOpen: boolean
  inboxExpanded: boolean

  // Workspace navigation
  setActiveWorkspace: (workspace: WorkspaceMode) => void
  openTriage: (tab?: TriageTab) => void
  setTriageTab: (tab: TriageTab) => void
  openFleet: (selection?: string, overviewTab?: FleetOverviewTab) => void
  setFleetSelection: (selection: string) => void
  setFleetOverviewTab: (tab: FleetOverviewTab) => void
  openMemory: (tab?: MemoryTab) => void
  setMemoryTab: (tab: MemoryTab) => void

  // Bot chat navigation (routed harmoniously into Fleet workspace)
  openBotChat: (chatId: string) => void
  closeBotChat: () => void

  // Build chrome controls
  setSidebarOpen: (open: boolean) => void
  toggleSidebar: () => void
  setBuildInspectorOpen: (open: boolean) => void
  toggleBuildInspector: (tab?: BuildInspectorTab) => void
  openBuildInspector: (tab: BuildInspectorTab) => void
  setTerminalDockOpen: (open: boolean) => void
  toggleTerminalDock: () => void
  setTerminalDockMaximized: (maximized: boolean) => void
  toggleTerminalDockMaximized: () => void

  // Legacy compatibility actions mapped to layered model
  setRightPaneOpen: (open: boolean) => void
  toggleRightPane: (tab?: RightPaneTab) => void
  setRightPaneTab: (tab: RightPaneTab) => void
  setInboxExpanded: (expanded: boolean) => void
  toggleInboxExpanded: () => void
  setBottomPaneOpen: (open: boolean) => void
  toggleBottomPane: () => void

  // Overlays & modals
  setCommandPaletteOpen: (open: boolean) => void
  toggleCommandPalette: () => void
  setSessionsModalOpen: (open: boolean) => void
  toggleSessionsModal: () => void
  openSettings: (tab?: SettingsTab) => void
  setSettingsOpen: (open: boolean) => void
  setSettingsTab: (tab: SettingsTab) => void
  setWorktreeDialogMode: (mode: WorktreeDialogMode) => void
  requestConfirm: (req: ConfirmDialogRequest) => void
  closeConfirm: () => void
  setBridgeStatus: (status: BridgeStatusState) => void
  lastStandardTheme: 'dark' | 'light'
  setTheme: (theme: ThemeMode) => void
  toggleTheme: () => void
  toggleSanguoTheme: () => void
}

const initial = loadPersistedLayout()
applyThemeClass(initial.theme)

function persistFromState(s: LayoutState): void {
  savePersistedLayout({
    activeWorkspace: s.activeWorkspace,
    triageTab: s.triageTab,
    memoryTab: s.memoryTab,
    fleetOverviewTab: s.fleetOverviewTab,
    sidebarOpen: s.sidebarOpen,
    buildInspectorOpen: s.buildInspectorOpen,
    buildInspectorTab: s.buildInspectorTab,
    terminalDockOpen: s.terminalDockOpen,
    terminalDockMaximized: s.terminalDockMaximized,
    theme: s.theme,
  })
}

function derivedCompat(partial: {
  activeWorkspace: WorkspaceMode
  buildInspectorOpen: boolean
  buildInspectorTab: BuildInspectorTab
  terminalDockOpen: boolean
  triageTab: TriageTab
  fleetSelection: string
}) {
  return {
    rightPaneOpen: partial.activeWorkspace === 'build' ? partial.buildInspectorOpen : false,
    rightPaneTab: partial.buildInspectorTab as RightPaneTab,
    bottomPaneOpen: partial.terminalDockOpen,
    inboxExpanded: partial.activeWorkspace === 'triage' && partial.triageTab === 'gates',
    activeBotChatId:
      partial.activeWorkspace === 'fleet' && partial.fleetSelection !== 'overview'
        ? partial.fleetSelection
        : null,
  }
}

export const useLayoutStore = create<LayoutState>((set, get) => ({
  ...initial,
  lastStandardTheme: initial.theme === 'light' ? 'light' : 'dark',
  fleetSelection: 'overview',
  commandPaletteOpen: false,
  sessionsModalOpen: false,
  settingsOpen: false,
  settingsTab: 'project',
  worktreeDialogMode: 'none',
  confirmDialog: null,
  bridgeStatus: eventBus.getBridgeStatus(),
  ...derivedCompat({ ...initial, fleetSelection: 'overview' }),

  setActiveWorkspace: (activeWorkspace) => {
    set((s) => ({
      activeWorkspace,
      ...derivedCompat({ ...s, activeWorkspace }),
    }))
    persistFromState(get())
  },

  openTriage: (tab) => {
    set((s) => {
      const triageTab = tab ?? s.triageTab
      const activeWorkspace: WorkspaceMode = 'triage'
      return {
        activeWorkspace,
        triageTab,
        ...derivedCompat({ ...s, activeWorkspace, triageTab }),
      }
    })
    persistFromState(get())
  },

  setTriageTab: (triageTab) => {
    set((s) => ({
      triageTab,
      ...derivedCompat({ ...s, triageTab }),
    }))
    persistFromState(get())
  },

  openFleet: (selection, overviewTab) => {
    set((s) => {
      const fleetSelection = selection ?? s.fleetSelection
      const fleetOverviewTab = overviewTab ?? s.fleetOverviewTab
      const activeWorkspace: WorkspaceMode = 'fleet'
      return {
        activeWorkspace,
        fleetSelection,
        fleetOverviewTab,
        ...derivedCompat({ ...s, activeWorkspace, fleetSelection }),
      }
    })
    persistFromState(get())
  },

  setFleetSelection: (fleetSelection) => {
    set((s) => ({
      fleetSelection,
      ...derivedCompat({ ...s, fleetSelection }),
    }))
  },

  setFleetOverviewTab: (fleetOverviewTab) => {
    set({ fleetOverviewTab, fleetSelection: 'overview' })
    persistFromState(get())
  },

  openMemory: (tab) => {
    set((s) => {
      const memoryTab = tab ?? s.memoryTab
      const activeWorkspace: WorkspaceMode = 'memory'
      return {
        activeWorkspace,
        memoryTab,
        ...derivedCompat({ ...s, activeWorkspace }),
      }
    })
    persistFromState(get())
  },

  setMemoryTab: (memoryTab) => {
    set({ memoryTab })
    persistFromState(get())
  },

  openBotChat: (chatId) => {
    set((s) => {
      const activeWorkspace: WorkspaceMode = 'fleet'
      return {
        activeWorkspace,
        fleetSelection: chatId,
        ...derivedCompat({ ...s, activeWorkspace, fleetSelection: chatId }),
      }
    })
    persistFromState(get())
  },

  closeBotChat: () => {
    set((s) => {
      const activeWorkspace: WorkspaceMode = 'build'
      return {
        activeWorkspace,
        ...derivedCompat({ ...s, activeWorkspace }),
      }
    })
    persistFromState(get())
  },

  setSidebarOpen: (sidebarOpen) => {
    set({ sidebarOpen })
    persistFromState(get())
  },

  toggleSidebar: () => {
    set((s) => ({ sidebarOpen: !s.sidebarOpen }))
    persistFromState(get())
  },

  setBuildInspectorOpen: (buildInspectorOpen) => {
    set((s) => ({
      buildInspectorOpen,
      ...derivedCompat({ ...s, buildInspectorOpen }),
    }))
    persistFromState(get())
  },

  openBuildInspector: (buildInspectorTab) => {
    set((s) => {
      const activeWorkspace: WorkspaceMode = 'build'
      const buildInspectorOpen = true
      return {
        activeWorkspace,
        buildInspectorOpen,
        buildInspectorTab,
        ...derivedCompat({ ...s, activeWorkspace, buildInspectorOpen, buildInspectorTab }),
      }
    })
    persistFromState(get())
  },

  toggleBuildInspector: (tab) => {
    const s = get()
    if (s.activeWorkspace !== 'build') {
      get().openBuildInspector(tab ?? s.buildInspectorTab)
      return
    }
    if (tab) {
      if (s.buildInspectorOpen && s.buildInspectorTab === tab) {
        get().setBuildInspectorOpen(false)
      } else {
        get().openBuildInspector(tab)
      }
    } else {
      get().setBuildInspectorOpen(!s.buildInspectorOpen)
    }
  },

  setTerminalDockOpen: (terminalDockOpen) => {
    set((s) => ({
      terminalDockOpen,
      terminalDockMaximized: terminalDockOpen ? s.terminalDockMaximized : false,
      ...derivedCompat({ ...s, terminalDockOpen }),
    }))
    persistFromState(get())
  },

  toggleTerminalDock: () => {
    const s = get()
    if (s.activeWorkspace !== 'build') {
      set({
        activeWorkspace: 'build',
        terminalDockOpen: true,
        ...derivedCompat({ ...s, activeWorkspace: 'build', terminalDockOpen: true }),
      })
      persistFromState(get())
      return
    }
    get().setTerminalDockOpen(!s.terminalDockOpen)
  },

  setTerminalDockMaximized: (terminalDockMaximized) => {
    set({ terminalDockMaximized })
    persistFromState(get())
  },

  toggleTerminalDockMaximized: () => {
    set((s) => ({ terminalDockMaximized: !s.terminalDockMaximized }))
    persistFromState(get())
  },

  // Compatibility wrappers routed cleanly through the 4-workspace architecture
  setRightPaneOpen: (open) => get().setBuildInspectorOpen(open),

  toggleRightPane: (tab) => {
    const s = get()
    if (!tab) {
      get().toggleBuildInspector()
      return
    }
    if (tab === 'diff' || tab === 'editor') {
      get().toggleBuildInspector(tab)
    } else if (tab === 'inbox') {
      if (s.activeWorkspace === 'triage' && s.triageTab === 'gates') get().setActiveWorkspace('build')
      else get().openTriage('gates')
    } else if (tab === 'outbox') {
      if (s.activeWorkspace === 'triage' && s.triageTab === 'outbox') get().setActiveWorkspace('build')
      else get().openTriage('outbox')
    } else if (tab === 'review') {
      if (s.activeWorkspace === 'triage' && s.triageTab === 'queue') get().setActiveWorkspace('build')
      else get().openTriage('queue')
    } else if (tab === 'scorecard') {
      if (s.activeWorkspace === 'fleet') get().setActiveWorkspace('build')
      else get().openFleet('overview', 'bots')
    } else if (tab === 'memory') {
      if (s.activeWorkspace === 'memory' && s.memoryTab === 'rules') get().setActiveWorkspace('build')
      else get().openMemory('rules')
    } else if (tab === 'vault') {
      if (s.activeWorkspace === 'memory' && s.memoryTab === 'vault') get().setActiveWorkspace('build')
      else get().openMemory('vault')
    }
  },

  setRightPaneTab: (tab) => {
    if (tab === 'diff' || tab === 'editor') get().openBuildInspector(tab)
    else if (tab === 'inbox') get().openTriage('gates')
    else if (tab === 'outbox') get().openTriage('outbox')
    else if (tab === 'review') get().openTriage('queue')
    else if (tab === 'scorecard') get().openFleet('overview', 'bots')
    else if (tab === 'memory') get().openMemory('rules')
    else if (tab === 'vault') get().openMemory('vault')
  },

  setInboxExpanded: (expanded) => {
    if (expanded) get().openTriage('gates')
    else get().setActiveWorkspace('build')
  },

  toggleInboxExpanded: () => {
    const s = get()
    if (s.activeWorkspace === 'triage') get().setActiveWorkspace('build')
    else get().openTriage('gates')
  },

  setBottomPaneOpen: (open) => get().setTerminalDockOpen(open),
  toggleBottomPane: () => get().toggleTerminalDock(),

  setCommandPaletteOpen: (commandPaletteOpen) => set({ commandPaletteOpen }),
  toggleCommandPalette: () => set((s) => ({ commandPaletteOpen: !s.commandPaletteOpen })),
  setSessionsModalOpen: (sessionsModalOpen) => set({ sessionsModalOpen }),
  toggleSessionsModal: () => set((s) => ({ sessionsModalOpen: !s.sessionsModalOpen })),

  openSettings: (tab) =>
    set((s) => ({
      settingsOpen: true,
      settingsTab: tab ?? s.settingsTab,
    })),

  setSettingsOpen: (settingsOpen) => set({ settingsOpen }),
  setSettingsTab: (settingsTab) => set({ settingsTab }),
  setWorktreeDialogMode: (worktreeDialogMode) => set({ worktreeDialogMode }),
  requestConfirm: (confirmDialog) => set({ confirmDialog }),
  closeConfirm: () => set({ confirmDialog: null }),
  setBridgeStatus: (bridgeStatus) => set({ bridgeStatus }),
  setTheme: (theme) => {
    applyThemeClass(theme)
    set((s) => ({
      theme,
      lastStandardTheme: theme === 'sanguo' ? s.lastStandardTheme : theme,
    }))
    persistFromState(get())
  },
  toggleTheme: () => {
    const cur = get().theme
    const next: 'dark' | 'light' =
      cur === 'light' ? 'dark' : cur === 'dark' ? 'light' : get().lastStandardTheme === 'dark' ? 'light' : 'dark'
    applyThemeClass(next)
    set({ theme: next, lastStandardTheme: next })
    persistFromState(get())
  },
  toggleSanguoTheme: () => {
    const cur = get().theme
    if (cur === 'sanguo') {
      const restore = get().lastStandardTheme
      applyThemeClass(restore)
      set({ theme: restore })
    } else {
      applyThemeClass('sanguo')
      set({ theme: 'sanguo', lastStandardTheme: cur })
    }
    persistFromState(get())
  },
}))

export function initLayoutBridgeSync(): () => void {
  return eventBus.subscribe('bridge.status', (ev) => {
    useLayoutStore.getState().setBridgeStatus(ev.state)
  })
}
