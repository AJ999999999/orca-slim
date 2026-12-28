import { useState } from 'react'
import { ArrowLeft, Search, Star } from 'lucide-react'
import { useV2Store } from '../../stores/v2Store'
import type { V2MailboxFolder } from '../../types/v2'
import { CampaignDagView } from './CampaignDagView'
import { ProofCardView } from './ProofCardView'
import { V2Sidebar } from './V2Sidebar'
import { compactModelName, formatRelativeTime } from './v2Utils'

export function MailboxWorkspace() {
  const cards = useV2Store((s) => s.cards)
  const selectedFolder = useV2Store((s) => s.selectedFolder)
  const selectedCampaignId = useV2Store((s) => s.selectedCampaignId)
  const selectedProjectId = useV2Store((s) => s.selectedProjectId)
  const mailboxSubView = useV2Store((s) => s.mailboxSubView)
  const selectedCardId = useV2Store((s) => s.selectedCardId)
  const searchQuery = useV2Store((s) => s.searchQuery)
  const setSelectedFolder = useV2Store((s) => s.setSelectedFolder)
  const setMailboxSubView = useV2Store((s) => s.setMailboxSubView)
  const selectCard = useV2Store((s) => s.selectCard)
  const setSearchQuery = useV2Store((s) => s.setSearchQuery)

  const [mobilePane, setMobilePane] = useState<'folders' | 'list' | 'detail'>('list')
  const [quickAll, setQuickAll] = useState(false)

  const inboxCount = cards.filter((c) => c.mailbox_folder === 'inbox' && c.status === 'inbox').length

  const filteredCards = cards.filter((c) => {
    if (!quickAll) {
      if (selectedCampaignId && c.campaign_id !== selectedCampaignId) return false
      if (selectedProjectId && c.project_id !== selectedProjectId) return false
      if (!selectedCampaignId && !selectedProjectId) {
        if (selectedFolder === 'flagged' && !c.is_flagged) return false
        else if (selectedFolder === 'reminders' && !c.remind_at) return false
        else if (
          selectedFolder !== 'flagged' &&
          selectedFolder !== 'reminders' &&
          c.mailbox_folder !== selectedFolder
        ) {
          return false
        }
      }
    }
    if (searchQuery.trim()) {
      const q = searchQuery.toLowerCase()
      return (
        c.title.toLowerCase().includes(q) ||
        c.summary.header.breadcrumb.toLowerCase().includes(q) ||
        c.summary.ten_second_box.done.toLowerCase().includes(q)
      )
    }
    return true
  })

  const activeCard = filteredCards.find((c) => c.id === selectedCardId) ?? filteredCards[0] ?? null
  const isDag = mailboxSubView === 'dag'

  const quickFilters: Array<{ id: 'all' | V2MailboxFolder; label: string }> = [
    { id: 'all', label: 'All' },
    { id: 'inbox', label: `Needs You (${inboxCount})` },
    { id: 'flagged', label: 'Flagged' },
    { id: 'auto_approved', label: 'Auto-Approved' },
    { id: 'ea_maintenance', label: 'Sleep' },
  ]

  const isQuickActive = (id: 'all' | V2MailboxFolder) => {
    if (id === 'all') return quickAll
    return !quickAll && !selectedCampaignId && !selectedProjectId && selectedFolder === id
  }

  return (
    <div className="v2-root" data-testid="v2-mailbox-workspace">
      <div className={`v2-mailbox ${isDag ? 'dag-mode' : ''} mobile-pane-${mobilePane}`}>
        <V2Sidebar
          className="v2-mb-left"
          onNavigateMobile={(pane) => {
            setQuickAll(false)
            setMobilePane(pane)
          }}
        />

        {!isDag && (
          <section className="v2-mb-list" aria-label="Cards list">
            <div className="v2-mb-list-header">
              <div className="v2-control-row v2-list-mobile-bar">
                <button
                  type="button"
                  className="v2-btn v2-btn-sm v2-mobile-back"
                  onClick={() => setMobilePane('folders')}
                >
                  <ArrowLeft size={12} />
                  <span>Views</span>
                </button>
                <span className="v2-list-title">
                  {quickAll
                    ? 'All Cards'
                    : selectedCampaignId === 'camp-blazor'
                      ? 'Blazor Migration'
                      : (selectedCampaignId ?? selectedProjectId ?? selectedFolder.replace('_', ' '))}{' '}
                  ({filteredCards.length})
                </span>
                {selectedCampaignId && (
                  <button
                    type="button"
                    className="v2-btn v2-btn-sm"
                    onClick={() => setMailboxSubView('dag')}
                  >
                    Live DAG
                  </button>
                )}
              </div>

              <div className="v2-search-wrap">
                <Search size={13} className="v2-search-icon" />
                <input
                  type="search"
                  className="v2-input v2-search-input"
                  placeholder="Search Inbox (Ctrl+K)…"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                />
              </div>

              <div className="v2-quick-filters" role="tablist" aria-label="Quick filters">
                {quickFilters.map((qf) => (
                  <button
                    key={qf.id}
                    type="button"
                    role="tab"
                    aria-selected={isQuickActive(qf.id)}
                    className={`v2-filter-pill ${qf.id === 'inbox' && inboxCount > 0 ? 'tone-danger' : ''} ${isQuickActive(qf.id) ? 'active' : ''}`}
                    onClick={() => {
                      if (qf.id === 'all') {
                        setQuickAll(true)
                      } else {
                        setQuickAll(false)
                        setSelectedFolder(qf.id)
                      }
                    }}
                  >
                    {qf.label}
                  </button>
                ))}
              </div>
            </div>

            <div className="v2-mb-items">
              {filteredCards.length === 0 ? (
                <div className="v2-empty-hint v2-empty-pad">No cards in this view.</div>
              ) : (
                filteredCards.map((c) => {
                  const kripkeOk = c.summary.gates.kripke === 'true'
                  const blocked = c.summary.gates.danger_flags.length > 0
                  return (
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
                      <div className="v2-card-row-title">
                        <span className={`v2-sev-dot v2-sev-${c.severity}`} aria-hidden="true" />
                        {c.is_flagged && <Star size={12} className="v2-star-icon" fill="currentColor" />}
                        <span className="truncate">{c.title}</span>
                      </div>
                      <div className="v2-card-row-meta truncate">
                        {c.project_name ?? c.project_id} · {formatRelativeTime(c.updated_at)} ·{' '}
                        {compactModelName(c.summary.header.executor_model)}
                      </div>
                      <div className="v2-card-row-chips">
                        <span className={`v2-pill ${kripkeOk ? 'v2-pill-ok' : 'v2-pill-danger'}`}>
                          Kripke: {c.summary.gates.kripke.toUpperCase()}
                        </span>
                        {c.card_type === 'pilot_review' && (
                          <span className="v2-pill v2-pill-info">Pilot #1</span>
                        )}
                        {c.card_type === 'tournament' && (
                          <span className="v2-pill v2-pill-purple">3 Candidates</span>
                        )}
                        {blocked && (
                          <span className="v2-pill v2-pill-danger truncate">
                            {c.summary.gates.danger_flags[0]}
                          </span>
                        )}
                      </div>
                      <div className="v2-card-row-done truncate">
                        Done: {c.summary.ten_second_box.done}
                      </div>
                    </button>
                  )
                })
              )}
            </div>
          </section>
        )}

        {isDag ? (
          <CampaignDagView onShowCards={() => setMailboxSubView('cards')} />
        ) : activeCard ? (
          <ProofCardView card={activeCard} onMobileBack={() => setMobilePane('list')} />
        ) : (
          <section className="v2-mb-detail v2-mb-empty">
            <div className="v2-empty-hint">Select a card to inspect its 10-second decision card.</div>
          </section>
        )}
      </div>
    </div>
  )
}
