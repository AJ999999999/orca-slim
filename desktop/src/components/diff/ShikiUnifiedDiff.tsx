import { useEffect, useMemo, useState } from 'react'
import type { Highlighter } from 'shiki'
import { Check, MessageSquarePlus, RotateCcw, Trash2 } from 'lucide-react'
import type { DiffCommentRecord } from '../../rpc'
import type { ParsedDiffFile, ParsedDiffHunk, ParsedDiffLine } from '../../types/workbench'

const SHIKI_LANGS = [
  'typescript',
  'tsx',
  'javascript',
  'jsx',
  'rust',
  'json',
  'markdown',
  'python',
  'css',
  'yaml',
  'bash',
  'html',
] as const

type SupportedShikiLang = (typeof SHIKI_LANGS)[number]

let highlighterPromise: Promise<Highlighter> | null = null

function getShikiHighlighter(): Promise<Highlighter> {
  if (!highlighterPromise) {
    highlighterPromise = import('shiki').then(({ createHighlighter, createJavaScriptRegexEngine }) =>
      createHighlighter({
        themes: ['github-dark-default'],
        langs: [...SHIKI_LANGS],
        engine: createJavaScriptRegexEngine(),
      }),
    )
  }
  return highlighterPromise
}

export function detectShikiLang(filePath: string): SupportedShikiLang | null {
  const ext = filePath.split('.').pop()?.toLowerCase() ?? ''
  switch (ext) {
    case 'ts':
    case 'mts':
    case 'cts':
      return 'typescript'
    case 'tsx':
      return 'tsx'
    case 'js':
    case 'mjs':
    case 'cjs':
      return 'javascript'
    case 'jsx':
      return 'jsx'
    case 'rs':
      return 'rust'
    case 'json':
      return 'json'
    case 'md':
    case 'mdx':
      return 'markdown'
    case 'py':
      return 'python'
    case 'css':
    case 'scss':
      return 'css'
    case 'yml':
    case 'yaml':
      return 'yaml'
    case 'sh':
    case 'bash':
      return 'bash'
    case 'html':
    case 'htm':
      return 'html'
    default:
      return null
  }
}

export function parseUnifiedDiff(raw: string): ParsedDiffFile[] {
  if (!raw.trim()) return []
  const files: ParsedDiffFile[] = []
  const lines = raw.split(/\r?\n/)
  let currentFile: ParsedDiffFile | null = null
  let currentHunk: ParsedDiffHunk | null = null
  let oldLine = 0
  let newLine = 0

  for (const line of lines) {
    if (line.startsWith('diff --git ')) {
      const m = /^diff --git "?a\/(.+?)"? "?b\/(.+?)"?$/.exec(line)
      const oldPath = m?.[1] ?? ''
      const newPath = m?.[2] ?? oldPath
      currentFile = {
        oldPath,
        newPath,
        displayPath: newPath || oldPath,
        hunks: [],
        additions: 0,
        deletions: 0,
        isBinary: false,
      }
      files.push(currentFile)
      currentHunk = null
      continue
    }

    if (!currentFile) continue

    if (line.startsWith('Binary files ')) {
      currentFile.isBinary = true
      continue
    }

    if (line.startsWith('--- a/')) {
      currentFile.oldPath = line.slice(6)
      continue
    }
    if (line.startsWith('+++ b/')) {
      currentFile.newPath = line.slice(6)
      currentFile.displayPath = currentFile.newPath || currentFile.oldPath
      continue
    }

    const hunkMatch = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$/.exec(line)
    if (hunkMatch) {
      oldLine = Number(hunkMatch[1])
      newLine = Number(hunkMatch[3])
      currentHunk = {
        header: line,
        oldStart: oldLine,
        oldCount: hunkMatch[2] ? Number(hunkMatch[2]) : 1,
        newStart: newLine,
        newCount: hunkMatch[4] ? Number(hunkMatch[4]) : 1,
        lines: [],
      }
      currentFile.hunks.push(currentHunk)
      continue
    }

    if (!currentHunk) continue

    if (line.startsWith('+')) {
      currentFile.additions++
      currentHunk.lines.push({
        type: 'add',
        content: line.slice(1),
        oldLine: null,
        newLine: newLine++,
      })
    } else if (line.startsWith('-')) {
      currentFile.deletions++
      currentHunk.lines.push({
        type: 'del',
        content: line.slice(1),
        oldLine: oldLine++,
        newLine: null,
      })
    } else if (line.startsWith(' ')) {
      currentHunk.lines.push({
        type: 'context',
        content: line.slice(1),
        oldLine: oldLine++,
        newLine: newLine++,
      })
    } else if (line.startsWith('\\')) {
      currentHunk.lines.push({
        type: 'meta',
        content: line,
        oldLine: null,
        newLine: null,
      })
    }
  }

  return files
}

interface TokenSpan {
  content: string
  color?: string
}

interface ComposerTarget {
  filePath: string
  side: 'old' | 'new'
  lineNumber: number
}

interface Props {
  files: ParsedDiffFile[]
  comments: DiffCommentRecord[]
  onCreateComment: (filePath: string, side: 'old' | 'new', lineNumber: number, body: string) => Promise<boolean>
  onResolveComment: (id: string, resolved: boolean) => Promise<void>
  onDeleteComment: (id: string) => Promise<void>
}

