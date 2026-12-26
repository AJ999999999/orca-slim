import { useEffect, useMemo, useState } from 'react'
import {
  Bot,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  FilePenLine,
  FileText,
  Globe,
  ListChecks,
  Loader2,
  Search,
  ShieldAlert,
  Terminal,
  Wrench,
  XCircle,
} from 'lucide-react'
import type { ToolCallItem } from '../../types/acp'

export type ToolCategory =
  | 'execute'
  | 'edit'
  | 'read'
  | 'search'
  | 'fetch'
  | 'agent'
  | 'plan'
  | 'other'

export function classifyToolCategory(tool: ToolCallItem): ToolCategory {
  const kind = (tool.kind ?? '').toLowerCase()
  if (kind === 'execute' || kind === 'shell' || kind === 'terminal' || kind === 'command') {
    return 'execute'
  }
  if (kind === 'edit' || kind === 'delete' || kind === 'move' || kind === 'write') return 'edit'
  if (kind === 'read') return 'read'
  if (kind === 'search') return 'search'
  if (kind === 'fetch' || kind === 'web') return 'fetch'
  if (kind === 'think' || kind === 'plan') return 'plan'

  if (tool.childAgentId) return 'agent'
  const n = tool.name.toLowerCase()
  if (
    /^(editing|edit_file|write_file|create|patch|replace|deleting|delete|update_file|apply_patch)\b/.test(
      n,
    )
  ) {
    return 'edit'
  }
  if (/^(reading|read_file|view|open_file|cat|get_file)\b/.test(n)) return 'read'
  if (/^(searching|grep|rg|find|glob|list_dir|ls|search)\b/.test(n)) return 'search'
  if (/^(fetching|web_fetch|web_search|search_web|curl|http)\b/.test(n)) return 'fetch'
  if (/\b(subagent|agent|delegate|task)\b/.test(n)) return 'agent'
  if (/\b(todo|plan|checklist)\b/.test(n)) return 'plan'
  if (
    /^(running|run_command|powershell|bash|sh|cmd|python|node|npm|pnpm|cargo|git|\$env:)/.test(n) ||
    n.includes('python ') ||
    n.includes('git ') ||
    n.includes('cargo ')
  ) {
    return 'execute'
  }
  return 'other'
}

function categoryIcon(cat: ToolCategory) {
  switch (cat) {
    case 'execute':
      return Terminal
    case 'edit':
      return FilePenLine
    case 'read':
      return FileText
    case 'search':
      return Search
    case 'fetch':
      return Globe
    case 'agent':
      return Bot
    case 'plan':
      return ListChecks
    default:
      return Wrench
  }
}

function clauseForCategory(cat: ToolCategory, count: number, live: boolean): string {
  const one = count === 1
  if (live) {
    switch (cat) {
      case 'execute':
        return one ? 'Running 1 command' : `Running ${count} commands`
      case 'edit':
        return one ? 'Editing 1 file' : `Editing ${count} files`
      case 'read':
        return one ? 'Reading 1 file' : `Reading ${count} files`
      case 'search':
        return one ? 'Searching' : `Searching ${count} times`
      case 'fetch':
        return one ? 'Fetching web resource' : `Fetching ${count} resources`
      case 'agent':
        return one ? 'Running 1 subagent' : `Running ${count} subagents`
      case 'plan':
        return 'Updating plan'
      default:
        return one ? 'Running 1 tool' : `Running ${count} tools`
    }
  }
  switch (cat) {
    case 'execute':
      return one ? 'Ran 1 command' : `Ran ${count} commands`
    case 'edit':
      return one ? 'Edited 1 file' : `Edited ${count} files`
    case 'read':
      return one ? 'Read 1 file' : `Read ${count} files`
    case 'search':
      return one ? 'Searched 1 time' : `Searched ${count} times`
    case 'fetch':
      return one ? 'Fetched 1 resource' : `Fetched ${count} resources`
    case 'agent':
      return one ? 'Ran 1 subagent' : `Ran ${count} subagents`
    case 'plan':
      return one ? 'Updated plan' : `Updated plan ${count} times`
    default:
      return one ? 'Used 1 tool' : `Used ${count} tools`
  }
}

