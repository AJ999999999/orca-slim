import { useEffect, useState } from 'react'
import { FileSearch, FolderOpen, Plus, Save, Trash2 } from 'lucide-react'
import {
  pickDirectory,
  pickFile,
  toRepoRelativePath,
  type ProjectConfig,
  type ProjectRecord,
} from '../../rpc'
import { useSettingsStore } from '../../stores/settingsStore'
import { useLayoutStore } from '../../stores/layoutStore'

interface Props {
  project: ProjectRecord | null
}

interface KvPair {
  key: string
  value: string
}

function recordToPairs(rec: Record<string, string> | undefined): KvPair[] {
  if (!rec) return []
  return Object.entries(rec).map(([key, value]) => ({ key, value }))
}

function pairsToRecord(pairs: KvPair[]): Record<string, string> {
  const out: Record<string, string> = {}
  for (const p of pairs) {
    const k = p.key.trim()
    if (k) out[k] = p.value
  }
  return out
}

export function ProjectConfigTab({ project }: Props) {
  const { savingConfig, saveProjectConfig } = useSettingsStore()

  const [envPairs, setEnvPairs] = useState<KvPair[]>([])
  const [secretPairs, setSecretPairs] = useState<KvPair[]>([])
  const [symlinksText, setSymlinksText] = useState('')
  const [instructionsPath, setInstructionsPath] = useState('')
  const [workspaceDomain, setWorkspaceDomain] = useState('')
  const [disabledSkillsText, setDisabledSkillsText] = useState('')
  const [formatterCmd, setFormatterCmd] = useState('')
  const [formatterInclude, setFormatterInclude] = useState('**/*.{ts,tsx,js,jsx,json,css,md,yaml,yml,rs}')
  const [formatOnSave, setFormatOnSave] = useState(false)
  const [savedNotice, setSavedNotice] = useState(false)

  useEffect(() => {
    const cfg = project?.config
    setEnvPairs(recordToPairs(cfg?.env_vars))
    setSecretPairs(recordToPairs(cfg?.secret_connectors))
    setSymlinksText((cfg?.symlink_paths ?? []).join('\n'))
    setInstructionsPath(cfg?.instructions_path ?? '')
    setWorkspaceDomain(cfg?.workspace_domain ?? '')
    setDisabledSkillsText((cfg?.disabled_skills ?? []).join('\n'))
    setFormatterCmd(cfg?.formatter?.command ?? '')
    setFormatterInclude(
      cfg?.formatter?.include?.length
        ? cfg.formatter.include.join('\n')
        : '**/*.{ts,tsx,js,jsx,json,css,md,yaml,yml,rs}',
    )
    setFormatOnSave(Boolean(cfg?.formatter?.format_on_save))
    setSavedNotice(false)
  }, [project])

  if (!project) {
    return <div className="empty-hint">Select a project to configure project settings.</div>
  }

  const handleSave = async () => {
    const nextConfig: ProjectConfig = {
      env_vars: pairsToRecord(envPairs),
      secret_connectors: pairsToRecord(secretPairs),
      symlink_paths: symlinksText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean),
      instructions_path: instructionsPath.trim() || null,
      workspace_domain:
        workspaceDomain
          .trim()
          .toLowerCase()
          .replace(/^env:/, '')
          .replace(/[^a-z0-9-_]+/g, '-')
          .replace(/^[-_]+|[-_]+$/g, '') || null,
      disabled_skills: disabledSkillsText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean),
      mcp_servers: project.config?.mcp_servers ?? [],
      formatter: formatterCmd.trim()
        ? {
            command: formatterCmd.trim(),
            include: formatterInclude
              .split(/\r?\n/)
              .map((s) => s.trim())
              .filter(Boolean),
            format_on_save: formatOnSave,
          }
        : null,
    }
    const updated = await saveProjectConfig(project.id, nextConfig)
    if (updated) {
      setSavedNotice(true)
      setTimeout(() => setSavedNotice(false), 2000)
    }
  }

  return (
    <div className="settings-tab-body" data-testid="project-config-tab">
      <div className="settings-field">
        <label className="field-label">Workspace Domain (Memory Isolation)</label>
        <div className="row-tight">
          <input
            className="mono"
            style={{ flex: 1 }}
            placeholder="Blank = Personal · e.g. corp, client-a"
            value={workspaceDomain}
            onChange={(e) => setWorkspaceDomain(e.target.value)}
            aria-label="Workspace domain for env memory isolation"
          />
          <button
            className="secondary"
            type="button"
            onClick={() => setWorkspaceDomain('')}
          >
            Personal
          </button>
          <button
            className="secondary"
            type="button"
            onClick={() => setWorkspaceDomain('corp')}
          >
            corp
          </button>
        </div>
        <div className="dc-settings-hint">
          {workspaceDomain.trim()
            ? `Isolated to env:${workspaceDomain.trim().toLowerCase().replace(/^env:/, '')} — corporate rules never leak into Personal repos or Global Soul.`
            : 'Personal/untagged — receives Personal Taste & Project Decisions only (never env:<domain> corporate rules).'}
        </div>
      </div>

      <div className="settings-field">
        <label className="field-label">Instructions Path</label>
        <div className="row-tight">
          <input
            className="mono"
            style={{ flex: 1 }}
            placeholder="e.g. AGENTS.md or .github/copilot-instructions.md"
            value={instructionsPath}
            onChange={(e) => setInstructionsPath(e.target.value)}
          />
          <button
            className="secondary"
            type="button"
            onClick={async () => {
              const picked = await pickFile({
                title: 'Select Instructions File',
                defaultPath: project.root_path,
                filters: [{ name: 'Markdown & Text', extensions: ['md', 'txt'] }],
              })
              if (picked) {
                setInstructionsPath(toRepoRelativePath(project.root_path, picked))
              }
            }}
          >
            <FileSearch size={13} /> Browse...
          </button>
        </div>
      </div>

      <div className="settings-field">
        <div className="field-header">
          <label className="field-label">Environment Variables</label>
          <button
            className="secondary"
            onClick={() => setEnvPairs((prev) => [...prev, { key: '', value: '' }])}
          >
            <Plus size={12} /> Add Env
          </button>
        </div>
        {envPairs.map((pair, idx) => (
          <div key={idx} className="kv-row">
            <input
              className="mono"
              placeholder="KEY"
              value={pair.key}
              onChange={(e) =>
                setEnvPairs((prev) =>
                  prev.map((p, i) => (i === idx ? { ...p, key: e.target.value } : p)),
                )
              }
            />
            <input
              className="mono"
              placeholder="value"
              value={pair.value}
              onChange={(e) =>
                setEnvPairs((prev) =>
                  prev.map((p, i) => (i === idx ? { ...p, value: e.target.value } : p)),
                )
              }
            />
            <button
              className="icon-btn danger"
              onClick={() => setEnvPairs((prev) => prev.filter((_, i) => i !== idx))}
              title="Remove variable"
            >
              <Trash2 size={13} />
            </button>
          </div>
        ))}
      </div>

      <div className="settings-field">
        <div className="field-header">
          <label className="field-label">Secret Connectors</label>
          <button
            className="secondary"
            onClick={() => setSecretPairs((prev) => [...prev, { key: '', value: '' }])}
          >
            <Plus size={12} /> Add Connector
          </button>
        </div>
        {secretPairs.map((pair, idx) => (
          <div key={idx} className="kv-row">
            <input
              className="mono"
              placeholder="ENV_VAR"
              value={pair.key}
              onChange={(e) =>
                setSecretPairs((prev) =>
                  prev.map((p, i) => (i === idx ? { ...p, key: e.target.value } : p)),
                )
              }
            />
            <input
              className="mono"
              placeholder="connector://ref"
              value={pair.value}
              onChange={(e) =>
                setSecretPairs((prev) =>
                  prev.map((p, i) => (i === idx ? { ...p, value: e.target.value } : p)),
                )
              }
            />
            <button
              className="icon-btn danger"
              onClick={() => setSecretPairs((prev) => prev.filter((_, i) => i !== idx))}
              title="Remove connector"
            >
              <Trash2 size={13} />
            </button>
          </div>
        ))}
      </div>

      <div className="settings-field">
        <div className="field-header">
          <label className="field-label">Symlink Paths (one per line)</label>
          <button
            className="secondary"
            type="button"
            onClick={async () => {
              const picked = await pickDirectory({
                title: 'Pick Folder to Symlink into Worktrees',
                defaultPath: project.root_path,
              })
              if (!picked) return
              const rel = toRepoRelativePath(project.root_path, picked)
              setSymlinksText((prev) => (prev.trim() ? `${prev.trim()}\n${rel}` : rel))
            }}
          >
            <FolderOpen size={12} /> Browse Folder...
          </button>
        </div>
        <textarea
          className="mono"
          rows={3}
          placeholder=".env.local&#10;node_modules"
          value={symlinksText}
          onChange={(e) => setSymlinksText(e.target.value)}
        />
      </div>

      <div className="settings-field">
        <div className="field-header">
          <label className="field-label">Skills Visibility</label>
          <button
            type="button"
            className="secondary"
            onClick={() => useLayoutStore.getState().setSettingsTab('skills')}
          >
            Manage in Skills Tab →
          </button>
        </div>
        <div className="dc-settings-hint">
          {disabledSkillsText.trim()
            ? `${disabledSkillsText.split(/\r?\n/).filter((s) => s.trim()).length} skill(s) disabled for this project.`
            : 'All active skills are enabled for this project.'}
        </div>
      </div>

      <div className="settings-field">
        <label className="field-label">Editor Formatter (stdin/stdout only, no --write / -w)</label>
        <input
          className="mono"
          placeholder="e.g. prettier --stdin-filepath ${relativeFile}"
          value={formatterCmd}
          onChange={(e) => setFormatterCmd(e.target.value)}
        />
        <textarea
          className="mono"
          rows={2}
          placeholder="**/*.{ts,tsx,js,jsx,json,css,md,yaml,yml,rs}"
          value={formatterInclude}
          onChange={(e) => setFormatterInclude(e.target.value)}
        />
        <label className="checkbox-label">
          <input
            type="checkbox"
            checked={formatOnSave}
            onChange={(e) => setFormatOnSave(e.target.checked)}
          />
          Format on save
        </label>
      </div>

      <div className="settings-footer-row">
        {savedNotice && <span className="badge badge-green">Saved</span>}
        <button className="primary" disabled={savingConfig} onClick={() => void handleSave()}>
          <Save size={13} /> {savingConfig ? 'Saving...' : 'Save Project Config'}
        </button>
      </div>
    </div>
  )
}
