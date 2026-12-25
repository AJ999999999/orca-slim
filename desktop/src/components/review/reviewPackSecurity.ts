import type {
  LineComment,
  PinnedComment,
  ReviewDecision,
  ReviewHostAction,
  ReviewVerdict,
} from '../../types/workbench'

export const REVIEW_PACK_CSP =
  "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; frame-src 'none'; object-src 'none'"

const EXISTING_CSP_META_RE =
  /<meta\b(?:"[^"]*"|'[^']*'|[^'">])*?\bhttp-equiv\s*=\s*(?:"\s*content-security-policy\s*"|'\s*content-security-policy\s*'|content-security-policy(?=\s|\/?>))(?:"[^"]*"|'[^']*'|[^'">])*?>/gi

const BASE_TAG_RE = /<base\b(?:"[^"]*"|'[^']*'|[^'">])*?>/gi
const HEAD_OPEN_RE = /<head\b(?:"[^"]*"|'[^']*'|[^'">])*?>/i
const DOCTYPE_RE = /<!doctype\b[^>]*>/i

const VALID_DECISIONS = new Set<ReviewDecision>([
  'approve',
  'approve_with_note',
  'request_changes',
  'skip',
  'reject',
])

const VALID_ACTIONS = new Set<ReviewHostAction>(['next', 'prev', 'palette', 'toggle_sidebar'])

const MAX_PINNED_COMMENTS = 100
const MAX_LINE_COMMENTS = 50
const MAX_ID_LEN = 128
const MAX_VIEWPORT_LEN = 64
const MAX_COMMENT_NOTE_LEN = 2048
const MAX_VERDICT_NOTE_LEN = 8192

export function wrapReviewPackHtml(rawHtml: string): string {
  const stripped = rawHtml.replace(EXISTING_CSP_META_RE, '').replace(BASE_TAG_RE, '')
  const cspMeta = `<meta http-equiv="Content-Security-Policy" content="${REVIEW_PACK_CSP}">`

  if (HEAD_OPEN_RE.test(stripped)) {
    return stripped.replace(HEAD_OPEN_RE, (match) => `${match}\n${cspMeta}`)
  }
  if (DOCTYPE_RE.test(stripped)) {
    return stripped.replace(DOCTYPE_RE, (match) => `${match}\n${cspMeta}`)
  }
  return `${cspMeta}\n${stripped}`
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return false
  const proto = Object.getPrototypeOf(value)
  return proto === Object.prototype || proto === null
}

function hasOnlyAllowedKeys(obj: Record<string, unknown>, allowed: readonly string[]): boolean {
  const set = new Set(allowed)
  for (const key of Object.keys(obj)) {
    if (!set.has(key)) return false
  }
  return true
}

function isNormalizedCoord(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 1
}

function validatePinnedComment(raw: unknown): PinnedComment | null {
  if (!isPlainObject(raw)) return null
  if (!hasOnlyAllowedKeys(raw, ['id', 'x', 'y', 'w', 'h', 'viewport', 'note'])) return null

  if (typeof raw.id !== 'string' || raw.id.length === 0 || raw.id.length > MAX_ID_LEN) return null
  if (!isNormalizedCoord(raw.x) || !isNormalizedCoord(raw.y) || !isNormalizedCoord(raw.w) || !isNormalizedCoord(raw.h)) {
    return null
  }
  if (typeof raw.viewport !== 'string' || raw.viewport.length === 0 || raw.viewport.length > MAX_VIEWPORT_LEN) {
    return null
  }
  if (typeof raw.note !== 'string' || raw.note.length > MAX_COMMENT_NOTE_LEN) return null

  return {
    id: raw.id,
    x: raw.x,
    y: raw.y,
    w: raw.w,
    h: raw.h,
    viewport: raw.viewport,
    note: raw.note,
  }
}