export function summarizeToolRun(tools: ToolCallItem[], live: boolean): string {
  const order: ToolCategory[] = ['execute', 'edit', 'read', 'search', 'fetch', 'agent', 'plan', 'other']
  const counts = new Map<ToolCategory, number>()
  const targetTools = live ? tools.filter((t) => t.status === 'running') : tools
  const source = targetTools.length > 0 ? targetTools : tools
  for (const tool of source) {
    const cat = classifyToolCategory(tool)
    counts.set(cat, (counts.get(cat) ?? 0) + 1)
  }
  const parts: string[] = []
  for (const cat of order) {
    const c = counts.get(cat)
    if (c) parts.push(clauseForCategory(cat, c, live))
  }
  if (parts.length === 0) return `${tools.length} tool call${tools.length === 1 ? '' : 's'}`
  if (parts.length === 1) return parts[0]
  if (parts.length === 2) return `${parts[0]} and ${parts[1].toLowerCase()}`
  return `${parts.slice(0, -1).join(', ')}, and ${parts[parts.length - 1].toLowerCase()}`
}

export function formatDurationMs(diffMs: number): string | null {
  if (!Number.isFinite(diffMs) || diffMs <= 0) return null
  if (diffMs < 1000) return `${Math.round(diffMs)}ms`
  if (diffMs < 60_000) return `${(diffMs / 1000).toFixed(1)}s`
  const totalSec = Math.floor(diffMs / 1000)
  const mins = Math.floor(totalSec / 60)
  const secs = totalSec % 60
  return `${mins}m ${String(secs).padStart(2, '0')}s`
}

function formatPayload(value: unknown): string {
  if (typeof value === 'string') return value
  try {
    return JSON.stringify(value, null, 2)
  } catch {
    return String(value)
  }
}

function extractExitCode(output: unknown): number | null {
  if (output && typeof output === 'object') {
    const rec = output as Record<string, unknown>
    for (const key of ['exitCode', 'exit_code', 'code', 'statusCode']) {
      if (typeof rec[key] === 'number' && Number.isFinite(rec[key])) {
        return rec[key] as number
      }
    }
  }
  if (typeof output === 'string') {
    const m = /exit(?:ed with)?(?: code)?[:\s]+(-?\d+)/i.exec(output)
    if (m) return Number(m[1])
  }
  return null
}

export function extractToolErrorSnippet(tool: ToolCallItem): string | null {
  if (tool.status !== 'failed' && tool.status !== 'denied') return null
  if (tool.output === undefined || tool.output === null) return null
  let raw = ''
  if (typeof tool.output === 'string') {
    raw = tool.output
  } else if (typeof tool.output === 'object') {
    const rec = tool.output as Record<string, unknown>
    const candidate = rec.error ?? rec.stderr ?? rec.message ?? rec.output
    raw = typeof candidate === 'string' ? candidate : formatPayload(tool.output)
  }
  const lines = raw
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.length > 0)
  if (lines.length === 0) return null
  // Search bottom-up for an explicit Error/Exception/Assertion line (skipping Python "Traceback" headers)
  const reversed = lines.slice().reverse()
  const errLine =
    reversed.find(
      (l) =>
        !/^traceback\b/i.test(l) &&
        /\b(error|exception|assertion|failed|errno|denied|panic|fatal)\b/i.test(l),
    ) ??
    reversed.find((l) => !/^traceback\b/i.test(l)) ??
    lines[lines.length - 1]
  return errLine.length > 140 ? `${errLine.slice(0, 139)}…` : errLine
}

function inferToolDisplayTitle(tool: ToolCallItem): string {
  const name = (tool.name ?? '').trim()
  if (name && name.toLowerCase() !== 'tool') return name
  if (tool.input && typeof tool.input === 'object') {
    const rec = tool.input as Record<string, unknown>
    for (const key of ['command', 'cmd', 'path', 'file_path', 'filePath', 'pattern', 'query', 'url']) {
      if (typeof rec[key] === 'string' && rec[key].trim()) {
        return rec[key].trim()
      }
    }
  }
  if (tool.locations && tool.locations.length > 0) {
    const first = tool.locations[0]
    return first.line ? `${first.path}:${first.line}` : first.path
  }
  return name || 'tool'
}

function InlineDiffPreview({ diff }: { diff: string }) {
  const lines = diff.split(/\r?\n/).slice(0, 120)
  return (
    <pre className="acp-tool-pre acp-tool-diff-pre">
      {lines.map((line, i) => {
        const isAdd = line.startsWith('+') && !line.startsWith('+++')
        const isDel = line.startsWith('-') && !line.startsWith('---')
        const isHunk = line.startsWith('@@')
        return (
          <div
            key={i}
            className={`acp-tool-diff-line ${isAdd ? 'add' : isDel ? 'del' : isHunk ? 'hunk' : ''}`}
          >
            {line || ' '}
          </div>
        )
      })}
      {diff.split(/\r?\n/).length > 120 && (
        <div className="muted-xs acp-tool-diff-trunc">
          … truncated (open Diff tab for full file)
        </div>
      )}
    </pre>
  )
}

