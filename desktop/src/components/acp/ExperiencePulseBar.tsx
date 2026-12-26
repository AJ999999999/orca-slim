import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  Brain,
  Check,
  ChevronRight,
  Link2,
  Loader2,
  Pin,
  RefreshCw,
  Sparkles,
  X,
} from 'lucide-react'
import {
  knowledgePromote,
  knowledgeRetire,
  memoryActivateSkill,
  memoryApproveSoulRule,
  memoryConsolidate,
  memoryGraduate,
  memoryHarvest,
  memoryLifecycleRun,
  memoryPulse,
  memorySyncCopilotMcp,
  type ExperiencePulseResponse,
  type PulseCandidateItem,
  type PulseGraduateItem,
  type PulseSkillItem,
} from '../../rpc'
import { Popover } from '../ui/Popover'

export type PulseQueueEntry =
  | { type: 'candidate'; item: PulseCandidateItem }
  | { type: 'skill'; item: PulseSkillItem }
  | { type: 'graduate'; item: PulseGraduateItem }

export function useExperiencePulse(
  projectId: string | null,
  projectName: string | null,
  refreshKey?: number,
) {
  const [pulse, setPulse] = useState<ExperiencePulseResponse | null>(null)
  const [loading, setLoading] = useState(false)
  const [busyAction, setBusyAction] = useState(false)
  const [statusNotice, setStatusNotice] = useState<string | null>(null)
  const [dismissedBar, setDismissedBar] = useState(false)
  const [cursor, setCursor] = useState(0)

  const refresh = useCallback(async () => {
    if (!projectId && !projectName) {
      setPulse(null)
      return
    }
    setLoading(true)
    try {
      const res = await memoryPulse({ project_id: projectId, project_name: projectName })
      setPulse(res)
    } catch {
      // Quietly ignore when daemon is disconnected (e.g. standalone browser preview)
    } finally {
      setLoading(false)
    }
  }, [projectId, projectName])

  useEffect(() => {
    setDismissedBar(false)
    setCursor(0)
    void refresh()
  }, [refresh, refreshKey])

  const queue: PulseQueueEntry[] = useMemo(() => {
    if (!pulse) return []
    const items: PulseQueueEntry[] = []
    for (const c of pulse.pending_candidates) {
      items.push({ type: 'candidate', item: c })
    }
    for (const s of pulse.pending_skills) {
      items.push({ type: 'skill', item: s })
    }
    for (const g of pulse.graduation_candidates ?? []) {
      items.push({ type: 'graduate', item: g })
    }
    return items
  }, [pulse])

  const currentEntry = queue.length > 0 ? queue[cursor % queue.length] : null

  const flashNotice = (msg: string) => {
    setStatusNotice(msg)
    window.setTimeout(() => setStatusNotice((cur) => (cur === msg ? null : cur)), 3200)
  }

  const runHarvestAndConsolidate = useCallback(async () => {
    setBusyAction(true)
    try {
      const h = await memoryHarvest()
      const c = await memoryConsolidate(projectId)
      flashNotice(
        `Synced ${h.vault_stats.messages} Vault msgs · +${c.knowledge_upserted} memories · +${c.skill_proposals_drafted} skills`,
      )
      await refresh()
    } finally {
      setBusyAction(false)
    }
  }, [projectId, refresh])

  const runSyncCopilotMcp = useCallback(async () => {
    setBusyAction(true)
    try {
      await memorySyncCopilotMcp()
      flashNotice('Synced orca-memory MCP to ~/.copilot/mcp-config.json')
      await refresh()
    } finally {
      setBusyAction(false)
    }
  }, [refresh])

  const approveSoul = useCallback(
    async (item: PulseCandidateItem) => {
      setBusyAction(true)
      try {
        await memoryApproveSoulRule({ knowledge_id: item.id })
        flashNotice('Approved Soul rule -> ~/.copilot/copilot-instructions.md')
        await refresh()
      } finally {
        setBusyAction(false)
      }
    },
    [refresh],
  )

  const pinMemory = useCallback(
    async (item: PulseCandidateItem, trustTier: 'trusted_kernel' | 'advisory') => {
      setBusyAction(true)
      try {
        await knowledgePromote({
          id: item.id,
          target_scope: item.scope === 'global' ? 'global' : 'app',
          target_scope_id: item.scope_id ?? undefined,
          target_trust_tier: trustTier,
          promoted_by: 'owner',
          is_human: true,
        })
        flashNotice(trustTier === 'trusted_kernel' ? 'Pinned to SessionStable memory' : 'Activated as advisory memory')
        await refresh()
      } finally {
        setBusyAction(false)
      }
    },
    [refresh],
  )

  const dismissMemory = useCallback(
    async (item: PulseCandidateItem) => {
      setBusyAction(true)
      try {
        await knowledgeRetire({ id: item.id, is_human: true })
        await refresh()
      } finally {
        setBusyAction(false)
      }
    },
    [refresh],
  )

  const activateSkill = useCallback(
    async (item: PulseSkillItem) => {
      setBusyAction(true)
      try {
        const res = await memoryActivateSkill(item.id)
        flashNotice(`Activated ${res.skill_id} -> ~/.copilot/skills/`)
        await refresh()
      } finally {
        setBusyAction(false)
      }
    },
    [refresh],
  )

  const graduateRule = useCallback(
    async (item: PulseGraduateItem) => {
      setBusyAction(true)
      try {
        await memoryGraduate(item.id)
        flashNotice('Graduated to deterministic rule stub and retired from prompt tokens')
        await refresh()
      } finally {
        setBusyAction(false)
      }
    },
    [refresh],
  )

  const runLifecycleGc = useCallback(async () => {
    setBusyAction(true)
    try {
      const rep = await memoryLifecycleRun()
      const retired =
        rep.retired_stale.length + rep.retired_falsified.length + rep.retired_expired.length
      flashNotice(`Lifecycle GC: +${rep.promoted.length} promoted · ${retired} retired`)
      await refresh()
    } finally {
      setBusyAction(false)
    }
  }, [refresh])

  return {
    pulse,
    loading,
    busyAction,
    statusNotice,
    queue,
    cursor,
    currentEntry,
    dismissedBar,
    setDismissedBar,
    nextItem: () => setCursor((c) => (queue.length > 0 ? (c + 1) % queue.length : 0)),
    refresh,
    runHarvestAndConsolidate,
    runSyncCopilotMcp,
    runLifecycleGc,
    approveSoul,
    pinMemory,
    dismissMemory,
    activateSkill,
    graduateRule,
  }
}

