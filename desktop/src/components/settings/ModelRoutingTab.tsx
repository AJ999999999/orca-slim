import { useEffect, useState } from 'react'
import { ArrowLeftRight, Loader2, RefreshCw, Save } from 'lucide-react'
import { v2RoutingGet, v2RoutingSave } from '../../rpc'
import { useV2Store } from '../../stores/v2Store'
import type { V2Difficulty, V2LiveModelCatalog, V2RoutingConfig } from '../../types/v2'

const FAMILY_OPTIONS = [
  { value: 'deepseek:latest', label: 'DeepSeek (latest)' },
  { value: 'minimax:latest', label: 'MiniMax (latest)' },
  { value: 'anthropic:latest', label: 'Anthropic (latest)' },
  { value: 'openai:latest', label: 'OpenAI (latest)' },
  { value: 'google:latest', label: 'Google (latest)' },
  { value: 'kimi:latest', label: 'Kimi (latest)' },
  { value: 'hunyuan:latest', label: 'Hunyuan (latest)' },
]

const TIER_META: Array<{
  tier: V2Difficulty
  label: string
  execKey: 'easy_model' | 'medium_model' | 'difficult_model'
  revKey: 'easy_reviewer' | 'medium_reviewer' | 'difficult_reviewer'
  autoExec: string
}> = [
  { tier: 'easy', label: 'Easy', execKey: 'easy_model', revKey: 'easy_reviewer', autoExec: 'auto:easy' },
  { tier: 'medium', label: 'Medium', execKey: 'medium_model', revKey: 'medium_reviewer', autoExec: 'auto:medium' },
  { tier: 'difficult', label: 'Difficult', execKey: 'difficult_model', revKey: 'difficult_reviewer', autoExec: 'auto:difficult' },
]

