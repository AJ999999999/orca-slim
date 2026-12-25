import { useEffect, useState } from 'react'
import { Bot, ChevronDown, ChevronRight, Users } from 'lucide-react'
import { GROUP_CHAT_ID } from '../../stores/botChatStore'
import { useBotScorecardStore } from '../../stores/botScorecardStore'
import { useLayoutStore } from '../../stores/layoutStore'

export function BotStatusStrip() {
  const { bots, apps, campaigns, daemonUnavailable, refresh } = useBotScorecardStore()
  const activeBotChatId = useLayoutStore((s) => s.activeBotChatId)
  const openBotChat = useLayoutStore((s) => s.openBotChat)
  const setRightPaneTab = useLayoutStore((s) => s.setRightPaneTab)
  const [open, setOpen] = useState(true)

  useEffect(() => {
    void refresh()
  }, [refresh])

  if (daemonUnavailable && bots.length === 0 && apps.length === 0 && campaigns.length === 0) {
    return null
  }

  return (
    <div className="sidebar-section">
      <div className="section-title">
        <button
          type="button"
          className="section-toggle"
          onClick={() => setOpen((v) => !v)}
          aria-expanded={open}
        >
          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          <span>Bots &amp; Fleet</span>
          <span className="sidebar-count">{bots.length}</span>
        </button>
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 'var(--space-0-5)' }}>
          <button
            type="button"
            className="icon-btn"
            style={{ width: 20, height: 20 }}
            title="Open Multi-Bot War Room"
            aria-label="Open Multi-Bot War Room"
            onClick={() => openBotChat(GROUP_CHAT_ID)}
          >
            <Users size={12} />
          </button>
          <button
            type="button"
            className="icon-btn"
            style={{ width: 20, height: 20 }}
            title="Open Bot Scorecard"
            aria-label="Open bot scorecard"
            onClick={() => setRightPaneTab('scorecard')}
          >
            <Bot size={12} />
          </button>
        </div>
      </div>

      {open && (
        <div className="bot-strip-body">
          {bots.length === 0 ? (
            <div className="empty-hint">No bots active.</div>
          ) : (
            <div className="bot-strip-chips">
              {bots.map((bot) => {
                const targetId = `bot:${bot.bot_id}`
                const isActive = activeBotChatId === targetId
                const roleTag = bot.bot_id === 'worker' ? 'dynamic skills' : 'read-only'
                const hoverDetails = [
                  `${bot.display_name} (@${bot.bot_id}) · ${roleTag}`,
                  `${bot.active_items} active · ${bot.review_ready_count} ready`,
                  bot.review_pair ? `Model: ${bot.review_pair}` : null,
                  bot.pending_upgrade ? `Upgrade: ${bot.pending_upgrade.candidate_model}` : null,
                  'Click to open bot conversation',
                ]
                  .filter(Boolean)
                  .join('\n')

                return (
                  <button
                    key={bot.bot_id}
                    type="button"
                    className={`bot-strip-chip ${isActive ? 'active' : ''}`}
                    data-current={isActive ? 'true' : undefined}
                    title={hoverDetails}
                    onClick={() => openBotChat(targetId)}
                  >
                    <span
                      className={`bot-status-dot ${
                        bot.pending_upgrade
                          ? 'busy'
                          : bot.active_items > 0
                            ? 'busy'
                            : 'idle'
                      }`}
                    />
                    <span className="truncate">{bot.display_name}</span>
                    {bot.review_ready_count > 0 ? (
                      <span
                        className="badge badge-accent mono"
                        onClick={(e) => {
                          e.stopPropagation()
                          setRightPaneTab('inbox')
                        }}
                      >
                        {bot.review_ready_count}
                      </span>
                    ) : (
                      <span className="badge badge-muted">
                        {bot.bot_id === 'worker' ? 'pool' : 'ro'}
                      </span>
                    )}
                  </button>
                )
              })}
            </div>
          )}

          {(campaigns.length > 0 || apps.length > 0) && (
            <div className="bot-strip-meta">
              {campaigns.slice(0, 2).map((c) => (
                <button
                  key={c.id}
                  type="button"
                  className="badge badge-accent"
                  style={{ border: 'none', cursor: 'pointer' }}
                  title={c.title}
                  onClick={() => setRightPaneTab('scorecard')}
                >
                  {c.title} ({c.total_items - c.decided_items - c.failed_items})
                </button>
              ))}
              {apps.slice(0, 3).map((a) => (
                <span key={a.app_id} className="badge badge-muted mono" title={a.name}>
                  {a.app_id}
                </span>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
