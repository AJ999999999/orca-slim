import { useState } from 'react'
import { History, Loader2, RotateCcw } from 'lucide-react'
import type { RewindCheckpointRecord } from '../../rpc'

interface Props {
  checkpoints: RewindCheckpointRecord[]
  restoringId: string | null
  onRestore: (checkpointId: string) => Promise<boolean>
}

export function RewindTimeline({ checkpoints, restoringId, onRestore }: Props) {
  const [confirmId, setConfirmId] = useState<string | null>(null)

  if (checkpoints.length === 0) return null

  return (
    <div className="acp-rewind-bar" aria-label="Rewind checkpoints">
      <span className="acp-rewind-label">
        <History size={12} />
        <span>Rewind ({checkpoints.length})</span>
      </span>

      {checkpoints.map((cp, idx) => {
        const isConfirming = confirmId === cp.id
        const isRestoring = restoringId === cp.id
        const shortSha = cp.git_tree_sha.slice(0, 7)
        const shortTurn = cp.turn_id.slice(0, 6)

        if (isConfirming) {
          return (
            <span key={cp.id} className="acp-rewind-confirm">
              <span>
                Restore T{idx + 1} ({shortSha})?
              </span>
              <button
                type="button"
                className="acp-btn acp-btn-danger acp-btn-xs"
                disabled={isRestoring}
                onClick={async () => {
                  const ok = await onRestore(cp.id)
                  if (ok) setConfirmId(null)
                }}
              >
                {isRestoring ? <Loader2 size={11} className="acp-spin" /> : <RotateCcw size={11} />}
                <span>Confirm</span>
              </button>
              <button
                type="button"
                className="acp-btn acp-btn-ghost acp-btn-xs"
                disabled={isRestoring}
                onClick={() => setConfirmId(null)}
              >
                Cancel
              </button>
            </span>
          )
        }

        return (
          <button
            key={cp.id}
            type="button"
            className="acp-rewind-chip"
            disabled={Boolean(restoringId)}
            onClick={() => setConfirmId(cp.id)}
            title={`Turn ${cp.turn_id} · Tree ${cp.git_tree_sha}`}
          >
            <RotateCcw size={10} />
            <span>
              T{idx + 1} · {shortTurn} · {shortSha}
            </span>
          </button>
        )
      })}
    </div>
  )
}
