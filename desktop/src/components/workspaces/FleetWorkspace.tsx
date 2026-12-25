import { useEffect } from 'react'
import { BarChart3, Bot, GitFork, RefreshCw, Users } from 'lucide-react'
import { GROUP_CHAT_ID, useBotChatStore } from '../../stores/botChatStore'
import { useBotScorecardStore } from '../../stores/botScorecardStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { BotHomeChatPanel } from '../bots/BotHomeChatPanel'
import { BotScorecardPanel } from '../bots/BotScorecardPanel'
import { PanelErrorBoundary } from '../workbench/PanelErrorBoundary'
import { SANGUO_ASSETS, sanguoBotEmblem } from '../workbench/sanguoAssets'

export function FleetWorkspace() {
  const fleetSelection = useLayoutStore((s) => s.fleetSelection)
  const theme = useLayoutStore((s) => s.theme)
  const isSanguo = theme === 'sanguo'
  const setFleetSelection = useLayoutStore((s) => s.setFleetSelection)
  const openTriage = useLayoutStore((s) => s.openTriage)

  const { bots, apps, campaigns, loading, refresh } = useBotScorecardStore()
  const threads = useBotChatStore((s) => s.threads)

  // Wave 3 on-demand hydration: fetch fleet details only when Fleet workspace opens
  useEffect(() => {
    void refresh()
  }, [refresh])

  const forkThreads = Object.keys(threads).filter((id) => id.startsWith('fork:'))

  return (
    <div className="ws-split" data-testid="fleet-workspace">
      <aside className="ws-master" aria-label="Fleet navigation">
        <div className="ws-master-head">
          <span className="section-heading">Fleet</span>
          <button
            type="button"
            className="icon-btn"
            style={{ width: 22, height: 22 }}
            disabled={loading}
            onClick={() => void refresh()}
            title="Refresh Fleet"
            aria-label="Refresh fleet"
          >
            <RefreshCw size={12} className={loading ? 'spin' : ''} />
          </button>
        </div>

        <div className="ws-master-scroll">
          <div className="ws-master-group">
            <button
              type="button"
              className={`ws-master-row ${fleetSelection === 'overview' ? 'active' : ''}`}
              onClick={() => setFleetSelection('overview')}
            >
              <BarChart3 size={13} className="muted-icon" />
              <span className="truncate" style={{ flex: 1 }}>
                Scorecard &amp; Overview
              </span>
              {(apps.length > 0 || campaigns.length > 0) && (
                <span className="badge badge-muted mono">{apps.length}</span>
              )}
            </button>

            <button
              type="button"
              className={`ws-master-row ${fleetSelection === GROUP_CHAT_ID ? 'active' : ''}`}
              onClick={() => setFleetSelection(GROUP_CHAT_ID)}
            >
              {isSanguo ? (
                <img src={SANGUO_ASSETS.fleet} alt="" className="sanguo-inline-emblem" />
              ) : (
                <Users size={13} className="muted-icon" />
              )}
              <span className="truncate" style={{ flex: 1 }}>
                {isSanguo ? '中军帐 · War Room' : 'Multi-Bot War Room'}
              </span>
              {(threads[GROUP_CHAT_ID]?.length ?? 0) > 0 && (
                <span className="badge badge-muted mono">{threads[GROUP_CHAT_ID].length}</span>
              )}
            </button>
          </div>

          <div className="ws-master-divider" />

          <div className="ws-master-group">
            <div className="ws-master-label">
              <span>Standing Bots</span>
              <span className="mono">{bots.length}</span>
            </div>

            {bots.length === 0 && !loading ? (
              <div className="muted-xs" style={{ padding: 'var(--space-1) var(--space-2)' }}>
                No standing bots registered.
              </div>
            ) : (
              bots.map((bot) => {
                const targetId = `bot:${bot.bot_id}`
                const active = fleetSelection === targetId
                const dotClass =
                  bot.pending_upgrade || bot.active_items > 0 ? 'busy' : 'idle'
                return (
                  <button
                    key={bot.bot_id}
                    type="button"
                    className={`ws-master-row ${active ? 'active' : ''}`}
                    onClick={() => setFleetSelection(targetId)}
                    title={`${bot.display_name} (@${bot.bot_id}) · ${bot.active_items} active · ${bot.review_ready_count} ready`}
                  >
                    <span className={`bot-status-dot ${dotClass}`} />
                    {isSanguo ? (
                      <img src={sanguoBotEmblem(bot.bot_id)} alt="" className="sanguo-inline-emblem" />
                    ) : (
                      <Bot size={12} className="muted-icon" />
                    )}
                    <span className="truncate" style={{ flex: 1 }}>
                      {bot.display_name}
                    </span>
                    {bot.review_ready_count > 0 ? (
                      <span
                        className="badge badge-amber mono"
                        title="Open pending gates in Triage"
                        onClick={(e) => {
                          e.stopPropagation()
                          openTriage('gates')
                        }}
                      >
                        {bot.review_ready_count}
                      </span>
                    ) : (
                      <span className="badge badge-muted mono">@{bot.bot_id}</span>
                    )}
                  </button>
                )
              })
            )}
          </div>

          {forkThreads.length > 0 && (
            <>
              <div className="ws-master-divider" />
              <div className="ws-master-group">
                <div className="ws-master-label">
                  <span>Forked Threads</span>
                  <span className="mono">{forkThreads.length}</span>
                </div>
                {forkThreads.map((fid) => (
                  <button
                    key={fid}
                    type="button"
                    className={`ws-master-row ${fleetSelection === fid ? 'active' : ''}`}
                    onClick={() => setFleetSelection(fid)}
                  >
                    <GitFork size={12} className="muted-icon" />
                    <span className="truncate mono" style={{ flex: 1 }}>
                      {fid.replace(/^fork:/, '')}
                    </span>
                    <span className="badge badge-muted mono">{threads[fid]?.length ?? 0}</span>
                  </button>
                ))}
              </div>
            </>
          )}
        </div>
      </aside>

      <div className="ws-stage">
        <PanelErrorBoundary key={fleetSelection} label="Fleet stage">
          {fleetSelection === 'overview' ? <BotScorecardPanel /> : <BotHomeChatPanel />}
        </PanelErrorBoundary>
      </div>
    </div>
  )
}
