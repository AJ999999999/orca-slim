import type { McpServerConfig } from '../rpc'

export type RightPaneTab = 'diff' | 'vault' | 'review'
export type DiffViewMode = 'unified' | 'side-by-side'
export type DiffScope = 'unstaged' | 'staged' | 'branch'
export type SettingsTab = 'project' | 'mcp' | 'hooks'

export interface WorktreeGitSummary {
  dirtyCount: number
  ahead: number
  behind: number
  branch?: string | null
  timestamp: number
}

export interface McpRuntimeStatus {
  id?: string
  running?: boolean
  pid?: number | null
  config_digest?: string | null
  started_at?: number | null
  last_error?: string | null
  [key: string]: unknown
}

export interface McpServerListItem {
  config: McpServerConfig
  config_digest: string
  source: string
  runtime: McpRuntimeStatus | null
}

export interface ParsedDiffLine {
  type: 'context' | 'add' | 'del' | 'meta'
  content: string
  oldLine: number | null
  newLine: number | null
}

export interface ParsedDiffHunk {
  header: string
  oldStart: number
  oldCount: number
  newStart: number
  newCount: number
  lines: ParsedDiffLine[]
}

export interface ParsedDiffFile {
  oldPath: string
  newPath: string
  displayPath: string
  hunks: ParsedDiffHunk[]
  additions: number
  deletions: number
  isBinary: boolean
}
