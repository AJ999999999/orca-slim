import { lazy, Suspense, useEffect, useMemo, useState } from 'react'
import { Bot, Columns2, GitCompare, Layers, List, Loader2, RefreshCw } from 'lucide-react'
import { useShallow } from 'zustand/react/shallow'
import { copyToClipboard } from '../../rpc'
import { useEditorStore } from '../../stores/editorStore'
import { useGitStore } from '../../stores/gitStore'
import { useLayoutStore } from '../../stores/layoutStore'
import { useSessionStore } from '../../stores/sessionStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'

const CANONICAL_BOT_IDS: BotId[] = ['lead', 'worker', 'ea']
function isCanonicalBotId(v: string): v is BotId {
  return CANONICAL_BOT_IDS.includes(v as BotId)
}
import type { BotId } from '../../types/workbench'
import { ChangedFilesList } from './ChangedFilesList'
import { SendNotesButton, buildReviewNotesPrompt } from './SendNotesButton'
import { ShikiUnifiedDiff, parseUnifiedDiff } from './ShikiUnifiedDiff'

const LazyCodeMirrorDiffView = lazy(async () => ({
  default: (await import('./CodeMirrorDiffView')).CodeMirrorDiffView,
}))

interface Props {
  worktreeId: string | null
}

export function DiffPanel({ worktreeId }: Props) {
  const {
    status,
    diff,
    comments,
    refs,
    selectedFilePath,
    scope,
    viewMode,
    baseRef,
    loadingStatus,
    loadingDiff,
    error,
    setWorktreeId,
    selectFileAndScope,
    setScope,
    setViewMode,
    setBaseRef,
    loadAll,
    refreshDiff,
    stageFiles,
    unstageFiles,
    applyHunk,
    createComment,
    resolveComment,
    deleteComment,
    subscribeWorktree,
  } = useGitStore(
    useShallow((s) => ({
      status: s.status,
      diff: s.diff,
      comments: s.comments,
      refs: s.refs,
      selectedFilePath: s.selectedFilePath,
      scope: s.scope,
      viewMode: s.viewMode,
      baseRef: s.baseRef,
      loadingStatus: s.loadingStatus,
      loadingDiff: s.loadingDiff,
      error: s.error,
      setWorktreeId: s.setWorktreeId,
      selectFileAndScope: s.selectFileAndScope,
      setScope: s.setScope,
      setViewMode: s.setViewMode,
      setBaseRef: s.setBaseRef,
      loadAll: s.loadAll,
      refreshDiff: s.refreshDiff,
      stageFiles: s.stageFiles,
      unstageFiles: s.unstageFiles,
      applyHunk: s.applyHunk,
      createComment: s.createComment,
      resolveComment: s.resolveComment,
      deleteComment: s.deleteComment,
      subscribeWorktree: s.subscribeWorktree,
    })),
  )

  const activeSessionId = useSessionStore((s) => s.activeSessionId)
  const sendPrompt = useSessionStore((s) => s.sendPrompt)
  const openFile = useEditorStore((s) => s.openFile)
  const setRightPaneTab = useLayoutStore((s) => s.setRightPaneTab)
  const worktrees = useWorkspaceStore((s) => s.worktrees)
  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)

  const activeWorktree = useMemo(
    () => worktrees.find((w) => w.id === worktreeId) ?? null,
    [worktrees, worktreeId],
  )
  // Folder / task-folder worktrees are plain directories: git RPCs against them always fail.
  const isNonGitWorktree = activeWorktree != null && activeWorktree.kind !== 'git_worktree'
  const detectedBranchBot: BotId = useMemo(() => {
    const branch = activeWorktree?.branch
    if (branch && branch.startsWith('bot/')) {
      const slug = branch.split('/')[1]
      if (slug && isCanonicalBotId(slug)) return slug
    }
    return 'worker'
  }, [activeWorktree?.branch])

  const [reviseBot, setReviseBot] = useState<BotId>(detectedBranchBot)
  const [sendingNotes, setSendingNotes] = useState(false)
  const [notesToast, setNotesToast] = useState<string | null>(null)

  useEffect(() => {
    setReviseBot(detectedBranchBot)
  }, [detectedBranchBot])

  useEffect(() => {
    setWorktreeId(worktreeId)
    if (!worktreeId || isNonGitWorktree) return
    void loadAll(worktreeId)
    return subscribeWorktree(worktreeId)
  }, [worktreeId, isNonGitWorktree, setWorktreeId, loadAll, subscribeWorktree])

  const parsedFiles = useMemo(() => {
    return parseUnifiedDiff(diff?.raw_unified ?? '')
  }, [diff?.raw_unified])

  const unresolvedComments = useMemo(() => comments.filter((c) => !c.resolved), [comments])

  const isSelectedUntracked = Boolean(
    selectedFilePath && status?.untracked.includes(selectedFilePath) && parsedFiles.length === 0,
  )

  const handleOpenInEditor = (filePath: string, line?: number) => {
    if (!worktreeId) return
    setRightPaneTab('editor')
    void openFile(worktreeId, filePath, line)
  }

  const handleSendNotes = async () => {
    const prompt = buildReviewNotesPrompt(unresolvedComments)
    if (!prompt) return
    if (!activeSessionId) {
      await copyToClipboard(prompt)
      setNotesToast('Copied review notes to clipboard (no live session).')
      setTimeout(() => setNotesToast(null), 2600)
      return
    }
    setSendingNotes(true)
    try {
      await sendPrompt(prompt)
      setNotesToast(`Sent ${unresolvedComments.length} note(s) to agent.`)
      setTimeout(() => setNotesToast(null), 2400)
    } finally {
      setSendingNotes(false)
    }
  }

  const handleSendNotesToBot = async () => {
    const prompt = buildReviewNotesPrompt(unresolvedComments)
    if (!prompt) return
    setSendingNotes(true)
    try {
      await useV2Store.getState().dispatchHelm(prompt, {
        projectId: activeProjectId,
        worktreeId,
        botId: reviseBot,
        readOnly: reviseBot === 'ea',
      })
      setNotesToast(`Dispatched ${unresolvedComments.length} diff-anchored note(s) to @${reviseBot} via Helm.`)
      setTimeout(() => setNotesToast(null), 2800)
    } finally {
      setSendingNotes(false)
    }
  }

  if (!worktreeId) {
    return (
      <div className="diff-panel empty-center">
        <GitCompare size={20} className="muted-icon" />
        <span className="muted-text">Select a worktree to inspect git status and diffs.</span>
      </div>
    )
  }

  if (isNonGitWorktree) {
    return (
      <div className="diff-panel empty-center" data-testid="diff-panel-non-git">
        <GitCompare size={20} className="muted-icon" />
        <span className="muted-text">
          This project is a plain folder, not a git repository. There is no status or diff to inspect.
        </span>
      </div>
    )
  }

  return (
    <div className="diff-panel" data-testid="diff-panel">
      <div className="diff-toolbar">
        <div className="segmented-control">
          <button
            className={`seg-btn ${scope === 'unstaged' ? 'active' : ''}`}
            onClick={() => setScope('unstaged')}
          >
            Unstaged
          </button>
          <button
            className={`seg-btn ${scope === 'staged' ? 'active' : ''}`}
            onClick={() => setScope('staged')}
          >
            Staged
          </button>
          <button
            className={`seg-btn ${scope === 'branch' ? 'active' : ''}`}
            onClick={() => setScope('branch')}
          >
            Branch
          </button>
        </div>

        <div className="row-tight">
          <SendNotesButton
            count={unresolvedComments.length}
            sending={sendingNotes}
            onSend={() => void handleSendNotes()}
          />
          {unresolvedComments.length > 0 && (
            <div className="row-tight" style={{ gap: 'var(--space-1)' }}>
              <select
                className="acp-select"
                style={{ fontSize: 'var(--text-2xs)', padding: 'var(--space-0-5) var(--space-1)' }}
                value={reviseBot}
                aria-label="Target bot for diff revision"
                onChange={(e) => setReviseBot(e.target.value as BotId)}
              >
                <option value="worker">@worker</option>
                <option value="lead">@lead</option>
                <option value="ea">@ea</option>
              </select>
              <button
                type="button"
                className="pill-btn"
                data-testid="send-notes-to-bot-btn"
                disabled={sendingNotes}
                onClick={() => void handleSendNotesToBot()}
                title={`Dispatch ${unresolvedComments.length} diff-anchored note(s) to @${reviseBot} on this worktree`}
              >
                <Bot size={11} />
                <span>Revise</span>
              </button>
            </div>
          )}

          <div className="segmented-control">
            <button
              className={`seg-btn ${viewMode === 'combined' ? 'active' : ''}`}
              onClick={() => {
                setViewMode('combined')
                if (selectedFilePath) selectFileAndScope(null)
              }}
              title="Combined scrollable diff review"
            >
              <Layers size={12} />
            </button>
            <button
              className={`seg-btn ${viewMode === 'unified' ? 'active' : ''}`}
              onClick={() => setViewMode('unified')}
              title="Unified Shiki diff with hunk actions & range comments"
            >
              <List size={12} />
            </button>
            <button
              className={`seg-btn ${viewMode === 'side-by-side' ? 'active' : ''}`}
              onClick={() => setViewMode('side-by-side')}
              title="Editable Side-by-Side CodeMirror MergeView"
            >
              <Columns2 size={12} />
            </button>
          </div>

          <button
            className="icon-btn"
            onClick={() => void loadAll(worktreeId)}
            disabled={loadingStatus || loadingDiff}
            title="Refresh git status & diff"
          >
            <RefreshCw size={13} className={loadingStatus || loadingDiff ? 'spin' : ''} />
          </button>
        </div>
      </div>

      {notesToast && (
        <div className="editor-toast-bar">
          <span>{notesToast}</span>
        </div>
      )}

      {scope === 'branch' && (
        <form
          className="branch-compare-bar"
          onSubmit={(e) => {
            e.preventDefault()
            void refreshDiff(worktreeId)
          }}
        >
          <span className="muted-xs">Base ref:</span>
          <input
            className="mono"
            list="orca-git-refs"
            value={baseRef}
            onChange={(e) => setBaseRef(e.target.value)}
            placeholder="main"
          />
          <datalist id="orca-git-refs">
            {refs.map((r) => (
              <option key={`${r.kind}-${r.name}`} value={r.name}>
                {r.kind} · {r.sha}
              </option>
            ))}
          </datalist>
          <button className="secondary" type="submit">
            Compare
          </button>
          {diff?.merge_base_sha && (
            <span className="mono muted-xs" title={`Merge base ${diff.merge_base_sha}`}>
              @{diff.merge_base_sha.slice(0, 7)}
            </span>
          )}
        </form>
      )}

      {error && <div className="error-banner compact">{error}</div>}

      <div className="diff-files-section">
        <ChangedFilesList
          status={status}
          comments={comments}
          selectedFilePath={selectedFilePath}
          onSelectFile={(path, scopeHint) => selectFileAndScope(path, scopeHint)}
          onStage={(paths) => void stageFiles(worktreeId, paths, false)}
          onUnstage={(paths) => void unstageFiles(worktreeId, paths, false)}
          onStageAll={() => void stageFiles(worktreeId, [], true)}
          onUnstageAll={() => void unstageFiles(worktreeId, [], true)}
        />
      </div>

      <div className="diff-viewer-section">
        {loadingDiff ? (
          <div className="empty-hint">
            <Loader2 size={14} className="spin" /> Loading diff...
          </div>
        ) : diff?.truncated ? (
          <div className="warn-banner compact">Diff output was truncated by the daemon size limit.</div>
        ) : null}

        {!loadingDiff &&
          (isSelectedUntracked && selectedFilePath ? (
            <div className="empty-hint" style={{ flexDirection: 'column', gap: 'var(--space-2)' }}>
              <span>
                <span className="mono">{selectedFilePath}</span> is untracked. Stage it to inspect its diff.
              </span>
              <div className="row-tight">
                <button
                  className="secondary"
                  onClick={() => handleOpenInEditor(selectedFilePath)}
                >
                  Open in Editor
                </button>
                <button
                  className="primary"
                  onClick={() => void stageFiles(worktreeId, [selectedFilePath], false)}
                >
                  Stage File
                </button>
              </div>
            </div>
          ) : viewMode === 'side-by-side' ? (
            <Suspense
              fallback={
                <div className="empty-hint">
                  <Loader2 size={14} className="spin" /> Loading side-by-side merge editor…
                </div>
              }
            >
              <LazyCodeMirrorDiffView
                worktreeId={worktreeId}
                gitRef={scope === 'branch' ? (diff?.merge_base_sha || baseRef || 'HEAD') : 'HEAD'}
                editable={scope !== 'staged'}
                files={parsedFiles}
                comments={comments}
                onCreateComment={async (filePath, side, lineNumber, body) => {
                  const created = await createComment({ worktreeId, filePath, side, lineNumber, body })
                  return Boolean(created)
                }}
                onResolveComment={resolveComment}
                onDeleteComment={deleteComment}
                onOpenFile={(fp) => handleOpenInEditor(fp)}
              />
            </Suspense>
          ) : (
            <ShikiUnifiedDiff
              files={parsedFiles}
              comments={comments}
              scope={scope}
              collapsible={viewMode === 'combined'}
              onCreateComment={async (filePath, side, lineNumber, body, endLineNumber) => {
                const created = await createComment({
                  worktreeId,
                  filePath,
                  side,
                  lineNumber,
                  endLineNumber,
                  body,
                })
                return Boolean(created)
              }}
              onResolveComment={resolveComment}
              onDeleteComment={deleteComment}
              onApplyHunk={(patch, mode) => void applyHunk(worktreeId, patch, mode)}
              onOpenFile={(fp, ln) => handleOpenInEditor(fp, ln)}
            />
          ))}
      </div>
    </div>
  )
}