export function ShikiUnifiedDiff({
  files,
  comments,
  onCreateComment,
  onResolveComment,
  onDeleteComment,
}: Props) {
  const [highlighter, setHighlighter] = useState<Highlighter | null>(null)
  const [composer, setComposer] = useState<ComposerTarget | null>(null)
  const [draft, setDraft] = useState('')
  const [submitting, setSubmitting] = useState(false)

  useEffect(() => {
    let active = true
    void getShikiHighlighter()
      .then((hl) => {
        if (active) setHighlighter(hl)
      })
      .catch(() => {
        // Fallback to plain monochrome code rendering if highlighter fails.
      })
    return () => {
      active = false
    }
  }, [])

  const commentsByKey = useMemo(() => {
    const map = new Map<string, DiffCommentRecord[]>()
    for (const c of comments) {
      const key = `${c.file_path}::${c.side}::${c.line_number}`
      const arr = map.get(key) ?? []
      arr.push(c)
      map.set(key, arr)
    }
    return map
  }, [comments])

  const highlightLine = (content: string, lang: SupportedShikiLang | null): TokenSpan[] | null => {
    if (!highlighter || !lang || !content) return null
    try {
      const res = highlighter.codeToTokens(content, {
        lang,
        theme: 'github-dark-default',
      })
      const firstLine = res.tokens[0]
      if (!firstLine) return null
      return firstLine.map((t) => ({ content: t.content, color: t.color }))
    } catch {
      return null
    }
  }

  const handleSubmitComment = async () => {
    if (!composer || !draft.trim()) return
    setSubmitting(true)
    try {
      const ok = await onCreateComment(composer.filePath, composer.side, composer.lineNumber, draft.trim())
      if (ok) {
        setDraft('')
        setComposer(null)
      }
    } finally {
      setSubmitting(false)
    }
  }

  if (files.length === 0) {
    return <div className="empty-hint">No diff hunks to display.</div>
  }

  return (
    <div className="shiki-diff-root" data-testid="shiki-unified-diff">
      {files.map((file) => {
        const lang = detectShikiLang(file.displayPath)
        return (
          <div key={file.displayPath} className="diff-file-card">
            <div className="diff-file-header">
              <span className="mono truncate">{file.displayPath}</span>
              <span className="diff-stats mono">
                <span className="stat-add">+{file.additions}</span>
                <span className="stat-del">-{file.deletions}</span>
              </span>
            </div>

            {file.isBinary ? (
              <div className="empty-hint">Binary file changed.</div>
            ) : (
              <div className="diff-table">
                {file.hunks.map((hunk, hi) => (
                  <div key={`${file.displayPath}-h-${hi}`}>
                    <div className="diff-hunk-header mono">{hunk.header}</div>
                    {hunk.lines.map((line: ParsedDiffLine, li) => {
                      const side: 'old' | 'new' = line.type === 'del' ? 'old' : 'new'
                      const lineNum = side === 'old' ? line.oldLine : line.newLine
                      const commentKey =
                        lineNum !== null ? `${file.displayPath}::${side}::${lineNum}` : null
                      const lineComments = commentKey ? (commentsByKey.get(commentKey) ?? []) : []
                      const isComposerOpen =
                        composer !== null &&
                        lineNum !== null &&
                        composer.filePath === file.displayPath &&
                        composer.side === side &&
                        composer.lineNumber === lineNum

                      const tokens = line.type === 'meta' ? null : highlightLine(line.content, lang)

                      return (
                        <div key={`${hi}-${li}`}>
                          <div className={`diff-line diff-line-${line.type}`}>
                            <span className="diff-gutter-action">
                              {lineNum !== null && (
                                <button
                                  className="gutter-comment-btn"
                                  title={`Comment on ${side} line ${lineNum}`}
                                  onClick={() => {
                                    setComposer({
                                      filePath: file.displayPath,
                                      side,
                                      lineNumber: lineNum,
                                    })
                                    setDraft('')
                                  }}
                                >
                                  <MessageSquarePlus size={12} />
                                </button>
                              )}
                            </span>
                            <span className="diff-ln mono">{line.oldLine ?? ''}</span>
                            <span className="diff-ln mono">{line.newLine ?? ''}</span>
                            <span className="diff-sign mono">
                              {line.type === 'add' ? '+' : line.type === 'del' ? '-' : ' '}
                            </span>
                            <span className="diff-code mono">
                              {tokens
                                ? tokens.map((tok, ti) => (
                                    <span key={ti} style={tok.color ? { color: tok.color } : undefined}>
                                      {tok.content}
                                    </span>
                                  ))
                                : line.content || ' '}
                            </span>
                          </div>

                          {lineComments.map((c) => (
                            <div
                              key={c.id}
                              className={`diff-comment-thread ${c.resolved ? 'resolved' : ''}`}
                            >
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

                          {isComposerOpen && (
                            <div className="diff-comment-composer">
                              <textarea
                                rows={2}
                                autoFocus
                                placeholder={`Add review comment on ${file.displayPath}:${lineNum}...`}
                                value={draft}
                                onChange={(e) => setDraft(e.target.value)}
                                onKeyDown={(e) => {
                                  if (e.key === 'Escape') setComposer(null)
                                  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
                                    void handleSubmitComment()
                                  }
                                }}
                              />
                              <div className="row-end">
                                <button className="secondary" onClick={() => setComposer(null)}>
                                  Cancel
                                </button>
                                <button
                                  className="primary"
                                  disabled={!draft.trim() || submitting}
                                  onClick={() => void handleSubmitComment()}
                                >
                                  Comment
                                </button>
                              </div>
                            </div>
                          )}
                        </div>
                      )
                    })}
                  </div>
                ))}
              </div>
            )}
          </div>
        )
      })}
    </div>
  )
}
