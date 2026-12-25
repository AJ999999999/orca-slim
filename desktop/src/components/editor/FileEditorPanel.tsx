import { useEffect, useMemo, useRef, useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { bracketMatching, foldGutter, indentOnInput } from '@codemirror/language'
import { highlightSelectionMatches, search, searchKeymap } from '@codemirror/search'
import { Compartment, EditorState, RangeSetBuilder, type Extension } from '@codemirror/state'
import {
  Decoration,
  EditorView,
  WidgetType,
  drawSelection,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  type DecorationSet,
} from '@codemirror/view'
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Eye,
  FileCode2,
  Folder,
  FolderOpen,
  GitBranch,
  PanelLeft,
  RotateCcw,
  Save,
  Sparkles,
  X,
} from 'lucide-react'
import type { FsEntry, GitBlameLine } from '../../rpc'
import { useEditorStore } from '../../stores/editorStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { MarkdownView } from '../acp/MarkdownView'
import { ExternalChangeCompareDialog } from './ExternalChangeCompareDialog'
import { applyConflictResolution, detectConflicts } from './conflictUtils'

async function loadLanguageExtension(filePath: string): Promise<Extension> {
  const ext = filePath.split('.').pop()?.toLowerCase() ?? ''
  switch (ext) {
    case 'ts':
    case 'mts':
    case 'cts':
      return (await import('@codemirror/lang-javascript')).javascript({ typescript: true })
    case 'tsx':
      return (await import('@codemirror/lang-javascript')).javascript({ typescript: true, jsx: true })
    case 'js':
    case 'mjs':
    case 'cjs':
      return (await import('@codemirror/lang-javascript')).javascript()
    case 'jsx':
      return (await import('@codemirror/lang-javascript')).javascript({ jsx: true })
    case 'rs':
      return (await import('@codemirror/lang-rust')).rust()
    case 'py':
      return (await import('@codemirror/lang-python')).python()
    case 'json':
    case 'jsonc':
      return (await import('@codemirror/lang-json')).json()
    case 'css':
    case 'scss':
      return (await import('@codemirror/lang-css')).css()
    case 'yml':
    case 'yaml':
      return (await import('@codemirror/lang-yaml')).yaml()
    case 'md':
    case 'mdx':
      return (await import('@codemirror/lang-markdown')).markdown()
    default:
      return []
  }
}

class BlameGhostWidget extends WidgetType {
  constructor(private readonly text: string) {
    super()
  }
  toDOM(): HTMLElement {
    const span = document.createElement('span')
    span.className = 'cm-blame-ghost'
    span.textContent = `   ${this.text}`
    return span
  }
  ignoreEvent(): boolean {
    return true
  }
}

function buildBlameDecorations(view: EditorView, blameMap: Map<number, GitBlameLine>): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>()
  if (blameMap.size === 0) return builder.finish()
  const activeLine = view.state.doc.lineAt(view.state.selection.main.head)
  const info = blameMap.get(activeLine.number)
  if (info) {
    const dateStr = info.timestamp
      ? new Date(info.timestamp * 1000).toLocaleDateString()
      : ''
    const label = `${info.author}${dateStr ? `, ${dateStr}` : ''} · ${info.sha} ${info.summary}`.trim()
    builder.add(
      activeLine.to,
      activeLine.to,
      Decoration.widget({ widget: new BlameGhostWidget(label), side: 1 }),
    )
  }
  return builder.finish()
}

function createBlamePlugin(blameMap: Map<number, GitBlameLine>): Extension {
  return EditorView.decorations.compute(['doc', 'selection'], (state) => {
    const builder = new RangeSetBuilder<Decoration>()
    if (blameMap.size === 0) return builder.finish()
    const activeLine = state.doc.lineAt(state.selection.main.head)
    const info = blameMap.get(activeLine.number)
    if (info) {
      const dateStr = info.timestamp
        ? new Date(info.timestamp * 1000).toLocaleDateString()
        : ''
      const label = `${info.author}${dateStr ? `, ${dateStr}` : ''} · ${info.sha} ${info.summary}`.trim()
      builder.add(
        activeLine.to,
        activeLine.to,
        Decoration.widget({ widget: new BlameGhostWidget(label), side: 1 }),
      )
    }
    return builder.finish()
  })
}

// Keep helper referenced for clarity
void buildBlameDecorations

