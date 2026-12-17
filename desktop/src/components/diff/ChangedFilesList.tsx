import { FileDiff, Minus, Plus, AlertTriangle, MessageSquare } from 'lucide-react'
import type { DiffCommentRecord, GitStatusReport } from '../../rpc'

interface Props {
  status: GitStatusReport | null
  comments: DiffCommentRecord[]
  selectedFilePath: string | null
  onSelectFile: (path: string | null, scopeHint?: 'staged' | 'unstaged') => void
  onStage: (paths: string[]) => void
  onUnstage: (paths: string[]) => void
  onStageAll: () => void
  onUnstageAll: () => void
}

export function ChangedFilesList({
  status,
  comments,
  selectedFilePath,
  onSelectFile,
  onStage,
  onUnstage,
  onStageAll,
  onUnstageAll,
}: Props) {
  if (!status) {
    return <div className="empty-hint">No git status loaded.</div>
  }

  const commentCountByFile = new Map<string, number>()
  for (const c of comments) {
    if (!c.resolved) {
      commentCountByFile.set(c.file_path, (commentCountByFile.get(c.file_path) ?? 0) + 1)
    }
  }

  const totalCount =
    status.staged.length +
    status.unstaged.length +
    status.untracked.length +
    status.conflicted.length

  if (totalCount === 0) {
    return (
      <div className="empty-hint">
        Working tree clean on <span className="mono">{status.branch ?? 'HEAD'}</span>.
      </div>
    )
  }

  return (
    <div className="changed-files-list" data-testid="changed-files-list">
      <button
        className={`file-row ${selectedFilePath === null ? 'active' : ''}`}
        onClick={() => onSelectFile(null)}
      >
        <span className="row-tight truncate">
          <FileDiff size={13} />
          <span>All changed files ({totalCount})</span>
        </span>
      </button>

      {status.conflicted.length > 0 && (
        <div className="file-group">
          <div className="file-group-header">
            <span className="row-tight" style={{ color: 'var(--red)' }}>
              <AlertTriangle size={12} />
              Conflicted ({status.conflicted.length})
            </span>
          </div>
          {status.conflicted.map((f) => (
            <div key={`conf-${f.path}`} className={`file-row ${selectedFilePath === f.path ? 'active' : ''}`}>
              <button className="file-row-btn" onClick={() => onSelectFile(f.path, 'unstaged')} title={f.path}>
                <span className="file-status-tag status-conflict">U</span>
                <span className="truncate mono">{f.path}</span>
              </button>
            </div>
          ))}
        </div>
      )}

      {status.staged.length > 0 && (
        <div className="file-group">
          <div className="file-group-header">
            <span>Staged ({status.staged.length})</span>
            <button className="text-btn" onClick={onUnstageAll} title="Unstage all files">
              Unstage All
            </button>
          </div>
          {status.staged.map((f) => {
            const count = commentCountByFile.get(f.path) ?? 0
            return (
              <div key={`staged-${f.path}`} className={`file-row ${selectedFilePath === f.path ? 'active' : ''}`}>
                <button className="file-row-btn" onClick={() => onSelectFile(f.path, 'staged')} title={f.path}>
                  <span className="file-status-tag status-staged">{f.index_status || 'M'}</span>
                  <span className="truncate mono">{f.path}</span>
                  {count > 0 && (
                    <span className="badge badge-accent row-tight">
                      <MessageSquare size={10} />
                      {count}
                    </span>
                  )}
                </button>
                <button className="icon-btn" title="Unstage file" onClick={() => onUnstage([f.path])}>
                  <Minus size={12} />
                </button>
              </div>
            )
          })}
        </div>
      )}

      {(status.unstaged.length > 0 || status.untracked.length > 0) && (
        <div className="file-group">
          <div className="file-group-header">
            <span>Changes ({status.unstaged.length + status.untracked.length})</span>
            <button className="text-btn" onClick={onStageAll} title="Stage all changes">
              Stage All
            </button>
          </div>
          {status.unstaged.map((f) => {
            const count = commentCountByFile.get(f.path) ?? 0
            return (
              <div key={`unstaged-${f.path}`} className={`file-row ${selectedFilePath === f.path ? 'active' : ''}`}>
                <button className="file-row-btn" onClick={() => onSelectFile(f.path, 'unstaged')} title={f.path}>
                  <span className="file-status-tag status-modified">{f.worktree_status || 'M'}</span>
                  <span className="truncate mono">{f.path}</span>
                  {count > 0 && (
                    <span className="badge badge-accent row-tight">
                      <MessageSquare size={10} />
                      {count}
                    </span>
                  )}
                </button>
                <button className="icon-btn" title="Stage file" onClick={() => onStage([f.path])}>
                  <Plus size={12} />
                </button>
              </div>
            )
          })}
          {status.untracked.map((path) => (
            <div key={`untracked-${path}`} className={`file-row ${selectedFilePath === path ? 'active' : ''}`}>
              <button className="file-row-btn" onClick={() => onSelectFile(path, 'unstaged')} title={path}>
                <span className="file-status-tag status-untracked">?</span>
                <span className="truncate mono">{path}</span>
              </button>
              <button className="icon-btn" title="Stage untracked file" onClick={() => onStage([path])}>
                <Plus size={12} />
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
