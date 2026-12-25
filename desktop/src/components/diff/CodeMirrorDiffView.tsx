import { useEffect, useMemo, useRef, useState } from 'react'
import { MergeView } from '@codemirror/merge'
import { EditorState, type Extension } from '@codemirror/state'
import { EditorView, lineNumbers } from '@codemirror/view'
import { defaultHighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { css } from '@codemirror/lang-css'
import { javascript } from '@codemirror/lang-javascript'
import { json } from '@codemirror/lang-json'
import { markdown } from '@codemirror/lang-markdown'
import { python } from '@codemirror/lang-python'
import { rust } from '@codemirror/lang-rust'
import { yaml } from '@codemirror/lang-yaml'
import { Check, FileCode2, MessageSquarePlus, RotateCcw, Save, Trash2 } from 'lucide-react'
import { daemonRpc, type DiffCommentRecord, type FsReadResult, type FsWriteResult } from '../../rpc'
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
    case 'py':
      return [python()]
    case 'json':
    case 'jsonc':
      return [json()]
    case 'css':
    case 'scss':
      return [css()]
    case 'yml':
    case 'yaml':
      return [yaml()]
    case 'md':
    case 'mdx':
      return [markdown()]
    default:
      return []
  }
}

const orcaMergeTheme = EditorView.theme({
  '&': {
    backgroundColor: 'var(--editor-surface)',
    color: 'var(--foreground)',
    fontSize: '12px',
    fontFamily: "var(--font-mono), 'Cascadia Code', Consolas, monospace",
  },
  '.cm-gutters': {
    backgroundColor: 'var(--background)',
    color: 'var(--muted-foreground)',
    borderRight: '1px solid var(--border)',
  },
  '.cm-content': {
    caretColor: 'var(--foreground)',
  },
  '.cm-changedLine': {
    backgroundColor: 'var(--diff-hunk-bg)',
  },
  '.cm-deletedChunk': {
    backgroundColor: 'var(--diff-del-bg)',
  },
  '.cm-insertedLine': {
    backgroundColor: 'var(--diff-add-bg)',
  },
})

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
  return { docA: oldLines.join('\n'), docB: newLines.join('\n') }
}

interface SingleProps {
  worktreeId?: string | null
  gitRef?: string
  editable?: boolean
  file: ParsedDiffFile
  comments: DiffCommentRecord[]
  onCreateComment: (filePath: string, side: 'old' | 'new', lineNumber: number, body: string) => Promise<boolean>
  onResolveComment: (id: string, resolved: boolean) => Promise<void>
  onDeleteComment: (id: string) => Promise<void>
  onOpenFile?: (filePath: string) => void
}

