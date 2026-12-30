import type { ProjectRecord } from '../rpc'

export interface ProjectAliasEntry {
  project: ProjectRecord
  slug: string
  shortSlug: string
  aliases: string[]
}

export type HelmBotId = 'ea' | 'lead' | 'worker'

export interface HelmBotPersona {
  id: HelmBotId
  label: string
  role: string
  readOnlyDefault: boolean
  description: string
}

export const HELM_BOT_PERSONAS: HelmBotPersona[] = [
  {
    id: 'ea',
    label: '@ea',
    role: 'Executive Assistant',
    readOnlyDefault: true,
    description: 'Read-only hygiene, worktree audits & JIRA triage briefings',
  },
  {
    id: 'lead',
    label: '@lead',
    role: 'Team Lead',
    readOnlyDefault: false,
    description: 'Architecture, decomposition, review & cross-task decisions',
  },
  {
    id: 'worker',
    label: '@worker',
    role: 'Universal Worker',
    readOnlyDefault: false,
    description: 'Isolated worktree implementation, bugfixes & verification',
  },
]

const BOT_MENTION_RE = /(?:^|\s)(@(ea|lead|worker))(?=\s|$)/i

export interface ProjectTargetMatch {
  project: ProjectRecord | null
  cleanedPrompt: string
  matchedToken: string | null
  source: 'slash' | 'at' | 'natural' | 'default' | 'all' | 'none'
  scope: 'project' | 'all'
  readOnlyHint: boolean
  jiraKey: string | null
  isJiraIntake: boolean
  botId: HelmBotId | null
  botToken: string | null
}

const JIRA_KEY_RE = /\b([A-Z][A-Z0-9]{1,9}-\d+)\b/

function normalizeToken(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '')
}

function deriveShortSlug(rawName: string): string {
  const trimmed = rawName.trim()
  const lower = trimmed.toLowerCase()
  const leadWord = lower.match(/^[a-z]+/)
  if (leadWord && leadWord[0].length >= 3) {
    // Only shorten CamelCase when the full name is long enough (e.g. MemoryCastle -> memory, SideJob -> sidejob).
    const camel = trimmed.match(/^[A-Za-z][a-z]+/)
    if (camel && camel[0].length >= 5 && trimmed.length > 8 && !lower.startsWith('local')) {
      return camel[0].toLowerCase()
    }
    return leadWord[0]
  }
  const seg = lower.split(/[-_.\s]+/)[0] ?? lower
  return normalizeToken(seg) || normalizeToken(lower)
}

export function buildProjectAliases(projects: ProjectRecord[]): ProjectAliasEntry[] {
  const base = projects.map((project) => {
    const slug = normalizeToken(project.name) || normalizeToken(project.id)
    const rawShort = deriveShortSlug(project.name)
    const shortSlug = rawShort || slug
    return { project, slug, shortSlug }
  })

  // Count shortSlug collisions so two projects never share the same primary slash command.
  const shortCounts = new Map<string, number>()
  for (const item of base) {
    shortCounts.set(item.shortSlug, (shortCounts.get(item.shortSlug) ?? 0) + 1)
  }

  return base.map(({ project, slug, shortSlug }) => {
    const finalShort = (shortCounts.get(shortSlug) ?? 0) > 1 ? slug : shortSlug
    const aliasSet = new Set<string>()
    aliasSet.add(slug)
    aliasSet.add(finalShort)
    aliasSet.add(project.name.trim().toLowerCase())
    const alnum = slug.replace(/[^a-z0-9]/g, '')
    if (alnum.length >= 3) aliasSet.add(alnum)
    return {
      project,
      slug,
      shortSlug: finalShort,
      aliases: Array.from(aliasSet),
    }
  })
}

