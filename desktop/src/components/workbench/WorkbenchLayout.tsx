import type { ReactNode } from 'react'
import { Group, Panel, Separator, useDefaultLayout } from 'react-resizable-panels'
import { Database, GitCompare, ListChecks, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { Sidebar } from './Sidebar'
import { Topbar } from './Topbar'
import { VisibleTerminalPanel } from '../VisibleTerminalPanel'
import { VaultInsightsPanel } from '../VaultInsightsPanel'
import { ReviewQueuePanel } from '../ReviewQueuePanel'
import { DiffPanel } from '../diff/DiffPanel'

interface Props {
  activeProjectId: string | null
  activeWorktreeId: string | null
  activeWorktreePath: string | null
  error: string | null
  onClearError: () => void
  centerPane: ReactNode
}

export function WorkbenchLayout({
  activeProjectId,
  activeWorktreeId,
  activeWorktreePath,
  error,
  onClearError,
  centerPane,
}: Props) {
  const {
    sidebarOpen,
    rightPaneOpen,
    rightPaneTab,
    bottomPaneOpen,
    setRightPaneOpen,
    setRightPaneTab,
    setBottomPaneOpen,
  } = useLayoutStore()

  const horizontalLayoutId = `orca.wb.h.${sidebarOpen ? 's1' : 's0'}.${rightPaneOpen ? 'r1' : 'r0'}`
  const { defaultLayout: hDefaultLayout, onLayoutChanged: onHLayoutChanged } = useDefaultLayout({
    id: horizontalLayoutId,
    storage: typeof window !== 'undefined' ? window.localStorage : undefined,
  })

  const verticalLayoutId = `orca.wb.v.${bottomPaneOpen ? 'b1' : 'b0'}`
  const { defaultLayout: vDefaultLayout, onLayoutChanged: onVLayoutChanged } = useDefaultLayout({
    id: verticalLayoutId,
    storage: typeof window !== 'undefined' ? window.localStorage : undefined,
  })

  return (
    <div className="wb-shell" data-testid="workbench-shell">
      <Topbar />

      {error && (
        <div className="wb-error-bar">
          <span>{error}</span>
          <button className="icon-btn" onClick={onClearError} title="Dismiss">
            <X size={13} />
          </button>
        </div>
      )}

      <div className="wb-body">
        <Group
          key={horizontalLayoutId}
          orientation="horizontal"
          defaultLayout={hDefaultLayout}
          onLayoutChanged={onHLayoutChanged}
          className="wb-panel-group"
        >
          {sidebarOpen && (
            <>
              <Panel id="sidebar" defaultSize="20%" minSize="14%" maxSize="36%" className="wb-panel">
                <Sidebar />
              </Panel>
              <Separator className="wb-separator wb-separator-h" />
            </>
          )}

          <Panel id="center-column" minSize="30%" className="wb-panel">
            <Group
              key={verticalLayoutId}
              orientation="vertical"
              defaultLayout={vDefaultLayout}
              onLayoutChanged={onVLayoutChanged}
              className="wb-panel-group"
            >
              <Panel id="center-main" minSize="25%" className="wb-panel">
                <div className="wb-center-pane">{centerPane}</div>
              </Panel>

              {bottomPaneOpen && (
                <>
                  <Separator className="wb-separator wb-separator-v" />
                  <Panel id="bottom-terminal" defaultSize="32%" minSize="15%" maxSize="70%" className="wb-panel">
                    <VisibleTerminalPanel
                      worktreeId={activeWorktreeId}
                      worktreePath={activeWorktreePath}
                      onClose={() => setBottomPaneOpen(false)}
                    />
                  </Panel>
                </>
              )}
            </Group>
          </Panel>

          {rightPaneOpen && (
            <>
              <Separator className="wb-separator wb-separator-h" />
              <Panel id="right-pane" defaultSize="34%" minSize="22%" maxSize="60%" className="wb-panel">
                <div className="wb-right-pane">
                  <div className="right-pane-header">
                    <div className="right-pane-tabs">
                      <button
                        className={`pane-tab ${rightPaneTab === 'diff' ? 'active' : ''}`}
                        onClick={() => setRightPaneTab('diff')}
                      >
                        <GitCompare size={13} />
                        Diff
                      </button>
                      <button
                        className={`pane-tab ${rightPaneTab === 'vault' ? 'active' : ''}`}
                        onClick={() => setRightPaneTab('vault')}
                      >
                        <Database size={13} />
                        Vault & Insights
                      </button>
                      <button
                        className={`pane-tab ${rightPaneTab === 'review' ? 'active' : ''}`}
                        onClick={() => setRightPaneTab('review')}
                      >
                        <ListChecks size={13} />
                        Review
                      </button>
                    </div>
                    <button
                      className="icon-btn"
                      onClick={() => setRightPaneOpen(false)}
                      title="Close Right Pane"
                    >
                      <X size={14} />
                    </button>
                  </div>

                  <div className="right-pane-content">
                    {rightPaneTab === 'diff' ? (
                      <DiffPanel worktreeId={activeWorktreeId} />
                    ) : rightPaneTab === 'review' ? (
                      <ReviewQueuePanel />
                    ) : (
                      <VaultInsightsPanel activeProjectId={activeProjectId} />
                    )}
                  </div>
                </div>
              </Panel>
            </>
          )}
        </Group>
      </div>
    </div>
  )
}
