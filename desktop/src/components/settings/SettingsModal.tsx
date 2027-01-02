import { useEffect, useState } from 'react'
import {
  ChevronDown,
  ChevronRight,
  FolderCog,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Terminal,
  X,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useSettingsStore } from '../../stores/settingsStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import { CopilotSessionsCatalog } from '../acp/CopilotSessionsModal'
import { BotStudioPanel } from '../v2/BotStudioPanel'
import { HeuristicsTab } from './HeuristicsTab'
import { HooksTab } from './HooksTab'
import { McpServersTab } from './McpServersTab'
import { ModelRoutingTab } from './ModelRoutingTab'
import { ProjectConfigTab } from './ProjectConfigTab'
import { SchedulesTab } from './SchedulesTab'
import { SkillsTab } from './SkillsTab'

export function SettingsModal() {
  const open = useLayoutStore((s) => s.settingsOpen)
  const tab = useLayoutStore((s) => s.settingsTab)
  const setOpen = useLayoutStore((s) => s.setSettingsOpen)
  const setTab = useLayoutStore((s) => s.setSettingsTab)

  const error = useSettingsStore((s) => s.error)
  const clearError = useSettingsStore((s) => s.clearError)

  const { projects, activeProjectId, activeWorktreeId } = useWorkspaceStore()
  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null

  const [mcpExpanded, setMcpExpanded] = useState(false)
  const [skillsSubTab, setSkillsSubTab] = useState<'skills' | 'heuristics' | 'bots' | 'schedules'>('skills')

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
      <div
        className="settings-dialog settings-dialog-v22 lg-glass-overlay"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="settings-header">
          <div className="row-tight">
            <h2 className="modal-title">Settings &amp; Copilot Sessions</h2>
            {activeProject && <span className="badge badge-muted">{activeProject.name}</span>}
            <span className="badge badge-muted lg-tabular">Copilot 1.0.129</span>
          </div>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setOpen(false)}
            title="Close (Esc)"
            aria-label="Close settings"
          >
            <X size={16} />
          </button>
        </div>

        <div className="settings-split-v22">
          <div className="settings-left-v22">
            <div className="settings-tabs" role="tablist" aria-label="Settings sections">
              <button
                type="button"
                role="tab"
                aria-selected={tab === 'project'}
                className={`settings-tab-btn ${tab === 'project' ? 'active' : ''}`}
                onClick={() => setTab('project')}
              >
                <FolderCog size={14} />
                <span>Project Config</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === 'hooks'}
                className={`settings-tab-btn ${tab === 'hooks' ? 'active' : ''}`}
                onClick={() => setTab('hooks')}
              >
                <Terminal size={14} />
                <span>Hooks &amp; Guardrails</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === 'routing'}
                className={`settings-tab-btn ${tab === 'routing' ? 'active' : ''}`}
                onClick={() => setTab('routing')}
              >
                <SlidersHorizontal size={14} />
                <span>Model Routing</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === 'skills'}
                className={`settings-tab-btn ${tab === 'skills' ? 'active' : ''}`}
                onClick={() => setTab('skills')}
              >
                <Sparkles size={14} />
                <span>Skills &amp; Bots</span>
              </button>
            </div>

            {error && (
              <div
                className="error-banner compact"
                style={{ margin: 'var(--space-2-5) var(--space-4) 0' }}
              >
                <span>{error}</span>
                <button type="button" className="icon-btn" onClick={clearError}>
                  <X size={12} />
                </button>
              </div>
            )}

            <div className="settings-content">
              {tab === 'project' && <ProjectConfigTab project={activeProject} />}

              {tab === 'hooks' && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-3)' }}>
                  <div className="lg-inset-card" style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 'var(--space-2)' }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
                      <ShieldCheck size={16} style={{ color: 'var(--lg-accent-emerald)', flexShrink: 0 }} />
                      <div>
                        <div style={{ fontSize: 'var(--text-xs)', fontWeight: 600 }}>
                          Canary Verified · PostToolUse Bot Short-Circuit Active
                        </div>
                        <div style={{ fontSize: 'var(--text-2xs)', color: 'var(--muted-foreground)' }}>
                          `ORCA_BOT_ROLE` skips interactive ledger reminders inside worker turns.
                        </div>
                      </div>
                    </div>
                    <span className="fd-proof-pill passed lg-tabular">1.0.129</span>
                  </div>

                  <HooksTab projectId={activeProjectId} worktreeId={activeWorktreeId} />

                  <div className="lg-inset-card" style={{ padding: 'var(--space-2)' }}>
                    <button
                      type="button"
                      className="fd-btn-ghost"
                      style={{ width: '100%', justifyContent: 'space-between', border: 'none', height: 'var(--control-h-sm)' }}
                      onClick={() => setMcpExpanded((v) => !v)}
                      aria-expanded={mcpExpanded}
                    >
                      <span>MCP Servers</span>
                      {mcpExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                    </button>
                    {mcpExpanded && (
                      <div style={{ paddingTop: 'var(--space-2)' }}>
                        <McpServersTab projectId={activeProjectId} />
                      </div>
                    )}
                  </div>
                </div>
              )}

              {tab === 'routing' && <ModelRoutingTab />}

              {tab === 'skills' && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 'var(--space-3)' }}>
                  <div className="fd-mode-group" role="tablist" aria-label="Skills and Bots" style={{ alignSelf: 'flex-start' }}>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={skillsSubTab === 'skills'}
                      className={`fd-mode-btn ${skillsSubTab === 'skills' ? 'active' : ''}`}
                      onClick={() => setSkillsSubTab('skills')}
                    >
                      Skills Registry
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={skillsSubTab === 'heuristics'}
                      className={`fd-mode-btn ${skillsSubTab === 'heuristics' ? 'active' : ''}`}
                      onClick={() => setSkillsSubTab('heuristics')}
                    >
                      Heuristics
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={skillsSubTab === 'bots'}
                      className={`fd-mode-btn ${skillsSubTab === 'bots' ? 'active' : ''}`}
                      onClick={() => setSkillsSubTab('bots')}
                    >
                      Bot Studio
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={skillsSubTab === 'schedules'}
                      className={`fd-mode-btn ${skillsSubTab === 'schedules' ? 'active' : ''}`}
                      onClick={() => setSkillsSubTab('schedules')}
                    >
                      Schedules
                    </button>
                  </div>

                  {skillsSubTab === 'skills' ? (
                    <SkillsTab project={activeProject} />
                  ) : skillsSubTab === 'heuristics' ? (
                    <HeuristicsTab project={activeProject} />
                  ) : skillsSubTab === 'bots' ? (
                    <BotStudioPanel />
                  ) : (
                    <SchedulesTab />
                  )}
                </div>
              )}
            </div>
          </div>

          <div className="settings-right-v22">
            <CopilotSessionsCatalog onOpened={() => setOpen(false)} />
          </div>
        </div>
      </div>
    </div>
  )
}