function findBestAliasMatch(
  token: string,
  entries: ProjectAliasEntry[],
): ProjectAliasEntry | null {
  const needle = normalizeToken(token)
  if (!needle) return null
  const exact = entries.find((e) => e.aliases.includes(needle))
  if (exact) return exact
  const stripped = needle.replace(/[^a-z0-9]/g, '')
  if (stripped.length >= 3) {
    const exactAlnum = entries.find((e) => e.aliases.some((a) => a.replace(/[^a-z0-9]/g, '') === stripped))
    if (exactAlnum) return exactAlnum
  }
  const prefixMatches = entries.filter(
    (e) =>
      e.shortSlug.startsWith(needle) ||
      e.slug.startsWith(needle) ||
      e.aliases.some((a) => a.startsWith(needle)),
  )
  return prefixMatches.length === 1 ? prefixMatches[0] : null
}

export function getBotMentionCandidates(input: string): HelmBotPersona[] {
  const trimmedStart = input.trimStart()
  if (!trimmedStart.startsWith('@')) return []
  if (/\s/.test(trimmedStart)) return []
  const query = trimmedStart.slice(1).toLowerCase()
  if (!query) return HELM_BOT_PERSONAS
  return HELM_BOT_PERSONAS.filter(
    (b) =>
      b.id.startsWith(query) ||
      b.role.toLowerCase().split(/\s+/).some((w) => w.startsWith(query)),
  )
}

/**
 * Returns slash/at autocomplete candidates while the user is typing a leading
 * `/token` or `@token` (before the first whitespace).
 */
export function getSlashCandidates(
  input: string,
  projects: ProjectRecord[],
): ProjectAliasEntry[] {
  const trimmedStart = input.trimStart()
  if (!trimmedStart.startsWith('/') && !trimmedStart.startsWith('@')) return []
  if (/\s/.test(trimmedStart)) return []
  const query = trimmedStart.slice(1).toLowerCase()
  const entries = buildProjectAliases(projects)
  if (trimmedStart.startsWith('@') && getBotMentionCandidates(input).length > 0 && !query) {
    return entries
  }
  if (!query) return entries
  return entries.filter(
    (e) =>
      e.shortSlug.startsWith(query) ||
      e.slug.startsWith(query) ||
      e.project.name.toLowerCase().includes(query) ||
      e.aliases.some((a) => a.includes(query)),
  )
}

/**
 * Detects target project and optional `@ea`/`@lead`/`@worker` bot persona from
 * leading `/alias`, `@alias`, or natural phrasing ("in orca-slim", "for trademind").
 */
