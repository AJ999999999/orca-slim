import { useState } from 'react'
import { Plus, Save } from 'lucide-react'
import { useV2Store } from '../../stores/v2Store'
import type { V2BotManifest, V2BotPermission, V2Difficulty } from '../../types/v2'

export function BotStudioPanel() {
  const bots = useV2Store((s) => s.bots)
  const selectedBotId = useV2Store((s) => s.selectedBotId)
  const setSelectedBotId = useV2Store((s) => s.setSelectedBotId)
  const toggleBot = useV2Store((s) => s.toggleBot)
  const saveBot = useV2Store((s) => s.saveBot)

  const current = bots.find((b) => b.id === selectedBotId) ?? bots[0]
  const [draft, setDraft] = useState<V2BotManifest>(current)

  const selectAndLoad = (bot: V2BotManifest) => {
    setSelectedBotId(bot.id)
    setDraft(bot)
  }

  const createNew = () => {
    const id = `custom_${bots.length + 1}`
    const created: V2BotManifest = {
      id,
      name: `Custom Bot ${bots.length + 1}`,
      icon: 'bot',
      color: 'gray',
      enabled: false,
      trigger: 'manual_toggle',
      mailbox_folder: 'ea_maintenance',
      default_difficulty: 'easy',
      model_override: '0x-included',
      permission: 'read-only',
      allowed_skills: [],
      allowed_mcps: [],
      soul_md: `# ${id}\nRead-only declarative bot.\n`,
      memory_md: `# Memory\nScope: bot:${id}.\n`,
    }
    saveBot(created)
    setDraft(created)
  }

  const soulLines = draft.soul_md.split(/\r?\n/).length
  const memoryLines = draft.memory_md.split(/\r?\n/).length

  return (
    <div className="v2-root" data-testid="v2-bot-studio">
      <div className="v2-studio">
        <aside className="v2-studio-list" aria-label="Registered bots">
          <div className="v2-control-row" style={{ justifyContent: 'space-between' }}>
            <span className="v2-mb-section-title" style={{ paddingInline: 0 }}>bots/{'{id}'}/</span>
            <button type="button" className="v2-btn v2-btn-sm" onClick={createNew}>
              <Plus size={12} />
              <span>New Bot</span>
            </button>
          </div>
          {bots.map((b) => (
            <button
              key={b.id}
              type="button"
              className={`v2-folder-btn ${draft.id === b.id ? 'active' : ''}`}
              onClick={() => selectAndLoad(b)}
            >
              <span className="truncate">{b.name}</span>
              <span className={`v2-bot-chip ${b.enabled ? 'on' : ''}`}>
                {b.enabled ? 'ON' : 'OFF'}
              </span>
            </button>
          ))}
        </aside>

        <section className="v2-studio-editor">
          <div className="v2-panel-heading">
            <span>Bot Studio — {draft.name}</span>
            <div className="v2-control-row">
              <button
                type="button"
                className={`v2-btn v2-btn-sm ${draft.enabled ? 'v2-btn-primary' : ''}`}
                onClick={() => {
                  const next = !draft.enabled
                  setDraft({ ...draft, enabled: next })
                  toggleBot(draft.id, next)
                }}
              >
                {draft.enabled ? 'ON (Active)' : 'OFF (0 Burn)'}
              </button>
              <button
                type="button"
                className="v2-btn v2-btn-primary v2-btn-sm"
                disabled={soulLines > 60 || memoryLines > 60}
                onClick={() => saveBot(draft)}
              >
                <Save size={12} />
                <span>Save bot.toml</span>
              </button>
            </div>
          </div>

          <div className="v2-form-grid">
            <label className="v2-field">
              <span>Name</span>
              <input
                className="v2-input"
                value={draft.name}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              />
            </label>
            <label className="v2-field">
              <span>Trigger</span>
              <input
                className="v2-input"
                value={draft.trigger}
                onChange={(e) => setDraft({ ...draft, trigger: e.target.value })}
              />
            </label>
            <label className="v2-field">
              <span>Mailbox Folder</span>
              <select
                className="v2-select"
                value={draft.mailbox_folder}
                onChange={(e) => setDraft({ ...draft, mailbox_folder: e.target.value })}
              >
                <option value="inbox">inbox</option>
                <option value="ea_maintenance">ea_maintenance</option>
                <option value="support_queue">support_queue</option>
                <option value="zpd_digest">zpd_digest</option>
              </select>
            </label>
            <label className="v2-field">
              <span>gate.rs Permission</span>
              <select
                className="v2-select"
                value={draft.permission}
                onChange={(e) => setDraft({ ...draft, permission: e.target.value as V2BotPermission })}
              >
                <option value="read-only">read-only</option>
                <option value="proposal-only">proposal-only</option>
                <option value="worktree-write">worktree-write</option>
              </select>
            </label>
            <label className="v2-field">
              <span>Default Difficulty</span>
              <select
                className="v2-select"
                value={draft.default_difficulty}
                onChange={(e) => setDraft({ ...draft, default_difficulty: e.target.value as V2Difficulty })}
              >
                <option value="easy">easy</option>
                <option value="medium">medium</option>
                <option value="difficult">difficult</option>
              </select>
            </label>
            <label className="v2-field">
              <span>Allowed Skills / MCPs</span>
              <input
                className="v2-input"
                value={`${draft.allowed_skills.join(', ')} | ${draft.allowed_mcps.join(', ')}`}
                onChange={(e) => {
                  const [skillsRaw = '', mcpsRaw = ''] = e.target.value.split('|')
                  setDraft({
                    ...draft,
                    allowed_skills: skillsRaw.split(',').map((s) => s.trim()).filter(Boolean),
                    allowed_mcps: mcpsRaw.split(',').map((s) => s.trim()).filter(Boolean),
                  })
                }}
              />
            </label>
          </div>

          <label className="v2-field">
            <span>SOUL.md ({soulLines} / 60 lines)</span>
            <textarea
              className="v2-textarea"
              value={draft.soul_md}
              onChange={(e) => setDraft({ ...draft, soul_md: e.target.value })}
            />
          </label>

          <label className="v2-field">
            <span>MEMORY.md ({memoryLines} / 60 lines)</span>
            <textarea
              className="v2-textarea"
              value={draft.memory_md}
              onChange={(e) => setDraft({ ...draft, memory_md: e.target.value })}
            />
          </label>
        </section>
      </div>
    </div>
  )
}
