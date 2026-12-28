import { useState } from 'react'
import {
  Archive,
  ArrowLeft,
  Bot,
  CheckCircle2,
  Clock,
  FolderGit2,
  GitBranch,
  Inbox,
  LifeBuoy,
  Plus,
  Search,
  Sparkles,
  Star,
  Wrench,
} from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { V2MailboxFolder } from '../../types/v2'
import { CampaignDagView } from './CampaignDagView'
import { ProofCardView } from './ProofCardView'

export function MailboxWorkspace() {
  const cards = useV2Store((s) => s.cards)
  const bots = useV2Store((s) => s.bots)
  const selectedFolder = useV2Store((s) => s.selectedFolder)
  const selectedCampaignId = useV2Store((s) => s.selectedCampaignId)
  const selectedProjectId = useV2Store((s) => s.selectedProjectId)
  const mailboxSubView = useV2Store((s) => s.mailboxSubView)
  const selectedCardId = useV2Store((s) => s.selectedCardId)
  const searchQuery = useV2Store((s) => s.searchQuery)
  const setSelectedFolder = useV2Store((s) => s.setSelectedFolder)
  const setSelectedCampaign = useV2Store((s) => s.setSelectedCampaign)
  const setSelectedProject = useV2Store((s) => s.setSelectedProject)
  const setMailboxSubView = useV2Store((s) => s.setMailboxSubView)
  const selectCard = useV2Store((s) => s.selectCard)
  const setSearchQuery = useV2Store((s) => s.setSearchQuery)
  const toggleBot = useV2Store((s) => s.toggleBot)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)
  const registeredProjects = useWorkspaceStore((s) => s.projects)
  const pickAndRegisterProject = useWorkspaceStore((s) => s.pickAndRegisterProject)

  const [mobilePane, setMobilePane] = useState<'folders' | 'list' | 'detail'>('list')

  const supportEnabled = bots.some((b) => b.id === 'support' && b.enabled)

  const folderItems: Array<{ id: V2MailboxFolder; label: string; icon: typeof Inbox; count: number }> = [
    { id: 'inbox', label: 'Inbox', icon: Inbox, count: cards.filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox').length },
    { id: 'flagged', label: 'Flagged', icon: Star, count: cards.filter((c) => c.is_flagged).length },
    { id: 'reminders', label: 'Reminders', icon: Clock, count: cards.filter((c) => Boolean(c.remind_at)).length },
    { id: 'auto_approved', label: 'Auto-Approved', icon: CheckCircle2, count: cards.filter((c) => c.mailbox_folder === 'auto_approved').length },
    { id: 'ea_maintenance', label: 'EA Maintenance', icon: Wrench, count: cards.filter((c) => c.mailbox_folder === 'ea_maintenance').length },
    ...(supportEnabled
      ? [{ id: 'support_queue' as V2MailboxFolder, label: 'Support Queue', icon: LifeBuoy, count: cards.filter((c) => c.mailbox_folder === 'support_queue').length }]
      : []),
    { id: 'zpd_digest', label: 'ZPD Digest', icon: Sparkles, count: cards.filter((c) => c.mailbox_folder === 'zpd_digest').length },
    { id: 'archive', label: 'Archive', icon: Archive, count: cards.filter((c) => c.mailbox_folder === 'archive').length },
  ]

  const campaigns = Array.from(new Set(cards.map((c) => c.campaign_id).filter(Boolean) as string[]))
  const projects = Array.from(new Set([...registeredProjects.map((p) => p.name), ...cards.map((c) => c.project_id)]))

  const filteredCards = cards.filter((c) => {
    if (selectedCampaignId && c.campaign_id !== selectedCampaignId) return false
    if (selectedProjectId && c.project_id !== selectedProjectId) return false
    if (!selectedCampaignId && !selectedProjectId) {
      if (selectedFolder === 'flagged' && !c.is_flagged) return false
      else if (selectedFolder === 'reminders' && !c.remind_at) return false
      else if (selectedFolder !== 'flagged' && selectedFolder !== 'reminders' && c.mailbox_folder !== selectedFolder) return false
    }
    if (searchQuery.trim()) {
      const q = searchQuery.toLowerCase()
      return c.title.toLowerCase().includes(q) || c.summary.header.breadcrumb.toLowerCase().includes(q)
    }
    return true
  })

  const activeCard = filteredCards.find((c) => c.id === selectedCardId) ?? filteredCards[0] ?? null

  return (
    <div className="v2-root" data-testid="v2-mailbox-workspace">
      <div className={`v2-mailbox mobile-pane-${mobilePane}`}>
        {/* Left Column: Smart Views, Campaign Tree, Project Tree, Bots Strip */}
        <aside className="v2-mb-left" aria-label="Mailbox navigation">
          <button
            type="button"
            className="v2-btn v2-btn-primary"
            onClick={() => setActiveWorkspace('home')}
          >
            <Plus size={12} />
            <span>Ask First Mate</span>
          </button>

          <div className="v2-mb-section-title">Smart Views</div>
          <div className="v2-folder-list">
            {folderItems.map((f) => {
              const Icon = f.icon
              const active = !selectedCampaignId && !selectedProjectId && selectedFolder === f.id
              return (
                <button
                  key={f.id}
                  type="button"
                  className={`v2-folder-btn ${active ? 'active' : ''}`}
                  onClick={() => {
                    setSelectedFolder(f.id)
                    setMobilePane('list')
                  }}
                >
                  <span className="v2-folder-label">
                    <Icon size={13} />
                    <span className="truncate">{f.label}</span>
                  </span>
                  <span className="v2-count-pill">{f.count}</span>
                </button>
              )
            })}
          </div>

          <div className="v2-mb-section-title">Campaigns</div>
          <div className="v2-folder-list">
            {campaigns.map((cid) => (
              <div key={cid} className="v2-control-row" style={{ gap: 'var(--space-1)', flexWrap: 'nowrap' }}>
                <button
                  type="button"
                  className={`v2-folder-btn ${selectedCampaignId === cid && mailboxSubView === 'cards' ? 'active' : ''}`}
                  style={{ flex: 1, minWidth: 0 }}
                  onClick={() => {
                    setSelectedCampaign(cid, 'cards')
                    setMobilePane('list')
                  }}
                >
                  <span className="v2-folder-label">
                    <GitBranch size={12} />
                    <span className="truncate">{cid}</span>
                  </span>
                </button>
                <button
                  type="button"
                  className={`v2-btn v2-btn-sm ${selectedCampaignId === cid && mailboxSubView === 'dag' ? 'v2-btn-primary' : ''}`}
                  onClick={() => {
                    setSelectedCampaign(cid, 'dag')
                    setMobilePane('detail')
                  }}
                >
                  DAG
                </button>
              </div>
            ))}
          </div>

          <div className="v2-control-row" style={{ justifyContent: 'space-between' }}>
            <div className="v2-mb-section-title">Projects</div>
            <button
              type="button"
              className="v2-btn v2-btn-sm"
              title="Add project folder"
              aria-label="Add project folder"
              onClick={() => void pickAndRegisterProject()}
            >
              <Plus size={12} />
            </button>
          </div>
          <div className="v2-folder-list">
            {projects.map((pid) => (
              <button
                key={pid}
                type="button"
                className={`v2-folder-btn ${selectedProjectId === pid ? 'active' : ''}`}
                onClick={() => {
                  setSelectedProject(pid)
                  setMobilePane('list')
                }}
              >
                <span className="v2-folder-label">
                  <FolderGit2 size={12} />
                  <span className="truncate">{pid}</span>
                </span>
              </button>
            ))}
          </div>

          <div className="v2-bots-strip">
            <div className="v2-mb-section-title">Bots Status</div>
            <div className="v2-bot-chips">
              {bots.filter((b) => b.id !== 'lead').map((b) => (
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
              className="v2-btn v2-btn-sm"
              onClick={() => setActiveWorkspace('bots')}
            >
              <Bot size={12} />
              <span>Bot Studio</span>
            </button>
          </div>
        </aside>

        {/* Middle Column: Scannable Card List */}
        <section className="v2-mb-list" aria-label="Cards list">
          <div className="v2-mb-list-header">
            <div className="v2-control-row" style={{ justifyContent: 'space-between' }}>
              <button type="button" className="v2-btn v2-btn-sm v2-mobile-back" onClick={() => setMobilePane('folders')}>
                <ArrowLeft size={12} />
                <span>Views</span>
              </button>
              <span style={{ fontSize: 'var(--text-xs)', fontWeight: 600 }}>
                {selectedCampaignId ?? selectedProjectId ?? selectedFolder.replace('_', ' ')} ({filteredCards.length})
              </span>
              {selectedCampaignId && (
                <button
                  type="button"
                  className="v2-btn v2-btn-sm"
                  onClick={() => setMailboxSubView(mailboxSubView === 'dag' ? 'cards' : 'dag')}
                >
                  {mailboxSubView === 'dag' ? 'Cards' : 'Live DAG'}
                </button>
              )}
            </div>
            <div style={{ position: 'relative', display: 'flex', alignItems: 'center' }}>
              <Search size={12} style={{ position: 'absolute', left: 'var(--space-2)', color: 'var(--muted-foreground)' }} />
              <input
                type="search"
                className="v2-input"
                style={{ width: '100%', paddingLeft: 'var(--space-6)' }}
                placeholder="Search cards…"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
              />
            </div>
          </div>

          <div className="v2-mb-items">
            {filteredCards.length === 0 ? (
              <div style={{ padding: 'var(--space-4)', fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)' }}>
                No cards in this view.
              </div>
            ) : (
              filteredCards.map((c) => (
                <button
                  key={c.id}
                  type="button"
                  className={`v2-card-row ${activeCard?.id === c.id ? 'active' : ''} ${c.is_read ? '' : 'unread'}`}
                  onClick={() => {
                    selectCard(c.id)
                    setMailboxSubView('cards')
                    setMobilePane('detail')
                  }}
                >
                  <div className="v2-card-row-top">
                    <span className="truncate">{c.project_name ?? c.project_id} · {c.summary.header.executor_model}</span>
                    {c.is_flagged && <Star size={11} fill="currentColor" />}
                  </div>
                  <div className="v2-card-row-title">
                    <span className={`v2-sev-dot v2-sev-${c.severity}`} aria-hidden="true" />
                    <span className="truncate">{c.title}</span>
                  </div>
                  <div className="v2-card-row-top">
                    <span>Kripke: {c.summary.gates.kripke}</span>
                    <span>{c.card_type.replace('_', ' ')}</span>
                  </div>
                </button>
              ))
            )}
          </div>
        </section>

        {/* Right Column: Proof Card OR Live Pipeline (DAG) */}
        {mailboxSubView === 'dag' ? (
          <CampaignDagView onShowCards={() => setMailboxSubView('cards')} />
        ) : activeCard ? (
          <ProofCardView card={activeCard} onMobileBack={() => setMobilePane('list')} />
        ) : (
          <section className="v2-mb-detail" style={{ alignItems: 'center', justifyContent: 'center' }}>
            <div style={{ fontSize: 'var(--text-xs)', color: 'var(--muted-foreground)' }}>
              Select a card to inspect its 10-second proof box.
            </div>
          </section>
        )}
      </div>
    </div>
  )
}
