import { useEffect, useMemo, useRef, useState } from 'react'
import { Check, MessageSquarePlus, RotateCcw, Trash2 } from 'lucide-react'
import { EditorState, type Extension } from '@codemirror/state'
import { EditorView, lineNumbers } from '@codemirror/view'
import { MergeView } from '@codemirror/merge'
import { defaultHighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { javascript } from '@codemirror/lang-javascript'
import { rust } from '@codemirror/lang-rust'
import { json } from '@codemirror/lang-json'
import { markdown } from '@codemirror/lang-markdown'
import { python } from '@codemirror/lang-python'
import { css } from '@codemirror/lang-css'
import { yaml } from '@codemirror/lang-yaml'
import type { DiffCommentRecord } from '../../rpc'
import type { ParsedDiffFile } from '../../types/workbench'

function languageExtensionFor(filePath: string): Extension[] {
  const ext = filePath.split('.').pop()?.toLowerCase() ?? ''
  switch (ext) {
    case 'ts':
    case 'mts':
    case 'cts':
      return [javascript({ typescript: true })]
    case 'tsx':
      return [javascript({ typescript: true, jsx: true })]
    case 'js':
    case 'mjs':
    case 'cjs':
      return [javascript()]
    case 'jsx':
      return [javascript({ jsx: true })]
    case 'rs':
      return [rust()]
    case 'json':
      return [json()]
    case 'md':
    case 'mdx':
      return [markdown()]
    case 'py':
      return [python()]
    case 'css':
    case 'scss':
      return [css()]
    case 'yml':
    case 'yaml':
      return [yaml()]
    default:
      return []
  }
}

const darkTheme = EditorView.theme(
  {
    '&': {
      backgroundColor: '#0e1116',
      color: '#e6edf3',
      fontSize: '12px',
      fontFamily: "var(--font-mono), 'Cascadia Code', Consolas, monospace",
    },
    '.cm-gutters': {
      backgroundColor: '#12161d',
      color: '#6e7681',
      borderRight: '1px solid #263040',
    },
    '.cm-content': {
      caretColor: '#3b82f6',
    },
    '.cm-changedLine': {
      backgroundColor: 'rgba(59, 130, 246, 0.12)',
    },
    '.cm-deletedChunk': {
      backgroundColor: 'rgba(248, 81, 73, 0.14)',
    },
    '.cm-insertedLine': {
      backgroundColor: 'rgba(46, 160, 67, 0.14)',
    },
  },
  { dark: true },
)

function buildSideDocs(file: ParsedDiffFile): { docA: string; docB: string } {
  const oldLines: string[] = []
  const newLines: string[] = []
  for (let i = 0; i < file.hunks.length; i++) {
    const hunk = file.hunks[i]
    if (i > 0) {
      oldLines.push(`// ... ${hunk.header}`)
      newLines.push(`// ... ${hunk.header}`)
    }
    for (const line of hunk.lines) {
      if (line.type === 'context') {
        oldLines.push(line.content)
        newLines.push(line.content)
      } else if (line.type === 'del') {
        oldLines.push(line.content)
      } else if (line.type === 'add') {
        newLines.push(line.content)
      }
    }
  }
  return {
    docA: oldLines.join('\n'),
    docB: newLines.join('\n'),
  }
}

interface SingleFileProps {
  file: ParsedDiffFile
  comments: DiffCommentRecord[]
  onCreateComment: (filePath: string, side: 'old' | 'new', lineNumber: number, body: string) => Promise<boolean>
  onResolveComment: (id: string, resolved: boolean) => Promise<void>
  onDeleteComment: (id: string) => Promise<void>
}

function SingleFileMergeView({
  file,
  comments,
  onCreateComment,
  onResolveComment,
  onDeleteComment,
}: SingleFileProps) {
  const hostRef = useRef<HTMLDivElement | null>(null)
  const { docA, docB } = useMemo(() => buildSideDocs(file), [file])
  const [composerOpen, setComposerOpen] = useState(false)
  const [side, setSide] = useState<'old' | 'new'>('new')
  const [lineInput, setLineInput] = useState(() => String(file.hunks[0]?.newStart ?? 1))
  const [draft, setDraft] = useState('')
  const [submitting, setSubmitting] = useState(false)

  const handleSubmit = async () => {
    const lineNum = Math.max(1, Number.parseInt(lineInput, 10) || 1)
    if (!draft.trim()) return
    setSubmitting(true)
    try {
      const ok = await onCreateComment(file.displayPath, side, lineNum, draft.trim())
      if (ok) {
        setDraft('')
        setComposerOpen(false)
      }
    } finally {
      setSubmitting(false)
    }
  }

  useEffect(() => {
    const host = hostRef.current
    if (!host) return

    const sharedExtensions: Extension[] = [
      lineNumbers(),
      EditorView.editable.of(false),
      EditorState.readOnly.of(true),
      syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
      darkTheme,
      ...languageExtensionFor(file.displayPath),
    ]

    const view = new MergeView({
      parent: host,
      a: {
        doc: docA,
        extensions: sharedExtensions,
      },
      b: {
        doc: docB,
        extensions: sharedExtensions,
      },
      highlightChanges: true,
      gutter: true,
      collapseUnchanged: { margin: 3, minSize: 4 },
    })

    return () => {
      view.destroy()
    }
  }, [docA, docB, file.displayPath])

  return (
    <div className="diff-file-card">
      <div className="diff-file-header">
        <span className="mono truncate">{file.displayPath}</span>
        <div className="row-tight">
          <span className="diff-stats mono">
            <span className="stat-add">+{file.additions}</span>
            <span className="stat-del">-{file.deletions}</span>
          </span>
          <button
            className="icon-btn"
            title="Add review comment on this file"
            onClick={() => setComposerOpen((v) => !v)}
          >
            <MessageSquarePlus size={12} />
          </button>
        </div>
      </div>
      {file.isBinary ? (
        <div className="empty-hint">Binary file changed.</div>
      ) : (
        <div className="cm-merge-host" ref={hostRef} />
      )}
      {comments.map((c) => (
        <div key={c.id} className={`diff-comment-thread ${c.resolved ? 'resolved' : ''}`}>
          <div className="diff-comment-meta">
            <span className="mono">
              <strong>{c.author}</strong> · L{c.line_number} ({c.side})
              {c.resolved && ' · resolved'}
            </span>
            <div className="row-tight">
              <button
                className="icon-btn"
                title={c.resolved ? 'Reopen comment' : 'Resolve comment'}
                onClick={() => void onResolveComment(c.id, !c.resolved)}
              >
                {c.resolved ? <RotateCcw size={12} /> : <Check size={12} />}
              </button>
              <button
                className="icon-btn danger"
                title="Delete comment"
                onClick={() => void onDeleteComment(c.id)}
              >
                <Trash2 size={12} />
              </button>
            </div>
          </div>
          <div className="diff-comment-body">{c.body}</div>
        </div>
      ))}
      {composerOpen && (
        <div className="diff-comment-composer">
          <div className="row-tight" style={{ marginBottom: 6 }}>
            <select value={side} onChange={(e) => setSide(e.target.value as 'old' | 'new')}>
              <option value="new">new</option>
              <option value="old">old</option>
            </select>
            <input
              type="number"
              min={1}
              className="mono"
              style={{ width: 84 }}
              value={lineInput}
              onChange={(e) => setLineInput(e.target.value)}
              placeholder="Line"
            />
          </div>
          <textarea
            rows={2}
            autoFocus
            placeholder={`Add review comment on ${file.displayPath}...`}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Escape') setComposerOpen(false)
              if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
                void handleSubmit()
              }
            }}
          />
          <div className="row-end">
            <button className="secondary" onClick={() => setComposerOpen(false)}>
              Cancel
            </button>
            <button
              className="primary"
              disabled={!draft.trim() || submitting}
              onClick={() => void handleSubmit()}
            >
              Comment
            </button>
          </div>
        </div>
      )}
    </div>
  )
}

interface Props {
  files: ParsedDiffFile[]
  comments: DiffCommentRecord[]
  onCreateComment: (filePath: string, side: 'old' | 'new', lineNumber: number, body: string) => Promise<boolean>
  onResolveComment: (id: string, resolved: boolean) => Promise<void>
  onDeleteComment: (id: string) => Promise<void>
}

export function CodeMirrorDiffView({
  files,
  comments,
  onCreateComment,
  onResolveComment,
  onDeleteComment,
}: Props) {
  if (files.length === 0) {
    return <div className="empty-hint">No diff hunks to display.</div>
  }

  return (
    <div className="cm-diff-root" data-testid="codemirror-diff-view">
      {files.map((file) => (
        <SingleFileMergeView
          key={file.displayPath}
          file={file}
          comments={comments.filter((c) => c.file_path === file.displayPath)}
          onCreateComment={onCreateComment}
          onResolveComment={onResolveComment}
          onDeleteComment={onDeleteComment}
        />
      ))}
    </div>
  )
}
