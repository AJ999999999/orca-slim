import { Activity, BookOpen, CalendarClock, Database, Sparkles } from 'lucide-react'
import { useAmbientStore } from '../../stores/ambientStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { MemoryTab } from '../../types/workbench'
import { MemoryWorkbenchPanel } from '../MemoryWorkbenchPanel'
import { SkillsRegistryPanel } from '../SkillsRegistryPanel'
import { VaultInsightsPanel } from '../VaultInsightsPanel'
import { PanelErrorBoundary } from '../workbench/PanelErrorBoundary'

export function MemoryWorkspace() {
  const memoryTab = useLayoutStore((s) => s.memoryTab)
  const setMemoryTab = useLayoutStore((s) => s.setMemoryTab)
  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const unreadBriefingsCount = useAmbientStore((s) => s.unreadBriefingsCount)
  const watchdogStatus = useAmbientStore((s) => s.watchdogStatus)

  const tabs: Array<{
    id: MemoryTab
    label: string
    icon: typeof BookOpen
    badge?: number | string
    badgeTone?: 'amber' | 'red'
  }> = [
    { id: 'rules', label: 'Ledger Rules', icon: BookOpen },
    { id: 'skills', label: 'Skills', icon: Sparkles },
    { id: 'vault', label: 'Vault & Insights', icon: Database },
    {
      id: 'briefings',
      label: '9–5 Briefings',
      icon: CalendarClock,
      badge: unreadBriefingsCount > 0 ? unreadBriefingsCount : undefined,
      badgeTone: 'amber',
    },
    {
      id: 'health',
      label: 'Health & Watchdog',
      icon: Activity,
      badge:
        watchdogStatus === 'alert'
          ? 'alert'
          : watchdogStatus === 'warn'
            ? 'warn'
            : undefined,
      badgeTone: watchdogStatus === 'alert' ? 'red' : 'amber',
    },
  ]

  return (
    <div className="ws-shell" data-testid="memory-workspace">
      <div className="ws-header">
        <div className="ws-tabs" role="tablist" aria-label="Memory and governance views">
          {tabs.map((t) => {
            const Icon = t.icon
            const active = memoryTab === t.id
            return (
              <button
                key={t.id}
                type="button"
                role="tab"
                aria-selected={active}
                className={`pane-tab ${active ? 'active' : ''}`}
                onClick={() => setMemoryTab(t.id)}
              >
                <Icon size={13} />
                <span>{t.label}</span>
                {t.badge !== undefined && (
                  <span
                    className={`badge ${t.badgeTone === 'red' ? 'badge-red' : 'badge-amber'} mono`}
                  >
                    {t.badge}
                  </span>
                )}
              </button>
            )
          })}
        </div>
        <span className="muted-xs ws-header-hint">
          {memoryTab === 'rules'
            ? 'Curate long-term ledger rules · click any row to inspect or promote'
            : memoryTab === 'skills'
              ? 'Manage Copilot skill library, ROI telemetry, & EA bot-worktree hygiene'
              : memoryTab === 'vault'
                ? 'FTS5 transcript search & STC synaptic insight graph'
                : memoryTab === 'briefings'
                  ? '9–5 Boot, Wrap-up & Dreaming briefings'
                  : '0-LLM Watchdog checks, ledger sync & governance friction telemetry'}
        </span>
      </div>

      <div className="ws-body">
        <PanelErrorBoundary key={memoryTab} label={`Memory ${memoryTab}`}>
          {memoryTab === 'vault' ? (
            <VaultInsightsPanel activeProjectId={activeProjectId} />
          ) : memoryTab === 'skills' ? (
            <SkillsRegistryPanel />
          ) : (
            <MemoryWorkbenchPanel section={memoryTab} />
          )}
        </PanelErrorBoundary>
      </div>
    </div>
  )
}
