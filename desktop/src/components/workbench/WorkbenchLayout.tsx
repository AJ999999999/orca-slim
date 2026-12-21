import { Suspense, type ReactNode } from 'react'
import { Group, Panel, Separator, useDefaultLayout } from 'react-resizable-panels'
import { FileCode2, GitCompare, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { PanelSkeleton } from '../ui/PanelSkeleton'
import { ActivityRail } from './ActivityRail'
import {
  LazyDiffPanel,
  LazyFileEditorPanel,
  LazyFleetWorkspace,
  LazyMemoryWorkspace,
  LazyTriageWorkspace,
  LazyVisibleTerminalPanel,
  LazyWorktreeCreateDialog,
  loadDiffPanel,
  loadFileEditorPanel,
  prefetchChunk,
} from './lazyChunks'
import { PanelErrorBoundary } from './PanelErrorBoundary'
import { Sidebar } from './Sidebar'
import { StatusBar } from './StatusBar'
import { Topbar } from './Topbar'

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
  const worktreeDialogMode = useLayoutStore((s) => s.worktreeDialogMode)
  const setBuildInspectorOpen = useLayoutStore((s) => s.setBuildInspectorOpen)
  const openBuildInspector = useLayoutStore((s) => s.openBuildInspector)
  const setTerminalDockOpen = useLayoutStore((s) => s.setTerminalDockOpen)
  const toggleTerminalDockMaximized = useLayoutStore((s) => s.toggleTerminalDockMaximized)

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
        <ActivityRail />

        <div className="wb-body">
          {/* Layer 1A: Build Workspace (kept mounted to preserve chat scroll/state; terminal strictly unmounts when hidden) */}
          <div
            className="wb-workspace-layer"
            style={{ display: isBuild ? 'flex' : 'none' }}
            aria-hidden={!isBuild}
          >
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
                                    ) : (
                                      <LazyDiffPanel worktreeId={activeWorktreeId} />
                                    )}
                                  </Suspense>
                                </PanelErrorBoundary>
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
          </div>

          {/* Layer 1B: Full-Canvas Control Plane Workspaces (strictly lazy-loaded on demand) */}
          {!isBuild && (
            <div className="wb-workspace-slot wb-workspace-slot-full">
              <div className="wb-workspace-card">
                <PanelErrorBoundary key={activeWorkspace} label={`${activeWorkspace} workspace`}>
                  <Suspense fallback={<PanelSkeleton variant="workspace" label={`Loading ${activeWorkspace}`} />}>
                    {activeWorkspace === 'triage' ? (
                      <LazyTriageWorkspace />
                    ) : activeWorkspace === 'fleet' ? (
                      <LazyFleetWorkspace />
                    ) : (
                      <LazyMemoryWorkspace />
                    )}
                  </Suspense>
                </PanelErrorBoundary>
              </div>
            </div>
          )}
        </div>
      </div>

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
