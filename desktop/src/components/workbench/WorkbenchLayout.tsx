import { Suspense, lazy, useEffect, useState, type ReactNode } from 'react'
import { Group, Panel, Separator, useDefaultLayout } from 'react-resizable-panels'
import { ArrowLeft, Compass, FileCode2, GitCompare, Layers, MessagesSquare, TerminalSquare, Users, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { PanelSkeleton } from '../ui/PanelSkeleton'
import { FlowDeckWorkspace } from '../v2/FlowDeckWorkspace'
import { HelmCommandWorkspace } from '../v2/HelmCommandWorkspace'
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
import { StageSwitcherRibbon } from './StageSwitcherRibbon'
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
  const returnContext = useLayoutStore((s) => s.returnContext)
  const setReturnContext = useLayoutStore((s) => s.setReturnContext)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const setBuildInspectorOpen = useLayoutStore((s) => s.setBuildInspectorOpen)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const setSidebarOpen = useLayoutStore((s) => s.setSidebarOpen)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)
  const toggleTerminalDockMaximized = useLayoutStore((s) => s.toggleTerminalDockMaximized)
  const setDagDrawerOpen = useLayoutStore((s) => s.setDagDrawerOpen)
  const openSettings = useLayoutStore((s) => s.openSettings)
  const openFlowCard = useV2Store((s) => s.openFlowCard)
  const needsYouCount = useV2Store((s) =>
    s.cards.filter((c) => {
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
    }).length,
  )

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

  const isHelm = activeWorkspace === 'helm'
  const isFlow = activeWorkspace === 'flow'
  const isBuild = activeWorkspace === 'build'
  const showTerminal = isBuild && terminalDockOpen

  const handleReturnFromWorkbench = () => {
    if (!returnContext) return
    const ctx = returnContext
    setReturnContext(null)
    if (ctx.from === 'flow' && ctx.cardId) {
      openFlowCard(ctx.cardId)
    } else {
      setActiveWorkspace(ctx.from)
    }
  }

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
          {/* 3-Stage Horizontal Spatial Track: Helm Command ↔ Flow Deck ↔ Focus Workbench */}
          <div className="wb-stage-viewport" data-stage={activeWorkspace}>
            <div className={`wb-stage-track stage-${activeWorkspace}`}>
              <section
                className={`wb-stage-pane ${isHelm ? 'active' : ''}`}
                aria-hidden={!isHelm}
              >
                <PanelErrorBoundary label="Helm Command">
                  <HelmCommandWorkspace />
                </PanelErrorBoundary>
              </section>

              <section
                className={`wb-stage-pane ${isFlow ? 'active' : ''}`}
                aria-hidden={!isFlow}
              >
                <PanelErrorBoundary label="Flow Deck">
                  <FlowDeckWorkspace />
                </PanelErrorBoundary>
              </section>

              <section
                className={`wb-stage-pane ${isBuild ? 'active' : ''}`}
                aria-hidden={!isBuild}
              >
                {returnContext && (
                  <div className="wb-return-bar" data-testid="workbench-return-bar">
                    <button
                      type="button"
                      className="wb-return-btn"
                      onClick={handleReturnFromWorkbench}
                    >
                      <ArrowLeft size={13} />
                      <span className="mono">
                        Back to {returnContext.taskKey || (returnContext.from === 'helm' ? 'Helm' : 'Flow Deck')}
                      </span>
                      {returnContext.title && (
                        <span className="truncate muted-xs">· {returnContext.title}</span>
                      )}
                      <span className="wb-return-kbd">Alt+←</span>
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      onClick={() => setReturnContext(null)}
                      aria-label="Dismiss return bar"
                    >
                      <X size={12} />
                    </button>
                  </div>
                )}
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
              </section>
            </div>
          </div>
        </div>
      </div>

      {/* Mobile Bottom Safe-Area Segmented Nav (visible <= 639px) */}
      <nav className="fd-mobile-bottom-nav" data-testid="mobile-bottom-nav" aria-label="Primary navigation">
        <button
          type="button"
          className={`fd-mobile-nav-btn ${activeWorkspace === 'helm' ? 'active' : ''}`}
          onClick={() => setActiveWorkspace('helm')}
        >
          <Compass size={16} />
          <span>Helm</span>
        </button>
        <button
          type="button"
          className={`fd-mobile-nav-btn ${activeWorkspace === 'flow' ? 'active' : ''}`}
          onClick={() => setActiveWorkspace('flow')}
        >
          <Layers size={16} />
          <span>Flow{needsYouCount > 0 ? ` (${needsYouCount})` : ''}</span>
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

      <StageSwitcherRibbon />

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
