import type {
  V2CardArchetype,
  V2CardRecord,
  V2CardStory,
  V2ChangedFileStat,
  V2DecisionChoice,
  V2RiskAxis,
  V2TimeBreakdown,
  V2VerificationRow,
  V2VisualProofItem,
} from '../../types/v2'

export interface CardViewModel {
  archetype: V2CardArchetype
  story: V2CardStory
  riskProfile: V2RiskAxis[]
  verificationRows: V2VerificationRow[]
  visualProof: V2VisualProofItem[]
  choices: V2DecisionChoice[]
  changedFileStats: V2ChangedFileStat[]
  timeBreakdown: V2TimeBreakdown
  doneSummary: string
  rawLog: string
}

function stripXml(input: string): string {
  return input.replace(/<final_answer>[\s\S]*?<\/final_answer>/gi, '').replace(/<\/?final_answer>/gi, '').trim()
}

function isNarration(line: string): boolean {
  const t = line.trim()
  const lower = t.toLowerCase()
  return (
    t.length < 240 &&
    (lower.startsWith("i'll start by") ||
      lower.startsWith('let me ') ||
      lower.startsWith('i found the ') ||
      lower.startsWith('now implementing') ||
      t.startsWith('末将领命') ||
      t.startsWith('先察'))
  )
}

function defaultRiskProfile(card: V2CardRecord, fileStats: V2ChangedFileStat[], checks: V2VerificationRow[]): V2RiskAxis[] {
  const kripke = card.summary.gates.kripke
  const flags = card.summary.gates.danger_flags
  const lines = fileStats.reduce((a, f) => a + f.added + f.removed, 0)
  return [
    {
      id: 'blast_radius',
      label: 'Blast radius',
      rating: fileStats.length >= 6 || lines >= 600 ? 'high' : fileStats.length >= 3 || lines >= 150 ? 'medium' : 'low',
      reason: fileStats.length === 0 ? 'No repository files changed.' : `${fileStats.length} file(s), ${lines} line(s) changed.`,
    },
    {
      id: 'behavior',
      label: 'Behavior',
      rating: flags.length > 0 ? 'high' : 'low',
      reason: flags.length > 0 ? flags.join(', ') : 'No Matzinger danger flags.',
    },
    {
      id: 'undo',
      label: 'Undo',
      rating: 'low',
      reason: fileStats.length === 0 ? 'Nothing to revert.' : 'Reversible with a single git revert.',
    },
    {
      id: 'evidence',
      label: 'Evidence',
      rating: kripke !== 'true' ? 'high' : checks.length === 0 && fileStats.length > 0 ? 'medium' : 'low',
      reason: kripke !== 'true' ? `Gate state: ${kripke}` : `${checks.length} verification check(s) recorded.`,
    },
    {
      id: 'sensitivity',
      label: 'Sensitivity',
      rating: fileStats.some((f) => /auth|hook|gate|secret|token|permission/i.test(f.path)) ? 'high' : 'low',
      reason: 'Derived from changed file paths.',
    },
    {
      id: 'novelty',
      label: 'Novelty',
      rating: lines >= 350 ? 'medium' : 'low',
      reason: lines >= 350 ? 'Substantial change in a single run.' : 'Follows existing patterns.',
    },
    {
      id: 'dependencies',
      label: 'Dependencies',
      rating: fileStats.some((f) => /package\.json|cargo\.toml|pyproject\.toml/i.test(f.path)) ? 'medium' : 'low',
      reason: 'Checks manifest modifications.',
    },
  ]
}

export function resolveCardViewModel(card: V2CardRecord): CardViewModel {
  const cleanedSummary = stripXml(card.assistant_summary ?? '')
  const rawLog = card.raw_log ?? cleanedSummary
  const changedFileStats = card.changed_file_stats ?? []
  const verificationRows = card.verification_rows ?? []
  const visualProof = card.visual_proof ?? []
  const choices = card.choices ?? []
  const timeBreakdown = card.time_breakdown ?? { working_sec: 0, checks_sec: 0, waiting_sec: 0, total_sec: 0 }

  if (card.story) {
    const archetype: V2CardArchetype =
      card.archetype ??
      (choices.length > 0
        ? 'decision'
        : changedFileStats.length > 0 || card.card_type === 'pilot_review'
          ? 'merge'
          : 'note')
    return {
      archetype,
      story: {
        why: card.story.why || card.summary.ten_second_box.done,
        what_changed: card.story.what_changed ?? [],
        not_checked:
          card.story.not_checked?.length > 0
            ? card.story.not_checked
            : card.summary.ten_second_box.unproven.filter((u) => u && u !== 'none'),
        obligations: card.obligations ?? card.story.obligations ?? [],
      },
      riskProfile: card.risk_profile?.length ? card.risk_profile : defaultRiskProfile(card, changedFileStats, verificationRows),
      verificationRows,
      visualProof,
      choices,
      changedFileStats,
      timeBreakdown,
      doneSummary: card.summary.ten_second_box.done,
      rawLog,
    }
  }

  // Fallback for legacy cards stored before daemon-side synthesis existed.
  const lines = cleanedSummary
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l && !isNarration(l))
  const bullets = lines
    .filter((l) => /^[-*•]\s+/.test(l))
    .map((l) => l.replace(/^[-*•]\s+/, '').replace(/\*\*/g, '').replace(/`/g, '').trim())
    .slice(0, 5)
  const doneRaw = card.summary.ten_second_box.done
  const doneClean = isNarration(doneRaw) || doneRaw.includes('<final_answer>')
    ? (bullets[0] || lines[0]?.replace(/\*\*/g, '') || card.title)
    : doneRaw
  const archetype: V2CardArchetype =
    card.card_type === 'guard_ask' || card.card_type === 'pushback'
      ? 'decision'
      : card.card_type === 'pilot_review' || changedFileStats.length > 0 || Boolean(card.diff_preview.trim())
        ? 'merge'
        : 'note'

  return {
    archetype,
    story: {
      why: doneClean,
      what_changed: bullets,
      not_checked: card.summary.ten_second_box.unproven.filter((u) => u && u !== 'none'),
      obligations: card.obligations ?? [],
    },
    riskProfile: card.risk_profile?.length ? card.risk_profile : defaultRiskProfile(card, changedFileStats, verificationRows),
    verificationRows,
    visualProof,
    choices,
    changedFileStats,
    timeBreakdown,
    doneSummary: doneClean,
    rawLog,
  }
}

export function formatDurationCompact(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return '0s'
  if (sec < 60) return `${Math.round(sec)}s`
  const m = Math.floor(sec / 60)
  const s = Math.round(sec % 60)
  return s > 0 ? `${m}m ${s}s` : `${m}m`
}
