import { useEffect } from 'react'
import { AgentChatPanel } from './components/AgentChatPanel'
import { AcpModalHost } from './components/acp/AcpModalHost'
import { CommandPalette } from './components/workbench/CommandPalette'
import { WorkbenchLayout } from './components/workbench/WorkbenchLayout'
import { SettingsModal } from './components/settings/SettingsModal'
import { registerCommands, useCommandRegistry } from './stores/commandRegistry'
import { eventBus } from './events/eventBus'
import { revealInExplorer } from './rpc'
import { useEditorStore } from './stores/editorStore'
import { useGitStore } from './stores/gitStore'
import { initLayoutBridgeSync, useLayoutStore } from './stores/layoutStore'
import { initBotScorecardSync } from './stores/botScorecardStore'
import { initReviewInboxSync } from './stores/reviewInboxStore'
import { initSchedulerEventSync, useSchedulerStore } from './stores/schedulerStore'
import { useTerminalStore } from './stores/terminalStore'
import { initWorkspaceEventSync, useWorkspaceStore } from './stores/workspaceStore'

export function App() {
  const {
    worktrees,
    activeProjectId,
    activeWorktreeId,
    error,
    clearError,
    refresh,
  } = useWorkspaceStore()

  const activeWorktree = worktrees.find((w) => w.id === activeWorktreeId) ?? null

  useEffect(() => {
    void refresh()
    const stopBridgeSync = initLayoutBridgeSync()
    const stopWorkspaceSync = initWorkspaceEventSync()
    const stopInboxSync = initReviewInboxSync()
    const stopBotSync = initBotScorecardSync()
    const stopSchedulerSync = initSchedulerEventSync()
    void useSchedulerStore.getState().refreshMetrics()
    const stopMenuSync = eventBus.subscribe('menu.command', ({ id }) => {
      void useCommandRegistry.getState().execute(id)
    })
    return () => {
      stopBridgeSync()
      stopWorkspaceSync()
      stopInboxSync()
      stopBotSync()
      stopSchedulerSync()
      stopMenuSync()
    }
  }, [refresh])

  useEffect(() => {
    const unregister = registerCommands([
      {
        id: 'workbench.toggleCommandPalette',
        title: 'Toggle Command Palette',
        category: 'Workbench',
        shortcut: 'Ctrl+K',
        keywords: ['commands', 'palette', 'search'],
        run: () => useLayoutStore.getState().toggleCommandPalette(),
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
        title: 'Toggle File Editor',
        category: 'Editor',
        shortcut: 'Ctrl+Shift+E',
        keywords: ['editor', 'file', 'code', 'codemirror'],
        run: () => useLayoutStore.getState().toggleRightPane('editor'),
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
        title: 'Toggle Terminal Panel',
        category: 'Terminal',
        shortcut: 'Ctrl+`',
        keywords: ['pty', 'shell', 'bottom'],
        run: () => useLayoutStore.getState().toggleBottomPane(),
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
          useLayoutStore.getState().setBottomPaneOpen(true)
          await useTerminalStore.getState().spawn(wt.path, wt.id)
        },
      },
      {
        id: 'workbench.toggleDiff',
        title: 'Toggle Diff Viewer',
        category: 'Git',
        shortcut: 'Ctrl+Shift+D',
        keywords: ['git', 'changes', 'status', 'review'],
        run: () => useLayoutStore.getState().toggleRightPane('diff'),
      },
      {
        id: 'workbench.toggleDiffMode',
        title: 'Toggle Unified / Side-by-Side Diff View',
        category: 'Git',
        keywords: ['shiki', 'codemirror', 'merge'],
        run: () => {
          const git = useGitStore.getState()
          useLayoutStore.getState().setRightPaneTab('diff')
          git.setViewMode(git.viewMode === 'unified' ? 'side-by-side' : 'unified')
        },
      },
      {
        id: 'workbench.compareBranch',
        title: 'Compare Active Worktree Against Branch',
        category: 'Git',
        keywords: ['branch', 'diff', 'base'],
        run: () => {
          useLayoutStore.getState().setRightPaneTab('diff')
          useGitStore.getState().setScope('branch')
        },
      },
      {
        id: 'workbench.toggleVault',
        title: 'Toggle AI Vault & Insights',
        category: 'Vault',
        shortcut: 'Ctrl+Shift+V',
        keywords: ['search', 'fts5', 'insights', 'memory'],
        run: () => useLayoutStore.getState().toggleRightPane('vault'),
      },
      {
        id: 'workbench.toggleDecisionInbox',
        title: 'Toggle Decision Inbox',
        category: 'Review',
        shortcut: 'Ctrl+Shift+I',
        keywords: ['inbox', 'decision', 'gate', 'review', 'pack'],
        run: () => useLayoutStore.getState().toggleRightPane('inbox'),
      },
      {
        id: 'workbench.toggleInboxExpanded',
        title: 'Expand / Restore Decision Inbox Center-Stage',
        category: 'Review',
        keywords: ['expand', 'wide', 'inbox', 'review'],
        run: () => useLayoutStore.getState().toggleInboxExpanded(),
      },
      {
        id: 'workbench.toggleBotScorecard',
        title: 'Toggle Bot Scorecard & Fleet',
        category: 'Review',
        shortcut: 'Ctrl+Shift+B',
        keywords: ['bots', 'scorecard', 'eval', 'apps', 'campaigns'],
        run: () => useLayoutStore.getState().toggleRightPane('scorecard'),
      },
      {
        id: 'workbench.toggleReviewQueue',
        title: 'Toggle Review Queue & Pressure',
        category: 'Workbench',
        keywords: ['review', 'queue', 'scheduler', 'wip', 'rho'],
        run: () => useLayoutStore.getState().toggleRightPane('review'),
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
      if (key === 'o' && !e.shiftKey && !e.altKey) {
        e.preventDefault()
        void useWorkspaceStore.getState().pickAndRegisterProject()
      } else if (key === 'k' && !e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().toggleCommandPalette()
      } else if (e.key === '`' && !e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().toggleBottomPane()
      } else if (key === 'd' && e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().toggleRightPane('diff')
      } else if (key === 'v' && e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().toggleRightPane('vault')
      } else if (key === 'i' && e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().toggleRightPane('inbox')
      } else if (key === 'b' && e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().toggleRightPane('scorecard')
      } else if (key === 'b' && !e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().toggleSidebar()
      } else if (e.key === ',' && !e.shiftKey && !e.altKey) {
        e.preventDefault()
        useLayoutStore.getState().openSettings()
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
        activeWorktreePath={activeWorktree?.path ?? null}
        error={error}
        onClearError={clearError}
        centerPane={<AgentChatPanel projectId={activeProjectId} worktreeId={activeWorktreeId} />}
      />
      <CommandPalette />
      <SettingsModal />
      <AcpModalHost projectId={activeProjectId} worktreeId={activeWorktreeId} />
    </>
  )
}
