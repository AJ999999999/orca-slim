import { useEffect, useMemo, useRef, useState } from 'react'
import { ChevronDown, Maximize2, Plus, Save, X } from 'lucide-react'
import { skillList } from '../../rpc'
import { useSettingsStore } from '../../stores/settingsStore'
import { useV2Store } from '../../stores/v2Store'
import type { V2BotManifest, V2BotPermission, V2Difficulty } from '../../types/v2'

type DocField = 'soul_md' | 'memory_md'

export function BotStudioPanel() {
  const bots = useV2Store((s) => s.bots)
  const selectedBotId = useV2Store((s) => s.selectedBotId)
  const setSelectedBotId = useV2Store((s) => s.setSelectedBotId)
  const toggleBot = useV2Store((s) => s.toggleBot)
  const saveBot = useV2Store((s) => s.saveBot)

  const current = bots.find((b) => b.id === selectedBotId) ?? bots[0]
  const [draft, setDraft] = useState<V2BotManifest>(current)
  const [skillOptions, setSkillOptions] = useState<string[]>([])
  const [mcpOptions, setMcpOptions] = useState<string[]>([])
  const [pickerOpen, setPickerOpen] = useState(false)
  const [pickerQuery, setPickerQuery] = useState('')
  const [editingDoc, setEditingDoc] = useState<DocField | null>(null)
  const pickerRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    let active = true
    void skillList({ status: 'active', limit: 300 })
      .then((list) => {
        if (active) setSkillOptions(list.map((s) => s.id))
      })
      .catch(() => {})
    void useSettingsStore
      .getState()
      .loadMcpServers()
      .then(() => {
        if (active) {
          setMcpOptions(useSettingsStore.getState().mcpServers.map((s) => s.config.id))
        }
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [])

  useEffect(() => {
    if (!pickerOpen) return
    const onPointerDown = (e: MouseEvent) => {
      if (pickerRef.current && !pickerRef.current.contains(e.target as Node)) {
        setPickerOpen(false)
      }
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setPickerOpen(false)
    }
    document.addEventListener('mousedown', onPointerDown)
    document.addEventListener('keydown', onKeyDown)
    return () => {
      document.removeEventListener('mousedown', onPointerDown)
      document.removeEventListener('keydown', onKeyDown)
    }
  }, [pickerOpen])

  useEffect(() => {
    if (!editingDoc) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setEditingDoc(null)
    }
    document.addEventListener('keydown', onKeyDown)
    return () => document.removeEventListener('keydown', onKeyDown)
  }, [editingDoc])

  const allSkillOptions = useMemo(
    () =>
      Array.from(
        new Set([
          ...skillOptions,
          ...bots.flatMap((b) => b.allowed_skills),
          ...draft.allowed_skills,
        ]),
      ).sort(),
    [skillOptions, bots, draft.allowed_skills],
  )

  const allMcpOptions = useMemo(
    () =>
      Array.from(
        new Set([...mcpOptions, ...bots.flatMap((b) => b.allowed_mcps), ...draft.allowed_mcps]),
      ).sort(),
    [mcpOptions, bots, draft.allowed_mcps],
  )

  const pickerGroups = useMemo(() => {
    const q = pickerQuery.trim().toLowerCase()
    return [
      {
        id: 'skills' as const,
        label: 'Skills',
        items: allSkillOptions.filter((id) => !q || id.toLowerCase().includes(q)),
      },
      {
        id: 'mcps' as const,
        label: 'MCPs',
        items: allMcpOptions.filter((id) => !q || id.toLowerCase().includes(q)),
      },
    ].filter((group) => group.items.length > 0)
  }, [allSkillOptions, allMcpOptions, pickerQuery])

  const selectedSummary =
    draft.allowed_skills.length || draft.allowed_mcps.length
      ? [
          draft.allowed_skills.join(', '),
          draft.allowed_skills.length && draft.allowed_mcps.length ? ' | ' : '',
          draft.allowed_mcps.join(', '),
        ].join('')
      : 'Select skills / MCPs'

  const toggleAllowance = (group: 'skills' | 'mcps', value: string) => {
    const key = group === 'skills' ? 'allowed_skills' : 'allowed_mcps'
    const currentValues = draft[key]
    setDraft({
      ...draft,
      [key]: currentValues.includes(value)
        ? currentValues.filter((v) => v !== value)
        : [...currentValues, value],
    })
  }

  const selectAndLoad = (bot: V2BotManifest) => {
    setSelectedBotId(bot.id)
    setDraft(bot)
    setPickerOpen(false)
    setEditingDoc(null)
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
            <div className="v2-field">
              <span>Allowed Skills / MCPs</span>
              <div className="v2-multiselect" ref={pickerRef}>
                <button
                  type="button"
                  className="v2-multiselect-trigger"
                  aria-haspopup="listbox"
                  aria-expanded={pickerOpen}
                  data-testid="v2-skills-mcps-picker"
                  onClick={() => {
                    setPickerOpen((v) => !v)
                    setPickerQuery('')
                  }}
                >
                  <span
                    className={`v2-multiselect-summary ${
                      draft.allowed_skills.length || draft.allowed_mcps.length
                        ? ''
                        : 'v2-multiselect-placeholder'
                    }`}
                  >
                    {selectedSummary}
                  </span>
                  <ChevronDown size={13} />
                </button>
                {pickerOpen && (
                  <div className="v2-multiselect-menu" role="listbox" aria-multiselectable="true">
                    <input
                      className="v2-input v2-multiselect-search"
                      placeholder="Filter skills / MCPs…"
                      value={pickerQuery}
                      onChange={(e) => setPickerQuery(e.target.value)}
                      aria-label="Filter skills and MCPs"
                    />
                    <div className="v2-multiselect-list">
                      {pickerGroups.map((group) => (
                        <div key={group.id} role="group" aria-label={group.label}>
                          <div className="v2-multiselect-group">{group.label}</div>
                          {group.items.map((id) => {
                            const checked = draft[
                              group.id === 'skills' ? 'allowed_skills' : 'allowed_mcps'
                            ].includes(id)
                            return (
                              <label key={`${group.id}:${id}`} className="v2-multiselect-option">
                                <input
                                  type="checkbox"
                                  checked={checked}
                                  onChange={() => toggleAllowance(group.id, id)}
                                />
                                <span className="truncate">{id}</span>
                              </label>
                            )
                          })}
                        </div>
                      ))}
                      {pickerGroups.length === 0 && (
                        <div className="v2-multiselect-empty">No matching skills or MCPs</div>
                      )}
                    </div>
                  </div>
                )}
              </div>
            </div>
          </div>

          <div className="v2-field">
            <div className="v2-field-header">
              <span>SOUL.md ({soulLines} / 60 lines)</span>
              <button
                type="button"
                className="v2-expand-btn"
                title="Expand SOUL.md editor"
                onClick={() => setEditingDoc('soul_md')}
              >
                <Maximize2 size={11} />
                <span>Expand</span>
              </button>
            </div>
            <textarea
              className="v2-textarea v2-doc-textarea"
              value={draft.soul_md}
              onChange={(e) => setDraft({ ...draft, soul_md: e.target.value })}
            />
          </div>

          <div className="v2-field">
            <div className="v2-field-header">
              <span>MEMORY.md ({memoryLines} / 60 lines)</span>
              <button
                type="button"
                className="v2-expand-btn"
                title="Expand MEMORY.md editor"
                onClick={() => setEditingDoc('memory_md')}
              >
                <Maximize2 size={11} />
                <span>Expand</span>
              </button>
            </div>
            <textarea
              className="v2-textarea v2-doc-textarea"
              value={draft.memory_md}
              onChange={(e) => setDraft({ ...draft, memory_md: e.target.value })}
            />
          </div>
        </section>
      </div>

      {editingDoc && (
        <div
          className="acp-modal-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label={`Edit ${editingDoc === 'soul_md' ? 'SOUL.md' : 'MEMORY.md'}`}
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) setEditingDoc(null)
          }}
        >
          <div className="acp-modal v2-doc-modal">
            <div className="acp-modal-header">
              <div className="acp-modal-title">
                <span>{editingDoc === 'soul_md' ? 'SOUL.md' : 'MEMORY.md'}</span>
                <span className="acp-pill">
                  {editingDoc === 'soul_md' ? soulLines : memoryLines} / 60 lines
                </span>
              </div>
              <button
                type="button"
                className="v2-icon-ghost"
                aria-label="Close editor"
                onClick={() => setEditingDoc(null)}
              >
                <X size={14} />
              </button>
            </div>
            <div className="v2-doc-modal-body">
              <textarea
                className="v2-textarea v2-doc-modal-textarea"
                autoFocus
                value={draft[editingDoc]}
                onChange={(e) => setDraft({ ...draft, [editingDoc]: e.target.value })}
              />
            </div>
            <div className="acp-modal-footer">
              {(editingDoc === 'soul_md' ? soulLines : memoryLines) > 60 && (
                <span className="v2-inline-error">Maximum 60 lines enforced on save</span>
              )}
              <button type="button" className="v2-btn v2-btn-sm" onClick={() => setEditingDoc(null)}>
                Close
              </button>
              <button
                type="button"
                className="v2-btn v2-btn-primary v2-btn-sm"
                disabled={soulLines > 60 || memoryLines > 60}
                onClick={() => {
                  saveBot(draft)
                  setEditingDoc(null)
                }}
              >
                <Save size={12} />
                <span>Save bot.toml</span>
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