export function ModelRoutingTab() {
  const refreshModelCatalog = useV2Store((s) => s.refreshModelCatalog)

  const [config, setConfig] = useState<V2RoutingConfig | null>(null)
  const [catalog, setCatalog] = useState<V2LiveModelCatalog | null>(null)
  const [configPath, setConfigPath] = useState('')
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = async () => {
    setLoading(true)
    setError(null)
    try {
      const res = await v2RoutingGet()
      setConfig(res.config)
      setCatalog(res.catalog)
      setConfigPath(res.config_path)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void load()
  }, [])

  const concreteModels = (catalog?.models ?? []).filter((m) => !m.is_auto)

  const updateField = <K extends keyof V2RoutingConfig>(key: K, value: V2RoutingConfig[K]) => {
    setConfig((prev) => (prev ? { ...prev, [key]: value } : prev))
    setNotice(null)
  }

  const swapTier = (
    execKey: 'easy_model' | 'medium_model' | 'difficult_model',
    revKey: 'easy_reviewer' | 'medium_reviewer' | 'difficult_reviewer',
    tier: V2Difficulty,
  ) => {
    if (!config) return
    const normFam = (f: string) => f.trim().toLowerCase().replace(/_/g, '')
    const live = catalog?.routes?.[tier]
    const liveExecFam = live ? normFam(live.executor_family) : ''
    const liveRevFam = live ? normFam(live.reviewer_family) : ''
    const sameFam = Boolean(live && liveExecFam && liveExecFam === liveRevFam)
    const curExec =
      config[execKey].startsWith('auto') && live
        ? sameFam
          ? live.executor_id
          : `${liveExecFam}:latest`
        : config[execKey]
    const curRev =
      config[revKey].startsWith('auto') && live
        ? sameFam
          ? live.reviewer_id
          : `${liveRevFam}:latest`
        : config[revKey]
    setConfig({
      ...config,
      [execKey]: curRev,
      [revKey]: curExec,
    })
    setNotice(null)
  }

  const handleSave = async () => {
    if (!config) return
    setSaving(true)
    setError(null)
    setNotice(null)
    try {
      const res = await v2RoutingSave({
        easy_model: config.easy_model,
        medium_model: config.medium_model,
        difficult_model: config.difficult_model,
        easy_reviewer: config.easy_reviewer,
        medium_reviewer: config.medium_reviewer,
        difficult_reviewer: config.difficult_reviewer,
        auto_upgrade_latest: config.auto_upgrade_latest,
        review_preferences: config.review_preferences,
      })
      setConfig(res.config)
      setCatalog(res.catalog)
      setConfigPath(res.config_path)
      if (res.catalog) {
        useV2Store.setState({ modelCatalog: res.catalog })
      }
      await refreshModelCatalog(false)
      setNotice('Saved to orca-daemon.toml and applied live to Ask Helm.')
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  if (loading) {
    return (
      <div className="dc-settings-empty">
        <Loader2 size={14} />
        <span>Loading live model routing…</span>
      </div>
    )
  }

  if (!config) {
    return <div className="dc-settings-empty">{error ?? 'Routing config unavailable.'}</div>
  }

  return (
    <div className="dc-settings-stack">
      <div className="dc-settings-hint">
        Controls which executor and orthogonal reviewer model Helm picks for each difficulty tier.
        {configPath && <span className="dc-settings-path"> ({configPath})</span>}
      </div>

      {error && <div className="dc-settings-error">{error}</div>}
      {notice && <div className="dc-settings-notice">{notice}</div>}

      <div className="dc-routing-list">
        {TIER_META.map(({ tier, label, execKey, revKey, autoExec }) => {
          const live = catalog?.routes?.[tier]
          const hasExecOpt =
            config[execKey] === autoExec ||
            FAMILY_OPTIONS.some((o) => o.value === config[execKey]) ||
            concreteModels.some((m) => m.id === config[execKey])
          const hasRevOpt =
            config[revKey] === 'auto' ||
            FAMILY_OPTIONS.some((o) => o.value === config[revKey]) ||
            concreteModels.some((m) => m.id === config[revKey])
          return (
            <div key={tier} className="dc-routing-card">
              <div className="dc-routing-head">
                <span className="dc-routing-tier">{label}</span>
                {live && (
                  <span className="dc-routing-resolved">
                    Live: {live.executor_name} → {live.reviewer_name}
                  </span>
                )}
                <button
                  type="button"
                  className="v2-btn v2-btn-xs"
                  title={`Swap ${label} executor and reviewer`}
                  onClick={() => swapTier(execKey, revKey, tier)}
                >
                  <ArrowLeftRight size={11} />
                  <span>Swap Exec ↔ Review</span>
                </button>
              </div>

              <div className="dc-routing-grid">
                <label className="dc-routing-field">
                  <span className="dc-routing-label">Executor</span>
                  <select
                    className="v2-select"
                    value={config[execKey]}
                    onChange={(e) => updateField(execKey, e.target.value)}
                  >
                    <option value={autoExec}>Auto (tier default)</option>
                    {!hasExecOpt && <option value={config[execKey]}>{config[execKey]}</option>}
                    {FAMILY_OPTIONS.map((opt) => (
                      <option key={opt.value} value={opt.value}>
                        {opt.label}
                      </option>
                    ))}
                    {concreteModels.map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.name} ({m.id})
                      </option>
                    ))}
                  </select>
                </label>

                <label className="dc-routing-field">
                  <span className="dc-routing-label">Reviewer</span>
                  <select
                    className="v2-select"
                    value={config[revKey]}
                    onChange={(e) => updateField(revKey, e.target.value)}
                  >
                    <option value="auto">Auto (orthogonal family)</option>
                    {!hasRevOpt && <option value={config[revKey]}>{config[revKey]}</option>}
                    {FAMILY_OPTIONS.map((opt) => (
                      <option key={opt.value} value={opt.value}>
                        {opt.label}
                      </option>
                    ))}
                    {concreteModels.map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.name} ({m.id})
                      </option>
                    ))}
                  </select>
                </label>
              </div>
            </div>
          )
        })}
      </div>

      <label className="dc-settings-check">
        <input
          type="checkbox"
          checked={config.auto_upgrade_latest}
          onChange={(e) => updateField('auto_upgrade_latest', e.target.checked)}
        />
        <span>Auto-upgrade pinned models to newest released version in the same family</span>
      </label>

      <div className="dc-settings-actions">
        <button type="button" className="v2-btn v2-btn-sm" onClick={() => void load()}>
          <RefreshCw size={12} />
          <span>Reload</span>
        </button>
        <button
          type="button"
          className="v2-btn v2-btn-primary v2-btn-sm"
          disabled={saving}
          onClick={() => void handleSave()}
        >
          {saving ? <Loader2 size={12} /> : <Save size={12} />}
          <span>{saving ? 'Saving…' : 'Save & Apply'}</span>
        </button>
      </div>
    </div>
  )
}
