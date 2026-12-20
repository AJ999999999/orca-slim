export interface ConflictRegion {
  id: number
  /** 1-based inclusive start line (`<<<<<<<`) */
  startLine: number
  /** 1-based inclusive separator line (`=======`) */
  midLine: number
  /** 1-based inclusive end line (`>>>>>>>`) */
  endLine: number
  currentLabel: string
  incomingLabel: string
  currentText: string
  incomingText: string
}

export function detectConflicts(content: string): ConflictRegion[] {
  const lines = content.split(/\r?\n/)
  const out: ConflictRegion[] = []
  let i = 0
  let id = 1
  while (i < lines.length) {
    if (lines[i].startsWith('<<<<<<<')) {
      const start = i
      const currentLabel = lines[i].slice(7).trim() || 'Current'
      let mid = -1
      let end = -1
      for (let j = i + 1; j < lines.length; j++) {
        if (mid === -1 && lines[j].startsWith('=======')) {
          mid = j
        } else if (mid !== -1 && lines[j].startsWith('>>>>>>>')) {
          end = j
          break
        }
      }
      if (mid !== -1 && end !== -1) {
        out.push({
          id: id++,
          startLine: start + 1,
          midLine: mid + 1,
          endLine: end + 1,
          currentLabel,
          incomingLabel: lines[end].slice(7).trim() || 'Incoming',
          currentText: lines.slice(start + 1, mid).join('\n'),
          incomingText: lines.slice(mid + 1, end).join('\n'),
        })
        i = end + 1
        continue
      }
    }
    i++
  }
  return out
}

export function applyConflictResolution(
  content: string,
  region: ConflictRegion,
  choice: 'current' | 'incoming' | 'both',
): string {
  const eol = content.includes('\r\n') ? '\r\n' : '\n'
  const lines = content.split(/\r?\n/)
  const replacement =
    choice === 'current'
      ? lines.slice(region.startLine, region.midLine - 1)
      : choice === 'incoming'
        ? lines.slice(region.midLine, region.endLine - 1)
        : [
            ...lines.slice(region.startLine, region.midLine - 1),
            ...lines.slice(region.midLine, region.endLine - 1),
          ]
  const next = [
    ...lines.slice(0, region.startLine - 1),
    ...replacement,
    ...lines.slice(region.endLine),
  ]
  return next.join(eol)
}
