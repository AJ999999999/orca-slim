import { useEffect, useState } from 'react'
import { Loader2, Pencil, Plus, RefreshCw, RotateCw, Server, Trash2 } from 'lucide-react'
import type { McpServerConfig, McpTransport } from '../../rpc'
import { useSettingsStore } from '../../stores/settingsStore'

interface Props {
  projectId: string | null
}

const EMPTY_FORM: {
  id: string
  name: string
  transport: McpTransport
  command: string
  args: string
  url: string
  enabled: boolean
  shared: boolean
} = {
  id: '',
  name: '',
  transport: 'stdio',
  command: '',
  args: '',
  url: '',
  enabled: true,
  shared: true,
}

export function McpServersTab({ projectId }: Props) {
  const {
    mcpServers,
    loadingMcp,
    loadMcpServers,
    upsertMcpServer,
    removeMcpServer,
    restartMcpServer,
  } = useSettingsStore()

  const [showAdd, setShowAdd] = useState(false)
  const [editingOriginal, setEditingOriginal] = useState<McpServerConfig | null>(null)
  const [form, setForm] = useState(EMPTY_FORM)
  const [submitting, setSubmitting] = useState(false)

  useEffect(() => {
    void loadMcpServers(projectId)
  }, [projectId, loadMcpServers])

  const isFormValid =
    Boolean(form.id.trim()) &&
    (form.transport === 'stdio' ? Boolean(form.command.trim()) : Boolean(form.url.trim()))

  const openEditForm = (cfg: McpServerConfig) => {
    setEditingOriginal(cfg)
    setForm({
      id: cfg.id,
      name: cfg.name ?? '',
      transport: cfg.transport,
      command: cfg.command ?? '',
      args: (cfg.args ?? []).join(' '),
      url: cfg.url ?? '',
      enabled: cfg.enabled,
      shared: cfg.shared,
    })
    setShowAdd(true)
  }

  const handleUpsert = async () => {
    if (!isFormValid) return
    setSubmitting(true)
    const server: McpServerConfig = {
      id: form.id.trim(),
      name: form.name.trim() || null,
      transport: form.transport,
      command: form.transport === 'stdio' ? form.command.trim() || null : null,
      args:
        form.transport === 'stdio'
          ? form.args
              .split(/\s+/)
              .map((s) => s.trim())
              .filter(Boolean)
          : [],
      url: form.transport !== 'stdio' ? form.url.trim() || null : null,
      env: editingOriginal?.id === form.id.trim() ? editingOriginal.env : {},
      headers: editingOriginal?.id === form.id.trim() ? editingOriginal.headers : {},
      enabled: form.enabled,
      shared: form.shared,
      extra_scrub_keys:
        editingOriginal?.id === form.id.trim() ? editingOriginal.extra_scrub_keys : [],
    }
    const ok = await upsertMcpServer(server, projectId)
    setSubmitting(false)
    if (ok) {
      setForm(EMPTY_FORM)
      setEditingOriginal(null)
      setShowAdd(false)
    }
  }

  return (
    <div className="settings-tab-body" data-testid="mcp-servers-tab">
      <div className="field-header">
        <span className="muted-text">
          Global & project-merged MCP servers managed by <span className="mono">orca-mcp</span>.
        </span>
        <div className="row-tight">
          <button
            className="icon-btn"
            onClick={() => void loadMcpServers(projectId)}
            disabled={loadingMcp}
            title="Refresh MCP servers"
          >
            <RefreshCw size={13} className={loadingMcp ? 'spin' : ''} />
          </button>
          <button
            className="primary"
            onClick={() => {
              if (showAdd) {
                setShowAdd(false)
                setEditingOriginal(null)
              } else {
                setEditingOriginal(null)
                setForm(EMPTY_FORM)
                setShowAdd(true)
              }
            }}
          >
            <Plus size={13} /> Add Server
          </button>
        </div>
      </div>

      {showAdd && (
        <div className="card inline-form">
          <div className="row">
            <input
              style={{ flex: 1 }}
              className="mono"
              placeholder="Server ID (e.g. context7)"
              value={form.id}
              onChange={(e) => setForm({ ...form, id: e.target.value })}
            />
            <input
              style={{ flex: 1 }}
              placeholder="Display Name (optional)"
              value={form.name}
              onChange={(e) => setForm({ ...form, name: e.target.value })}
            />
            <select
              value={form.transport}
              onChange={(e) => setForm({ ...form, transport: e.target.value as McpTransport })}
            >
              <option value="stdio">stdio</option>
              <option value="http">http</option>
              <option value="sse">sse</option>
            </select>
          </div>

          {form.transport === 'stdio' ? (
            <div className="row">
              <input
                style={{ flex: 1 }}
                className="mono"
                placeholder="Command (e.g. npx)"
                value={form.command}
                onChange={(e) => setForm({ ...form, command: e.target.value })}
              />
              <input
                style={{ flex: 2 }}
                className="mono"
                placeholder="Args (space-separated)"
                value={form.args}
                onChange={(e) => setForm({ ...form, args: e.target.value })}
              />
            </div>
          ) : (
            <input
              className="mono"
              placeholder="Endpoint URL (https://...)"
              value={form.url}
              onChange={(e) => setForm({ ...form, url: e.target.value })}
            />
          )}

          <div className="row" style={{ justifyContent: 'space-between' }}>
            <div className="row">
              <label className="checkbox-label">
                <input
                  type="checkbox"
                  checked={form.enabled}
                  onChange={(e) => setForm({ ...form, enabled: e.target.checked })}
                />
                Enabled
              </label>
              <label className="checkbox-label">
                <input
                  type="checkbox"
                  checked={form.shared}
                  onChange={(e) => setForm({ ...form, shared: e.target.checked })}
                />
                Shared host process
              </label>
            </div>
            <div className="row-tight">
              <button
                className="secondary"
                onClick={() => {
                  setShowAdd(false)
                  setEditingOriginal(null)
                }}
              >
                Cancel
              </button>
              <button
                className="primary"
                disabled={!isFormValid || submitting}
                onClick={() => void handleUpsert()}
              >
                {submitting ? 'Saving...' : editingOriginal ? 'Update Server' : 'Save Server'}
              </button>
            </div>
          </div>
        </div>
      )}

      {loadingMcp ? (
        <div className="empty-hint">
          <Loader2 size={14} className="spin" /> Loading MCP servers...
        </div>
      ) : mcpServers.length === 0 ? (
        <div className="empty-hint">
          <Server size={14} /> No MCP servers configured.
        </div>
      ) : (
        <div className="mcp-list">
          {mcpServers.map((item) => {
            const { config, config_digest, source, runtime } = item
            const running = Boolean(runtime?.running || runtime?.pid)
            return (
              <div key={config.id} className="card mcp-card">
                <div className="mcp-card-top">
                  <div className="row-tight">
                    <strong>{config.name || config.id}</strong>
                    <span className="badge badge-muted mono">{config.transport}</span>
                    <span className="badge badge-muted">{source}</span>
                    <span className={`badge ${running ? 'badge-green' : 'badge-muted'}`}>
                      {running ? `running${runtime?.pid ? ` #${runtime.pid}` : ''}` : config.enabled ? 'idle' : 'disabled'}
                    </span>
                  </div>
                  <div className="row-tight">
                    <span
                      className="badge badge-accent mono"
                      title={`SHA-256 config digest: ${config_digest}`}
                    >
                      sha256:{config_digest.slice(0, 10)}
                    </span>
                    <button
                      className="icon-btn"
                      title={
                        source === 'project'
                          ? 'Copy to global override & edit'
                          : 'Edit MCP server'
                      }
                      onClick={() => openEditForm(config)}
                    >
                      <Pencil size={13} />
                    </button>
                    <button
                      className="icon-btn"
                      disabled={source === 'project'}
                      title={
                        source === 'project'
                          ? 'Project-scoped servers restart via Project Config'
                          : 'Restart MCP server'
                      }
                      onClick={() => void restartMcpServer(config.id, projectId)}
                    >
                      <RotateCw size={13} />
                    </button>
                    <button
                      className="icon-btn danger"
                      disabled={source === 'project'}
                      title={
                        source === 'project'
                          ? 'Project-scoped servers are managed in Project Config'
                          : 'Remove MCP server'
                      }
                      onClick={() => void removeMcpServer(config.id, projectId)}
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                </div>
                <div className="mono muted-xs">
                  {config.transport === 'stdio'
                    ? `${config.command ?? ''} ${(config.args ?? []).join(' ')}`
                    : (config.url ?? '')}
                </div>
              </div>
            )
          })}
        </div>
      )}
    </div>
  )
}
