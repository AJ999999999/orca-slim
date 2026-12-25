import { useEffect, useState } from 'react'
import {
  Activity,
  AppWindow,
  Bot,
  Flag,
  Loader2,
  MessageSquare,
  Play,
  RefreshCw,
  Shield,
  XCircle,
} from 'lucide-react'
import { botApplyModelUpgrade, governanceMetrics, waveList } from '../../rpc'
import { useBotScorecardStore } from '../../stores/botScorecardStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { sanguoBotEmblem } from '../workbench/sanguoAssets'
import type { GovernanceMetrics, WaveRecord } from '../../types/workbench'

type ScorecardTab = 'bots' | 'apps' | 'campaigns'

function formatPercent(rate: number): string {
  if (!Number.isFinite(rate)) return '—'
  return `${(rate * 100).toFixed(1)}%`
}

function formatDurationMs(ms: number): string {
  if (!Number.isFinite(ms)) return '—'
  if (ms < 1000) return `${Math.round(ms)}ms`
  return `${(ms / 1000).toFixed(1)}s`
}

export function BotScorecardPanel() {
  const {
    bots,
    metrics,
    apps,
    campaigns,
    evalSummary,
    loading,
    runningEval,
    daemonUnavailable,
    error,
    clearError,
    refresh,
    runGoldenEval,
  } = useBotScorecardStore()

  const theme = useLayoutStore((s) => s.theme)
  const isSanguo = theme === 'sanguo'
  const tab = useLayoutStore((s) => s.fleetOverviewTab)
  const setTab = useLayoutStore((s) => s.setFleetOverviewTab)
  const setFleetSelection = useLayoutStore((s) => s.setFleetSelection)
  const [waves, setWaves] = useState<WaveRecord[]>([])
  const [govMetrics, setGovMetrics] = useState<GovernanceMetrics | null>(null)
  const [upgradingBot, setUpgradingBot] = useState<string | null>(null)

  useEffect(() => {
    void refresh()
  }, [refresh])

  useEffect(() => {
    if (daemonUnavailable) return
    governanceMetrics()
      .then((res) => setGovMetrics(res))
      .catch(() => setGovMetrics(null))
  }, [daemonUnavailable, loading])

  useEffect(() => {
    if (tab !== 'campaigns' || daemonUnavailable) return
    waveList()
      .then((res) => setWaves(res))
      .catch(() => setWaves([]))
  }, [tab, daemonUnavailable])

  const handleApproveUpgrade = async (
    botId: Parameters<typeof botApplyModelUpgrade>[0]['bot_id'],
    role: string,
    candidate: string,
    evalPassed: boolean,
  ) => {
    setUpgradingBot(botId)
    try {
      await botApplyModelUpgrade({
        bot_id: botId,
        role,
        target_model: candidate,
        eval_passed: evalPassed,
      })
      await refresh()
    } finally {
      setUpgradingBot(null)
    }
  }

  const metricsByBot = new Map(metrics.map((m) => [m.bot_id, m]))

  return (
    <div className="scorecard-panel" data-testid="bot-scorecard-panel">
      <div className="scorecard-toolbar">
        <div className="scorecard-tabs" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'bots'}
            className={`pill-btn ${tab === 'bots' ? 'active' : ''}`}
            onClick={() => setTab('bots')}
          >
            <Bot size={12} /> Bots ({bots.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'apps'}
            className={`pill-btn ${tab === 'apps' ? 'active' : ''}`}
            onClick={() => setTab('apps')}
          >
            <AppWindow size={12} /> Apps ({apps.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'campaigns'}
            className={`pill-btn ${tab === 'campaigns' ? 'active' : ''}`}
            onClick={() => setTab('campaigns')}
          >
            <Flag size={12} /> Campaigns ({campaigns.length})
          </button>
        </div>

        <div className="row-tight">
          <button
            type="button"
            className="secondary"
            disabled={runningEval || daemonUnavailable}
            onClick={() => void runGoldenEval()}
            title="Validate Golden Eval JSON fixtures (schema/consistency check, no live model run)"
          >
            {runningEval ? <Loader2 size={12} className="spin" /> : <Play size={12} />}
            Validate Fixtures
          </button>
          <button
            type="button"
            className="icon-btn"
            disabled={loading}
            onClick={() => void refresh()}
            title="Refresh Scorecard"
            aria-label="Refresh scorecard"
          >
            <RefreshCw size={13} className={loading ? 'spin' : ''} />
          </button>
        </div>
      </div>

      {error && (
        <div className="error-banner compact">
          <span>{error}</span>
          <button type="button" className="icon-btn" onClick={clearError} aria-label="Dismiss error">
            <XCircle size={12} />
          </button>
        </div>
      )}

      {govMetrics && (
        <div
          className="scorecard-eval-banner"
          data-testid="governance-metrics-strip"
          title="Governance friction metrics: ignore / undo / reuse"
        >
          <span className="muted-xs">Ignore:</span>
          <span className="mono">{formatPercent(govMetrics.ignore_rate)}</span>
          <span className="muted-xs">Undo:</span>
          <span className="mono">{formatPercent(govMetrics.undo_rate)}</span>
          <span className="muted-xs">Reuse:</span>
          <span className="mono">
            {govMetrics.reused_global_entries}/{govMetrics.active_global_entries}
          </span>
          {govMetrics.expired_waivers > 0 && (
            <span className="badge badge-red">
              {govMetrics.expired_waivers} expired waiver{govMetrics.expired_waivers === 1 ? '' : 's'}
            </span>
          )}
        </div>
      )}

      {evalSummary && (
        <div className="scorecard-eval-banner" title="Validates Golden Eval JSON fixture self-consistency only; does not run live model evaluations.">
          <Activity size={13} className="muted-icon" />
          <span>Fixture Check:</span>
          <span
            className={`badge ${
              evalSummary.total_cases > 0 && evalSummary.failed_cases === 0
                ? 'badge-green'
                : evalSummary.failed_cases > 0
                  ? 'badge-red'
                  : 'badge-muted'
            }`}
          >
            {evalSummary.total_cases === 0
              ? 'NO CASES'
              : evalSummary.failed_cases === 0
                ? 'PASS'
                : 'FAIL'}
          </span>
          <span className="mono muted-xs">
            {evalSummary.passed_cases}/{evalSummary.total_cases} passed
          </span>
        </div>
      )}

      {daemonUnavailable ? (
        <div className="inbox-empty-state">
          <Bot size={20} className="muted-icon" />
          <div className="inbox-empty-title">Bot scorecard endpoint not active</div>
          <div className="muted-xs">
            Standing bots, metrics, and apps will appear once the daemon exposes <code>bot.list</code>.
          </div>
          <button type="button" className="secondary" onClick={() => void refresh()}>
            Retry
          </button>
        </div>
      ) : (
        <div className="scorecard-body">
          {tab === 'bots' && (
            <div className="scorecard-list">
              {bots.length === 0 && !loading ? (
                <div className="empty-hint">No standing bots registered.</div>
              ) : (
                bots.map((bot) => {
                  const m = metricsByBot.get(bot.bot_id)
                  const streak = Math.max(0, Math.min(20, m?.clean_streak ?? 0))
                  const streakPct = (streak / 20) * 100
                  return (
                    <div key={bot.bot_id} className="scorecard-card">
                      <div className="scorecard-card-header">
                        <div className="row-tight">
                          {isSanguo && (
                            <img
                              src={sanguoBotEmblem(bot.bot_id)}
                              alt=""
                              className="sanguo-inline-emblem"
                            />
                          )}
                          <span className="scorecard-card-title">{bot.display_name}</span>
                          <span className="badge badge-muted mono">{bot.bot_id}</span>
                        </div>
                        <div className="row-tight">
                          <span
                            className={`badge ${bot.bot_id === 'worker' ? 'badge-accent' : 'badge-amber'}`}
                            title={
                              bot.bot_id === 'worker'
                                ? 'Universal worker: profile-bounded authority & dynamic runtime skills'
                                : 'Read-only authority ceiling'
                            }
                          >
                            <Shield size={10} />
                            {bot.bot_id === 'worker' ? 'dynamic skills' : 'read-only'}
                          </span>
                          {bot.review_ready_count > 0 && (
                            <span className="badge badge-accent mono">
                              {bot.review_ready_count} ready
                            </span>
                          )}
                          <span
                            className={`badge ${
                              bot.active_items > 0 ? 'badge-accent' : 'badge-green'
                            }`}
                          >
                            {bot.active_items > 0 ? `${bot.active_items} active` : 'idle'}
                          </span>
                          <button
                            type="button"
                            className="acp-btn acp-btn-ghost acp-btn-xs"
                            onClick={() => setFleetSelection(`bot:${bot.bot_id}`)}
                            title={`Open conversation with @${bot.bot_id}`}
                          >
                            <MessageSquare size={11} />
                            <span>Chat</span>
                          </button>
                        </div>
                      </div>

                      {(bot.review_pair || bot.model_policy || bot.pending_upgrade) && (
                        <div className="row-tight" style={{ flexWrap: 'wrap', gap: 'var(--space-1-5)', marginTop: 4 }}>
                          {bot.review_pair && (
                            <span className="badge badge-muted mono" title="Draft -> Review model pair">
                              {bot.review_pair}
                            </span>
                          )}
                          {bot.model_policy && (
                            <span className="badge badge-muted" title="Model upgrade policy">
                              {bot.model_policy.upgrade_policy}
                            </span>
                          )}
                          {bot.pending_upgrade && (() => {
                            const pu = bot.pending_upgrade
                            const requiresEval =
                              pu.policy === 'propose_after_eval' || pu.policy === 'auto_after_eval'
                            const evalVerified =
                              pu.status === 'ready_for_gate' || pu.status === 'auto_eligible'
                            const canApprove = !requiresEval || evalVerified
                            return (
                              <button
                                type="button"
                                className={`pill-btn mono ${canApprove ? 'active' : ''}`}
                                disabled={upgradingBot === bot.bot_id || !canApprove}
                                title={
                                  canApprove
                                    ? `Approve upgrade ${pu.current_model} -> ${pu.candidate_model} (${pu.status})`
                                    : `Eval required before approving ${pu.candidate_model} (status: ${pu.status})`
                                }
                                onClick={() =>
                                  void handleApproveUpgrade(
                                    bot.bot_id,
                                    pu.role,
                                    pu.candidate_model,
                                    evalVerified,
                                  )
                                }
                              >
                                {upgradingBot === bot.bot_id
                                  ? 'Upgrading...'
                                  : canApprove
                                    ? `Approve ${pu.candidate_model}`
                                    : `Eval needed (${pu.candidate_model})`}
                              </button>
                            )
                          })()}
                        </div>
                      )}

                      <div className="scorecard-metrics-grid">
                        <div className="scorecard-metric">
                          <span className="scorecard-metric-label">False-Pass Rate</span>
                          <span className="scorecard-metric-val mono">
                            {m ? formatPercent(m.false_pass_rate) : '—'}
                          </span>
                        </div>
                        <div className="scorecard-metric">
                          <span className="scorecard-metric-label">False-Escalation Rate</span>
                          <span className="scorecard-metric-val mono">
                            {m ? formatPercent(m.false_escalation_rate) : '—'}
                          </span>
                        </div>
                        <div className="scorecard-metric">
                          <span className="scorecard-metric-label">Root-Cause Hit Rate</span>
                          <span className="scorecard-metric-val mono">
                            {m ? formatPercent(m.root_cause_hit_rate) : '—'}
                          </span>
                        </div>
                        <div className="scorecard-metric">
                          <span className="scorecard-metric-label">Avg Gate Time</span>
                          <span className="scorecard-metric-val mono">
                            {m ? formatDurationMs(m.avg_gate_time_ms) : '—'}
                          </span>
                        </div>
                      </div>

                      <div className="scorecard-streak">
                        <div className="scorecard-streak-header">
                          <span className="muted-xs">Clean Streak</span>
                          <span className="mono muted-xs">{streak} / 20</span>
                        </div>
                        <div className="scorecard-streak-track" aria-label={`Clean streak ${streak} of 20`}>
                          <div
                            className="scorecard-streak-fill"
                            style={{ width: `${streakPct}%` }}
                          />
                        </div>
                      </div>
                    </div>
                  )
                })
              )}
            </div>
          )}

          {tab === 'apps' && (
            <div className="scorecard-list">
              {apps.length === 0 && !loading ? (
                <div className="empty-hint">No apps registered in apps/ yet.</div>
              ) : (
                apps.map((app) => (
                  <div key={app.app_id} className="scorecard-card">
                    <div className="scorecard-card-header">
                      <div className="row-tight">
                        <span className="scorecard-card-title">{app.name}</span>
                        <span className="badge badge-muted mono">{app.app_id}</span>
                        <span className="badge badge-muted">{app.app_kind}</span>
                      </div>
                      {app.locked_by ? (
                        <span className="badge badge-amber mono">locked: {app.locked_by}</span>
                      ) : (
                        <span className="badge badge-green">unlocked</span>
                      )}
                    </div>
                    <div className="inbox-gate-meta">
                      <span className="mono muted-xs">
                        {app.active_work_items} active · {app.pending_gates} pending gates
                      </span>
                    </div>
                  </div>
                ))
              )}
            </div>
          )}

          {tab === 'campaigns' && (
            <div className="scorecard-list">
              {campaigns.length === 0 && !loading ? (
                <div className="empty-hint">No active campaigns in campaigns/ yet.</div>
              ) : (
                campaigns.map((camp) => (
                  <div key={camp.id} className="scorecard-card">
                    <div className="scorecard-card-header">
                      <span className="scorecard-card-title">{camp.title}</span>
                      <span className="badge badge-accent mono">{camp.id}</span>
                    </div>
                    <div className="inbox-gate-meta">
                      <span className="mono muted-xs">
                        {camp.decided_items}/{camp.total_items} decided
                        {camp.failed_items > 0 ? ` · ${camp.failed_items} failed` : ''}
                      </span>
                    </div>
                  </div>
                ))
              )}
              {waves.length > 0 && (
                <>
                  <div className="muted-xs" style={{ marginTop: 8 }}>Waves</div>
                  {waves.map((wave) => (
                    <div key={wave.id} className="scorecard-card">
                      <div className="scorecard-card-header">
                        <div className="row-tight">
                          <span className="scorecard-card-title">{wave.name}</span>
                          <span className="badge badge-muted mono">{wave.campaign_id}</span>
                        </div>
                        <div className="row-tight">
                          <span
                            className={`badge ${
                              wave.state === 'completed'
                                ? 'badge-green'
                                : wave.state === 'rolled_back'
                                  ? 'badge-red'
                                  : 'badge-accent'
                            }`}
                          >
                            {wave.state}
                          </span>
                          <span className={`badge ${wave.soak_passed ? 'badge-green' : 'badge-muted'}`}>
                            {wave.soak_passed ? 'soak OK' : 'soak pending'}
                          </span>
                        </div>
                      </div>
                      <div className="inbox-gate-meta">
                        <span className="mono muted-xs">
                          #{wave.order_index} · {wave.app_ids.length} apps
                        </span>
                      </div>
                    </div>
                  ))}
                </>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