const orcaEditorTheme = (isDark: boolean) =>
  EditorView.theme(
    {
      '&': {
        height: '100%',
        backgroundColor: 'var(--editor-surface)',
        color: 'var(--foreground)',
        fontSize: '12.5px',
        fontFamily: 'var(--font-mono)',
      },
      '.cm-scroller': {
        overflow: 'auto',
        lineHeight: '1.55',
      },
      '.cm-content': {
        caretColor: 'var(--foreground)',
        padding: 'var(--space-2) 0',
      },
      '.cm-gutters': {
        backgroundColor: 'var(--editor-surface)',
        color: 'var(--muted-foreground)',
        borderRight: '1px solid var(--border-subtle)',
        opacity: '0.82',
      },
      '.cm-activeLine': {
        backgroundColor: 'color-mix(in srgb, var(--foreground) 4%, transparent)',
      },
      '.cm-activeLineGutter': {
        backgroundColor: 'color-mix(in srgb, var(--foreground) 6%, transparent)',
        color: 'var(--foreground)',
      },
      '.cm-selectionBackground, &.cm-focused .cm-selectionBackground': {
        backgroundColor: isDark ? 'rgb(255 255 255 / 0.16)' : 'rgb(0 0 0 / 0.12)',
      },
      '.cm-cursor': {
        borderLeftColor: 'var(--foreground)',
      },
      '.cm-panels': {
        backgroundColor: 'var(--card)',
        color: 'var(--foreground)',
        borderBottom: '1px solid var(--border)',
      },
    },
    { dark: isDark },
  )

// Module-level constant: selectors must return a referentially stable value
// (zustand v5 / React 19 useSyncExternalStore loops forever on a fresh []).
const EMPTY_ENTRIES: FsEntry[] = []

interface FileTreeNodeProps {
  worktreeId: string
  dir: string
  depth: number
}

function FileTreeLevel({ worktreeId, dir, depth }: FileTreeNodeProps) {
  const entries = useEditorStore((s) => s.treeByDir[dir] ?? EMPTY_ENTRIES)
  const expandedDirs = useEditorStore((s) => s.expandedDirs)
  const activePath = useEditorStore((s) => s.activePath)
  const tabs = useEditorStore((s) => s.tabs)
  const toggleDir = useEditorStore((s) => s.toggleDir)
  const openFile = useEditorStore((s) => s.openFile)

  return (
    <>
      {entries.map((entry) => {
        const isOpen = Boolean(expandedDirs[entry.path])
        const isCurrent = entry.path === activePath
        const dirty = tabs.some((t) => t.path === entry.path && t.dirty)
        return (
          <div key={entry.path}>
            <button
              type="button"
              className={`editor-tree-row ${isCurrent ? 'active' : ''}`}
              style={{ paddingLeft: 8 + depth * 12 }}
              onClick={() => {
                if (entry.is_dir) {
                  void toggleDir(worktreeId, entry.path)
                } else {
                  void openFile(worktreeId, entry.path)
                }
              }}
              title={entry.path}
            >
              {entry.is_dir ? (
                isOpen ? (
                  <>
                    <ChevronDown size={11} className="muted-icon" />
                    <FolderOpen size={13} className="muted-icon" />
                  </>
                ) : (
                  <>
                    <ChevronRight size={11} className="muted-icon" />
                    <Folder size={13} className="muted-icon" />
                  </>
                )
              ) : (
                <>
                  <span style={{ width: 11, flexShrink: 0 }} />
                  <FileCode2 size={12} className="muted-icon" />
                </>
              )}
              <span className="truncate">{entry.name}</span>
              {dirty && <span className="editor-dirty-dot" title="Unsaved changes" />}
            </button>
            {entry.is_dir && isOpen && (
              <FileTreeLevel worktreeId={worktreeId} dir={entry.path} depth={depth + 1} />
            )}
          </div>
        )
      })}
    </>
  )
}

interface Props {
  worktreeId: string | null
}

