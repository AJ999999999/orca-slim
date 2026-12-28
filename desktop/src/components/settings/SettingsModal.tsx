import { useEffect } from 'react'
import { FolderCog, Server, SlidersHorizontal, Sparkles, Terminal, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useSettingsStore } from '../../stores/settingsStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import { ProjectConfigTab } from './ProjectConfigTab'
import { ModelRoutingTab } from './ModelRoutingTab'
import { SkillsTab } from './SkillsTab'
import { McpServersTab } from './McpServersTab'
import { HooksTab } from './HooksTab'

export function SettingsModal() {
  const open = useLayoutStore((s) => s.settingsOpen)
  const tab = useLayoutStore((s) => s.settingsTab)
  const setOpen = useLayoutStore((s) => s.setSettingsOpen)
  const setTab = useLayoutStore((s) => s.setSettingsTab)

  const error = useSettingsStore((s) => s.error)
  const clearError = useSettingsStore((s) => s.clearError)

  const { projects, activeProjectId, activeWorktreeId } = useWorkspaceStore()
  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null

  useEffect(() => {
    if (!open) return
    clearError()
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        setOpen(false)
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [open, setOpen, clearError])

  useEffect(() => {
    clearError()
  }, [tab, clearError])

  if (!open) return null

  return (
    <div
      className="modal-backdrop"
      data-testid="settings-modal"
      onClick={() => setOpen(false)}
    >
      <div className="settings-dialog" onClick={(e) => e.stopPropagation()}>
        <div className="settings-header">
          <div className="row-tight">
            <h2 className="modal-title">Workspace Settings</h2>
            {activeProject && <span className="badge badge-muted">{activeProject.name}</span>}
          </div>
          <button className="icon-btn" onClick={() => setOpen(false)} title="Close (Esc)">
            <X size={16} />
          </button>
        </div>

        <div className="settings-tabs">
          <button
            className={`settings-tab-btn ${tab === 'project' ? 'active' : ''}`}
            onClick={() => setTab('project')}
          >
            <FolderCog size={14} />
            Project Config
          </button>
          <button
            className={`settings-tab-btn ${tab === 'routing' ? 'active' : ''}`}
            onClick={() => setTab('routing')}
          >
            <SlidersHorizontal size={14} />
            Model Routing
          </button>
          <button
            className={`settings-tab-btn ${tab === 'skills' ? 'active' : ''}`}
            onClick={() => setTab('skills')}
          >
            <Sparkles size={14} />
            Skills
          </button>
          <button
            className={`settings-tab-btn ${tab === 'mcp' ? 'active' : ''}`}
            onClick={() => setTab('mcp')}
          >
            <Server size={14} />
            MCP Servers
          </button>
          <button
            className={`settings-tab-btn ${tab === 'hooks' ? 'active' : ''}`}
            onClick={() => setTab('hooks')}
          >
            <Terminal size={14} />
            Hooks (orca.yaml)
          </button>
        </div>

        {error && (
          <div className="error-banner compact" style={{ margin: 'var(--space-2-5) var(--space-4) 0' }}>
            <span>{error}</span>
            <button className="icon-btn" onClick={clearError}>
              <X size={12} />
            </button>
          </div>
        )}

        <div className="settings-content">
          {tab === 'project' && <ProjectConfigTab project={activeProject} />}
          {tab === 'routing' && <ModelRoutingTab />}
          {tab === 'skills' && <SkillsTab project={activeProject} />}
          {tab === 'mcp' && <McpServersTab projectId={activeProjectId} />}
          {tab === 'hooks' && (
            <HooksTab projectId={activeProjectId} worktreeId={activeWorktreeId} />
          )}
        </div>
      </div>
    </div>
  )
}