interface ToolLineProps {
  tool: ToolCallItem
  nowMs: number
  live: boolean
  onOpenFileLine?: (path: string, line: number) => void
  defaultExpanded?: boolean
}

function ToolActivityLine({
  tool,
  nowMs,
  live,
  onOpenFileLine,
  defaultExpanded = false,
}: ToolLineProps) {
  const [expanded, setExpanded] = useState(defaultExpanded)
  const category = classifyToolCategory(tool)
  const CatIcon = categoryIcon(category)
  const displayTitle = inferToolDisplayTitle(tool)
  const exitCode = extractExitCode(tool.output)
  const errorSnippet = extractToolErrorSnippet(tool)
  const isRunning = live && tool.status === 'running'
  const effectiveStatus = !live && tool.status === 'running' ? 'completed' : tool.status
  const elapsedMs = isRunning
    ? Math.max(0, nowMs - tool.startedAt)
    : Math.max(0, tool.updatedAt - tool.startedAt)
  const duration = formatDurationMs(elapsedMs)
  const hasDetail =
    tool.input !== undefined || tool.output !== undefined || Boolean(tool.diff) || isRunning

  const StatusIcon =
    effectiveStatus === 'completed'
      ? CheckCircle2
      : effectiveStatus === 'failed'
        ? XCircle
        : effectiveStatus === 'denied'
          ? ShieldAlert
          : Loader2

  return (
    <div className={`acp-tool-line ${effectiveStatus}`}>
      <div className="acp-tool-line-row">
        <button
          type="button"
          className="acp-tool-line-btn"
          onClick={() => hasDetail && setExpanded((v) => !v)}
          aria-expanded={hasDetail ? expanded : undefined}
          title={displayTitle}
        >
          <span className="acp-tool-line-icon">
            <CatIcon
              size={12}
              className={
                effectiveStatus === 'failed'
                  ? 'acp-tone-failed'
                  : isRunning
                    ? 'acp-tone-running'
                    : undefined
              }
            />
          </span>
          <span className="acp-tool-line-label mono">{displayTitle}</span>
        </button>

        <span className="acp-tool-line-meta">
          {tool.childAgentId && (
            <span className="acp-pill purple">child:{tool.childAgentId.slice(0, 8)}</span>
          )}
          {tool.locations && tool.locations.length > 0 && onOpenFileLine && (
            <button
              type="button"
              className="acp-tool-loc-btn mono"
              title={`Open ${tool.locations[0].path}${tool.locations[0].line ? `:${tool.locations[0].line}` : ''}`}
              onClick={() =>
                onOpenFileLine(tool.locations![0].path.replace(/\\/g, '/'), tool.locations![0].line ?? 1)
              }
            >
              {tool.locations[0].path.split(/[\\/]/).pop()}
              {tool.locations[0].line ? `:${tool.locations[0].line}` : ''}
            </button>
          )}
          {exitCode !== null && (
            <span className={`acp-pill ${exitCode === 0 ? 'green' : 'red'} mono`}>
              exit {exitCode}
            </span>
          )}
          {duration && <span className="acp-tool-duration mono">{duration}</span>}
          <span className={`acp-tool-status-dot ${effectiveStatus}`} title={effectiveStatus}>
            <StatusIcon size={12} className={isRunning ? 'acp-spin' : undefined} />
          </span>
          {hasDetail && (
            <button
              type="button"
              className="acp-tool-chevron-btn"
              onClick={() => setExpanded((v) => !v)}
              aria-label={expanded ? 'Collapse tool details' : 'Expand tool details'}
            >
              {expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
            </button>
          )}
        </span>
      </div>

      {!expanded && errorSnippet && (
        <div className="acp-tool-error-preview mono" title={errorSnippet}>
          {errorSnippet}
        </div>
      )}

      {expanded && (
        <div className="acp-tool-line-detail">
          {tool.input !== undefined && (
            <div>
              <div className="acp-tool-section-label">Input</div>
              <pre className="acp-tool-pre">{formatPayload(tool.input)}</pre>
            </div>
          )}
          {tool.diff && (
            <div>
              <div className="acp-tool-section-label">Diff</div>
              <InlineDiffPreview diff={tool.diff} />
            </div>
          )}
          {tool.output !== undefined && (
            <div>
              <div className="acp-tool-section-label">Output</div>
              <pre className="acp-tool-pre">{formatPayload(tool.output)}</pre>
            </div>
          )}
          {tool.input === undefined && tool.output === undefined && !tool.diff && (
            <div className="muted-xs">
              Waiting for tool output (call_id: <code>{tool.callId}</code>)…
            </div>
          )}
        </div>
      )}
    </div>
  )
}

interface RunProps {
  tools: ToolCallItem[]
  turnStreaming?: boolean
  onOpenFileLine?: (path: string, line: number) => void
}

export function ToolActivityRun({ tools, turnStreaming = false, onOpenFileLine }: RunProps) {
  const [open, setOpen] = useState(false)
  const hasRunning = tools.some((t) => t.status === 'running')
  const live = hasRunning && turnStreaming

  const [nowMs, setNowMs] = useState(() => Date.now())
  useEffect(() => {
    if (!live) return
    setNowMs(Date.now())
    const timer = window.setInterval(() => setNowMs(Date.now()), 500)
    return () => window.clearInterval(timer)
  }, [live])

  const stats = useMemo(() => {
    let completed = 0
    let failed = 0
    let denied = 0
    let running = 0
    let minStart = Number.POSITIVE_INFINITY
    let maxEnd = 0
    for (const t of tools) {
      const effective = !live && t.status === 'running' ? 'completed' : t.status
      if (effective === 'completed') completed += 1
      else if (effective === 'failed') failed += 1
      else if (effective === 'denied') denied += 1
      else running += 1
      if (t.startedAt < minStart) minStart = t.startedAt
      if (t.updatedAt > maxEnd) maxEnd = t.updatedAt
    }
    return { completed, failed, denied, running, minStart, maxEnd }
  }, [tools, live])

  if (tools.length === 0) return null

  const summarySentence = summarizeToolRun(tools, live)
  const activeTool = live ? (tools.slice().reverse().find((t) => t.status === 'running') ?? null) : null
  const loneTool = tools.length === 1 ? tools[0] : null
  const headerPrimary =
    !live && loneTool ? inferToolDisplayTitle(loneTool) : summarySentence
  const headerSubtitle = live && activeTool ? inferToolDisplayTitle(activeTool) : null

  const spanMs =
    stats.minStart < Number.POSITIVE_INFINITY
      ? (live ? nowMs : stats.maxEnd) - stats.minStart
      : 0
  const spanLabel = formatDurationMs(spanMs)

  // While collapsed, still spotlight currently live tools and failed/denied tools so progress & errors are never invisible.
  const spotlightTools = !open
    ? tools.filter(
        (t) =>
          (live && t.status === 'running') ||
          t.status === 'failed' ||
          t.status === 'denied',
      )
    : []

  const allSucceeded = !live && stats.failed === 0 && stats.denied === 0

  return (
    <div className={`acp-tool-run ${live ? 'live' : 'settled'}`} data-testid="tool-activity-run">
      <button
        type="button"
        className="acp-tool-run-header"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        title={headerSubtitle ?? headerPrimary}
      >
        <span className="acp-tool-run-chevron">
          {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        </span>

        {live ? (
          <Loader2 size={12} className="acp-spin acp-tone-running" />
        ) : allSucceeded ? (
          <Check size={12} className="acp-tone-success" />
        ) : stats.failed > 0 ? (
          <XCircle size={12} className="acp-tone-failed" />
        ) : stats.denied > 0 ? (
          <ShieldAlert size={12} className="acp-tone-warn" />
        ) : (
          <Check size={12} className="acp-tone-success" />
        )}

        <span className={`acp-tool-run-sentence ${live ? 'live' : ''}`}>{headerPrimary}</span>

        {headerSubtitle && (
          <span className="acp-tool-run-subtitle mono">{headerSubtitle}</span>
        )}

        <span className="acp-tool-run-right">
          {stats.failed > 0 && (
            <span className="acp-pill red">{stats.failed} failed</span>
          )}
          {stats.denied > 0 && (
            <span className="acp-pill amber">{stats.denied} denied</span>
          )}
          {tools.length > 1 && (
            <span className="acp-tool-run-count mono">
              {stats.completed}/{tools.length}
            </span>
          )}
          {spanLabel && <span className="acp-tool-duration mono">{spanLabel}</span>}
        </span>
      </button>

      {open ? (
        <div className="acp-tool-run-list">
          {tools.map((tool) => (
            <ToolActivityLine
              key={tool.callId}
              tool={tool}
              nowMs={nowMs}
              live={live}
              onOpenFileLine={onOpenFileLine}
              defaultExpanded={Boolean(tool.diff) && tools.length === 1}
            />
          ))}
        </div>
      ) : (
        spotlightTools.length > 0 && (
          <div className="acp-tool-run-list spotlight">
            {spotlightTools.map((tool) => (
              <ToolActivityLine
                key={tool.callId}
                tool={tool}
                nowMs={nowMs}
                live={live}
                onOpenFileLine={onOpenFileLine}
              />
            ))}
          </div>
        )
      )}
    </div>
  )
}