export function FileEditorPanel({ worktreeId }: Props) {
  const {
    tabs,
    activePath,
    explorerOpen,
    blameEnabled,
    blameByPath,
    compareOpen,
    revealTarget,
    error,
    setWorktreeId,
    toggleExplorer,
    toggleBlame,
    setCompareOpen,
    loadDir,
    selectTab,
    closeTab,
    updateContent,
    toggleMarkdownPreview,
    saveFile,
    formatFile,
    reloadFromDisk,
    keepLocalContent,
    clearReveal,
    subscribeFsChanged,
  } = useEditorStore(
    useShallow((s) => ({
      tabs: s.tabs,
      activePath: s.activePath,
      explorerOpen: s.explorerOpen,
      blameEnabled: s.blameEnabled,
      blameByPath: s.blameByPath,
      compareOpen: s.compareOpen,
      revealTarget: s.revealTarget,
      error: s.error,
      setWorktreeId: s.setWorktreeId,
      toggleExplorer: s.toggleExplorer,
      toggleBlame: s.toggleBlame,
      setCompareOpen: s.setCompareOpen,
      loadDir: s.loadDir,
      selectTab: s.selectTab,
      closeTab: s.closeTab,
      updateContent: s.updateContent,
      toggleMarkdownPreview: s.toggleMarkdownPreview,
      saveFile: s.saveFile,
      formatFile: s.formatFile,
      reloadFromDisk: s.reloadFromDisk,
      keepLocalContent: s.keepLocalContent,
      clearReveal: s.clearReveal,
      subscribeFsChanged: s.subscribeFsChanged,
    })),
  )

  const theme = useLayoutStore((s) => s.theme)
  const isDark = theme !== 'light'

  const activeTab = tabs.find((t) => t.path === activePath) ?? null
  const isMarkdown = Boolean(activeTab && /\.(md|mdx)$/i.test(activeTab.path))
  const conflicts = useMemo(
    () => (activeTab ? detectConflicts(activeTab.content) : []),
    [activeTab?.content],
  )
  const [conflictIdx, setConflictIdx] = useState(0)

  const editorHostRef = useRef<HTMLDivElement | null>(null)
  const viewRef = useRef<EditorView | null>(null)
  const langCompRef = useRef(new Compartment())
  const themeCompRef = useRef(new Compartment())
  const blameCompRef = useRef(new Compartment())
  const suppressingSyncRef = useRef(false)

  useEffect(() => {
    setWorktreeId(worktreeId)
    if (!worktreeId) return
    void loadDir(worktreeId, '')
    return subscribeFsChanged(worktreeId)
  }, [worktreeId, setWorktreeId, loadDir, subscribeFsChanged])

  // Build / swap CodeMirror EditorView when active tab changes
  useEffect(() => {
    const host = editorHostRef.current
    if (!host || !activeTab) return

    const blameMap = new Map<number, GitBlameLine>()
    if (blameEnabled) {
      for (const b of blameByPath[activeTab.path] ?? []) {
        blameMap.set(b.line, b)
      }
    }

    const tabPath = activeTab.path
    const state = EditorState.create({
      doc: activeTab.content,
      extensions: [
        lineNumbers(),
        highlightActiveLineGutter(),
        highlightActiveLine(),
        history(),
        foldGutter(),
        drawSelection(),
        indentOnInput(),
        bracketMatching(),
        highlightSelectionMatches(),
        search({ top: true }),
        langCompRef.current.of([]),
        themeCompRef.current.of(orcaEditorTheme(isDark)),
        blameCompRef.current.of(blameEnabled ? createBlamePlugin(blameMap) : []),
        keymap.of([
          {
            key: 'Mod-s',
            run: () => {
              void saveFile(tabPath)
              return true
            },
          },
          indentWithTab,
          ...searchKeymap,
          ...defaultKeymap,
          ...historyKeymap,
        ]),
        EditorView.updateListener.of((update) => {
          if (update.docChanged && !suppressingSyncRef.current) {
            useEditorStore.getState().updateContent(tabPath, update.state.doc.toString())
          }
        }),
      ],
    })

    const view = new EditorView({ state, parent: host })
    viewRef.current = view

    let cancelled = false
    void loadLanguageExtension(tabPath).then((ext) => {
      if (cancelled || viewRef.current !== view) return
      view.dispatch({ effects: langCompRef.current.reconfigure(ext) })
    })

    return () => {
      cancelled = true
      view.destroy()
      viewRef.current = null
    }
  }, [activeTab?.path])

  // Sync external store content changes (e.g. reload, format-on-save, conflict resolution)
  useEffect(() => {
    const view = viewRef.current
    if (!view || !activeTab) return
    const currentDoc = view.state.doc.toString()
    if (currentDoc !== activeTab.content) {
      suppressingSyncRef.current = true
      view.dispatch({
        changes: { from: 0, to: currentDoc.length, insert: activeTab.content },
      })
      suppressingSyncRef.current = false
    }
  }, [activeTab?.content])

  // Live theme reconfiguration
  useEffect(() => {
    viewRef.current?.dispatch({
      effects: themeCompRef.current.reconfigure(orcaEditorTheme(isDark)),
    })
  }, [isDark])

  // Live inline blame reconfiguration
  useEffect(() => {
    if (!viewRef.current || !activeTab) return
    const blameMap = new Map<number, GitBlameLine>()
    if (blameEnabled) {
      for (const b of blameByPath[activeTab.path] ?? []) {
        blameMap.set(b.line, b)
      }
    }
    viewRef.current.dispatch({
      effects: blameCompRef.current.reconfigure(blameEnabled ? createBlamePlugin(blameMap) : []),
    })
  }, [blameEnabled, blameByPath, activeTab?.path])

  // Reveal target line from diff / vault / conflict navigation
  useEffect(() => {
    if (!revealTarget || !activeTab || revealTarget.path !== activeTab.path) return
    const view = viewRef.current
    if (!view) return
    const clampedLine = Math.max(1, Math.min(view.state.doc.lines, revealTarget.line))
    const lineInfo = view.state.doc.line(clampedLine)
    view.dispatch({
      selection: { anchor: lineInfo.from },
      effects: EditorView.scrollIntoView(lineInfo.from, { y: 'center' }),
    })
    view.focus()
    clearReveal()
  }, [revealTarget, activeTab?.path, clearReveal])

  const jumpToLine = (lineNum: number) => {
    const view = viewRef.current
    if (!view) return
    const clamped = Math.max(1, Math.min(view.state.doc.lines, lineNum))
    const info = view.state.doc.line(clamped)
    view.dispatch({
      selection: { anchor: info.from },
      effects: EditorView.scrollIntoView(info.from, { y: 'center' }),
    })
    view.focus()
  }

  if (!worktreeId) {
    return (
      <div className="empty-center">
        <FileCode2 size={20} className="muted-icon" />
        <span className="muted-text">Select a worktree to browse and edit files.</span>
      </div>
    )
  }

  const activeConflict =
    conflicts.length > 0 ? conflicts[Math.min(conflictIdx, conflicts.length - 1)] : null

  return (
    <div className="editor-panel" data-testid="file-editor-panel">
      <div className="editor-toolbar">
        <div className="row-tight" style={{ minWidth: 0 }}>
          <button
            className={`icon-btn ${explorerOpen ? 'active' : ''}`}
            onClick={toggleExplorer}
            title="Toggle File Explorer"
          >
            <PanelLeft size={13} />
          </button>
          {activeTab && (
            <span className="mono muted-xs truncate" title={activeTab.path}>
              {activeTab.path}
              {activeTab.dirty ? ' •' : ''}
            </span>
          )}
        </div>

        <div className="row-tight">
          {activeTab && (
            <>
              <button
                className={`pane-tab ${blameEnabled ? 'active' : ''}`}
                style={{ height: 22, padding: '0 var(--space-2)', fontSize: 'var(--text-2xs)' }}
                onClick={toggleBlame}
                title="Toggle inline git blame"
              >
                <GitBranch size={11} />
                Blame
              </button>
              <button
                className="pane-tab"
                style={{ height: 22, padding: '0 var(--space-2)', fontSize: 'var(--text-2xs)' }}
                onClick={() => void formatFile(activeTab.path)}
                title="Format with project stdin/stdout formatter"
              >
                <Sparkles size={11} />
                Format
              </button>
              {isMarkdown && (
                <button
                  className={`pane-tab ${activeTab.markdownPreview ? 'active' : ''}`}
                  style={{ height: 22, padding: '0 var(--space-2)', fontSize: 'var(--text-2xs)' }}
                  onClick={() => toggleMarkdownPreview(activeTab.path)}
                  title="Toggle Markdown preview"
                >
                  <Eye size={11} />
                  Preview
                </button>
              )}
              <button
                className="primary"
                style={{ height: 22, padding: '0 9px', fontSize: 'var(--text-2xs)' }}
                disabled={!activeTab.dirty || activeTab.saving}
                onClick={() => void saveFile(activeTab.path)}
                title="Save (Ctrl+S)"
              >
                <Save size={11} />
                {activeTab.saving ? 'Saving…' : 'Save'}
              </button>
            </>
          )}
        </div>
      </div>

      <div className="editor-body">
        {explorerOpen && (
          <aside className="editor-explorer">
            <FileTreeLevel worktreeId={worktreeId} dir="" depth={0} />
          </aside>
        )}

        <div className="editor-main">
          {tabs.length > 0 && (
            <div className="editor-tab-strip">
              {tabs.map((t) => {
                const name = t.path.split('/').pop() ?? t.path
                const isActive = t.path === activePath
                return (
                  <div
                    key={t.path}
                    className={`editor-tab ${isActive ? 'active' : ''}`}
                    onClick={() => selectTab(t.path)}
                    title={t.path}
                  >
                    <span className="truncate">{name}</span>
                    {t.dirty && <span className="editor-dirty-dot" />}
                    {t.externalChange && (
                      <AlertTriangle size={11} style={{ color: 'var(--status-warning-text)' }} />
                    )}
                    <button
                      type="button"
                      className="editor-tab-close"
                      onClick={(e) => {
                        e.stopPropagation()
                        closeTab(t.path)
                      }}
                      aria-label={`Close ${name}`}
                    >
                      <X size={11} />
                    </button>
                  </div>
                )
              })}
            </div>
          )}

          {(error || activeTab?.error) && (
            <div className="error-banner compact" style={{ margin: 'var(--space-1-5) var(--space-2) 0' }}>
              <span>{activeTab?.error ?? error}</span>
            </div>
          )}

          {activeTab?.externalChange && (
            <div className="editor-external-banner">
              <div className="row-tight">
                <AlertTriangle size={13} style={{ color: 'var(--status-warning-text)' }} />
                <span>This file changed on disk while you have unsaved edits.</span>
              </div>
              <div className="row-tight">
                {activeTab.diskContent !== null && (
                  <button className="secondary" onClick={() => setCompareOpen(true)}>
                    Compare
                  </button>
                )}
                <button className="secondary" onClick={() => void reloadFromDisk(activeTab.path)}>
                  <RotateCcw size={12} /> Reload
                </button>
                <button className="primary" onClick={() => void keepLocalContent(activeTab.path)}>
                  Keep mine
                </button>
              </div>
            </div>
          )}

          {activeTab && activeConflict && (
            <div className="editor-conflict-bar">
              <div className="row-tight">
                <AlertTriangle size={13} style={{ color: 'var(--destructive)' }} />
                <span>
                  Conflict {Math.min(conflictIdx, conflicts.length - 1) + 1} of {conflicts.length}{' '}
                  <span className="mono muted-xs">(L{activeConflict.startLine})</span>
                </span>
                <button
                  className="icon-btn"
                  title="Previous conflict"
                  onClick={() => {
                    const next = (conflictIdx - 1 + conflicts.length) % conflicts.length
                    setConflictIdx(next)
                    jumpToLine(conflicts[next].startLine)
                  }}
                >
                  <ChevronUp size={13} />
                </button>
                <button
                  className="icon-btn"
                  title="Next conflict"
                  onClick={() => {
                    const next = (conflictIdx + 1) % conflicts.length
                    setConflictIdx(next)
                    jumpToLine(conflicts[next].startLine)
                  }}
                >
                  <ChevronDown size={13} />
                </button>
              </div>
              <div className="row-tight">
                <button
                  className="secondary"
                  onClick={() =>
                    updateContent(
                      activeTab.path,
                      applyConflictResolution(activeTab.content, activeConflict, 'current'),
                    )
                  }
                >
                  Accept Current
                </button>
                <button
                  className="secondary"
                  onClick={() =>
                    updateContent(
                      activeTab.path,
                      applyConflictResolution(activeTab.content, activeConflict, 'incoming'),
                    )
                  }
                >
                  Accept Incoming
                </button>
                <button
                  className="secondary"
                  onClick={() =>
                    updateContent(
                      activeTab.path,
                      applyConflictResolution(activeTab.content, activeConflict, 'both'),
                    )
                  }
                >
                  Accept Both
                </button>
              </div>
            </div>
          )}

          {activeTab ? (
            <div className={`editor-canvas ${activeTab.markdownPreview && isMarkdown ? 'split' : ''}`}>
              <div ref={editorHostRef} className="editor-cm-host" />
              {activeTab.markdownPreview && isMarkdown && (
                <div className="editor-md-preview">
                  <MarkdownView content={activeTab.content} />
                </div>
              )}
            </div>
          ) : (
            <div className="empty-center">
              <FileCode2 size={20} className="muted-icon" />
              <span className="muted-text">Pick a file from the explorer to edit.</span>
            </div>
          )}
        </div>
      </div>

      {compareOpen && activeTab && activeTab.diskContent !== null && (
        <ExternalChangeCompareDialog
          filePath={activeTab.path}
          diskContent={activeTab.diskContent}
          localContent={activeTab.content}
          onReloadDisk={() => void reloadFromDisk(activeTab.path)}
          onKeepLocal={() => void keepLocalContent(activeTab.path)}
          onClose={() => setCompareOpen(false)}
        />
      )}
    </div>
  )
}