interface HeaderPillProps {
  controller: ReturnType<typeof useExperiencePulse>
}

export function MemoryHeaderPill({ controller }: HeaderPillProps) {
  const [open, setOpen] = useState(false)
  const {
    pulse,
    loading,
    busyAction,
    statusNotice,
    queue,
    refresh,
    runHarvestAndConsolidate,
    runSyncCopilotMcp,
    runLifecycleGc,
  } = controller

  const activeCount = pulse?.active_count ?? 0
  const pendingCount = queue.length
  const hasState = Boolean(pulse?.state_md)

  return (
    <div className="popover-anchor">
      <button
        type="button"
        className={`acp-btn acp-btn-ghost acp-btn-xs ${open ? 'active' : ''}`}
        onClick={() => {
          const next = !open
          setOpen(next)
          if (next) void refresh()
        }}
        aria-expanded={open}
        title="Active project Working State (STATE.md), memories, and Copilot CLI brain sync"
        data-testid="chat-memory-pill"
      >
        <Brain size={12} />
        <span>Memory</span>
        {(activeCount > 0 || pendingCount > 0) && (
          <span className="acp-memory-pill-count mono">
            {activeCount}
            {pendingCount > 0 ? `+${pendingCount}` : ''}
          </span>
        )}
      </button>

      <Popover open={open} onClose={() => setOpen(false)} align="right" side="bottom" width={340}>
        <div className="popover-title">
          <span className="row-tight">
            <Brain size={12} />
            <span>Working State &amp; Memory</span>
          </span>
          <span className="badge badge-muted mono">
            {activeCount} active · {pulse?.pinned_count ?? 0} pinned
          </span>
        </div>

        <div className="acp-memory-pop-body">
          {statusNotice && <div className="acp-memory-pop-notice">{statusNotice}</div>}

          {hasState ? (
            <pre className="acp-memory-state-pre">{pulse!.state_md}</pre>
          ) : (
            <div className="acp-memory-pop-empty">
              No STATE.md yet for this workspace. Click Harvest &amp; Consolidate to index your
              Copilot sessions.
            </div>
          )}

          {pulse && (
            <div className="acp-memory-pop-stats mono">
              <span>Vault: {pulse.vault_stats.sessions} sessions · {pulse.vault_stats.messages} msgs</span>
              <span>Pending: {pendingCount}</span>
            </div>
          )}

          <div className="acp-memory-pop-actions">
            <button
              type="button"
              className="acp-btn acp-btn-xs"
              disabled={busyAction || loading}
              onClick={() => void runHarvestAndConsolidate()}
            >
              {busyAction ? <Loader2 size={11} className="spin" /> : <RefreshCw size={11} />}
              <span>Harvest &amp; Consolidate</span>
            </button>

            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
              disabled={busyAction}
              onClick={() => void runSyncCopilotMcp()}
              title="Register orca-memory MCP server inside ~/.copilot/mcp-config.json for terminal Copilot CLI"
            >
              <Link2 size={11} />
              <span>{pulse?.copilot_mcp_synced ? 'CLI MCP Synced' : 'Sync CLI MCP'}</span>
            </button>

            <button
              type="button"
              className="acp-btn acp-btn-ghost acp-btn-xs"
              disabled={busyAction}
              onClick={() => void runLifecycleGc()}
              title="Run evidence-gated lifecycle GC (retire stale, falsified, or expired memories)"
            >
              <span>Run GC</span>
            </button>
          </div>
        </div>
      </Popover>
    </div>
  )
}

