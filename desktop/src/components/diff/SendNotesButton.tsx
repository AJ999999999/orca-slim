import { Loader2, Send } from 'lucide-react'
import type { DiffCommentRecord } from '../../rpc'

/** Compiles unresolved review notes into a concise, line-anchored prompt for the agent. */
export function buildReviewNotesPrompt(comments: DiffCommentRecord[]): string {
  const open = comments.filter((c) => !c.resolved)
  if (open.length === 0) return ''

  const byFile = new Map<string, DiffCommentRecord[]>()
  for (const c of open) {
    const arr = byFile.get(c.file_path) ?? []
    arr.push(c)
    byFile.set(c.file_path, arr)
  }

  const lines: string[] = [
    `Please address the following ${open.length} diff review note${open.length === 1 ? '' : 's'}:`,
    '',
  ]
  for (const [filePath, items] of byFile.entries()) {
    const sorted = [...items].sort((a, b) => a.line_number - b.line_number)
    lines.push(`### ${filePath}`)
    for (const c of sorted) {
      const range =
        c.end_line_number && c.end_line_number !== c.line_number
          ? `L${c.line_number}-L${c.end_line_number}`
          : `L${c.line_number}`
      lines.push(`- **${range} (${c.side})**: ${c.body}`)
    }
    lines.push('')
  }
  return lines.join('\n').trim()
}

interface Props {
  count: number
  sending: boolean
  disabled?: boolean
  onSend: () => void
  title?: string
}

/** Matches Orca's quiet compact Send N notes action. */
export function SendNotesButton({ count, sending, disabled, onSend, title }: Props) {
  if (count <= 0) return null
  return (
    <button
      type="button"
      className="primary send-notes-btn"
      disabled={disabled || sending}
      onClick={onSend}
      title={title ?? `Send ${count} unresolved review note${count === 1 ? '' : 's'} to active agent`}
    >
      {sending ? <Loader2 size={12} className="spin" /> : <Send size={12} />}
      <span>
        {sending
          ? 'Sending…'
          : `Send ${count} note${count === 1 ? '' : 's'}`}
      </span>
    </button>
  )
}
