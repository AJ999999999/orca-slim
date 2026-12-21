import type { ReactNode } from 'react'
import { Group, Panel, Separator, useDefaultLayout } from 'react-resizable-panels'
import { BookOpen, Bot, Database, FileCode2, GitCompare, Inbox, ListChecks, Send, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { Sidebar } from './Sidebar'
import { Topbar } from './Topbar'
import { VisibleTerminalPanel } from '../VisibleTerminalPanel'
import { VaultInsightsPanel } from '../VaultInsightsPanel'
import { DiffPanel } from '../diff/DiffPanel'
import { FileEditorPanel } from '../editor/FileEditorPanel'
import { DecisionInboxPanel } from '../review/DecisionInboxPanel'
import { ReviewQueuePanel } from '../ReviewQueuePanel'
import { BotScorecardPanel } from '../bots/BotScorecardPanel'
import { BotHomeChatPanel } from '../bots/BotHomeChatPanel'
import { ActionOutboxPanel } from '../ActionOutboxPanel'
import { MemoryWorkbenchPanel } from '../MemoryWorkbenchPanel'
import { PanelErrorBoundary } from './PanelErrorBoundary'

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
    inboxExpanded,
    activeBotChatId,
    bottomPaneOpen,
    setRightPaneOpen,
    setRightPaneTab,
    setBottomPaneOpen,
  } = useLayoutStore()

  const outerLayoutId = `orca.wb.outer.${sidebarOpen ? 's1' : 's0'}`
  const { defaultLayout: outerDefaultLayout, onLayoutChanged: onOuterLayoutChanged } =
    useDefaultLayout({
      id: outerLayoutId,
      storage: typeof window !== 'undefined' ? window.localStorage : undefined,
    })

  const innerLayoutId = `orca.wb.inner.${rightPaneOpen ? 'r1' : 'r0'}`
  const { defaultLayout: innerDefaultLayout, onLayoutChanged: onInnerLayoutChanged } =
    useDefaultLayout({
      id: innerLayoutId,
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
          <button className="icon-btn" onClick={onClearError} title="Dismiss" aria-label="Dismiss">
            <X size={13} />
          </button>
        </div>
      )}

      <div className="wb-body">
        <Group
          key={outerLayoutId}
          orientation="horizontal"
          defaultLayout={outerDefaultLayout}
          onLayoutChanged={onOuterLayoutChanged}
          className="wb-panel-group"
        >
          {sidebarOpen && (
            <>
              <Panel id="sidebar" defaultSize="20%" minSize="14%" maxSize="34%" className="wb-panel">
                <Sidebar />
              </Panel>
              <Separator className="wb-separator wb-separator-h wb-separator-shell" />
            </>
          )}

          <Panel id="workspace-card" minSize="40%" className="wb-panel">
            <div className={`wb-workspace-slot ${sidebarOpen ? 'has-sidebar' : ''}`}>
              <div className="wb-workspace-card">
                <Group
                  key={innerLayoutId}
                  orientation="horizontal"
                  defaultLayout={innerDefaultLayout}
                  onLayoutChanged={onInnerLayoutChanged}
                  className="wb-panel-group"
                >
                  <Panel id="center-column" minSize="30%" className="wb-panel">
                    <Group
                      key={verticalLayoutId}
                      orientation="vertical"
                      defaultLayout={vDefaultLayout}
                      onLayoutChanged={onVLayoutChanged}
                      className="wb-panel-group"
                    >
                      <Panel id="center-main" minSize="25%" className="wb-panel">
                        <div className="wb-center-pane">
                          <PanelErrorBoundary
                            key={inboxExpanded ? 'inbox-expanded' : activeBotChatId ? `bot-${activeBotChatId}` : 'center'}
                            label="Center pane"
                          >
                            {inboxExpanded ? (
                              <DecisionInboxPanel />
                            ) : activeBotChatId ? (
                              <BotHomeChatPanel />
                            ) : (
                              centerPane
                            )}
                          </PanelErrorBoundary>
                        </div>
                      </Panel>

                      {bottomPaneOpen && (
                        <>
                          <Separator className="wb-separator wb-separator-v" />
                          <Panel
                            id="bottom-terminal"
                            defaultSize="32%"
                            minSize="15%"
                            maxSize="70%"
                            className="wb-panel"
                          >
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

                  {rightPaneOpen && !(inboxExpanded && rightPaneTab === 'inbox') && (
                    <>
                      <Separator className="wb-separator wb-separator-h" />
                      <Panel
                        id="right-pane"
                        defaultSize="35%"
                        minSize="22%"
                        maxSize="58%"
                        className="wb-panel"
                      >
                        <div className="wb-right-pane">
                          <div className="right-pane-header">
                            <div className="right-pane-tabs" role="tablist">
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'editor'}
                                className={`pane-tab ${rightPaneTab === 'editor' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('editor')}
                              >
                                <FileCode2 size={13} />
                                Editor
                              </button>
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'diff'}
                                className={`pane-tab ${rightPaneTab === 'diff' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('diff')}
                              >
                                <GitCompare size={13} />
                                Diff
                              </button>
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'vault'}
                                className={`pane-tab ${rightPaneTab === 'vault' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('vault')}
                              >
                                <Database size={13} />
                                Vault
                              </button>
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'inbox'}
                                className={`pane-tab ${rightPaneTab === 'inbox' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('inbox')}
                              >
                                <Inbox size={13} />
                                Inbox
                              </button>
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'scorecard'}
                                className={`pane-tab ${rightPaneTab === 'scorecard' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('scorecard')}
                              >
                                <Bot size={13} />
                                Bots
                              </button>
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'review'}
                                className={`pane-tab ${rightPaneTab === 'review' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('review')}
                              >
                                <ListChecks size={13} />
                                Review
                              </button>
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'outbox'}
                                className={`pane-tab ${rightPaneTab === 'outbox' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('outbox')}
                              >
                                <Send size={13} />
                                Outbox
                              </button>
                              <button
                                role="tab"
                                aria-selected={rightPaneTab === 'memory'}
                                className={`pane-tab ${rightPaneTab === 'memory' ? 'active' : ''}`}
                                onClick={() => setRightPaneTab('memory')}
                              >
                                <BookOpen size={13} />
                                Memory
                              </button>
                            </div>
                            <button
                              className="icon-btn"
                              onClick={() => setRightPaneOpen(false)}
                              title="Close"
                              aria-label="Close right pane"
                            >
                              <X size={14} />
                            </button>
                          </div>

                          <div className="right-pane-content">
                            <PanelErrorBoundary key={rightPaneTab} label={`${rightPaneTab} panel`}>
                              {rightPaneTab === 'editor' ? (
                                <FileEditorPanel worktreeId={activeWorktreeId} />
                              ) : rightPaneTab === 'diff' ? (
                                <DiffPanel worktreeId={activeWorktreeId} />
                              ) : rightPaneTab === 'inbox' ? (
                                <DecisionInboxPanel />
                              ) : rightPaneTab === 'scorecard' ? (
                                <BotScorecardPanel />
                              ) : rightPaneTab === 'review' ? (
                                <ReviewQueuePanel />
                              ) : rightPaneTab === 'outbox' ? (
                                <ActionOutboxPanel />
                              ) : rightPaneTab === 'memory' ? (
                                <MemoryWorkbenchPanel />
                              ) : (
                                <VaultInsightsPanel activeProjectId={activeProjectId} />
                              )}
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
    </div>
  )
}
