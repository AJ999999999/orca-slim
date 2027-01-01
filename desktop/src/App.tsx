import { Suspense, useEffect } from 'react'
import { AgentChatPanel } from './components/AgentChatPanel'
import { AcpModalHost } from './components/acp/AcpModalHost'
import {
  LazyCommandPalette,
  LazySettingsModal,
  scheduleIdlePrefetch,
} from './components/workbench/lazyChunks'
import { WorkbenchLayout } from './components/workbench/WorkbenchLayout'
import { eventBus } from './events/eventBus'
import { revealInExplorer } from './rpc'
import { initAmbientSync, useAmbientStore } from './stores/ambientStore'
import { registerCommands, useCommandRegistry } from './stores/commandRegistry'
import { useEditorStore } from './stores/editorStore'
import { useGitStore } from './stores/gitStore'
import { initLayoutBridgeSync, useLayoutStore } from './stores/layoutStore'
import { initMindTreeEventSync, useMindTreeStore } from './stores/mindTreeStore'
import { initSchedulerEventSync, useSchedulerStore } from './stores/schedulerStore'
import { useTerminalStore } from './stores/terminalStore'
import { useV2Store } from './stores/v2Store'
import { initWorkspaceEventSync, useWorkspaceStore } from './stores/workspaceStore'