export function detectProjectTarget(
  input: string,
  projects: ProjectRecord[],
  fallbackProject: ProjectRecord | null,
): ProjectTargetMatch {
  let trimmed = input.trim()
  let readOnlyHint = false
  let isJiraIntake = false
  let botId: HelmBotId | null = null
  let botToken: string | null = null

  // Extract explicit `@ea` / `@lead` / `@worker` anywhere as a standalone token.
  const botMatch = BOT_MENTION_RE.exec(trimmed)
  if (botMatch) {
    botToken = botMatch[1]
    botId = botMatch[2].toLowerCase() as HelmBotId
    if (botId === 'ea') {
      readOnlyHint = true
    }
    const before = trimmed.slice(0, botMatch.index).trimEnd()
    const after = trimmed.slice(botMatch.index + botMatch[0].length).trimStart()
    trimmed = [before, after].filter(Boolean).join(' ').trim()
  }

  // 0a. Leading `/jira` support intake preset (implies read-only triage + UntrustedExternal framing).
  const jiraMatch = /^\/jira(?:\s+([\s\S]*))?$/i.exec(trimmed)
  if (jiraMatch) {
    readOnlyHint = true
    isJiraIntake = true
    trimmed = (jiraMatch[1] ?? '').trim()
  }

  // 0b. Leading `/ask` flips read-only briefing mode without skipping project routing.
  const askMatch = /^\/ask(?:\s+([\s\S]*))?$/i.exec(trimmed)
  if (askMatch) {
    readOnlyHint = true
    trimmed = (askMatch[1] ?? '').trim()
  }

  const jiraKey = JIRA_KEY_RE.exec(trimmed)?.[1] ?? null

  // 0c. Leading `/all` selects cross-project scope.
  const allMatch = /^\/all(?:\s+([\s\S]*))?$/i.exec(trimmed)
  if (allMatch) {
    return {
      project: null,
      cleanedPrompt: (allMatch[1] ?? '').trim(),
      matchedToken: '/all',
      source: 'all',
      scope: 'all',
      readOnlyHint,
      jiraKey,
      isJiraIntake,
      botId,
      botToken,
    }
  }

  if (!trimmed || projects.length === 0) {
    return {
      project: fallbackProject,
      cleanedPrompt: trimmed,
      matchedToken: null,
      source: fallbackProject ? 'default' : 'none',
      scope: 'project',
      readOnlyHint,
      jiraKey,
      isJiraIntake,
      botId,
      botToken,
    }
  }

  const entries = buildProjectAliases(projects)

  // 1. Explicit leading `/project` or `@project` command (skip bot persona ids)
  const leadCmd = /^([/@])([a-zA-Z0-9._-]+)(?:\s+([\s\S]*))?$/.exec(trimmed)
  if (leadCmd) {
    const prefix = leadCmd[1]
    const rawTok = leadCmd[2]
    const rest = (leadCmd[3] ?? '').trim()
    const isBotToken =
      prefix === '@' && (rawTok.toLowerCase() === 'ea' || rawTok.toLowerCase() === 'lead' || rawTok.toLowerCase() === 'worker')
    const hit = isBotToken ? null : findBestAliasMatch(rawTok, entries)
    if (hit) {
      return {
        project: hit.project,
        cleanedPrompt: rest,
        matchedToken: `${prefix}${rawTok}`,
        source: prefix === '/' ? 'slash' : 'at',
        scope: 'project',
        readOnlyHint,
        jiraKey: JIRA_KEY_RE.exec(rest)?.[1] ?? jiraKey,
        isJiraIntake,
        botId,
        botToken,
      }
    }
  }

  // 2. Natural-language preposition ("in orca-slim", "for trademind", "on sidejob")
  const prepRe = /(?:^|\s)(?:in|for|on|under)\s+([a-zA-Z0-9._-]{3,})/gi
  let prepMatch: RegExpExecArray | null
  while ((prepMatch = prepRe.exec(trimmed)) !== null) {
    const candidate = prepMatch[1]
    const hit = findBestAliasMatch(candidate, entries)
    if (hit) {
      return {
        project: hit.project,
        cleanedPrompt: trimmed,
        matchedToken: candidate,
        source: 'natural',
        scope: 'project',
        readOnlyHint,
        jiraKey,
        isJiraIntake,
        botId,
        botToken,
      }
    }
  }

  // 3. Direct whole-word mention of a unique project slug/name (skip generic short words)
  const lower = trimmed.toLowerCase()
  for (const e of entries) {
    const needles = Array.from(new Set([e.slug, e.shortSlug])).filter((n) => n.length >= 4)
    for (const needle of needles) {
      const escaped = needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
      const re = new RegExp(`(?:^|[^a-z0-9])${escaped}(?:$|[^a-z0-9])`, 'i')
      if (re.test(lower)) {
        return {
          project: e.project,
          cleanedPrompt: trimmed,
          matchedToken: needle,
          source: 'natural',
          scope: 'project',
          readOnlyHint,
          jiraKey,
          isJiraIntake,
          botId,
          botToken,
        }
      }
    }
  }

  return {
    project: fallbackProject,
    cleanedPrompt: trimmed,
    matchedToken: null,
    source: fallbackProject ? 'default' : 'none',
    scope: 'project',
    readOnlyHint,
    jiraKey,
    isJiraIntake,
    botId,
    botToken,
  }
}
