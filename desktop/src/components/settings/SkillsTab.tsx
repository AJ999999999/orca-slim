import { useEffect, useMemo, useState } from 'react'
import { ChevronDown, ChevronRight, Loader2, RefreshCw, Save, Search } from 'lucide-react'
import { skillList, skillLoad, skillSave, skillSetStatus, type ProjectRecord } from '../../rpc'
import { useSettingsStore } from '../../stores/settingsStore'
import { useV2Store } from '../../stores/v2Store'
import type { SkillRecord } from '../../types/workbench'

interface Props {
  project: ProjectRecord | null
}

export function SkillsTab({ project }: Props) {
  const bots = useV2Store((s) => s.bots)
  const saveBot = useV2Store((s) => s.saveBot)
  const saveProjectConfig = useSettingsStore((s) => s.saveProjectConfig)

  const [skills, setSkills] = useState<SkillRecord[]>([])
  const [query, setQuery] = useState('')
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [expandedId, setExpandedId] = useState<string | null>(null)
  const [editorText, setEditorText] = useState('')
  const [editorLoading, setEditorLoading] = useState(false)
  const [savingId, setSavingId] = useState<string | null>(null)

  const disabledSet = useMemo(
    () => new Set(project?.config?.disabled_skills ?? []),
    [project?.config?.disabled_skills],
  )

  const loadSkills = async () => {
    setLoading(true)
    setError(null)
    try {
      const list = await skillList({ refresh: true, limit: 200 })
      setSkills(Array.isArray(list) ? list : [])
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void loadSkills()
  }, [])

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase()
    if (!q) return skills
    return skills.filter(
      (s) =>
        s.id.toLowerCase().includes(q) ||
        s.name.toLowerCase().includes(q) ||
        s.description.toLowerCase().includes(q),
    )
  }, [query, skills])

  const handleToggleStatus = async (skill: SkillRecord) => {
    setError(null)
    setNotice(null)
    const nextStatus = skill.status === 'retired' ? 'active' : 'retired'
    try {
      const updated = await skillSetStatus(skill.id, nextStatus, true)
      setSkills((prev) => prev.map((s) => (s.id === skill.id ? updated : s)))
      setNotice(`${skill.id} marked ${nextStatus}.`)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  const handleToggleProjectVisible = async (skillId: string) => {
    if (!project) return
    setError(null)
    setNotice(null)
    const current = project.config?.disabled_skills ?? []
    const nextDisabled = current.includes(skillId)
      ? current.filter((x) => x !== skillId)
      : [...current, skillId]
    await saveProjectConfig(project.id, {
      env_vars: project.config?.env_vars ?? {},
      secret_connectors: project.config?.secret_connectors ?? {},
      symlink_paths: project.config?.symlink_paths ?? [],
      instructions_path: project.config?.instructions_path ?? null,
      workspace_domain: project.config?.workspace_domain ?? null,
      mcp_servers: project.config?.mcp_servers ?? [],
      formatter: project.config?.formatter ?? null,
      disabled_skills: nextDisabled,
    })
    setNotice(
      nextDisabled.includes(skillId)
        ? `Disabled ${skillId} in ${project.name}.`
        : `Enabled ${skillId} in ${project.name}.`,
    )
  }

  const handleToggleBotSkill = (botId: string, skillId: string) => {
    const bot = bots.find((b) => b.id === botId)
    if (!bot) return
    const has = bot.allowed_skills.includes(skillId)
    saveBot({
      ...bot,
      allowed_skills: has
        ? bot.allowed_skills.filter((s) => s !== skillId)
        : [...bot.allowed_skills, skillId],
    })
    setNotice(`${has ? 'Removed' : 'Added'} ${skillId} for bot ${bot.id}.`)
  }

  const openEditor = async (skill: SkillRecord) => {
    if (expandedId === skill.id) {
      setExpandedId(null)
      return
    }
    setExpandedId(skill.id)
    setEditorText('')
    setEditorLoading(true)
    setError(null)
    try {
      const loaded = await skillLoad(skill.id, true)
      setEditorText(loaded.body_raw ?? '')
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setEditorLoading(false)
    }
  }

  const handleSaveSkill = async (skillId: string) => {
    setSavingId(skillId)
    setError(null)
    setNotice(null)
    try {
      const res = await skillSave(skillId, editorText)
      setSkills((prev) => prev.map((s) => (s.id === skillId ? res.skill : s)))
      setNotice(`Saved ${skillId}/SKILL.md.`)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setSavingId(null)
    }
  }

  return (
    <div className="dc-settings-stack">
      <div className="dc-skills-toolbar">
        <div className="v2-search-wrap dc-skills-search">
          <Search size={13} className="v2-search-icon" />
          <input
            type="search"
            className="v2-input v2-search-input"
            placeholder="Search skills…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <button type="button" className="v2-btn v2-btn-sm" onClick={() => void loadSkills()}>
          <RefreshCw size={12} />
          <span>Sync</span>
        </button>
      </div>

      {error && <div className="dc-settings-error">{error}</div>}
      {notice && <div className="dc-settings-notice">{notice}</div>}

      {loading ? (
        <div className="dc-settings-empty">
          <Loader2 size={14} />
          <span>Loading skills…</span>
        </div>
      ) : filtered.length === 0 ? (
        <div className="dc-settings-empty">No matching skills found.</div>
      ) : (
        <div className="dc-skills-list">
          {filtered.map((skill) => {
            const isOpen = expandedId === skill.id
            const isDiskBacked = Boolean(skill.dir_path?.trim())
            const projectVisible = !disabledSet.has(skill.id)
            return (
              <div key={skill.id} className="dc-skill-card">
                <div className="dc-skill-head">
                  <div className="dc-skill-title-col">
                    <div className="dc-skill-name-row">
                      <span className="dc-skill-name">{skill.name || skill.id}</span>
                      <span
                        className={`v2-pill ${skill.status === 'active' ? 'v2-pill-ok' : skill.status === 'retired' ? 'v2-pill-danger' : 'v2-pill-warn'}`}
                      >
                        {skill.status}
                      </span>
                    </div>
                    <div className="dc-skill-desc">{skill.description || skill.id}</div>
                  </div>
                  <div className="dc-skill-head-actions">
                    <button
                      type="button"
                      className="v2-btn v2-btn-xs"
                      onClick={() => void handleToggleStatus(skill)}
                    >
                      <span>{skill.status === 'retired' ? 'Enable' : 'Retire'}</span>
                    </button>
                    {isDiskBacked && (
                      <button
                        type="button"
                        className="v2-btn v2-btn-xs"
                        onClick={() => void openEditor(skill)}
                      >
                        {isOpen ? <ChevronDown size={11} /> : <ChevronRight size={11} />}
                        <span>Edit SKILL.md</span>
                      </button>
                    )}
                  </div>
                </div>

                <div className="dc-skill-vis-row">
                  {project && (
                    <label className="dc-settings-check compact">
                      <input
                        type="checkbox"
                        checked={projectVisible}
                        onChange={() => void handleToggleProjectVisible(skill.id)}
                      />
                      <span>Visible in {project.name}</span>
                    </label>
                  )}
                  <div className="dc-bot-chips">
                    {bots.map((bot) => {
                      const active = bot.allowed_skills.includes(skill.id)
                      return (
                        <button
                          key={bot.id}
                          type="button"
                          className={`dc-bot-scope-chip ${active ? 'on' : ''}`}
                          onClick={() => handleToggleBotSkill(bot.id, skill.id)}
                          title={`Toggle ${skill.id} for bot ${bot.name}`}
                        >
                          @{bot.id}
                        </button>
                      )
                    })}
                  </div>
                </div>

                {isOpen && (
                  <div className="dc-skill-editor">
                    {editorLoading ? (
                      <div className="dc-settings-empty">
                        <Loader2 size={13} />
                        <span>Loading SKILL.md…</span>
                      </div>
                    ) : (
                      <>
                        <textarea
                          className="mono dc-skill-textarea"
                          rows={10}
                          value={editorText}
                          onChange={(e) => setEditorText(e.target.value)}
                        />
                        <div className="dc-settings-actions">
                          <button
                            type="button"
                            className="v2-btn v2-btn-primary v2-btn-xs"
                            disabled={savingId === skill.id}
                            onClick={() => void handleSaveSkill(skill.id)}
                          >
                            {savingId === skill.id ? <Loader2 size={11} /> : <Save size={11} />}
                            <span>{savingId === skill.id ? 'Saving…' : 'Save SKILL.md'}</span>
                          </button>
                        </div>
                      </>
                    )}
                  </div>
                )}
              </div>
            )
          })}
        </div>
      )}
    </div>
  )
}