function validateLineComment(raw: unknown): LineComment | null {
  if (!isPlainObject(raw)) return null
  if (!hasOnlyAllowedKeys(raw, ['file', 'startLine', 'endLine', 'chapter', 'note'])) return null
  if (
    typeof raw.file !== 'string' ||
    raw.file.trim().length === 0 ||
    raw.file.length > 300 ||
    raw.file.includes('..') ||
    raw.file.includes('\0')
  ) {
    return null
  }
  if (
    typeof raw.startLine !== 'number' ||
    !Number.isInteger(raw.startLine) ||
    raw.startLine < 1 ||
    typeof raw.endLine !== 'number' ||
    !Number.isInteger(raw.endLine) ||
    raw.endLine < raw.startLine
  ) {
    return null
  }
  if (
    raw.chapter !== undefined &&
    (typeof raw.chapter !== 'number' || !Number.isInteger(raw.chapter) || raw.chapter < 1)
  ) {
    return null
  }
  if (
    typeof raw.note !== 'string' ||
    raw.note.trim().length === 0 ||
    raw.note.length > MAX_COMMENT_NOTE_LEN
  ) {
    return null
  }
  const out: LineComment = {
    file: raw.file.trim(),
    startLine: raw.startLine,
    endLine: raw.endLine,
    note: raw.note.trim(),
  }
  if (raw.chapter !== undefined) out.chapter = raw.chapter
  return out
}

export function validateReviewVerdictPayload(raw: unknown): ReviewVerdict | null {
  if (!isPlainObject(raw)) return null
  if (
    !hasOnlyAllowedKeys(raw, [
      'decision',
      'selectedOptionId',
      'note',
      'pinnedComments',
      'lineComments',
      'saveAsGolden',
    ])
  ) {
    return null
  }

  if (typeof raw.decision !== 'string' || !VALID_DECISIONS.has(raw.decision as ReviewDecision)) {
    return null
  }

  if (raw.selectedOptionId !== undefined) {
    if (typeof raw.selectedOptionId !== 'string' || raw.selectedOptionId.length > MAX_ID_LEN) {
      return null
    }
  }

  if (raw.note !== undefined) {
    if (typeof raw.note !== 'string' || raw.note.length > MAX_VERDICT_NOTE_LEN) {
      return null
    }
  }

  if (raw.saveAsGolden !== undefined && typeof raw.saveAsGolden !== 'boolean') {
    return null
  }

  if (!Array.isArray(raw.pinnedComments) || raw.pinnedComments.length > MAX_PINNED_COMMENTS) {
    return null
  }

  const pinnedComments: PinnedComment[] = []
  for (const item of raw.pinnedComments) {
    const validated = validatePinnedComment(item)
    if (!validated) return null
    pinnedComments.push(validated)
  }

  let lineComments: LineComment[] | undefined
  if (raw.lineComments !== undefined) {
    if (!Array.isArray(raw.lineComments) || raw.lineComments.length > MAX_LINE_COMMENTS) {
      return null
    }
    lineComments = []
    for (const item of raw.lineComments) {
      const validated = validateLineComment(item)
      if (!validated) return null
      lineComments.push(validated)
    }
  }

  const out: ReviewVerdict = {
    decision: raw.decision as ReviewDecision,
    pinnedComments,
  }
  if (lineComments && lineComments.length > 0) out.lineComments = lineComments
  if (raw.selectedOptionId !== undefined) out.selectedOptionId = raw.selectedOptionId
  if (raw.note !== undefined) out.note = raw.note
  if (raw.saveAsGolden !== undefined) out.saveAsGolden = raw.saveAsGolden
  return out
}

export type ParsedReviewIframeMessage =
  | { kind: 'verdict'; payload: ReviewVerdict }
  | { kind: 'action'; action: ReviewHostAction }

export function parseReviewIframeMessage(
  data: unknown,
  expectedNonce: string,
): ParsedReviewIframeMessage | null {
  if (!expectedNonce || !isPlainObject(data)) return null
  if (typeof data.nonce !== 'string' || data.nonce !== expectedNonce) return null

  if (data.type === 'orca:review:verdict') {
    if (!hasOnlyAllowedKeys(data, ['type', 'nonce', 'payload'])) return null
    const payload = validateReviewVerdictPayload(data.payload)
    if (!payload) return null
    return { kind: 'verdict', payload }
  }

  if (data.type === 'orca:review:action') {
    if (!hasOnlyAllowedKeys(data, ['type', 'nonce', 'action'])) return null
    if (typeof data.action !== 'string' || !VALID_ACTIONS.has(data.action as ReviewHostAction)) {
      return null
    }
    return { kind: 'action', action: data.action as ReviewHostAction }
  }

  return null
}
