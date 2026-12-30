import { useCallback, useEffect, useState } from 'react'
import { CalendarClock, Play, Plus } from 'lucide-react'
import {
  botScheduleList,
  botScheduleRun,
  botScheduleUpsert,
  type BotScheduleEntry,
} from '../../rpc'
import type { BotId } from '../../types/workbench'

const SCHEDULE_BOTS: BotId[] = ['ea', 'lead', 'worker']

export function SchedulesTab() {
  const [schedules, setSchedules] = useState<BotScheduleEntry[]>([])
  const [botId, setBotId] = useState<BotId>('ea')
  const [label, setLabel] = useState('')
  const [intervalMins, setIntervalMins] = useState(60)
  const [action, setAction] = useState('poll_queue')
  const [notice, setNotice] = useState<string | null>(null)

  const loadSchedules = useCallback(async () => {
    try {
      const rows = await botScheduleList()
      if (Array.isArray(rows)) setSchedules(rows)
    } catch {
      // daemon may be disconnected in headless preview
    }
  }, [])

  const upsertSchedule = useCallback(
    async (entry: {
      bot_id: BotId
      label: string
      interval_mins: number
      action: string
      enabled: boolean
    }) => {
      try {
        await botScheduleUpsert(entry)
        await loadSchedules()
      } catch (err) {
        setNotice(String(err))
      }
    },
    [loadSchedules],
  )

  const runScheduleNow = useCallback(
    async (id: string) => {
      try {
        await botScheduleRun(id)
        await loadSchedules()
      } catch (err) {
        setNotice(String(err))
      }
    },
    [loadSchedules],
  )

  useEffect(() => {
    void loadSchedules()
  }, [loadSchedules])

  const flash = (msg: string) => {
    setNotice(msg)
    window.setTimeout(() => setNotice((cur) => (cur === msg ? null : cur)), 3000)
  }

  return (
    <div className="sched-shell" data-testid="settings-schedules-tab">
      <div className="lg-inset-card sched-note">
        <CalendarClock size={14} style={{ color: 'var(--lg-accent-blue)', flexShrink: 0 }} />
        <span>
          Scheduled bot runs execute in the background and deliver results directly into{' '}
          <strong>Flow Deck</strong>.
        </span>
      </div>

      <div className="lg-inset-card sched-form">
        <select
          className="acp-select sched-select-bot"
          value={botId}
          onChange={(e) => setBotId(e.target.value as BotId)}
          aria-label="Bot runner"
        >
          {SCHEDULE_BOTS.map((id) => (
            <option key={id} value={id}>
              @{id}
            </option>
          ))}
        </select>

        <input
          type="text"
          className="acp-select sched-input-label"
          placeholder="Label (e.g. Morning JIRA triage, Nightly worktree GC)"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
        />

        <input
          type="number"
          className="acp-select sched-input-mins lg-tabular"
          min={1}
          value={intervalMins}
          onChange={(e) => setIntervalMins(Math.max(1, Number(e.target.value) || 60))}
          title="Interval in minutes"
          aria-label="Interval minutes"
        />

        <select
          className="acp-select"
          value={action}
          onChange={(e) => setAction(e.target.value)}
          aria-label="Schedule action"
        >
          <option value="poll_queue">poll_queue</option>
          <option value="worktree_gc">worktree_gc</option>
          <option value="workday_boot">workday_boot</option>
          <option value="sleep_consolidate">sleep_consolidate (45d)</option>
          <option value="daily_digest">daily_digest</option>
          <option value="model_catalog_check">model_catalog_check</option>
        </select>

        <button
          type="button"
          className="fd-btn-indigo sched-add-btn"
          disabled={!label.trim()}
          onClick={() => {
            void upsertSchedule({
              bot_id: botId,
              label: label.trim(),
              interval_mins: intervalMins,
              action,
              enabled: true,
            })
            flash(`Added schedule "${label.trim()}"`)
            setLabel('')
          }}
        >
          <Plus size={12} />
          <span>Add</span>
        </button>
      </div>

      {notice && <div className="hc-inline-hint">{notice}</div>}

      {schedules.length === 0 ? (
        <div className="lg-inset-card fd-card-subtitle">
          No local schedules configured yet. Add one above for nightly worktree hygiene or JIRA support polling.
        </div>
      ) : (
        <div className="sched-list">
          {schedules.map((s) => (
            <div key={s.id} className="lg-inset-card sched-row">
              <div className="sched-row-meta">
                <span className="sched-row-title">{s.label}</span>
                <div className="sched-row-badges">
                  <span className="fd-proof-pill mono">@{s.bot_id}</span>
                  <span className="fd-proof-pill mono">{s.action}</span>
                  <span className="fd-proof-pill lg-tabular">every {s.interval_mins}m</span>
                </div>
                {s.last_run_at && (
                  <span className="fd-card-subtitle lg-tabular">
                    Last run: {new Date(s.last_run_at).toLocaleString()}
                  </span>
                )}
              </div>
              <button
                type="button"
                className="fd-btn-ghost"
                onClick={() => {
                  void runScheduleNow(s.id)
                  flash(`Triggered "${s.label}" — check Flow Deck`)
                }}
              >
                <Play size={11} />
                <span>Run Now</span>
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
