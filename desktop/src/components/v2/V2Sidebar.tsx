import { useState } from 'react'
import {
  Archive,
  ArrowLeftRight,
  Bot,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  FolderGit2,
  FolderOpen,
  Inbox,
  LifeBuoy,
  Moon,
  Plus,
  Sparkles,
  Star,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { V2MailboxFolder } from '../../types/v2'

interface Props {
  onNavigateMobile?: (pane: 'list' | 'detail') => void
  onNewTask?: () => void
  className?: string
}

export function V2Sidebar({ onNavigateMobile, onNewTask, className }: Props) {
  const cards = useV2Store((s) => s.cards)
  const runs = useV2Store((s) => s.runs)
  const dagNodes = useV2Store((s) => s.dagNodes)
  const bots = useV2Store((s) => s.bots)
  const selectedFolder = useV2Store((s) => s.selectedFolder)
  const selectedCampaignId = useV2Store((s) => s.selectedCampaignId)
  const selectedProjectId = useV2Store((s) => s.selectedProjectId)
  const mailboxSubView = useV2Store((s) => s.mailboxSubView)
  const setSelectedFolder = useV2Store((s) => s.setSelectedFolder)
  const setSelectedCampaign = useV2Store((s) => s.setSelectedCampaign)
  const setSelectedProject = useV2Store((s) => s.setSelectedProject)
  const selectCard = useV2Store((s) => s.selectCard)
  const toggleBot = useV2Store((s) => s.toggleBot)

  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)

  const registeredProjects = useWorkspaceStore((s) => s.projects)
  const pickAndRegisterProject = useWorkspaceStore((s) => s.pickAndRegisterProject)

  const [expandedCampaigns, setExpandedCampaigns] = useState<Record<string, boolean>>({})

  const supportEnabled = bots.some((b) => b.id === 'support' && b.enabled)
  const inboxCount = cards.filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox').length
  const flaggedCount = cards.filter((c) => c.is_flagged).length
  const remindersCount = cards.filter((c) => Boolean(c.remind_at)).length
  const autoApprovedCount = cards.filter((c) => c.mailbox_folder === 'auto_approved').length
  const sleepCount = cards.filter((c) => c.mailbox_folder === 'ea_maintenance').length
  const supportCount = cards.filter((c) => c.mailbox_folder === 'support_queue').length
  const zpdCount = cards.filter((c) => c.mailbox_folder === 'zpd_digest').length
  const archiveCount = cards.filter((c) => c.mailbox_folder === 'archive').length

  const folderItems: Array<{
    id: V2MailboxFolder
    label: string
    subtitle?: string
    icon: typeof Inbox
    count: number
    tone?: 'danger' | 'warn' | 'ok' | 'neutral'
  }> = [
    { id: 'inbox', label: 'Inbox (Needs You)', icon: Inbox, count: inboxCount, tone: inboxCount > 0 ? 'danger' : 'neutral' },
    { id: 'flagged', label: 'Flagged / Important', icon: Star, count: flaggedCount, tone: flaggedCount > 0 ? 'warn' : 'neutral' },
    { id: 'reminders', label: 'Reminders / Overdue', icon: Clock, count: remindersCount, tone: remindersCount > 0 ? 'warn' : 'neutral' },
    { id: 'auto_approved', label: 'Auto-Approved', subtitle: 'precedents', icon: CheckCircle2, count: autoApprovedCount, tone: autoApprovedCount > 0 ? 'ok' : 'neutral' },
    { id: 'ea_maintenance', label: 'Sleep Proposals', subtitle: 'nightly lessons.md updates', icon: Moon, count: sleepCount, tone: 'neutral' },
    ...(supportEnabled
      ? [{ id: 'support_queue' as V2MailboxFolder, label: 'Support Queue', icon: LifeBuoy, count: supportCount, tone: 'warn' as const }]
      : []),
    { id: 'zpd_digest', label: 'ZPD Digest', icon: Sparkles, count: zpdCount, tone: 'neutral' },
    { id: 'archive', label: 'Archive', icon: Archive, count: archiveCount, tone: 'neutral' },
  ]

  const campaignIds = Array.from(
    new Set([
      ...cards.map((c) => c.campaign_id).filter(Boolean) as string[],
      ...(dagNodes.length > 0 && selectedCampaignId ? [selectedCampaignId] : []),
    ]),
  )

  const projectMap = new Map<string, { id: string; label: string; count: number }>()
  const byNameLower = new Map<string, string>()
  for (const p of registeredProjects) {
    projectMap.set(p.id, { id: p.id, label: p.name, count: 0 })
    byNameLower.set(p.name.toLowerCase(), p.id)
  }
  for (const c of cards) {
    const canonId = projectMap.has(c.project_id)
      ? c.project_id
      : (byNameLower.get(c.project_id.toLowerCase()) ??
        byNameLower.get((c.project_name ?? '').toLowerCase()) ??
        c.project_id)
    const existing = projectMap.get(canonId)
    if (existing) {
      existing.count += 1
    } else {
      projectMap.set(canonId, { id: canonId, label: c.project_name ?? c.project_id, count: 1 })
    }
  }
  const projectList = Array.from(projectMap.values())

  const activeWorkerCount =
    runs.filter((r) => r.lifecycle === 'staged').length ||
    dagNodes.filter((n) => n.status === 'running').length

  const runningDagCount = dagNodes.filter((n) => n.status === 'running').length

  const isExpanded = (cid: string) => expandedCampaigns[cid] ?? true

  const badgeClass = (tone?: 'danger' | 'warn' | 'ok' | 'neutral') => {
    if (tone === 'danger') return 'v2-count-pill v2-count-danger'
    if (tone === 'warn') return 'v2-count-pill v2-count-warn'
    if (tone === 'ok') return 'v2-count-pill v2-count-ok'
    return 'v2-count-pill'
  }

  return (
    <aside className={`v2-sidebar ${className ?? ''}`} aria-label="Helm navigation">
      <button
        type="button"
        className="v2-btn v2-btn-primary v2-sidebar-cta"
        onClick={() => {
          setActiveWorkspace('home')
          onNewTask?.()
        }}
      >
        <Plus size={13} />
        <span>New Task / Ask Helm</span>
      </button>

      <div className="v2-sidebar-scroll">
        <div className="v2-mb-section-title">Smart Mailboxes</div>
        <div className="v2-folder-list">
          {folderItems.map((f) => {
            const Icon = f.icon
            const active =
              activeWorkspace === 'mailbox' &&
              !selectedCampaignId &&
              !selectedProjectId &&
              selectedFolder === f.id
            return (
              <button
                key={f.id}
                type="button"
                className={`v2-folder-btn ${f.subtitle ? 'has-sub' : ''} ${active ? 'active' : ''}`}
                onClick={() => {
                  setSelectedFolder(f.id)
                  setActiveWorkspace('mailbox')
                  onNavigateMobile?.('list')
                }}
              >
                <span className="v2-folder-label">
                  <Icon size={13} className="v2-folder-icon" />
                  <span className="v2-folder-text">
                    <span className="truncate">{f.label}</span>
                    {f.subtitle && <span className="v2-folder-sub truncate">{f.subtitle}</span>}
                  </span>
                </span>
                {(f.count > 0 || f.id === 'inbox') && (
                  <span className={badgeClass(f.tone)}>{f.count}</span>
                )}
              </button>
            )
          })}
        </div>

        <div className="v2-sidebar-section-header">
          <div className="v2-mb-section-title">Campaigns</div>
        </div>
        <div className="v2-folder-list">
          {campaignIds.length === 0 ? (
            <div className="v2-sidebar-empty">No active campaigns</div>
          ) : (
            campaignIds.map((cid) => {
              const campCards = cards.filter((c) => c.campaign_id === cid)
              const open = isExpanded(cid)
              const campActive = activeWorkspace === 'mailbox' && selectedCampaignId === cid
              const label = cid === 'camp-blazor' ? 'Blazor Migration' : cid
              return (
                <div key={cid} className="v2-camp-group">
                  <div className="v2-camp-row">
                    <button
                      type="button"
                      className={`v2-folder-btn v2-camp-toggle ${campActive && mailboxSubView === 'cards' ? 'active' : ''}`}
                      onClick={() => {
                        setSelectedCampaign(cid, 'cards')
                        setActiveWorkspace('mailbox')
                        onNavigateMobile?.('list')
                      }}
                    >
                      <span className="v2-folder-label">
                        <span
                          role="presentation"
                          className="v2-chevron-hit"
                          onClick={(e) => {
                            e.stopPropagation()
                            setExpandedCampaigns((prev) => ({ ...prev, [cid]: !open }))
                          }}
                        >
                          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                        </span>
                        <FolderOpen size={13} className="v2-folder-icon" />
                        <span className="v2-folder-text">
                          <span className="truncate">{label}</span>
                          {dagNodes.length > 0 && (
                            <span className="v2-folder-sub truncate">
                              Running ({runningDagCount}/{dagNodes.length})
                            </span>
                          )}
                        </span>
                      </span>
                      <span className="v2-count-pill">{campCards.length}</span>
                    </button>
                    <button
                      type="button"
                      className={`v2-btn v2-btn-xs ${campActive && mailboxSubView === 'dag' ? 'v2-btn-primary' : ''}`}
                      title="Open Campaign Live Pipeline (DAG)"
                      onClick={() => {
                        setSelectedCampaign(cid, 'dag')
                        setActiveWorkspace('mailbox')
                        onNavigateMobile?.('detail')
                      }}
                    >
                      DAG
                    </button>
                  </div>

                  {open && campCards.length > 0 && (
                    <div className="v2-camp-children">
                      {campCards.slice(0, 4).map((c) => {
                        const childLabel =
                          c.card_type === 'pilot_review'
                            ? 'Pilot #1 Sample'
                            : c.mailbox_folder === 'auto_approved'
                              ? 'Auto-Approved'
                              : c.title
                        return (
                          <button
                            key={c.id}
                            type="button"
                            className="v2-camp-child"
                            onClick={() => {
                              setSelectedCampaign(cid, 'cards')
                              selectCard(c.id)
                              setActiveWorkspace('mailbox')
                              onNavigateMobile?.('detail')
                            }}
                          >
                            <span className={`v2-sev-dot v2-sev-${c.severity}`} aria-hidden="true" />
                            <span className="truncate">{childLabel}</span>
                            {c.mailbox_folder === 'auto_approved' ? (
                              <span className="v2-child-meta">Auto</span>
                            ) : c.severity === 'red' ? (
                              <span className="v2-count-pill v2-count-danger">!</span>
                            ) : null}
                          </button>
                        )
                      })}
                    </div>
                  )}
                </div>
              )
            })
          )}
        </div>

        <div className="v2-sidebar-section-header">
          <div className="v2-mb-section-title">Projects</div>
          <button
            type="button"
            className="v2-icon-mini"
            title="Add project folder"
            aria-label="Add project folder"
            onClick={() => void pickAndRegisterProject()}
          >
            <Plus size={12} />
          </button>
        </div>
        <div className="v2-folder-list">
          {projectList.length === 0 ? (
            <div className="v2-sidebar-empty">No projects registered</div>
          ) : (
            projectList.map((proj) => (
              <button
                key={proj.id}
                type="button"
                className={`v2-folder-btn ${activeWorkspace === 'mailbox' && selectedProjectId === proj.id ? 'active' : ''}`}
                onClick={() => {
                  setSelectedProject(proj.id)
                  setActiveWorkspace('mailbox')
                  onNavigateMobile?.('list')
                }}
              >
                <span className="v2-folder-label">
                  <FolderGit2 size={13} className="v2-folder-icon" />
                  <span className="truncate">{proj.label}</span>
                </span>
                {proj.count > 0 && <span className="v2-count-pill">{proj.count}</span>}
              </button>
            ))
          )}
        </div>
      </div>

      <div className="v2-bots-strip">
        <div className="v2-fm-header">
          <div className="v2-fm-status">
            <span className={`v2-fm-dot ${activeWorkerCount > 0 ? 'running' : ''}`} aria-hidden="true" />
            <span className="truncate">
              <strong>Helm</strong> · {activeWorkerCount} active
            </span>
          </div>
          <button
            type="button"
            className="v2-bot-chip"
            title="Open Bot Studio"
            onClick={() => setActiveWorkspace('bots')}
          >
            <Bot size={10} />
            <span>Studio</span>
          </button>
        </div>

        <div className="v2-bot-chips">
          {bots
            .filter((b) => b.id !== 'lead')
            .map((b) => (
              <button
                key={b.id}
                type="button"
                className={`v2-bot-chip ${b.enabled ? 'on' : ''}`}
                title={`Toggle ${b.name}`}
                onClick={() => toggleBot(b.id, !b.enabled)}
              >
                <span>{b.id === 'ea' ? 'EA' : b.id === 'support' ? 'Sup' : b.id === 'zpd_digest' ? 'ZPD' : b.id}</span>
                <span>{b.enabled ? 'ON' : 'OFF'}</span>
              </button>
            ))}
        </div>

        <button
          type="button"
          className="v2-btn v2-btn-sm v2-sidebar-live-btn"
          onClick={() => setActiveWorkspace('build')}
        >
          <ArrowLeftRight size={12} />
          <span>Switch to Live Chat / Terminal</span>
        </button>
      </div>
    </aside>
  )
}
