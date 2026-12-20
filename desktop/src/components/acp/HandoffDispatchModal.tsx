import { useEffect, useState } from 'react'
import {
  ArrowRightLeft,
  GitBranch,
  Loader2,
  Plus,
  Rocket,
  Trash2,
  X,
} from 'lucide-react'
import { eventBus } from '../../events/eventBus'
import {
  type AgentKind,
  type AgentSessionRecord,
  daemonRpc,
  type GitStatusReport,
  type MailboxEventNotification,
  type WorktreeRecord,
} from '../../rpc'
import { useAcpModalStore } from '../../stores/acpModalStore'
import { useSessionStore } from '../../stores/sessionStore'
import type { ParallelWorkerSpec, ParallelWorkerStatus } from '../../types/acp'

interface Props {
  projectId: string | null
  worktreeId: string | null
  onClose: () => void
}

export function HandoffDispatchModal({ projectId, worktreeId, onClose }: Props) {
  const tab = useAcpModalStore((s) => s.handoffModalTab)
  const setTab = useAcpModalStore((s) => s.setHandoffModalTab)

  const activeSessionId = useSessionStore((s) => s.activeSessionId)
  const sessions = useSessionStore((s) => s.sessions)
  const handoffPreview = useSessionStore((s) => s.handoffPreview)
  const compileHandoff = useSessionStore((s) => s.compileHandoff)
  const startSession = useSessionStore((s) => s.startSession)
  const sendPrompt = useSessionStore((s) => s.sendPrompt)

  const activeSession = sessions.find((s) => s.id === activeSessionId) ?? null
  const defaultTarget: AgentKind =
    activeSession?.agent_kind === 'copilot' ? 'antigravity' : 'copilot'

  // Tab 1: Handoff state
  const [targetAgent, setTargetAgent] = useState<AgentKind>(defaultTarget)
  const [goal, setGoal] = useState('')
  const [keyDecisionsText, setKeyDecisionsText] = useState('')
  const [blockersText, setBlockersText] = useState('')
  const [workspaceBranch, setWorkspaceBranch] = useState<string>('')
  const [dirtyFiles, setDirtyFiles] = useState<string[]>([])
  const [handoffBusy, setHandoffBusy] = useState(false)
  const [handoffStatus, setHandoffStatus] = useState<string | null>(null)
  const [modalError, setModalError] = useState<string | null>(null)

  // Tab 2: Parallel Dispatch state
  const [worktrees, setWorktrees] = useState<WorktreeRecord[]>([])
  const [runGoal, setRunGoal] = useState('')
  const [workers, setWorkers] = useState<ParallelWorkerSpec[]>(() => [
    {
      id: 'w-1',
      name: 'worker-1',
      agent: 'copilot',
      worktreeId: worktreeId ?? '',
      branch: '',
      taskPrompt: '',
    },
    {
      id: 'w-2',
      name: 'worker-2',
      agent: 'antigravity',
      worktreeId: worktreeId ?? '',
      branch: '',
      taskPrompt: '',
    },
  ])
  const [activeRunId, setActiveRunId] = useState<string | null>(null)
  const [workerStatuses, setWorkerStatuses] = useState<ParallelWorkerStatus[]>([])
  const [mailboxEvents, setMailboxEvents] = useState<MailboxEventNotification[]>([])
  const [dispatchBusy, setDispatchBusy] = useState(false)

  // Close on Escape
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        onClose()
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [onClose])

  // Hydrate git status + worktrees when modal opens
  useEffect(() => {
    let cancelled = false
    if (worktreeId) {
      void daemonRpc<GitStatusReport>('git.status', { worktree_id: worktreeId })
        .then((report) => {
          if (cancelled) return
          if (report.branch) setWorkspaceBranch(report.branch)
          const files = [
            ...report.staged.map((f) => f.path),
            ...report.unstaged.map((f) => f.path),
            ...report.untracked,
          ]
          setDirtyFiles(Array.from(new Set(files)))
        })
        .catch(() => {})
    }
    if (projectId) {
      void daemonRpc<WorktreeRecord[]>('worktree.list', { project_id: projectId })
        .then((list) => {
          if (cancelled || !Array.isArray(list)) return
          setWorktrees(list)
          setWorkers((prev) =>
            prev.map((w) => ({
              ...w,
              worktreeId: w.worktreeId || worktreeId || list[0]?.id || '',
            })),
          )
        })
        .catch(() => {})
    }
    return () => {
      cancelled = true
    }
  }, [projectId, worktreeId])

  // Subscribe to live mailbox.event for active parallel dispatch run
  useEffect(() => {
    if (!activeRunId) return
    const unsub = eventBus.subscribe(
      'mailbox.event',
      (ev) => {
        setMailboxEvents((prev) => [...prev.slice(-24), ev])
        setWorkerStatuses((prev) =>
          prev.map((ws) => {
            const bodyObj =
              typeof ev.body === 'object' && ev.body !== null
                ? (ev.body as Record<string, unknown>)
                : null
            const matchesDispatch =
              bodyObj && typeof bodyObj.dispatch_id === 'string' && bodyObj.dispatch_id === ws.dispatchId
            const matchesSession =
              ev.from_session_id && ws.sessionId && ev.from_session_id === ws.sessionId
            if (!matchesDispatch && !matchesSession) return ws
            const nextState =
              ev.kind === 'worker_done'
                ? 'done'
                : ev.kind === 'dispatch.brief_fetched'
                  ? 'running'
                  : ws.state
            return { ...ws, state: nextState, lastEvent: ev.kind }
          }),
        )
      },
      { run_ids: [activeRunId] },
    )
    return () => unsub()
  }, [activeRunId])

  const splitLines = (raw: string): string[] =>
    raw
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean)

  const handleCompilePreview = async () => {
    setModalError(null)
    setHandoffStatus(null)
    setHandoffBusy(true)
    try {
      await compileHandoff({
        goal: goal.trim() || 'Continue active task',
        keyDecisions: splitLines(keyDecisionsText),
        workspaceBranch: workspaceBranch.trim() || null,
        dirtyFiles,
        openBlockers: splitLines(blockersText),
      })
    } finally {
      setHandoffBusy(false)
    }
  }

  const handleExecuteHandoff = async () => {
    if (!projectId || !worktreeId) {
      setModalError('Select a project and worktree first.')
      return
    }
    setModalError(null)
    setHandoffBusy(true)
    try {
      const compiled =
        handoffPreview ??
        (await compileHandoff({
          goal: goal.trim() || 'Continue active task',
          keyDecisions: splitLines(keyDecisionsText),
          workspaceBranch: workspaceBranch.trim() || null,
          dirtyFiles,
          openBlockers: splitLines(blockersText),
        }))
      if (!compiled) {
        setModalError('Failed to compile handoff packet.')
        return
      }

      const targetSession = await startSession(projectId, worktreeId, targetAgent)
      if (!targetSession) {
        setModalError('Failed to launch target ACP session.')
        return
      }

      // Record handoff in mailbox so daemon auto-distills durable insights
      const run = await daemonRpc<{ id: string }>('run.create', {
        project_id: projectId,
        worktree_id: worktreeId,
        goal: goal.trim() || `Handoff to ${targetAgent}`,
      })
      await daemonRpc('mailbox.post', {
        run_id: run.id,
        kind: 'handoff',
        from_session_id: activeSessionId,
        to_session_id: targetSession.id,
        project_id: projectId,
        worktree_id: worktreeId,
        body: {
          summary: `${goal.trim() || 'Session handoff'} (target: ${targetAgent})`,
          decisions: splitLines(keyDecisionsText),
          blockers: splitLines(blockersText),
        },
      })

      setHandoffStatus(`Launched ${targetAgent} session ${targetSession.id.slice(0, 8)} and dispatched packet.`)
      void sendPrompt(compiled, targetSession.id)
      onClose()
    } catch (err) {
      setModalError(err instanceof Error ? err.message : String(err))
    } finally {
      setHandoffBusy(false)
    }
  }

  const handleAddWorker = () => {
    const nextIdx = workers.length + 1
    setWorkers((prev) => [
      ...prev,
      {
        id: `w-${Date.now()}`,
        name: `worker-${nextIdx}`,
        agent: nextIdx % 2 === 0 ? 'antigravity' : 'copilot',
        worktreeId: worktreeId ?? worktrees[0]?.id ?? '',
        branch: '',
        taskPrompt: '',
      },
    ])
  }

  const handleDispatchParallel = async () => {
    if (!projectId || !worktreeId) {
      setModalError('Select a project and worktree before dispatching.')
      return
    }
    const validWorkers = workers.filter((w) => w.taskPrompt.trim().length > 0)
    if (validWorkers.length === 0) {
      setModalError('Add at least one worker with a task prompt.')
      return
    }

    setModalError(null)
    setDispatchBusy(true)
    setMailboxEvents([])

    const initialStatuses: ParallelWorkerStatus[] = validWorkers.map((w) => ({
      workerId: w.id,
      name: w.name,
      agent: w.agent,
      taskId: null,
      dispatchId: null,
      nonce: null,
      sessionId: null,
      state: 'queued',
      lastEvent: null,
      error: null,
    }))
    setWorkerStatuses(initialStatuses)

    try {
      const run = await daemonRpc<{ id: string }>('run.create', {
        project_id: projectId,
        worktree_id: worktreeId,
        goal: runGoal.trim() || 'Parallel multi-agent worktree run',
      })
      setActiveRunId(run.id)

      await Promise.all(
        validWorkers.map(async (w) => {
          try {
            const targetWt = w.worktreeId || worktreeId
            const task = await daemonRpc<{ id: string }>('task.create', {
              run_id: run.id,
              assigned_agent: w.agent,
              spec: {
                name: w.name,
                worktree_id: targetWt,
                prompt: w.taskPrompt.trim(),
              },
            })

            const dispatch = await daemonRpc<{ dispatch_id: string; nonce: string }>(
              'dispatch.create',
              {
                task_id: task.id,
                run_id: run.id,
                handoff_packet: {
                  goal: runGoal.trim() || w.name,
                  worker: w.name,
                  instructions: w.taskPrompt.trim(),
                },
              },
            )

            setWorkerStatuses((prev) =>
              prev.map((s) =>
                s.workerId === w.id
                  ? {
                      ...s,
                      taskId: task.id,
                      dispatchId: dispatch.dispatch_id,
                      nonce: dispatch.nonce,
                      state: 'dispatched',
                      lastEvent: 'dispatch.created',
                    }
                  : s,
              ),
            )

            // Verify HMAC nonce & fetch brief
            await daemonRpc('dispatch.fetch_brief', {
              dispatch_id: dispatch.dispatch_id,
              nonce: dispatch.nonce,
              run_id: run.id,
            })

            const sess = await daemonRpc<AgentSessionRecord>('session.start', {
              project_id: projectId,
              worktree_id: targetWt,
              agent: w.agent,
              permission_mode: 'auto',
            })

            setWorkerStatuses((prev) =>
              prev.map((s) =>
                s.workerId === w.id
                  ? { ...s, sessionId: sess.id, state: 'running', lastEvent: 'session.started' }
                  : s,
              ),
            )

            void daemonRpc('session.prompt', {
              session_id: sess.id,
              text: `[Run ${run.id.slice(0, 8)} · Dispatch ${dispatch.dispatch_id.slice(0, 8)}]\n\n${w.taskPrompt.trim()}`,
            })
              .then(() => {
                setWorkerStatuses((prev) =>
                  prev.map((s) =>
                    s.workerId === w.id ? { ...s, state: 'done', lastEvent: 'turn.completed' } : s,
                  ),
                )
              })
              .catch((err) => {
                setWorkerStatuses((prev) =>
                  prev.map((s) =>
                    s.workerId === w.id
                      ? {
                          ...s,
                          state: 'error',
                          error: err instanceof Error ? err.message : String(err),
                        }
                      : s,
                  ),
                )
              })
          } catch (err) {
            setWorkerStatuses((prev) =>
              prev.map((s) =>
                s.workerId === w.id
                  ? {
                      ...s,
                      state: 'error',
                      error: err instanceof Error ? err.message : String(err),
                    }
                  : s,
              ),
            )
          }
        }),
      )
    } catch (err) {
      setModalError(err instanceof Error ? err.message : String(err))
    } finally {
      setDispatchBusy(false)
    }
  }

  return (
    <div
      className="acp-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Handoff and Parallel Dispatch"
      onClick={onClose}
    >
      <div className="acp-modal wide" onClick={(e) => e.stopPropagation()}>
        <div className="acp-modal-header">
          <div className="acp-modal-title">
            <ArrowRightLeft size={16} style={{ color: 'var(--muted-foreground)' }} />
            <span>Handoff &amp; Parallel Worktree Dispatch</span>
          </div>
          <button type="button" className="acp-btn acp-btn-ghost acp-btn-xs" onClick={onClose}>
            <X size={15} />
          </button>
        </div>

        <div className="acp-tabs">
          <button
            type="button"
            className={`acp-tab ${tab === 'handoff' ? 'active' : ''}`}
            onClick={() => setTab('handoff')}
          >
            Copilot &lt;-&gt; AGY Handoff
          </button>
          <button
            type="button"
            className={`acp-tab ${tab === 'parallel' ? 'active' : ''}`}
            onClick={() => setTab('parallel')}
          >
            Parallel Worktree Dispatch
          </button>
        </div>

        <div className="acp-modal-body">
          {modalError && <div className="acp-error-banner">{modalError}</div>}
          {handoffStatus && <div className="acp-pill green">{handoffStatus}</div>}

          {tab === 'handoff' ? (
            <>
              <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
                <span className="acp-pill">
                  Source: {activeSession ? `${activeSession.agent_kind} (${activeSession.id.slice(0, 8)})` : 'none'}
                </span>
                {workspaceBranch && (
                  <span className="acp-pill cyan">
                    <GitBranch size={11} />
                    <span>{workspaceBranch}</span>
                  </span>
                )}
                {dirtyFiles.length > 0 && (
                  <span className="acp-pill amber">{dirtyFiles.length} dirty files</span>
                )}
              </div>

              <div className="acp-field">
                <label className="acp-field-label">Target Agent</label>
                <select
                  className="acp-select"
                  value={targetAgent}
                  onChange={(e) => setTargetAgent(e.target.value as AgentKind)}
                >
                  <option value="copilot">GitHub Copilot (ACP)</option>
                  <option value="antigravity">Antigravity / AGY (ACP)</option>
                </select>
              </div>

              <div className="acp-field">
                <label className="acp-field-label">Handoff Goal</label>
                <input
                  className="acp-input"
                  value={goal}
                  onChange={(e) => setGoal(e.target.value)}
                  placeholder="Describe the objective for the receiving agent..."
                />
              </div>

              <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 10 }}>
                <div className="acp-field">
                  <label className="acp-field-label">Key Decisions (one per line)</label>
                  <textarea
                    className="acp-textarea"
                    rows={3}
                    value={keyDecisionsText}
                    onChange={(e) => setKeyDecisionsText(e.target.value)}
                    placeholder="e.g. Keep main.mjs <= 250 LOC"
                  />
                </div>
                <div className="acp-field">
                  <label className="acp-field-label">Open Blockers (one per line)</label>
                  <textarea
                    className="acp-textarea"
                    rows={3}
                    value={blockersText}
                    onChange={(e) => setBlockersText(e.target.value)}
                    placeholder="e.g. Pending API confirmation"
                  />
                </div>
              </div>

              {handoffPreview && (
                <div className="acp-field">
                  <div className="acp-field-label">Compiled Trust-Labeled Prompt IR Preview</div>
                  <pre className="acp-tool-pre" style={{ maxHeight: 180 }}>
                    {handoffPreview}
                  </pre>
                </div>
              )}
            </>
          ) : (
            <>
              <div className="acp-field">
                <label className="acp-field-label">Run Goal</label>
                <input
                  className="acp-input"
                  value={runGoal}
                  onChange={(e) => setRunGoal(e.target.value)}
                  placeholder="Coordinate parallel tasks across worktrees..."
                />
              </div>

              <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                  <span className="acp-field-label">Workers ({workers.length})</span>
                  <button type="button" className="acp-btn acp-btn-xs" onClick={handleAddWorker}>
                    <Plus size={12} />
                    <span>Add Worker</span>
                  </button>
                </div>

                {workers.map((w, idx) => (
                  <div key={w.id} className="acp-worker-row">
                    <select
                      className="acp-select"
                      value={w.agent}
                      onChange={(e) =>
                        setWorkers((prev) =>
                          prev.map((item) =>
                            item.id === w.id ? { ...item, agent: e.target.value as AgentKind } : item,
                          ),
                        )
                      }
                    >
                      <option value="copilot">Copilot</option>
                      <option value="antigravity">Antigravity</option>
                    </select>

                    <select
                      className="acp-select"
                      value={w.worktreeId}
                      onChange={(e) =>
                        setWorkers((prev) =>
                          prev.map((item) =>
                            item.id === w.id ? { ...item, worktreeId: e.target.value } : item,
                          ),
                        )
                      }
                    >
                      {worktrees.length === 0 ? (
                        <option value={worktreeId ?? ''}>Active Worktree</option>
                      ) : (
                        worktrees.map((wt) => (
                          <option key={wt.id} value={wt.id}>
                            {wt.branch || wt.path.split(/[\\/]/).pop() || wt.id.slice(0, 8)}
                          </option>
                        ))
                      )}
                    </select>

                    <input
                      className="acp-input"
                      value={w.taskPrompt}
                      onChange={(e) =>
                        setWorkers((prev) =>
                          prev.map((item) =>
                            item.id === w.id ? { ...item, taskPrompt: e.target.value } : item,
                          ),
                        )
                      }
                      placeholder={`Worker ${idx + 1} brief...`}
                    />

                    <button
                      type="button"
                      className="acp-btn acp-btn-ghost acp-btn-xs"
                      disabled={workers.length <= 1}
                      onClick={() => setWorkers((prev) => prev.filter((item) => item.id !== w.id))}
                      title="Remove worker"
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                ))}
              </div>

              {workerStatuses.length > 0 && (
                <div className="acp-field">
                  <div className="acp-field-label">
                    Live Dispatch Status {activeRunId ? `(run ${activeRunId.slice(0, 8)})` : ''}
                  </div>
                  <div className="acp-worker-status-list">
                    {workerStatuses.map((ws) => {
                      const cls =
                        ws.state === 'done'
                          ? 'green'
                          : ws.state === 'error'
                            ? 'red'
                            : ws.state === 'running'
                              ? 'cyan'
                              : 'amber'
                      return (
                        <span
                          key={ws.workerId}
                          className={`acp-pill ${cls}`}
                          title={ws.error ?? ws.lastEvent ?? ws.state}
                        >
                          {ws.name} ({ws.agent}): {ws.state}
                          {ws.dispatchId ? ` · #${ws.dispatchId.slice(0, 6)}` : ''}
                        </span>
                      )
                    })}
                  </div>
                </div>
              )}

              {mailboxEvents.length > 0 && (
                <div className="acp-field">
                  <div className="acp-field-label">Live Mailbox Events</div>
                  <pre className="acp-tool-pre" style={{ maxHeight: 120 }}>
                    {mailboxEvents
                      .map((ev) => `[${ev.kind}] ${JSON.stringify(ev.body)}`)
                      .join('\n')}
                  </pre>
                </div>
              )}
            </>
          )}
        </div>

        <div className="acp-modal-footer">
          <button type="button" className="acp-btn" onClick={onClose}>
            Close
          </button>

          {tab === 'handoff' ? (
            <>
              <button
                type="button"
                className="acp-btn"
                disabled={handoffBusy}
                onClick={() => void handleCompilePreview()}
              >
                Compile Preview
              </button>
              <button
                type="button"
                className="acp-btn acp-btn-primary"
                disabled={handoffBusy || !projectId || !worktreeId}
                onClick={() => void handleExecuteHandoff()}
              >
                {handoffBusy ? <Loader2 size={14} className="acp-spin" /> : <Rocket size={14} />}
                <span>Launch &amp; Handoff</span>
              </button>
            </>
          ) : (
            <button
              type="button"
              className="acp-btn acp-btn-primary"
              disabled={dispatchBusy || !projectId || !worktreeId}
              onClick={() => void handleDispatchParallel()}
            >
              {dispatchBusy ? <Loader2 size={14} className="acp-spin" /> : <Rocket size={14} />}
              <span>Dispatch Parallel Run</span>
            </button>
          )}
        </div>
      </div>
    </div>
  )
}
