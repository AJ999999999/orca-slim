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
  const [disabledSkillsText, setDisabledSkillsText] = useState('')
  const [savedNotice, setSavedNotice] = useState(false)

  useEffect(() => {
    const cfg = project?.config
    setEnvPairs(recordToPairs(cfg?.env_vars))
    setSecretPairs(recordToPairs(cfg?.secret_connectors))
    setSymlinksText((cfg?.symlink_paths ?? []).join('\n'))
    setInstructionsPath(cfg?.instructions_path ?? '')
    setDisabledSkillsText((cfg?.disabled_skills ?? []).join('\n'))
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
      disabled_skills: disabledSkillsText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean),
      mcp_servers: project.config?.mcp_servers ?? [],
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
        <label className="field-label">Disabled Skills (one per line)</label>
        <textarea
          className="mono"
          rows={2}
          placeholder="skill-name"
          value={disabledSkillsText}
          onChange={(e) => setDisabledSkillsText(e.target.value)}
        />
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
