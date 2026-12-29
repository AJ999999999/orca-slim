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

export type ThemeMode = 'dark' | 'light'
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
  activeWorkspace: 'flow',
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

function normalizeWorkspaceMode(v: unknown): WorkspaceMode {
  if (v === 'helm') return 'helm'
  if (v === 'build') return 'build'
  if (
    v === 'flow' ||
    v === 'home' ||
    v === 'mailbox' ||
    v === 'bots' ||
    v === 'triage' ||
    v === 'fleet' ||
    v === 'memory'
  ) {
    return 'flow'
  }
  return DEFAULT_LAYOUT_V2.activeWorkspace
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
  return v === 'dark' || v === 'light'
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
  if (rightOpen && (rightTab === 'diff' || rightTab === 'editor')) {
    next.activeWorkspace = 'build'
    next.buildInspectorOpen = true
    next.buildInspectorTab = rightTab
  } else {
    next.activeWorkspace = 'flow'
    if (rightTab === 'diff' || rightTab === 'editor') {
      next.buildInspectorTab = rightTab
    }
  }
  return next
}

export function parsePersistedLayoutV2(raw: unknown): PersistedLayoutV2 {
  if (!raw || typeof raw !== 'object') return DEFAULT_LAYOUT_V2
  const p = raw as Record<string, unknown>
  return {
    activeWorkspace: normalizeWorkspaceMode(p.activeWorkspace),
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
  root.classList.remove('dark', 'light')
  root.classList.add(theme)
  root.style.colorScheme = theme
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

export interface ReturnContext {
  from: 'helm' | 'flow'
  cardId?: string
  taskKey?: string
  title?: string
}

const STAGE_ORDER: WorkspaceMode[] = ['helm', 'flow', 'build']

interface LayoutState extends PersistedLayoutV2 {
  fleetSelection: string
  activeBotChatId: string | null
  commandPaletteOpen: boolean
  sessionsModalOpen: boolean
  dagDrawerOpen: boolean
  settingsOpen: boolean
  settingsTab: SettingsTab
  worktreeDialogMode: WorktreeDialogMode
  confirmDialog: ConfirmDialogRequest | null
  bridgeStatus: BridgeStatusState
  stageRibbonOpen: boolean
  returnContext: ReturnContext | null
  helmFocusNonce: number
  hasUserSelectedWorkspace: boolean

  // Derived compatibility aliases
  rightPaneOpen: boolean
  rightPaneTab: RightPaneTab
  bottomPaneOpen: boolean
  inboxExpanded: boolean

  setActiveWorkspace: (workspace: WorkspaceMode, opts?: { fromUser?: boolean }) => void
  cycleWorkspace: (delta?: 1 | -1) => void
  setStageRibbonOpen: (open: boolean) => void
  toggleStageRibbon: () => void
  setReturnContext: (ctx: ReturnContext | null) => void
  focusHelmComposer: () => void
  openTriage: (tab?: TriageTab) => void
  setTriageTab: (tab: TriageTab) => void
  openFleet: (selection?: string, overviewTab?: FleetOverviewTab) => void
  setFleetSelection: (selection: string) => void
  setFleetOverviewTab: (tab: FleetOverviewTab) => void
  openMemory: (tab?: MemoryTab) => void
  setMemoryTab: (tab: MemoryTab) => void
  openBotChat: (chatId: string) => void
  closeBotChat: () => void

  setSidebarOpen: (open: boolean) => void
  toggleSidebar: () => void
  setBuildInspectorOpen: (open: boolean) => void
  toggleBuildInspector: (tab?: BuildInspectorTab) => void
  openBuildInspector: (tab: BuildInspectorTab) => void
  setTerminalDockOpen: (open: boolean) => void
  toggleTerminalDock: () => void
  setTerminalDockMaximized: (maximized: boolean) => void
  toggleTerminalDockMaximized: () => void

  setRightPaneOpen: (open: boolean) => void
  toggleRightPane: (tab?: RightPaneTab) => void
  setRightPaneTab: (tab: RightPaneTab) => void
  setInboxExpanded: (expanded: boolean) => void
  toggleInboxExpanded: () => void
  setBottomPaneOpen: (open: boolean) => void
  toggleBottomPane: () => void

  setCommandPaletteOpen: (open: boolean) => void
  toggleCommandPalette: () => void
  setSessionsModalOpen: (open: boolean) => void
  toggleSessionsModal: () => void
  setDagDrawerOpen: (open: boolean) => void
  toggleDagDrawer: () => void
  openSettings: (tab?: SettingsTab) => void
  setSettingsOpen: (open: boolean) => void
  setSettingsTab: (tab: SettingsTab) => void
  setWorktreeDialogMode: (mode: WorktreeDialogMode) => void
  requestConfirm: (req: ConfirmDialogRequest) => void
  closeConfirm: () => void
  setBridgeStatus: (status: BridgeStatusState) => void
  setTheme: (theme: ThemeMode) => void
  toggleTheme: () => void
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
    inboxExpanded: false,
    activeBotChatId: null,
  }
}

export const useLayoutStore = create<LayoutState>((set, get) => ({
  ...initial,
  fleetSelection: 'overview',
  commandPaletteOpen: false,
  sessionsModalOpen: false,
  dagDrawerOpen: false,
  settingsOpen: false,
  settingsTab: 'project',
  worktreeDialogMode: 'none',
  confirmDialog: null,
  bridgeStatus: eventBus.getBridgeStatus(),
  stageRibbonOpen: false,
  returnContext: null,
  helmFocusNonce: 0,
  hasUserSelectedWorkspace: false,
  ...derivedCompat({ ...initial, fleetSelection: 'overview' }),

  setActiveWorkspace: (raw, opts) => {
    const activeWorkspace = normalizeWorkspaceMode(raw)
    set((s) => ({
      activeWorkspace,
      hasUserSelectedWorkspace: opts?.fromUser === false ? s.hasUserSelectedWorkspace : true,
      ...derivedCompat({ ...s, activeWorkspace }),
    }))
    persistFromState(get())
  },

  cycleWorkspace: (delta = 1) => {
    const cur = get().activeWorkspace
    const idx = Math.max(0, STAGE_ORDER.indexOf(cur))
    const next = STAGE_ORDER[(idx + delta + STAGE_ORDER.length) % STAGE_ORDER.length]
    get().setActiveWorkspace(next)
  },

  setStageRibbonOpen: (stageRibbonOpen) => set({ stageRibbonOpen }),
  toggleStageRibbon: () => set((s) => ({ stageRibbonOpen: !s.stageRibbonOpen })),
  setReturnContext: (returnContext) => set({ returnContext }),
  focusHelmComposer: () => {
    set((s) => ({
      activeWorkspace: 'helm',
      helmFocusNonce: s.helmFocusNonce + 1,
      hasUserSelectedWorkspace: true,
      ...derivedCompat({ ...s, activeWorkspace: 'helm' }),
    }))
    persistFromState(get())
  },

  // Legacy routes converge cleanly into the 4-screen Flow Deck & Settings architecture.
  openTriage: (tab) => {
    set((s) => ({
      activeWorkspace: 'flow',
      triageTab: tab ?? s.triageTab,
      ...derivedCompat({ ...s, activeWorkspace: 'flow' }),
    }))
    persistFromState(get())
  },

  setTriageTab: (triageTab) => {
    set({ triageTab })
    persistFromState(get())
  },

  openFleet: (selection, overviewTab) => {
    if (overviewTab === 'campaigns') {
      set({ dagDrawerOpen: true })
      return
    }
    set({
      fleetSelection: selection ?? get().fleetSelection,
      fleetOverviewTab: overviewTab ?? get().fleetOverviewTab,
      settingsOpen: true,
      settingsTab: 'skills',
    })
  },

  setFleetSelection: (fleetSelection) => set({ fleetSelection }),
  setFleetOverviewTab: (fleetOverviewTab) => {
    set({ fleetOverviewTab, fleetSelection: 'overview' })
    persistFromState(get())
  },

  openMemory: (tab) => {
    set({
      memoryTab: tab ?? get().memoryTab,
      settingsOpen: true,
      settingsTab: tab === 'skills' ? 'skills' : 'hooks',
    })
  },

  setMemoryTab: (memoryTab) => {
    set({ memoryTab })
    persistFromState(get())
  },

  openBotChat: () => {
    set((s) => ({
      activeWorkspace: 'build',
      ...derivedCompat({ ...s, activeWorkspace: 'build' }),
    }))
    persistFromState(get())
  },

  closeBotChat: () => {
    set((s) => ({
      activeWorkspace: 'flow',
      ...derivedCompat({ ...s, activeWorkspace: 'flow' }),
    }))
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

  setRightPaneOpen: (open) => get().setBuildInspectorOpen(open),

  toggleRightPane: (tab) => {
    if (!tab || tab === 'diff' || tab === 'editor') {
      get().toggleBuildInspector(tab)
      return
    }
    if (tab === 'inbox' || tab === 'outbox' || tab === 'review') {
      get().setActiveWorkspace('flow')
    } else if (tab === 'scorecard') {
      get().openSettings('skills')
    } else {
      get().openSettings('hooks')
    }
  },

  setRightPaneTab: (tab) => {
    if (tab === 'diff' || tab === 'editor') get().openBuildInspector(tab)
    else get().setActiveWorkspace('flow')
  },

  setInboxExpanded: () => get().setActiveWorkspace('flow'),
  toggleInboxExpanded: () => get().setActiveWorkspace('flow'),
  setBottomPaneOpen: (open) => get().setTerminalDockOpen(open),
  toggleBottomPane: () => get().toggleTerminalDock(),

  setCommandPaletteOpen: (commandPaletteOpen) => set({ commandPaletteOpen }),
  toggleCommandPalette: () => set((s) => ({ commandPaletteOpen: !s.commandPaletteOpen })),
  setSessionsModalOpen: (sessionsModalOpen) => set({ sessionsModalOpen, settingsOpen: sessionsModalOpen ? true : get().settingsOpen }),
  toggleSessionsModal: () => {
    const next = !get().sessionsModalOpen
    set({ sessionsModalOpen: next, settingsOpen: next || get().settingsOpen })
  },
  setDagDrawerOpen: (dagDrawerOpen) => set({ dagDrawerOpen }),
  toggleDagDrawer: () => set((s) => ({ dagDrawerOpen: !s.dagDrawerOpen })),

  openSettings: (tab) =>
    set((s) => ({
      settingsOpen: true,
      settingsTab: tab ?? s.settingsTab,
    })),

  setSettingsOpen: (settingsOpen) =>
    set({ settingsOpen, sessionsModalOpen: settingsOpen ? get().sessionsModalOpen : false }),
  setSettingsTab: (settingsTab) => set({ settingsTab }),
  setWorktreeDialogMode: (worktreeDialogMode) => set({ worktreeDialogMode }),
  requestConfirm: (confirmDialog) => set({ confirmDialog }),
  closeConfirm: () => set({ confirmDialog: null }),
  setBridgeStatus: (bridgeStatus) => set({ bridgeStatus }),
  setTheme: (theme) => {
    applyThemeClass(theme)
    set({ theme })
    persistFromState(get())
  },
  toggleTheme: () => {
    const next: ThemeMode = get().theme === 'light' ? 'dark' : 'light'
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
