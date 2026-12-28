import { Suspense, useEffect } from 'react'
import { AgentChatPanel } from './components/AgentChatPanel'
import { AcpModalHost } from './components/acp/AcpModalHost'
import { CopilotSessionsModal } from './components/acp/CopilotSessionsModal'
import {
  LazyCommandPalette,
  LazySettingsModal,
  scheduleIdlePrefetch,
} from './components/workbench/lazyChunks'
import { WorkbenchLayout } from './components/workbench/WorkbenchLayout'
import { eventBus } from './events/eventBus'
import { revealInExplorer } from './rpc'
import { initAmbientSync, useAmbientStore } from './stores/ambientStore'
import { initBotChatEventSync } from './stores/botChatStore'
import { initBotScorecardSync } from './stores/botScorecardStore'
import { registerCommands, useCommandRegistry } from './stores/commandRegistry'
import { useEditorStore } from './stores/editorStore'
import { useGitStore } from './stores/gitStore'
import { initLayoutBridgeSync, useLayoutStore } from './stores/layoutStore'
import { initReviewInboxSync, useReviewInboxStore } from './stores/reviewInboxStore'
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
  const sessionsModalOpen = useLayoutStore((s) => s.sessionsModalOpen)
  const settingsOpen = useLayoutStore((s) => s.settingsOpen)

  useEffect(() => {
    // Wave 1 (Critical Path): workspace & daemon health + lightweight push subscriptions
    void refresh()
    const stopBridgeSync = initLayoutBridgeSync()
    const stopWorkspaceSync = initWorkspaceEventSync()
    const stopInboxSync = initReviewInboxSync()
    const stopBotSync = initBotScorecardSync()
    const stopBotChatSync = initBotChatEventSync()
    const stopSchedulerSync = initSchedulerEventSync()
    const stopAmbientSync = initAmbientSync()
    const stopMenuSync = eventBus.subscribe('menu.command', ({ id }) => {
      void useCommandRegistry.getState().execute(id)
    })

    // Wave 2 (Deferred Ambient Badges + Idle Chunk Prefetch): runs after first paint
    const runWave2 = () => {
      void useReviewInboxStore.getState().refreshListOnly()
      void useSchedulerStore.getState().refreshMetrics()
      void useAmbientStore.getState().refreshLightCounts()
      void useV2Store.getState().refreshFromDaemon()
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
      cancelWave2()
      cancelPrefetch()
      stopBridgeSync()
      stopWorkspaceSync()
      stopInboxSync()
      stopBotSync()
      stopBotChatSync()
      stopSchedulerSync()
      stopAmbientSync()
      stopMenuSync()
    }
  }, [refresh])

  useEffect(() => {
    const unregister = registerCommands([
      {
        id: 'workspace.home',
        title: 'Switch to Launch Home / Ask First Mate',
        subtitle: 'Command deck, health bar, priority inbox & resume context',
        category: 'Workspace',
        shortcut: 'Ctrl+1',
        keywords: ['home', 'first mate', 'launch', 'dispatch'],
        run: () => useLayoutStore.getState().setActiveWorkspace('home'),
      },
      {
        id: 'workspace.mailbox',
        title: 'Switch to Email Mailbox',
        subtitle: '3-column decision mailbox, proof cards & Live DAG',
        category: 'Workspace',
        shortcut: 'Ctrl+2',
        keywords: ['mailbox', 'inbox', 'cards', 'dag', 'precedent'],
        run: () => useLayoutStore.getState().setActiveWorkspace('mailbox'),
      },
      {
        id: 'workspace.bots',
        title: 'Switch to Bot Studio',
        subtitle: 'Declarative bots/{id}/ config, SOUL & MEMORY',
        category: 'Workspace',
        shortcut: 'Ctrl+3',
        keywords: ['bots', 'studio', 'support', 'ea', 'zpd'],
        run: () => useLayoutStore.getState().setActiveWorkspace('bots'),
      },
      {
        id: 'workspace.build',
        title: 'Switch to Live Chat / Terminal',
        subtitle: 'Agent chat, diffs, file editor & terminal dock',
        category: 'Workspace',
        shortcut: 'Ctrl+4',
        keywords: ['build', 'chat', 'code', 'live', 'terminal'],
        run: () => useLayoutStore.getState().setActiveWorkspace('build'),
      },
      {
        id: 'workspace.triage',
        title: 'Switch to Triage Workspace',
        subtitle: 'Decision Gates, Action Outbox & Live Queue',
        category: 'Workspace',
        keywords: ['triage', 'inbox', 'outbox', 'review', 'decision', 'gate', 'queue'],
        run: () => useLayoutStore.getState().openTriage(),
      },
      {
        id: 'workspace.fleet',
        title: 'Switch to Fleet Workspace',
        subtitle: 'Standing bots, War Room, scorecards & campaigns',
        category: 'Workspace',
        keywords: ['fleet', 'bots', 'warroom', 'scorecard', 'apps', 'campaigns'],
        run: () => useLayoutStore.getState().openFleet(),
      },
      {
        id: 'workspace.memory',
        title: 'Switch to Memory Workspace',
        subtitle: 'Ledger rules, AI Vault, 9–5 briefings & Watchdog health',
        category: 'Workspace',
        shortcut: 'Ctrl+5',
        keywords: ['memory', 'ledger', 'vault', 'briefings', 'watchdog', 'knowledge'],
        run: () => useLayoutStore.getState().openMemory(),
      },
      {
        id: 'workbench.toggleCommandPalette',
        title: 'Toggle Command Palette',
        category: 'Workbench',
        shortcut: 'Ctrl+K',
        keywords: ['commands', 'palette', 'search'],
        run: () => useLayoutStore.getState().toggleCommandPalette(),
      },
      {
        id: 'sessions.openAllCopilot',
        title: 'All Copilot Sessions (Browse, Rename & Label)',
        subtitle: 'Search all Orca & Copilot CLI sessions across workspaces',
        category: 'Sessions',
        keywords: ['copilot', 'sessions', 'history', 'rename', 'label', 'resume', 'cli'],
        run: () => useLayoutStore.getState().setSessionsModalOpen(true),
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
        id: 'workbench.toggleVault',
        title: 'Open AI Vault & Insights',
        category: 'Memory',
        shortcut: 'Ctrl+Shift+V',
        keywords: ['search', 'fts5', 'insights', 'memory', 'vault'],
        run: () => useLayoutStore.getState().openMemory('vault'),
      },
      {
        id: 'workbench.openMemoryRules',
        title: 'Open Ledger Rules & Memory',
        category: 'Memory',
        keywords: ['ledger', 'rules', 'knowledge', 'promote'],
        run: () => useLayoutStore.getState().openMemory('rules'),
      },
      {
        id: 'workbench.openWatchdogHealth',
        title: 'Open Watchdog & Setup Health',
        category: 'Memory',
        keywords: ['watchdog', 'health', 'briefings', 'waivers'],
        run: () => useLayoutStore.getState().openMemory('health'),
      },
      {
        id: 'workbench.toggleDecisionInbox',
        title: 'Open Decision Gates (Triage)',
        category: 'Triage',
        shortcut: 'Ctrl+Shift+I',
        keywords: ['inbox', 'decision', 'gate', 'review', 'pack'],
        run: () => useLayoutStore.getState().openTriage('gates'),
      },
      {
        id: 'workbench.openActionOutbox',
        title: 'Open Action Outbox (Triage)',
        category: 'Triage',
        keywords: ['outbox', 'approve', 'jira', 'mr', 'deploy'],
        run: () => useLayoutStore.getState().openTriage('outbox'),
      },
      {
        id: 'workbench.toggleReviewQueue',
        title: 'Open Live Queue & Pressure (Triage)',
        category: 'Triage',
        keywords: ['review', 'queue', 'scheduler', 'wip', 'rho'],
        run: () => useLayoutStore.getState().openTriage('queue'),
      },
      {
        id: 'workbench.toggleBotScorecard',
        title: 'Open Bot Scorecard & Fleet',
        category: 'Fleet',
        shortcut: 'Ctrl+Shift+B',
        keywords: ['bots', 'scorecard', 'eval', 'apps', 'campaigns'],
        run: () => useLayoutStore.getState().openFleet('overview', 'bots'),
      },
      {
        id: 'workbench.openSettings',
        title: 'Open Workspace Settings',
        category: 'Settings',
        shortcut: 'Ctrl+,',
        keywords: ['config', 'env', 'project'],
        run: () => useLayoutStore.getState().openSettings('project'),
      },
      {
        id: 'workbench.openMcpSettings',
        title: 'Configure MCP Servers',
        category: 'Settings',
        keywords: ['mcp', 'tools', 'stdio', 'http'],
        run: () => useLayoutStore.getState().openSettings('mcp'),
      },
      {
        id: 'workbench.openHooksSettings',
        title: 'Inspect & Run orca.yaml Hooks',
        category: 'Settings',
        keywords: ['hooks', 'scripts', 'trust', 'yaml'],
        run: () => useLayoutStore.getState().openSettings('hooks'),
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
      if (!mod) return

      const key = e.key.toLowerCase()
      if (!e.shiftKey && !e.altKey) {
        if (key === '1') {
          e.preventDefault()
          useLayoutStore.getState().setActiveWorkspace('home')
          return
        }
        if (key === '2') {
          e.preventDefault()
          useLayoutStore.getState().setActiveWorkspace('mailbox')
          return
        }
        if (key === '3') {
          e.preventDefault()
          useLayoutStore.getState().setActiveWorkspace('bots')
          return
        }
        if (key === '4') {
          e.preventDefault()
          useLayoutStore.getState().setActiveWorkspace('build')
          return
        }
        if (key === '5') {
          e.preventDefault()
          useLayoutStore.getState().openMemory()
          return
        }
        if (key === 'o') {
          e.preventDefault()
          void useWorkspaceStore.getState().pickAndRegisterProject()
          return
        }
        if (key === 'k') {
          e.preventDefault()
          useLayoutStore.getState().toggleCommandPalette()
          return
        }
        if (e.key === '`') {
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
        } else if (key === 'v') {
          e.preventDefault()
          useLayoutStore.getState().openMemory('vault')
        } else if (key === 'i') {
          e.preventDefault()
          useLayoutStore.getState().openTriage('gates')
        } else if (key === 'b') {
          e.preventDefault()
          useLayoutStore.getState().openFleet('overview', 'bots')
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
      {sessionsModalOpen && <CopilotSessionsModal />}
      <AcpModalHost projectId={activeProjectId} worktreeId={activeWorktreeId} />
    </>
  )
}
