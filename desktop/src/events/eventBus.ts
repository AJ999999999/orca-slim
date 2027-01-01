import {
  daemonRpc,
  type AcpEventNotification,
  type AcpPromptRequestNotification,
  type BridgeStatusNotification,
  type BridgeStatusState,
  type DaemonNotification,
  type FsChangedNotification,
  type GitChangedNotification,
  type MailboxEventNotification,
  type MenuCommandNotification,
  type MindTreeUpdatedNotification,
  type NotificationTopic,
  type PtyOutputNotification,
  type SchedulerStateNotification,
  type SubscriptionFilters,
  type WorkItemChangedNotification,
  type WorkItemProgressNotification,
} from '../rpc'

export const TOPIC_WORK_ITEM_CHANGED = 'work_item.changed' as const
export const TOPIC_WORK_ITEM_PROGRESS = 'work_item.progress' as const

export interface EventPayloadMap {
  'bridge.status': BridgeStatusNotification
  'menu.command': MenuCommandNotification
  'pty.output': PtyOutputNotification
  'acp.event': AcpEventNotification
  'acp.prompt_request': AcpPromptRequestNotification
  'git.changed': GitChangedNotification
  'fs.changed': FsChangedNotification
  'mailbox.event': MailboxEventNotification
  'work_item.changed': WorkItemChangedNotification
  'work_item.progress': WorkItemProgressNotification
  'scheduler.state': SchedulerStateNotification
  'v2.mindtree.updated': MindTreeUpdatedNotification
}

export type EventMethod = keyof EventPayloadMap

type Listener<K extends EventMethod> = (params: EventPayloadMap[K]) => void

interface SubscriptionEntry {
  topic: EventMethod
  listener: (params: unknown) => void
  filters?: SubscriptionFilters
}

const DAEMON_TOPICS = new Set<EventMethod>([
  'pty.output',
  'acp.event',
  'acp.prompt_request',
  'git.changed',
  'fs.changed',
  'mailbox.event',
  TOPIC_WORK_ITEM_CHANGED,
  TOPIC_WORK_ITEM_PROGRESS,
  'scheduler.state',
  'v2.mindtree.updated',
])

function matchesFilter(topic: EventMethod, params: unknown, filters?: SubscriptionFilters): boolean {
  if (!filters) return true
  const p = params as Record<string, unknown>
  if (topic === 'pty.output' && filters.pty_ids?.length) {
    return typeof p.pty_id === 'string' && filters.pty_ids.includes(p.pty_id)
  }
  if ((topic === 'acp.event' || topic === 'acp.prompt_request') && filters.session_ids?.length) {
    return typeof p.session_id === 'string' && filters.session_ids.includes(p.session_id)
  }
  if ((topic === 'git.changed' || topic === 'fs.changed') && filters.worktree_ids?.length) {
    return typeof p.worktree_id === 'string' && filters.worktree_ids.includes(p.worktree_id)
  }
  if (topic === 'mailbox.event' && filters.run_ids?.length) {
    return typeof p.run_id === 'string' && filters.run_ids.includes(p.run_id)
  }
  if (
    (topic === TOPIC_WORK_ITEM_CHANGED || topic === TOPIC_WORK_ITEM_PROGRESS) &&
    filters.work_item_ids?.length
  ) {
    return typeof p.work_item_id === 'string' && filters.work_item_ids.includes(p.work_item_id)
  }
  return true
}

function mergeFiltersFor(entries: Set<SubscriptionEntry>, key: keyof SubscriptionFilters): string[] | undefined {
  const merged = new Set<string>()
  for (const entry of entries) {
    const ids = entry.filters?.[key]
    if (!ids || ids.length === 0) return undefined
    for (const id of ids) merged.add(id)
  }
  return merged.size > 0 ? Array.from(merged).sort() : undefined
}

export class OrcaEventBus {
  private entries = new Map<EventMethod, Set<SubscriptionEntry>>()
  private bridgeStatus: BridgeStatusState = 'disconnected'
  private attached = false
  private detachBridge: (() => void) | null = null

  private ensureAttached(): void {
    if (this.attached || typeof window === 'undefined' || !window.orca?.onEvent) return
    this.attached = true
    this.detachBridge = window.orca.onEvent((ev: DaemonNotification) => this.dispatch(ev))
  }

  getBridgeStatus(): BridgeStatusState {
    return this.bridgeStatus
  }

