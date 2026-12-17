import { useEffect, useMemo } from 'react'
import { Columns2, GitCompare, List, Loader2, RefreshCw } from 'lucide-react'
import { useGitStore } from '../../stores/gitStore'
import { ChangedFilesList } from './ChangedFilesList'
import { ShikiUnifiedDiff, parseUnifiedDiff } from './ShikiUnifiedDiff'
import { CodeMirrorDiffView } from './CodeMirrorDiffView'

interface Props {
  worktreeId: string | null
}

export function DiffPanel({ worktreeId }: Props) {
  const {
    status,
    diff,
    comments,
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
    createComment,
    resolveComment,
    deleteComment,
    subscribeWorktree,
  } = useGitStore()

  useEffect(() => {
    setWorktreeId(worktreeId)
    if (!worktreeId) return
    void loadAll(worktreeId)
    return subscribeWorktree(worktreeId)
  }, [worktreeId, setWorktreeId, loadAll, subscribeWorktree])

  const parsedFiles = useMemo(() => {
    return parseUnifiedDiff(diff?.raw_unified ?? '')
  }, [diff?.raw_unified])

  const isSelectedUntracked = Boolean(
    selectedFilePath && status?.untracked.includes(selectedFilePath) && parsedFiles.length === 0,
  )

  if (!worktreeId) {
    return (
      <div className="diff-panel empty-center">
        <GitCompare size={20} className="muted-icon" />
        <span className="muted-text">Select a worktree to inspect git status and diffs.</span>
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
          <div className="segmented-control">
            <button
              className={`seg-btn ${viewMode === 'unified' ? 'active' : ''}`}
              onClick={() => setViewMode('unified')}
              title="Unified Shiki Diff with inline comments"
            >
              <List size={12} />
            </button>
            <button
              className={`seg-btn ${viewMode === 'side-by-side' ? 'active' : ''}`}
              onClick={() => setViewMode('side-by-side')}
              title="Side-by-Side CodeMirror MergeView"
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
            value={baseRef}
            onChange={(e) => setBaseRef(e.target.value)}
            placeholder="main"
          />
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
            <div className="empty-hint" style={{ flexDirection: 'column', gap: 8 }}>
              <span>
                <span className="mono">{selectedFilePath}</span> is untracked. Stage it to inspect its diff.
              </span>
              <button
                className="secondary"
                onClick={() => void stageFiles(worktreeId, [selectedFilePath], false)}
              >
                Stage File
              </button>
            </div>
          ) : viewMode === 'unified' ? (
            <ShikiUnifiedDiff
              files={parsedFiles}
              comments={comments}
              onCreateComment={async (filePath, side, lineNumber, body) => {
                const created = await createComment({ worktreeId, filePath, side, lineNumber, body })
                return Boolean(created)
              }}
              onResolveComment={resolveComment}
              onDeleteComment={deleteComment}
            />
          ) : (
            <CodeMirrorDiffView
              files={parsedFiles}
              comments={comments}
              onCreateComment={async (filePath, side, lineNumber, body) => {
                const created = await createComment({ worktreeId, filePath, side, lineNumber, body })
                return Boolean(created)
              }}
              onResolveComment={resolveComment}
              onDeleteComment={deleteComment}
            />
          ))}
      </div>
    </div>
  )
}