export function App() {
  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const activeWorktreeId = useWorkspaceStore((s) => s.activeWorktreeId)
  const activeWorktreePath = useWorkspaceStore(
    (s) => s.worktrees.find((w) => w.id === s.activeWorktreeId)?.path ?? null,
  )
  const error = useWorkspaceStore((s) => s.error)
  const clearError = useWorkspaceStore((s) => s.clearError)
  const refresh = useWorkspaceStore((s) => s.refresh)

  const commandPaletteOpen = useLayoutStore((s) => s.commandPaletteOpen)
  const settingsOpen = useLayoutStore((s) => s.settingsOpen)

  useEffect(() => {
    // Support reproducible URL query seeds for headless visual verification.
    if (typeof window !== 'undefined') {
      const qs = new URLSearchParams(window.location.search)
      const wsParam = qs.get('workspace')
      if (wsParam === 'helm' || wsParam === 'flow' || wsParam === 'build') {
        useLayoutStore.getState().setActiveWorkspace(wsParam)
      }
      if (qs.get('ribbon') === '1') {
        useLayoutStore.getState().setStageRibbonOpen(true)
      }
      if (qs.get('drawer') === 'dag') {
        useLayoutStore.getState().setDagDrawerOpen(true)
      }
      if (qs.get('overlay') === 'mindtree') {
        if (qs.get('mtview') === 'outline') {
          useMindTreeStore.getState().setViewMode('outline')
        }
        useMindTreeStore.getState().applySeedIfStandalone()
        useLayoutStore.getState().setMindTreeOverlayOpen(true)
      }
      if (qs.get('modal') === 'settings') {
        useLayoutStore.getState().openSettings('project')
      }
    }

    const orcaBridge = (
      window as Window & {
        orca?: {
          onWindowState?: (
            cb: (state: { maximized: boolean; platform?: string; titleBarOverlay?: boolean }) => void,
          ) => () => void
          setThemeChrome?: (t: 'dark' | 'light') => Promise<boolean>
        }
      }
    ).orca
    const stopWindowState = orcaBridge?.onWindowState?.(({ maximized, platform, titleBarOverlay }) => {
      document.documentElement.setAttribute('data-window-maximized', maximized ? 'true' : 'false')
      if (platform) document.documentElement.setAttribute('data-platform', platform)
      if (typeof titleBarOverlay === 'boolean') {
        document.documentElement.setAttribute('data-titlebar-overlay', titleBarOverlay ? 'true' : 'false')
      }
    })
    orcaBridge?.setThemeChrome?.(useLayoutStore.getState().theme)?.catch?.(() => {})

    // Wave 1 (Critical Path): workspace & daemon health + lightweight push subscriptions
    void refresh()
    const stopBridgeSync = initLayoutBridgeSync()
    const stopWorkspaceSync = initWorkspaceEventSync()
    const stopSchedulerSync = initSchedulerEventSync()
    const stopAmbientSync = initAmbientSync()
    const stopMindTreeSync = initMindTreeEventSync()
    const stopMenuSync = eventBus.subscribe('menu.command', ({ id }) => {
      void useCommandRegistry.getState().execute(id)
    })

    // Wave 2 (Deferred Ambient Badges + Idle Chunk Prefetch): runs after first paint
    const runWave2 = () => {
      void useSchedulerStore.getState().refreshMetrics()
      void useAmbientStore.getState().refreshLightCounts()
      void useV2Store.getState().refreshFromDaemon().then(() => {
        // Put Helm Command in the driver seat on empty-queue startup (no explicit URL seed).
        const qs = new URLSearchParams(window.location.search)
        if (qs.get('card') || qs.get('workspace') || qs.get('drawer') || qs.get('modal') || qs.get('overlay')) return
        const ls = useLayoutStore.getState()
        if (ls.hasUserSelectedWorkspace || ls.activeWorkspace !== 'flow') return
        const pending = useV2Store.getState().cards.filter((c) => {
          if (
            c.status === 'approved' ||
            c.status === 'rejected' ||
            c.status === 'archived' ||
            c.mailbox_folder === 'archive'
          ) {
            return false
          }
          const fcStatus = c.flow_card?.status
          if (fcStatus) return fcStatus === 'needs_you' || fcStatus === 'revising'
          return c.status === 'inbox'
        }).length
        if (pending === 0) {
          useLayoutStore.getState().setActiveWorkspace('helm', { fromUser: false })
        }
      })
    }
    const win = window as Window & {
      requestIdleCallback?: (cb: () => void, opts?: { timeout: number }) => number
      cancelIdleCallback?: (id: number) => void
    }
    let cancelWave2: () => void
    if (typeof win.requestIdleCallback === 'function') {
      const id = win.requestIdleCallback(runWave2, { timeout: 900 })
      cancelWave2 = () => win.cancelIdleCallback?.(id)
    } else {
      const timer = window.setTimeout(runWave2, 300)
      cancelWave2 = () => window.clearTimeout(timer)
    }

    const cancelPrefetch = scheduleIdlePrefetch()

    return () => {
      stopWindowState?.()
      cancelWave2()
      cancelPrefetch()
      stopBridgeSync()
      stopWorkspaceSync()
      stopSchedulerSync()
      stopAmbientSync()
      stopMindTreeSync()
      stopMenuSync()
    }
  }, [refresh])

  useEffect(() => {
    const unregister = registerCommands([
      {
        id: 'workspace.helm',
        title: 'Switch to Helm Command',
        subtitle: 'Multi-project command chat with /project routing & live task capsules',
        category: 'Workspace',
        shortcut: 'Ctrl+1',
        keywords: ['helm', 'chat', 'command', 'home', 'dispatch'],
        run: () => useLayoutStore.getState().focusHelmComposer(),
      },
      {
        id: 'workspace.flow',
        title: 'Switch to Flow Deck',
        subtitle: 'Priority queue & polymorphic 10-second decision cards',
        category: 'Workspace',
        shortcut: 'Ctrl+2',
        keywords: ['flow', 'deck', 'inbox', 'cards'],
        run: () => useLayoutStore.getState().setActiveWorkspace('flow'),
      },
      {
        id: 'workspace.build',
        title: 'Switch to Focus Workbench',
        subtitle: 'Agent chat, diffs, file editor & terminal dock',
        category: 'Workspace',
        shortcut: 'Ctrl+3',
        keywords: ['build', 'focus', 'workbench', 'chat', 'code', 'terminal'],
        run: () => useLayoutStore.getState().setActiveWorkspace('build'),
      },
      {
        id: 'workspace.stageRibbon',
        title: 'Open Stage Switcher Ribbon',
        subtitle: 'Scroll through Helm Command, active Flow Cards, and Workbench',
        category: 'Workspace',
        shortcut: 'Ctrl+Tab',
        keywords: ['switch', 'ribbon', 'stages', 'task view'],
        run: () => useLayoutStore.getState().toggleStageRibbon(),
      },
      {
        id: 'workbench.toggleDagDrawer',
        title: 'Toggle Campaign Live DAG Drawer',
        subtitle: 'Inspect running nodes, critical path & steering notes',
        category: 'Workspace',
        shortcut: 'Ctrl+3',
        keywords: ['dag', 'campaign', 'pipeline', 'graph', 'drawer'],
        run: () => useLayoutStore.getState().toggleDagDrawer(),
      },
      {
        id: 'workbench.toggleMindTree',
        title: 'Open MindTree',
        subtitle: 'Branching Explore / Decision / Implement workspace with 1-line rollups',
        category: 'Workspace',
        shortcut: 'Ctrl+Shift+T',
        keywords: ['mindtree', 'tree', 'branch', 'plan', 'explore', 'decision'],
        run: () => useLayoutStore.getState().toggleMindTreeOverlay(),
      },
      {
        id: 'workbench.toggleCommandPalette',
        title: 'Toggle Command Palette',
        category: 'Workbench',
        keywords: ['commands', 'palette', 'search'],
        run: () => useLayoutStore.getState().toggleCommandPalette(),
      },
      {
        id: 'sessions.openAllCopilot',
        title: 'All Copilot Sessions (Browse, Rename & Label)',
        subtitle: 'Opens inside Settings & Sessions split modal',
        category: 'Sessions',
        keywords: ['copilot', 'sessions', 'history', 'rename', 'label', 'resume', 'cli'],
        run: () => useLayoutStore.getState().openSettings('project'),
      },
      {
        id: 'workbench.openProjectFolder',
        title: 'Open Project Folder...',
        category: 'Workbench',
        shortcut: 'Ctrl+O',
        keywords: ['add', 'project', 'folder', 'explorer', 'repo'],
        run: () => useWorkspaceStore.getState().pickAndRegisterProject(),
      },
      {
        id: 'workbench.newWorktree',
        title: 'New Git Worktree...',
        category: 'Workbench',
        keywords: ['worktree', 'branch', 'create'],
        when: () => Boolean(useWorkspaceStore.getState().activeProjectId),
        run: () => useLayoutStore.getState().setWorktreeDialogMode('worktree'),
      },
      {
        id: 'workbench.newTaskFolder',
        title: 'New Multi-Repo TaskFolder...',
        category: 'Workbench',
        keywords: ['task', 'folder', 'multi-repo', 'create'],
        when: () => Boolean(useWorkspaceStore.getState().activeProjectId),
        run: () => useLayoutStore.getState().setWorktreeDialogMode('task_folder'),
      },
      {
        id: 'workbench.revealWorktree',
        title: 'Reveal Active Worktree in Explorer',
        category: 'Workbench',
        keywords: ['explorer', 'finder', 'folder', 'open'],
        when: () => {
          const ws = useWorkspaceStore.getState()
          return Boolean(ws.worktrees.find((w) => w.id === ws.activeWorktreeId))
        },
        run: async () => {
          const ws = useWorkspaceStore.getState()
          const wt = ws.worktrees.find((w) => w.id === ws.activeWorktreeId)
          if (wt) await revealInExplorer(wt.path)
        },
      },
      {
        id: 'workbench.toggleSidebar',
        title: 'Toggle Sidebar',
        category: 'Workbench',
        shortcut: 'Ctrl+B',
        keywords: ['projects', 'worktrees', 'panel'],
        run: () => useLayoutStore.getState().toggleSidebar(),
      },
      {
        id: 'workbench.toggleTheme',
        title: 'Toggle Light / Dark Theme',
        category: 'Appearance',
        keywords: ['theme', 'dark', 'light', 'mode', 'color'],
        run: () => useLayoutStore.getState().toggleTheme(),
      },
      {
        id: 'workbench.toggleEditor',
        title: 'Toggle File Editor Inspector',
        category: 'Editor',
        shortcut: 'Ctrl+Shift+E',
        keywords: ['editor', 'file', 'code', 'codemirror'],
        run: () => useLayoutStore.getState().toggleBuildInspector('editor'),
      },
      {
        id: 'editor.saveActiveFile',
        title: 'Save Active File',
        category: 'Editor',
        shortcut: 'Ctrl+S',
        keywords: ['save', 'write', 'file'],
        when: () => Boolean(useEditorStore.getState().activePath),
        run: async () => {
          const p = useEditorStore.getState().activePath
          if (p) await useEditorStore.getState().saveFile(p)
        },
      },
      {
        id: 'editor.formatActiveFile',
        title: 'Format Active File',
        category: 'Editor',
        keywords: ['format', 'prettier', 'rustfmt'],
        when: () => Boolean(useEditorStore.getState().activePath),
        run: async () => {
          const p = useEditorStore.getState().activePath
          if (p) await useEditorStore.getState().formatFile(p)
        },
      },
      {
        id: 'editor.toggleBlame',
        title: 'Toggle Inline Git Blame',
        category: 'Editor',
        keywords: ['git', 'blame', 'history'],
        run: () => useEditorStore.getState().toggleBlame(),
      },
      {
        id: 'workbench.toggleTerminal',
        title: 'Toggle Terminal Dock',
        category: 'Terminal',
        shortcut: 'Ctrl+`',
        keywords: ['pty', 'shell', 'bottom', 'dock'],
        run: () => useLayoutStore.getState().toggleTerminalDock(),
      },
      {
        id: 'workbench.newTerminal',
        title: 'Spawn New Terminal in Active Worktree',
        category: 'Terminal',
        keywords: ['pty', 'spawn', 'shell'],
        when: () => {
          const ws = useWorkspaceStore.getState()
          return Boolean(ws.worktrees.find((w) => w.id === ws.activeWorktreeId))
        },
        run: async () => {
          const ws = useWorkspaceStore.getState()
          const wt = ws.worktrees.find((w) => w.id === ws.activeWorktreeId)
          if (!wt) return
          useLayoutStore.getState().setActiveWorkspace('build')
          useLayoutStore.getState().setTerminalDockOpen(true)
          await useTerminalStore.getState().spawn(wt.path, wt.id)
        },
      },
      {
        id: 'workbench.toggleDiff',
        title: 'Toggle Diff Inspector',
        category: 'Git',
        shortcut: 'Ctrl+Shift+D',
        keywords: ['git', 'changes', 'status', 'review'],
        run: () => useLayoutStore.getState().toggleBuildInspector('diff'),
      },
      {
        id: 'workbench.toggleDiffMode',
        title: 'Toggle Unified / Side-by-Side Diff View',
        category: 'Git',
        keywords: ['shiki', 'codemirror', 'merge'],
        run: () => {
          const git = useGitStore.getState()
          useLayoutStore.getState().openBuildInspector('diff')
          git.setViewMode(git.viewMode === 'unified' ? 'side-by-side' : 'unified')
        },
      },
      {
        id: 'workbench.compareBranch',
        title: 'Compare Active Worktree Against Branch',
        category: 'Git',
        keywords: ['branch', 'diff', 'base'],
        run: () => {
          useLayoutStore.getState().openBuildInspector('diff')
          useGitStore.getState().setScope('branch')
        },
      },
      {
        id: 'workbench.openSettings',
        title: 'Open Settings & Copilot Sessions',
        category: 'Settings',
        shortcut: 'Ctrl+,',
        keywords: ['config', 'env', 'project', 'sessions'],
        run: () => useLayoutStore.getState().openSettings('project'),
      },
      {
        id: 'workbench.openHooksSettings',
        title: 'Hooks, Guardrails & MCP Servers',
        category: 'Settings',
        keywords: ['hooks', 'guardrails', 'mcp', 'scripts', 'yaml'],
        run: () => useLayoutStore.getState().openSettings('hooks'),
      },
      {
        id: 'workbench.openRoutingSettings',
        title: 'Model Routing & Auto-Discovery',
        category: 'Settings',
        keywords: ['routing', 'models', 'copilot', 'reviewer'],
        run: () => useLayoutStore.getState().openSettings('routing'),
      },
      {
        id: 'workbench.openSkillsSettings',
        title: 'Skills Registry & Bot Studio',
        category: 'Settings',
        keywords: ['skills', 'bots', 'studio', 'soul'],
        run: () => useLayoutStore.getState().openSettings('skills'),
      },
      {
        id: 'workbench.refreshWorkspace',
        title: 'Refresh Projects & Worktrees',
        category: 'Workbench',
        keywords: ['reload', 'daemon', 'health'],
        run: () => useWorkspaceStore.getState().refresh(),
      },
    ])
    return unregister
  }, [])

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey
      const key = e.key.toLowerCase()

      // Alt+← / Alt+→ step smoothly across the 3-stage track (or return to source Flow Card)
      if (e.altKey && !mod && !e.shiftKey) {
        if (e.key === 'ArrowLeft') {
          e.preventDefault()
          const ls = useLayoutStore.getState()
          if (ls.activeWorkspace === 'build' && ls.returnContext) {
            const ctx = ls.returnContext
            ls.setReturnContext(null)
            if (ctx.from === 'flow' && ctx.cardId) {
              useV2Store.getState().openFlowCard(ctx.cardId)
            } else if (ctx.from === 'mindtree') {
              useLayoutStore.getState().setMindTreeOverlayOpen(true)
            } else {
              ls.setActiveWorkspace(ctx.from)
            }
          } else {
            ls.cycleWorkspace(-1)
          }
          return
        }
        if (e.key === 'ArrowRight') {
          e.preventDefault()
          useLayoutStore.getState().cycleWorkspace(1)
          return
        }
      }

      if (!mod) return

      // Ctrl+Tab / Ctrl+Shift+Tab opens the Windows-style Stage Switcher Ribbon
      if (e.key === 'Tab') {
        e.preventDefault()
        if (!useLayoutStore.getState().stageRibbonOpen) {
          useLayoutStore.getState().setStageRibbonOpen(true)
        }
        return
      }

      if (!e.shiftKey && !e.altKey) {
        if (key === '1') {
          e.preventDefault()
          useLayoutStore.getState().setActiveWorkspace('helm')
          return
        }
        if (key === '2') {
          e.preventDefault()
          useLayoutStore.getState().setActiveWorkspace('flow')
          return
        }
        if (key === '3') {
          e.preventDefault()
          useLayoutStore.getState().setActiveWorkspace('build')
          return
        }
        if (key === 'k') {
          e.preventDefault()
          useLayoutStore.getState().focusHelmComposer()
          return
        }
        if (key === 'o') {
          e.preventDefault()
          void useWorkspaceStore.getState().pickAndRegisterProject()
          return
        }
        if (key === '`') {
          e.preventDefault()
          useLayoutStore.getState().toggleTerminalDock()
          return
        }
        if (key === 'b') {
          e.preventDefault()
          useLayoutStore.getState().toggleSidebar()
          return
        }
        if (e.key === ',') {
          e.preventDefault()
          useLayoutStore.getState().openSettings()
          return
        }
      } else if (e.shiftKey && !e.altKey) {
        if (key === 'd') {
          e.preventDefault()
          useLayoutStore.getState().toggleBuildInspector('diff')
        } else if (key === 'e') {
          e.preventDefault()
          useLayoutStore.getState().toggleBuildInspector('editor')
        } else if (key === 'p') {
          e.preventDefault()
          useLayoutStore.getState().toggleCommandPalette()
        } else if (key === 't') {
          e.preventDefault()
          useLayoutStore.getState().toggleMindTreeOverlay()
        }
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [])

  return (
    <>
      <WorkbenchLayout
        activeProjectId={activeProjectId}
        activeWorktreeId={activeWorktreeId}
        activeWorktreePath={activeWorktreePath}
        error={error}
        onClearError={clearError}
        centerPane={<AgentChatPanel projectId={activeProjectId} worktreeId={activeWorktreeId} />}
      />
      {commandPaletteOpen && (
        <Suspense fallback={null}>
          <LazyCommandPalette />
        </Suspense>
      )}
      {settingsOpen && (
        <Suspense fallback={null}>
          <LazySettingsModal />
        </Suspense>
      )}
      <AcpModalHost projectId={activeProjectId} worktreeId={activeWorktreeId} />
    </>
  )
}