function SingleFileMergeView({
  worktreeId,
  gitRef = 'HEAD',
  editable = true,
  file,
  comments,
  onCreateComment,
  onResolveComment,
  onDeleteComment,
  onOpenFile,
}: SingleProps) {
  const hostRef = useRef<HTMLDivElement | null>(null)
  const mergeViewRef = useRef<MergeView | null>(null)
  const fallbackDocs = useMemo(() => buildSideDocs(file), [file])

  const [docA, setDocA] = useState(fallbackDocs.docA)
  const [docB, setDocB] = useState(fallbackDocs.docB)
  const [isRealFile, setIsRealFile] = useState(false)
  const [diskSha, setDiskSha] = useState<string | null>(null)
  const [dirty, setDirty] = useState(false)
  const [saving, setSaving] = useState(false)
  const [saveError, setSaveError] = useState<string | null>(null)

  const [composerOpen, setComposerOpen] = useState(false)
  const [side, setSide] = useState<'old' | 'new'>('new')
  const [lineInput, setLineInput] = useState('1')
  const [draft, setDraft] = useState('')
  const [submitting, setSubmitting] = useState(false)

  // Hydrate full original + working file so the right side can be edited directly in diff.
  useEffect(() => {
    let cancelled = false
    if (!worktreeId || !editable || file.isBinary) {
      setDocA(fallbackDocs.docA)
      setDocB(fallbackDocs.docB)
      setIsRealFile(false)
      setDiskSha(null)
      setDirty(false)
      return
    }
    void (async () => {
      try {
        const [origRes, workRes] = await Promise.all([
          daemonRpc<{ content: string | null }>('git.file_at_ref', {
            worktree_id: worktreeId,
            git_ref: gitRef,
            path: file.oldPath || file.displayPath,
          }),
          daemonRpc<FsReadResult>('fs.read', {
            worktree_id: worktreeId,
            path: file.displayPath,
          }),
        ])
        if (cancelled) return
        setDocA(origRes.content ?? '')
        setDocB(workRes.content)
        setDiskSha(workRes.sha256)
        setIsRealFile(true)
        setDirty(false)
        setSaveError(null)
      } catch {
        if (cancelled) return
        setDocA(fallbackDocs.docA)
        setDocB(fallbackDocs.docB)
        setIsRealFile(false)
        setDiskSha(null)
        setDirty(false)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [worktreeId, gitRef, editable, file.displayPath, file.oldPath, file.isBinary, fallbackDocs])

  useEffect(() => {
    const host = hostRef.current
    if (!host) return

    const baseExtensions: Extension[] = [
      lineNumbers(),
      syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
      orcaMergeTheme,
      ...languageExtensionFor(file.displayPath),
    ]

    const rightExtensions: Extension[] = isRealFile
      ? [
          ...baseExtensions,
          EditorView.updateListener.of((update) => {
            if (update.docChanged) {
              setDirty(true)
              setSaveError(null)
            }
          }),
        ]
      : [...baseExtensions, EditorView.editable.of(false), EditorState.readOnly.of(true)]

    const view = new MergeView({
      parent: host,
      a: {
        doc: docA,
        extensions: [...baseExtensions, EditorView.editable.of(false), EditorState.readOnly.of(true)],
      },
      b: {
        doc: docB,
        extensions: rightExtensions,
      },
      highlightChanges: true,
      gutter: true,
      collapseUnchanged: { margin: 3, minSize: 4 },
    })
    mergeViewRef.current = view

    return () => {
      view.destroy()
      mergeViewRef.current = null
    }
  }, [docA, docB, file.displayPath, isRealFile])

  const handleSave = async () => {
    if (!worktreeId || !mergeViewRef.current || !isRealFile) return
    const nextContent = mergeViewRef.current.b.state.doc.toString()
    setSaving(true)
    setSaveError(null)
    try {
      const res = await daemonRpc<FsWriteResult>('fs.write', {
        worktree_id: worktreeId,
        path: file.displayPath,
        content: nextContent,
        expected_sha256: diskSha ?? undefined,
        format_on_save: true,
      })
      setDiskSha(res.sha256)
      setDirty(false)
    } catch (err) {
      setSaveError(err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  const handleSubmit = async () => {
    const ln = Math.max(1, Number.parseInt(lineInput, 10) || 1)
    if (!draft.trim()) return
    setSubmitting(true)
    try {
      const ok = await onCreateComment(file.displayPath, side, ln, draft.trim())
      if (ok) {
        setDraft('')
        setComposerOpen(false)
      }
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div className="diff-file-card">
      <div className="diff-file-header">
        <div className="row-tight" style={{ minWidth: 0 }}>
          <span className="mono truncate">{file.displayPath}</span>
          {isRealFile && <span className="badge badge-muted">editable</span>}
          {dirty && <span className="badge badge-amber">unsaved</span>}
        </div>
        <div className="row-tight">
          <span className="diff-stats mono">
            <span className="stat-add">+{file.additions}</span>
            <span className="stat-del">-{file.deletions}</span>
          </span>
          {isRealFile && dirty && (
            <button
              className="primary"
              style={{ height: 22, padding: '0 var(--space-2)', fontSize: 'var(--text-2xs)' }}
              disabled={saving}
              onClick={() => void handleSave()}
              title="Save working tree file"
            >
              <Save size={11} /> {saving ? 'Saving…' : 'Save'}
            </button>
          )}
          {onOpenFile && (
            <button
              className="icon-btn"
              title="Open in full editor"
              onClick={() => onOpenFile(file.displayPath)}
            >
              <FileCode2 size={12} />
            </button>
          )}
          <button
            className="icon-btn"
            title="Add review comment on this file"
            onClick={() => setComposerOpen((v) => !v)}
          >
            <MessageSquarePlus size={12} />
          </button>
        </div>
      </div>
      {saveError && <div className="error-banner compact">{saveError}</div>}
      {file.isBinary ? (
        <div className="empty-hint">Binary file changed.</div>
      ) : (
        <div className="cm-merge-host" ref={hostRef} />
      )}
      {comments.map((c) => (
        <div key={c.id} className={`diff-comment-thread ${c.resolved ? 'resolved' : ''}`}>
          <div className="diff-comment-meta">
            <span className="mono">
              <strong>{c.author}</strong> ·{' '}
              {c.end_line_number && c.end_line_number !== c.line_number
                ? `L${c.line_number}-L${c.end_line_number}`
                : `L${c.line_number}`}{' '}
              ({c.side})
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
  worktreeId?: string | null
  gitRef?: string
  editable?: boolean
  files: ParsedDiffFile[]
  comments: DiffCommentRecord[]
  onCreateComment: (filePath: string, side: 'old' | 'new', lineNumber: number, body: string) => Promise<boolean>
  onResolveComment: (id: string, resolved: boolean) => Promise<void>
  onDeleteComment: (id: string) => Promise<void>
  onOpenFile?: (filePath: string) => void
}

export function CodeMirrorDiffView({
  worktreeId,
  gitRef,
  editable = true,
  files,
  comments,
  onCreateComment,
  onResolveComment,
  onDeleteComment,
  onOpenFile,
}: Props) {
  if (files.length === 0) {
    return <div className="empty-hint">No diff hunks to display.</div>
  }

  return (
    <div className="cm-diff-root" data-testid="codemirror-diff-view">
      {files.map((file) => (
        <SingleFileMergeView
          key={file.displayPath}
          worktreeId={worktreeId}
          gitRef={gitRef}
          editable={editable}
          file={file}
          comments={comments.filter((c) => c.file_path === file.displayPath)}
          onCreateComment={onCreateComment}
          onResolveComment={onResolveComment}
          onDeleteComment={onDeleteComment}
          onOpenFile={onOpenFile}
        />
      ))}
    </div>
  )
}
