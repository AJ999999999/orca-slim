import { useEffect, useMemo, useState } from 'react'
import { Check, CheckCircle2, Loader2, Play, RefreshCw, Send, X } from 'lucide-react'
import { outboxDecide, outboxList, outboxMarkExecuted } from '../rpc'
import { useAmbientStore } from '../stores/ambientStore'
import type { ActionOutboxRecord } from '../types/workbench'
import { EmptyState } from './ui/EmptyState'

const STATUSES: Array<ActionOutboxRecord['status'] | 'all'> = [
  'pending',
  'approved',
  'executed',
  'rejected',
  'failed',
  'all',
]

function errText(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function statusBadgeClass(status: ActionOutboxRecord['status']): string {
  if (status === 'approved' || status === 'executed') return 'badge badge-green'
  if (status === 'rejected' || status === 'failed') return 'badge badge-red'
  return 'badge badge-amber'
}

export function ActionOutboxPanel() {
  const [items, setItems] = useState<ActionOutboxRecord[]>([])
  const [statusFilter, setStatusFilter] = useState<ActionOutboxRecord['status'] | 'all'>('pending')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [draft, setDraft] = useState('')
  const [receipt, setReceipt] = useState('')
  const [loading, setLoading] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)

  const selected = useMemo(
    () => items.find((item) => item.id === selectedId) ?? null,
    [items, selectedId],
  )

  const refresh = async (status: ActionOutboxRecord['status'] | 'all') => {
    setLoading(true)
    setError(null)
    try {
      const rows = await outboxList({
        status: status === 'all' ? undefined : status,
        limit: 100,
      })
      setItems(rows)
      setSelectedId((prev) =>
        prev && rows.some((row) => row.id === prev) ? prev : (rows[0]?.id ?? null),
      )
    } catch (err) {
      setError(errText(err))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void refresh(statusFilter)
  }, [statusFilter])

  useEffect(() => {
    setDraft(selected?.preview_md ?? '')
    setReceipt('')
  }, [selected?.id, selected?.preview_md])

  const decide = async (decision: 'approved' | 'rejected') => {
    if (!selected || busy) return
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      const edited = draft !== selected.preview_md ? draft : undefined
      await outboxDecide({
        id: selected.id,
        decision,
        decided_by: 'owner',
        edited_preview_md: edited,
      })
      setNotice(decision === 'approved' ? 'Approved' : 'Rejected')
      await refresh(statusFilter)
      void useAmbientStore.getState().refreshLightCounts()
    } catch (err) {
      setError(errText(err))
    } finally {
      setBusy(false)
    }
  }

  const markExecuted = async () => {
    if (!selected || busy || !receipt.trim()) return
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      await outboxMarkExecuted({
        id: selected.id,
        outcome: 'executed',
        receipt: receipt.trim(),
      })
      setNotice('Execution receipt stored')
      await refresh(statusFilter)
      void useAmbientStore.getState().refreshLightCounts()
    } catch (err) {
      setError(errText(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="gov-panel" data-testid="action-outbox-panel">
      <div className="gov-toolbar">
        <div className="row-tight">
          <Send size={14} className="muted-icon" />
          <span className="inbox-toolbar-title">Action Outbox</span>
          <span className="badge badge-muted mono">{items.length}</span>
        </div>
        <div className="row-tight">
          <div className="segmented-control" role="tablist" aria-label="Filter outbox status">
            {STATUSES.map((status) => (
              <button
                key={status}
                type="button"
                role="tab"
                aria-selected={statusFilter === status}
                className={`seg-btn ${statusFilter === status ? 'active' : ''}`}
                onClick={() => setStatusFilter(status)}
              >
                {status}
              </button>
            ))}
          </div>
          <button
            type="button"
            className="icon-btn"
            onClick={() => void refresh(statusFilter)}
            disabled={loading}
            title="Refresh Action Outbox"
            aria-label="Refresh action outbox"
          >
            <RefreshCw size={13} className={loading ? 'spin' : ''} />
          </button>
        </div>
      </div>

      {error && <div className="error-banner compact">{error}</div>}
      {notice && <div className="gov-notice">{notice}</div>}

      <div className="gov-body">
        <div className="gov-list">
          {loading && items.length === 0 ? (
            <div className="gov-empty">
              <Loader2 size={14} className="spin" /> Loading outbox...
            </div>
          ) : items.length === 0 ? (
            <div className="gov-empty">No outbox actions.</div>
          ) : (
            items.map((item) => (
              <button
                key={item.id}
                type="button"
                className={`gov-item ${item.id === selectedId ? 'active' : ''}`}
                onClick={() => setSelectedId(item.id)}
              >
                <div className="row-tight">
                  <span className={statusBadgeClass(item.status)}>{item.status}</span>
                  <span className="mono muted-xs">{item.target_type}</span>
                </div>
                <div className="gov-item-title">{item.title}</div>
                <div className="muted-xs">
                  {item.app_name} · {item.evidence_status}
                </div>
              </button>
            ))
          )}
        </div>

        <div className="gov-detail">
          {!selected ? (
            <EmptyState
              icon={<CheckCircle2 size={20} />}
              title={items.length === 0 ? 'Outbox clear' : 'Select an action'}
              description={
                items.length === 0
                  ? `No ${statusFilter === 'all' ? '' : `${statusFilter} `}staged external actions right now.`
                  : 'Select a staged outbox action on the left to preview, edit, or approve.'
              }
            />
          ) : (
            <>
              <div className="gov-detail-head">
                <strong>{selected.title}</strong>
                <span className={statusBadgeClass(selected.status)}>{selected.status}</span>
              </div>
              <div className="muted-xs">
                {selected.bot_id} · {selected.app_name}
                {selected.target_ref ? ` · ${selected.target_ref}` : ''}
              </div>
              {selected.likely_failure_point && (
                <div className="gov-risk">
                  Likely failure point: {selected.likely_failure_point}
                </div>
              )}
              <textarea
                className="gov-textarea"
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                rows={8}
                readOnly={selected.status !== 'pending'}
                aria-label="Outbox preview markdown"
              />
              {selected.status === 'pending' && (
                <div className="row-tight">
                  <button
                    type="button"
                    className="primary"
                    disabled={busy}
                    onClick={() => void decide('approved')}
                  >
                    <Check size={13} /> Approve
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void decide('rejected')}
                  >
                    <X size={13} /> Reject
                  </button>
                </div>
              )}
              {selected.status === 'approved' && (
                <div className="gov-receipt-row">
                  <input
                    placeholder="Execution receipt (e.g. MR !42 posted)"
                    value={receipt}
                    onChange={(e) => setReceipt(e.target.value)}
                  />
                  <button
                    type="button"
                    className="primary"
                    disabled={busy || !receipt.trim()}
                    onClick={() => void markExecuted()}
                  >
                    <Play size={13} /> Mark executed
                  </button>
                </div>
              )}
              {selected.execution_receipt && (
                <div className="muted-xs">Receipt: {selected.execution_receipt}</div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  )
}