interface BarProps {
  controller: ReturnType<typeof useExperiencePulse>
}

export function ExperiencePulseBar({ controller }: BarProps) {
  const {
    queue,
    cursor,
    currentEntry,
    dismissedBar,
    setDismissedBar,
    busyAction,
    statusNotice,
    nextItem,
    approveSoul,
    pinMemory,
    dismissMemory,
    activateSkill,
    graduateRule,
  } = controller

  if (dismissedBar || (!currentEntry && !statusNotice)) return null

  const idxDisplay = queue.length > 0 ? `${(cursor % queue.length) + 1}/${queue.length}` : ''

  return (
    <div className="acp-pulse-wrap" data-testid="experience-pulse-bar">
      <div className="acp-pulse-bar">
        {currentEntry ? (
          <>
            <div className="acp-pulse-main">
              <span className="acp-pill mono">
                <Sparkles size={10} />
                <span>
                  {currentEntry.type === 'skill'
                    ? 'Skill Draft'
                    : currentEntry.type === 'graduate'
                      ? 'Graduate -> Rule'
                      : currentEntry.item.is_soul_candidate
                        ? 'Soul Rule'
                        : currentEntry.item.conflict_with
                          ? 'Conflict'
                          : 'Memory'}
                </span>
              </span>
              <span
                className="acp-pulse-title truncate"
                title={
                  currentEntry.type === 'skill'
                    ? currentEntry.item.description
                    : currentEntry.type === 'graduate'
                      ? `${currentEntry.item.title} (helped ${currentEntry.item.helped_count}x, used ${currentEntry.item.used_count}x)`
                      : `${currentEntry.item.title}\nQuote: "${currentEntry.item.quote}"`
                }
              >
                {currentEntry.type === 'skill'
                  ? currentEntry.item.name
                  : currentEntry.item.title}
              </span>
              {queue.length > 1 && <span className="acp-pulse-counter mono">{idxDisplay}</span>}
            </div>

            <div className="acp-pulse-actions">
              {currentEntry.type === 'skill' ? (
                <button
                  type="button"
                  className="acp-btn acp-btn-xs"
                  disabled={busyAction}
                  onClick={() => void activateSkill(currentEntry.item)}
                  title="Write SKILL.md to ~/.copilot/skills/ and activate for both Chat and CLI"
                >
                  <Check size={11} />
                  <span>Activate to Copilot</span>
                </button>
              ) : currentEntry.type === 'graduate' ? (
                <button
                  type="button"
                  className="acp-btn acp-btn-xs"
                  disabled={busyAction}
                  onClick={() => void graduateRule(currentEntry.item)}
                  title="Graduate this frequently used prose rule into a deterministic rule stub and retire it from prompt tokens"
                >
                  <Check size={11} />
                  <span>Graduate to Rule</span>
                </button>
              ) : currentEntry.item.is_soul_candidate ? (
                <>
                  <button
                    type="button"
                    className="acp-btn acp-btn-xs"
                    disabled={busyAction}
                    onClick={() => void approveSoul(currentEntry.item)}
                    title="Approve into ~/.copilot/copilot-instructions.md (bounded orca-soul block)"
                  >
                    <Pin size={11} />
                    <span>Approve to Soul</span>
                  </button>
                  <button
                    type="button"
                    className="acp-btn acp-btn-ghost acp-btn-xs"
                    disabled={busyAction}
                    onClick={() => void pinMemory(currentEntry.item, 'advisory')}
                  >
                    <span>Advisory</span>
                  </button>
                  <button
                    type="button"
                    className="acp-btn acp-btn-ghost acp-btn-xs"
                    disabled={busyAction}
                    onClick={() => void dismissMemory(currentEntry.item)}
                  >
                    <span>Dismiss</span>
                  </button>
                </>
              ) : (
                <>
                  <button
                    type="button"
                    className="acp-btn acp-btn-xs"
                    disabled={busyAction}
                    onClick={() => void pinMemory(currentEntry.item, 'trusted_kernel')}
                    title="Pin into SessionStable invariants"
                  >
                    <Pin size={11} />
                    <span>Pin</span>
                  </button>
                  <button
                    type="button"
                    className="acp-btn acp-btn-ghost acp-btn-xs"
                    disabled={busyAction}
                    onClick={() => void pinMemory(currentEntry.item, 'advisory')}
                    title="Activate as TurnDelta advisory memory"
                  >
                    <Check size={11} />
                    <span>Keep</span>
                  </button>
                  <button
                    type="button"
                    className="acp-btn acp-btn-ghost acp-btn-xs"
                    disabled={busyAction}
                    onClick={() => void dismissMemory(currentEntry.item)}
                  >
                    <span>Dismiss</span>
                  </button>
                </>
              )}

              {queue.length > 1 && (
                <button
                  type="button"
                  className="icon-btn"
                  onClick={nextItem}
                  title="Next candidate"
                  aria-label="Next experience candidate"
                >
                  <ChevronRight size={12} />
                </button>
              )}
              <button
                type="button"
                className="icon-btn"
                onClick={() => setDismissedBar(true)}
                title="Hide for now"
                aria-label="Hide experience pulse bar"
              >
                <X size={12} />
              </button>
            </div>
          </>
        ) : (
          <div className="acp-pulse-main">
            <span className="acp-pulse-title">{statusNotice}</span>
          </div>
        )}
      </div>
    </div>
  )
}
