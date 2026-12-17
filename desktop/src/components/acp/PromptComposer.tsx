import { useState, type FormEvent, type KeyboardEvent } from 'react'
import { Send, Square } from 'lucide-react'

interface Props {
  disabled: boolean
  promptInFlight: boolean
  placeholder?: string
  onSend: (text: string) => void
  onCancel: () => void
}

export function PromptComposer({
  disabled,
  promptInFlight,
  placeholder = 'Send prompt to active Copilot / Antigravity ACP session...',
  onSend,
  onCancel,
}: Props) {
  const [text, setText] = useState('')

  const submit = () => {
    const trimmed = text.trim()
    if (!trimmed || disabled || promptInFlight) return
    setText('')
    onSend(trimmed)
  }

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault()
    submit()
  }

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault()
      submit()
    }
  }

  return (
    <form className="acp-composer" onSubmit={handleSubmit}>
      <div className="acp-composer-row">
        <textarea
          className="acp-textarea acp-composer-input"
          rows={2}
          placeholder={placeholder}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={handleKeyDown}
          disabled={disabled}
        />
        {promptInFlight ? (
          <button
            type="button"
            className="acp-btn acp-btn-danger"
            onClick={onCancel}
            title="Cancel active turn"
          >
            <Square size={13} />
            <span>Cancel</span>
          </button>
        ) : (
          <button
            type="submit"
            className="acp-btn acp-btn-primary"
            disabled={disabled || !text.trim()}
          >
            <Send size={13} />
            <span>Send</span>
          </button>
        )}
      </div>
      <div className="acp-composer-hint">
        <span>Enter to send · Shift+Enter for newline</span>
        <span>{promptInFlight ? 'Streaming live via ACP...' : 'Ready'}</span>
      </div>
    </form>
  )
}
