import { useEffect } from 'react'
import { Loader2, Play, RefreshCw, ShieldAlert, ShieldCheck, ShieldOff } from 'lucide-react'
import { useSettingsStore } from '../../stores/settingsStore'

interface Props {
  projectId: string | null
  worktreeId: string | null
}

export function HooksTab({ projectId, worktreeId }: Props) {
  const {
    hookStatus,
    loadingHooks,
    runningHook,
    lastHookRun,
    loadHookStatus,
    setHookTrust,
    runHook,
  } = useSettingsStore()

  useEffect(() => {
    if (worktreeId) {
      void loadHookStatus(worktreeId)
    }
  }, [worktreeId, loadHookStatus])

  if (!projectId || !worktreeId) {
    return <div className="empty-hint">Select a project and worktree to inspect orca.yaml hooks.</div>
  }

  const scriptEntries = Object.entries(hookStatus?.scripts ?? {}).filter(
    ([, val]) => val !== null && val !== undefined && val !== '',
  )

  return (
    <div className="settings-tab-body" data-testid="hooks-tab">
      <div className="field-header">
        <span className="muted-text">
          Repository lifecycle hooks from <span className="mono">orca.yaml</span> (SHA-256 trust gated).
        </span>
        <button
          className="icon-btn"
          onClick={() => void loadHookStatus(worktreeId)}
          disabled={loadingHooks}
          title="Refresh hooks status"
        >
          <RefreshCw size={13} className={loadingHooks ? 'spin' : ''} />
        </button>
      </div>

      {loadingHooks ? (
        <div className="empty-hint">
          <Loader2 size={14} className="spin" /> Inspecting orca.yaml...
        </div>
      ) : !hookStatus?.found ? (
        <div className="card muted-text">
          No <span className="mono">orca.yaml</span> found in this worktree or repository root.
        </div>
      ) : (
        <>
          <div className="card hook-trust-card">
            <div className="row" style={{ justifyContent: 'space-between' }}>
              <div className="row-tight">
                {hookStatus.trusted ? (
                  <ShieldCheck size={16} style={{ color: 'var(--green)' }} />
                ) : (
                  <ShieldAlert size={16} style={{ color: 'var(--amber)' }} />
                )}
                <strong>{hookStatus.trusted ? 'Trusted orca.yaml' : 'Untrusted orca.yaml'}</strong>
                {hookStatus.trust_sha256 && (
                  <span className="badge badge-muted mono" title={hookStatus.trust_sha256}>
                    sha256:{hookStatus.trust_sha256.slice(0, 12)}
                  </span>
                )}
              </div>

              {hookStatus.trusted ? (
                <button
                  className="secondary"
                  onClick={() => void setHookTrust(projectId, worktreeId, null, false)}
                >
                  <ShieldOff size={13} /> Revoke Trust
                </button>
              ) : (
                <button
                  className="primary"
                  disabled={!hookStatus.trust_sha256}
                  onClick={() =>
                    void setHookTrust(projectId, worktreeId, hookStatus.trust_sha256, true)
                  }
                >
                  <ShieldCheck size={13} /> Trust This Hash
                </button>
              )}
            </div>
          </div>

          <div className="hooks-list">
            {scriptEntries.length === 0 ? (
              <div className="empty-hint">No scripts defined under scripts in orca.yaml.</div>
            ) : (
              scriptEntries.map(([name, cmd]) => {
                const isRunning = runningHook === name
                return (
                  <div key={name} className="card hook-script-row">
                    <div className="hook-script-info">
                      <span className="mono">
                        <strong>{name}</strong>
                      </span>
                      <span className="mono muted-xs truncate">
                        {typeof cmd === 'string' ? cmd : JSON.stringify(cmd)}
                      </span>
                    </div>
                    <button
                      className="secondary"
                      disabled={!hookStatus.trusted || Boolean(runningHook)}
                      onClick={() => void runHook(worktreeId, name)}
                      title={hookStatus.trusted ? `Run ${name}` : 'Trust orca.yaml first'}
                    >
                      {isRunning ? <Loader2 size={12} className="spin" /> : <Play size={12} />}
                      Run
                    </button>
                  </div>
                )
              })
            )}
          </div>

          {lastHookRun && (
            <div className="card hook-output-card">
              <div className="hook-output-header">
                <span className="mono">
                  <strong>{lastHookRun.hook}</strong> · exit {lastHookRun.exit_code} ·{' '}
                  {lastHookRun.duration_ms}ms
                  {lastHookRun.timed_out ? ' · TIMED OUT' : ''}
                  {lastHookRun.truncated ? ' · TRUNCATED' : ''}
                </span>
                <span
                  className={`badge ${lastHookRun.exit_code === 0 ? 'badge-green' : 'badge-red'}`}
                >
                  {lastHookRun.exit_code === 0 ? 'OK' : 'FAILED'}
                </span>
              </div>
              {lastHookRun.stdout && (
                <pre className="hook-pre mono">{lastHookRun.stdout}</pre>
              )}
              {lastHookRun.stderr && (
                <pre className="hook-pre hook-stderr mono">{lastHookRun.stderr}</pre>
              )}
            </div>
          )}
        </>
      )}
    </div>
  )
}
