import { Suspense, lazy, useEffect, useState, type ReactNode } from 'react'
import { Group, Panel, Separator, useDefaultLayout } from 'react-resizable-panels'
import { FileCode2, GitCompare, Layers, MessagesSquare, TerminalSquare, Users, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { PanelSkeleton } from '../ui/PanelSkeleton'
import { FlowDeckWorkspace } from '../v2/FlowDeckWorkspace'
import {
  LazyBotHomeChatPanel,
  LazyDiffPanel,
  LazyFileEditorPanel,
  LazyVisibleTerminalPanel,
  LazyWorktreeCreateDialog,
  loadBotHomeChatPanel,
  loadDiffPanel,
  loadFileEditorPanel,
  prefetchChunk,
} from './lazyChunks'
import { PanelErrorBoundary } from './PanelErrorBoundary'
import { Sidebar } from './Sidebar'
import { StatusBar } from './StatusBar'
import { Topbar } from './Topbar'

const LazyCampaignDagView = lazy(() =>
  import('../v2/CampaignDagView').then((m) => ({ default: m.CampaignDagView })),
)

interface Props {
  activeProjectId: string | null
  activeWorktreeId: string | null
  activeWorktreePath: string | null
  error: string | null
  onClearError: () => void
  centerPane: ReactNode
}

export function WorkbenchLayout({
  activeWorktreeId,
  activeWorktreePath,
  error,
  onClearError,
  centerPane,
}: Props) {
  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const sidebarOpen = useLayoutStore((s) => s.sidebarOpen)
  const buildInspectorOpen = useLayoutStore((s) => s.buildInspectorOpen)
  const buildInspectorTab = useLayoutStore((s) => s.buildInspectorTab)
  const terminalDockOpen = useLayoutStore((s) => s.terminalDockOpen)
  const terminalDockMaximized = useLayoutStore((s) => s.terminalDockMaximized)
  const dagDrawerOpen = useLayoutStore((s) => s.dagDrawerOpen)
  const worktreeDialogMode = useLayoutStore((s) => s.worktreeDialogMode)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const setBuildInspectorOpen = useLayoutStore((s) => s.setBuildInspectorOpen)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const setSidebarOpen = useLayoutStore((s) => s.setSidebarOpen)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)
  const toggleTerminalDockMaximized = useLayoutStore((s) => s.toggleTerminalDockMaximized)
  const setDagDrawerOpen = useLayoutStore((s) => s.setDagDrawerOpen)
  const openSettings = useLayoutStore((s) => s.openSettings)

  const [isCompactViewport, setIsCompactViewport] = useState<boolean>(() =>
    typeof window !== 'undefined' ? window.matchMedia('(max-width: 639px)').matches : false,
  )

  useEffect(() => {
    if (typeof window === 'undefined') return
    const mq = window.matchMedia('(max-width: 639px)')
    const onChange = (e: MediaQueryListEvent) => {
      setIsCompactViewport(e.matches)
      if (e.matches) setSidebarOpen(false)
    }
    setIsCompactViewport(mq.matches)
    if (mq.matches) setSidebarOpen(false)
    mq.addEventListener('change', onChange)
    return () => mq.removeEventListener('change', onChange)
  }, [setSidebarOpen])

  const outerLayoutId = `orca.wb.v2.outer.${sidebarOpen ? 's1' : 's0'}`
  const { defaultLayout: outerDefaultLayout, onLayoutChanged: onOuterLayoutChanged } =
    useDefaultLayout({
      id: outerLayoutId,
      storage: typeof window !== 'undefined' ? window.localStorage : undefined,
    })

  const innerLayoutId = `orca.wb.v2.inner.${buildInspectorOpen ? 'r1' : 'r0'}`
  const { defaultLayout: innerDefaultLayout, onLayoutChanged: onInnerLayoutChanged } =
    useDefaultLayout({
      id: innerLayoutId,
      storage: typeof window !== 'undefined' ? window.localStorage : undefined,
    })

  const verticalLayoutId = `orca.wb.v2.vert.${terminalDockOpen ? 't1' : 't0'}`
  const { defaultLayout: verticalDefaultLayout, onLayoutChanged: onVerticalLayoutChanged } =
    useDefaultLayout({
      id: verticalLayoutId,
      storage: typeof window !== 'undefined' ? window.localStorage : undefined,
    })

  const isBuild = activeWorkspace === 'build'
  const showTerminal = isBuild && terminalDockOpen

  return (
    <div className="wb-shell" data-testid="workbench-shell" data-workspace={activeWorkspace}>
      <Topbar />

      {error && (
        <div className="wb-error-bar">
          <span>{error}</span>
          <button
            type="button"
            className="icon-btn"
            onClick={onClearError}
            title="Dismiss"
            aria-label="Dismiss"
          >
            <X size={13} />
          </button>
        </div>
      )}

      <div className="wb-main-row">
        <div className="wb-body">
          {/* Primary Default View: Flow Deck */}
          <div
            className="wb-workspace-layer"
            style={{ display: isBuild ? 'none' : 'flex' }}
            aria-hidden={isBuild}
          >
            <PanelErrorBoundary label="Flow Deck">
              <FlowDeckWorkspace />
            </PanelErrorBoundary>
          </div>

          {/* Secondary View: Focus Workbench (Chat + Diff/Editor/War Room + Terminal Dock) */}
          <div
            className="wb-workspace-layer"
            style={{ display: isBuild ? 'flex' : 'none' }}
            aria-hidden={!isBuild}
          >
            {isCompactViewport ? (
              <div className="wb-workspace-slot" style={{ width: '100%' }}>
                <div className="wb-workspace-card">
                  {buildInspectorOpen ? (
                    <div className="wb-right-pane">
                      <div className="right-pane-header">
                        <div className="row-tight" role="tablist" aria-label="Build inspector">
                          <button
                            type="button"
                            role="tab"
                            aria-selected={buildInspectorTab === 'diff'}
                            className={`pane-tab ${buildInspectorTab === 'diff' ? 'active' : ''}`}
                            onClick={() => openBuildInspector('diff')}
                          >
                            <GitCompare size={12} />
                            <span>Diff</span>
                          </button>
                          <button
                            type="button"
                            role="tab"
                            aria-selected={buildInspectorTab === 'editor'}
                            className={`pane-tab ${buildInspectorTab === 'editor' ? 'active' : ''}`}
                            onClick={() => openBuildInspector('editor')}
                          >
                            <FileCode2 size={12} />
                            <span>Editor</span>
                          </button>
                          <button
                            type="button"
                            role="tab"
                            aria-selected={buildInspectorTab === 'war-room'}
                            className={`pane-tab ${buildInspectorTab === 'war-room' ? 'active' : ''}`}
                            onClick={() => openBuildInspector('war-room')}
                          >
                            <Users size={12} />
                            <span>War Room</span>
                          </button>
                        </div>
                        <button
                          type="button"
                          className="icon-btn"
                          onClick={() => setBuildInspectorOpen(false)}
                          title="Close inspector"
                          aria-label="Close inspector"
                        >
                          <X size={14} />
                        </button>
                      </div>
                      <div className="right-pane-content">
                        {isBuild && (
                          <PanelErrorBoundary key={buildInspectorTab} label={`${buildInspectorTab} inspector`}>
                            <Suspense fallback={<PanelSkeleton variant="inspector" label={`Loading ${buildInspectorTab}`} />}>
                              {buildInspectorTab === 'diff' && <LazyDiffPanel worktreeId={activeWorktreeId} />}
                              {buildInspectorTab === 'editor' && <LazyFileEditorPanel worktreeId={activeWorktreeId} />}
                              {buildInspectorTab === 'war-room' && <LazyBotHomeChatPanel />}
                            </Suspense>
                          </PanelErrorBoundary>
                        )}
                      </div>
                    </div>
                  ) : (
                    <div className="wb-center-pane">
                      <PanelErrorBoundary label="Agent Chat">{centerPane}</PanelErrorBoundary>
                    </div>
                  )}
                </div>
                {sidebarOpen && (
                  <div
                    className="wb-mobile-drawer-backdrop"
                    onClick={() => setSidebarOpen(false)}
                    data-testid="mobile-sidebar-drawer"
                  >
                    <div className="wb-mobile-drawer-panel" onClick={(e) => e.stopPropagation()}>
                      <Sidebar />
                    </div>
                  </div>
                )}
              </div>
            ) : (
              <Group
                key={outerLayoutId}
                orientation="horizontal"
                defaultLayout={outerDefaultLayout}
                onLayoutChanged={onOuterLayoutChanged}
                className="wb-panel-group"
              >
                {sidebarOpen && (
                  <>
                    <Panel id="sidebar" defaultSize="19%" minSize="14%" maxSize="32%" className="wb-panel">
                      <Sidebar />
                    </Panel>
                    <Separator className="wb-separator wb-separator-h wb-separator-shell" />
                  </>
                )}

                <Panel id="workspace-card" minSize="42%" className="wb-panel">
                  <div className={`wb-workspace-slot ${sidebarOpen ? 'has-sidebar' : ''}`}>
                    <div className="wb-workspace-card">
                      <Group
                        key={innerLayoutId}
                        orientation="horizontal"
                        defaultLayout={innerDefaultLayout}
                        onLayoutChanged={onInnerLayoutChanged}
                        className="wb-panel-group"
                      >
                        <Panel id="center-column" minSize="32%" className="wb-panel">
                          <div className="wb-center-pane">
                            {showTerminal && terminalDockMaximized ? (
                              <PanelErrorBoundary label="Terminal dock">
                                <Suspense fallback={<PanelSkeleton variant="terminal" label="Loading terminal" />}>
                                  <LazyVisibleTerminalPanel
                                    worktreeId={activeWorktreeId}
                                    worktreePath={activeWorktreePath}
                                    maximized
                                    onToggleMaximize={toggleTerminalDockMaximized}
                                    onClose={() => setTerminalDockOpen(false)}
                                  />
                                </Suspense>
                              </PanelErrorBoundary>
                            ) : showTerminal ? (
                              <Group
                                key={verticalLayoutId}
                                orientation="vertical"
                                defaultLayout={verticalDefaultLayout}
                                onLayoutChanged={onVerticalLayoutChanged}
                                className="wb-panel-group"
                              >
                                <Panel id="chat-stage" defaultSize="66%" minSize="26%" className="wb-panel">
                                  <PanelErrorBoundary label="Agent Chat">
                                    {centerPane}
                                  </PanelErrorBoundary>
                                </Panel>
                                <Separator className="wb-separator wb-separator-v" />
                                <Panel id="terminal-dock" defaultSize="34%" minSize="16%" maxSize="72%" className="wb-panel">
                                  <PanelErrorBoundary label="Terminal dock">
                                    <Suspense fallback={<PanelSkeleton variant="terminal" label="Loading terminal" />}>
                                      <LazyVisibleTerminalPanel
                                        worktreeId={activeWorktreeId}
                                        worktreePath={activeWorktreePath}
                                        maximized={false}
                                        onToggleMaximize={toggleTerminalDockMaximized}
                                        onClose={() => setTerminalDockOpen(false)}
                                      />
                                    </Suspense>
                                  </PanelErrorBoundary>
                                </Panel>
                              </Group>
                            ) : (
                              <PanelErrorBoundary label="Agent Chat">{centerPane}</PanelErrorBoundary>
                            )}
                          </div>
                        </Panel>

                        {buildInspectorOpen && (
                          <>
                            <Separator className="wb-separator wb-separator-h" />
                            <Panel
                              id="right-inspector"
                              defaultSize="40%"
                              minSize="24%"
                              maxSize="62%"
                              className="wb-panel"
                            >
                              <div className="wb-right-pane">
                                <div className="right-pane-header">
                                  <div className="row-tight" role="tablist" aria-label="Build inspector">
                                    <button
                                      type="button"
                                      role="tab"
                                      aria-selected={buildInspectorTab === 'diff'}
                                      className={`pane-tab ${buildInspectorTab === 'diff' ? 'active' : ''}`}
                                      onMouseEnter={() => prefetchChunk('diff', loadDiffPanel)}
                                      onClick={() => openBuildInspector('diff')}
                                    >
                                      <GitCompare size={12} />
                                      <span>Diff</span>
                                    </button>
                                    <button
                                      type="button"
                                      role="tab"
                                      aria-selected={buildInspectorTab === 'editor'}
                                      className={`pane-tab ${buildInspectorTab === 'editor' ? 'active' : ''}`}
                                      onMouseEnter={() => prefetchChunk('editor', loadFileEditorPanel)}
                                      onClick={() => openBuildInspector('editor')}
                                    >
                                      <FileCode2 size={12} />
                                      <span>Editor</span>
                                    </button>
                                    <button
                                      type="button"
                                      role="tab"
                                      aria-selected={buildInspectorTab === 'war-room'}
                                      className={`pane-tab ${buildInspectorTab === 'war-room' ? 'active' : ''}`}
                                      onMouseEnter={() => prefetchChunk('war-room', loadBotHomeChatPanel)}
                                      onClick={() => openBuildInspector('war-room')}
                                    >
                                      <Users size={12} />
                                      <span>War Room</span>
                                    </button>
                                  </div>

                                  <button
                                    type="button"
                                    className="icon-btn"
                                    onClick={() => setBuildInspectorOpen(false)}
                                    title="Close inspector"
                                    aria-label="Close inspector"
                                  >
                                    <X size={14} />
                                  </button>
                                </div>

                                <div className="right-pane-content">
                                  {isBuild ? (
                                    <PanelErrorBoundary key={buildInspectorTab} label={`${buildInspectorTab} inspector`}>
                                      <Suspense
                                        fallback={
                                          <PanelSkeleton
                                            variant="inspector"
                                            label={`Loading ${buildInspectorTab}`}
                                          />
                                        }
                                      >
                                        {buildInspectorTab === 'editor' ? (
                                          <LazyFileEditorPanel worktreeId={activeWorktreeId} />
                                        ) : buildInspectorTab === 'war-room' ? (
                                          <LazyBotHomeChatPanel />
                                        ) : (
                                          <LazyDiffPanel worktreeId={activeWorktreeId} />
                                        )}
                                      </Suspense>
                                    </PanelErrorBoundary>
                                  ) : null}
                                </div>
                              </div>
                            </Panel>
                          </>
                        )}
                      </Group>
                    </div>
                  </div>
                </Panel>
              </Group>
            )}
          </div>
        </div>
      </div>

      {/* Mobile Bottom Safe-Area Segmented Nav (visible <= 639px) */}
      <nav className="fd-mobile-bottom-nav" data-testid="mobile-bottom-nav" aria-label="Primary navigation">
        <button
          type="button"
          className={`fd-mobile-nav-btn ${activeWorkspace === 'flow' ? 'active' : ''}`}
          onClick={() => setActiveWorkspace('flow')}
        >
          <Layers size={16} />
          <span>Flow</span>
        </button>
        <button
          type="button"
          className={`fd-mobile-nav-btn ${activeWorkspace === 'build' ? 'active' : ''}`}
          onClick={() => setActiveWorkspace('build')}
        >
          <TerminalSquare size={16} />
          <span>Focus</span>
        </button>
        <button
          type="button"
          className="fd-mobile-nav-btn"
          onClick={() => openSettings('project')}
        >
          <MessagesSquare size={16} />
          <span>Sessions</span>
        </button>
      </nav>

      {/* Lazy Right-Side Campaign Live DAG Inspect Drawer */}
      {dagDrawerOpen && (
        <div
          className="fd-drawer-backdrop"
          data-testid="dag-inspect-drawer"
          onClick={() => setDagDrawerOpen(false)}
        >
          <div className="fd-dag-drawer lg-glass-overlay" onClick={(e) => e.stopPropagation()}>
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
              <h2 className="modal-title" style={{ margin: 0 }}>
                Campaign Live DAG
              </h2>
              <button
                type="button"
                className="icon-btn"
                onClick={() => setDagDrawerOpen(false)}
                aria-label="Close Campaign DAG drawer"
              >
                <X size={16} />
              </button>
            </div>
            <PanelErrorBoundary label="Campaign Live DAG">
              <Suspense fallback={<PanelSkeleton variant="workspace" label="Loading DAG" />}>
                <LazyCampaignDagView onShowCards={() => setDagDrawerOpen(false)} />
              </Suspense>
            </PanelErrorBoundary>
          </div>
        </div>
      )}

      <StatusBar />

      {worktreeDialogMode !== 'none' && (
        <Suspense fallback={null}>
          <LazyWorktreeCreateDialog />
        </Suspense>
      )}
      <ConfirmDialog />
    </div>
  )
}