  subscribe<K extends EventMethod>(
    topic: K,
    listener: Listener<K>,
    filters?: SubscriptionFilters,
  ): () => void {
    this.ensureAttached()
    let set = this.entries.get(topic)
    if (!set) {
      set = new Set()
      this.entries.set(topic, set)
    }
    const entry: SubscriptionEntry = {
      topic,
      listener: listener as (params: unknown) => void,
      filters,
    }
    set.add(entry)

    if (DAEMON_TOPICS.has(topic)) {
      void this.syncTopicSubscription(topic as NotificationTopic)
    }

    return () => {
      const current = this.entries.get(topic)
      if (!current) return
      current.delete(entry)
      if (current.size === 0) {
        this.entries.delete(topic)
        if (DAEMON_TOPICS.has(topic)) {
          void this.unsubscribeTopic(topic as NotificationTopic)
        }
      } else if (DAEMON_TOPICS.has(topic)) {
        void this.syncTopicSubscription(topic as NotificationTopic)
      }
    }
  }

  private dispatch(ev: DaemonNotification): void {
    if (ev.method === 'bridge.status') {
      const prev = this.bridgeStatus
      this.bridgeStatus = ev.params.state
      if (ev.params.state === 'connected' && prev !== 'connected') {
        void this.resubscribeAll()
      }
    }
    const set = this.entries.get(ev.method)
    if (!set) return
    for (const entry of Array.from(set)) {
      if (matchesFilter(ev.method, ev.params, entry.filters)) {
        try {
          entry.listener(ev.params)
        } catch (err) {
          console.error(`[eventBus] listener error for ${ev.method}:`, err)
        }
      }
    }
  }

  private buildActiveFilters(): SubscriptionFilters {
    const out: SubscriptionFilters = {}
    const pty = this.entries.get('pty.output')
    if (pty?.size) {
      const ids = mergeFiltersFor(pty, 'pty_ids')
      if (ids) out.pty_ids = ids
    }
    const acpCombined = new Set<SubscriptionEntry>([
      ...(this.entries.get('acp.event') ?? []),
      ...(this.entries.get('acp.prompt_request') ?? []),
    ])
    if (acpCombined.size) {
      const ids = mergeFiltersFor(acpCombined, 'session_ids')
      if (ids) out.session_ids = ids
    }
    const wtCombined = new Set<SubscriptionEntry>([
      ...(this.entries.get('git.changed') ?? []),
      ...(this.entries.get('fs.changed') ?? []),
    ])
    if (wtCombined.size) {
      const ids = mergeFiltersFor(wtCombined, 'worktree_ids')
      if (ids) out.worktree_ids = ids
    }
    const mailbox = this.entries.get('mailbox.event')
    if (mailbox?.size) {
      const ids = mergeFiltersFor(mailbox, 'run_ids')
      if (ids) out.run_ids = ids
    }
    const workItemsCombined = new Set<SubscriptionEntry>([
      ...(this.entries.get(TOPIC_WORK_ITEM_CHANGED) ?? []),
      ...(this.entries.get(TOPIC_WORK_ITEM_PROGRESS) ?? []),
    ])
    if (workItemsCombined.size) {
      const ids = mergeFiltersFor(workItemsCombined, 'work_item_ids')
      if (ids) out.work_item_ids = ids
    }
    return out
  }

  private async syncTopicSubscription(topic: NotificationTopic): Promise<void> {
    if (typeof window === 'undefined' || !window.orca) return
    try {
      await daemonRpc('rpc.subscribe', {
        topics: [topic],
        filters: this.buildActiveFilters(),
      })
    } catch {
      // Re-subscribed automatically once bridge.status emits 'connected'.
    }
  }

  private async unsubscribeTopic(topic: NotificationTopic): Promise<void> {
    if (typeof window === 'undefined' || !window.orca) return
    try {
      await daemonRpc('rpc.unsubscribe', { topics: [topic] })
    } catch {
      // Connection already closed; server dropped connection state.
    }
  }

  private async resubscribeAll(): Promise<void> {
    if (typeof window === 'undefined' || !window.orca) return
    const topics: NotificationTopic[] = []
    for (const [topic, set] of this.entries.entries()) {
      if (set.size > 0 && DAEMON_TOPICS.has(topic)) {
        topics.push(topic as NotificationTopic)
      }
    }
    if (topics.length === 0) return
    try {
      await daemonRpc('rpc.subscribe', {
        topics,
        filters: this.buildActiveFilters(),
      })
    } catch {
      // Will retry on next reconnect.
    }
  }

  dispose(): void {
    this.detachBridge?.()
    this.detachBridge = null
    this.attached = false
    this.entries.clear()
  }
}

export const eventBus = new OrcaEventBus()
