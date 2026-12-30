export const DEFAULT_RECENT_TICK_COUNT = 15
export const DEFAULT_BUCKET_SIZE = 16

export type HistoryTickTone = 'default' | 'running' | 'needs_you' | 'merged' | 'discarded'

export interface HistoryTickEntry {
  id: string
  title: string
  summary?: string
  timestamp?: number
  meta?: string
  tone?: HistoryTickTone
  onSelect: () => void
}

export type HistoryTickNode =
  | {
      kind: 'anchor'
      key: string
      index: number
      item: HistoryTickEntry
      isActive: boolean
    }
  | {
      kind: 'bucket'
      key: string
      startIndex: number
      endIndex: number
      items: HistoryTickEntry[]
      containsActive: boolean
    }
  | {
      kind: 'dot'
      key: string
      index: number
      item: HistoryTickEntry
      isActive: boolean
    }

export interface BuildHistoryTickOpts {
  recentCount?: number
  bucketSize?: number
}

/**
 * Buckets an oldest->newest item list using the adaptive AGY tick-rail geometry:
 * - <= recentCount + 1 items: every item is an individual dot.
 * - >  recentCount + 1 items:
 *     1. First item (index 0) as an anchor pill.
 *     2. Middle items chunked left-to-right into bucket pills of `bucketSize` (16).
 *     3. Last `recentCount` (15) items as individual high-res dots.
 */
export function buildHistoryTickNodes(
  items: HistoryTickEntry[],
  activeId: string | null,
  opts?: BuildHistoryTickOpts,
): HistoryTickNode[] {
  const recentCount = Math.max(1, opts?.recentCount ?? DEFAULT_RECENT_TICK_COUNT)
  const bucketSize = Math.max(1, opts?.bucketSize ?? DEFAULT_BUCKET_SIZE)

  if (items.length === 0) return []

  if (items.length <= recentCount + 1) {
    return items.map((item, index) => ({
      kind: 'dot',
      key: item.id,
      index,
      item,
      isActive: item.id === activeId,
    }))
  }

  const nodes: HistoryTickNode[] = []

  const first = items[0]
  nodes.push({
    kind: 'anchor',
    key: `anchor:${first.id}`,
    index: 0,
    item: first,
    isActive: first.id === activeId,
  })

  const tailStart = items.length - recentCount
  for (let start = 1; start < tailStart; start += bucketSize) {
    const end = Math.min(tailStart, start + bucketSize)
    const slice = items.slice(start, end)
    const endIndex = end - 1
    nodes.push({
      kind: 'bucket',
      key: `bucket:${start}-${endIndex}`,
      startIndex: start,
      endIndex,
      items: slice,
      containsActive: slice.some((entry) => entry.id === activeId),
    })
  }

  for (let index = tailStart; index < items.length; index++) {
    const item = items[index]
    nodes.push({
      kind: 'dot',
      key: item.id,
      index,
      item,
      isActive: item.id === activeId,
    })
  }

  return nodes
}

export function formatTickTime(ts?: number): string {
  if (!ts || !Number.isFinite(ts)) return ''
  try {
    return new Date(ts).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })
  } catch {
    return ''
  }
}

export function formatTickDate(ts?: number): string {
  if (!ts || !Number.isFinite(ts)) return ''
  try {
    return new Date(ts).toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' })
  } catch {
    return ''
  }
}

export function formatTickRange(startTs?: number, endTs?: number): string {
  const startOk = Boolean(startTs && Number.isFinite(startTs))
  const endOk = Boolean(endTs && Number.isFinite(endTs))
  if (!startOk && !endOk) return ''
  if (startOk && !endOk) return `${formatTickDate(startTs)}, ${formatTickTime(startTs)}`
  if (!startOk && endOk) return `${formatTickDate(endTs)}, ${formatTickTime(endTs)}`
  const startDate = formatTickDate(startTs)
  const endDate = formatTickDate(endTs)
  const startTime = formatTickTime(startTs)
  const endTime = formatTickTime(endTs)
  if (startDate === endDate) {
    return `${startDate}, ${startTime} – ${endTime}`
  }
  return `${startDate}, ${startTime} – ${endDate}, ${endTime}`
}
