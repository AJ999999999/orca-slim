import { create } from 'zustand'
import {
  v2BotsList,
  v2BotsSave,
  v2BotsToggle,
  v2CampaignPauseDownstream,
  v2CampaignPauseNode,
  v2CampaignSteer,
  v2CardsAction,
  v2CardsList,
  v2CardsReply,
  v2DashboardGet,
  v2HelmDispatch,
  v2ModelsCatalog,
  v2RunsList,
} from '../rpc'
import { useLayoutStore } from './layoutStore'
import { useSessionStore } from './sessionStore'
import { useWorkspaceStore } from './workspaceStore'
import type {
  V2BotManifest,
  V2CardRecord,
  V2CardSummary,
  V2DagNode,
  V2DetailTab,
  V2Difficulty,
  V2DispatchMode,
  V2LiveModelCatalog,
  V2MailboxFolder,
  V2MorningHealth,
  V2RunRecord,
} from '../types/v2'

let runPollTimer: number | null = null

function ensureDaemonPolling(getState: () => V2State): void {
  if (typeof window === 'undefined' || runPollTimer !== null) return
  runPollTimer = window.setInterval(() => {
    void getState().refreshFromDaemon().then(() => {
      const s = getState()
      const stillActive =
        s.runs.some((r) => r.lifecycle === 'staged') ||
        s.cards.some((c) => c.resolution?.status === 'revising')
      if (!stillActive && runPollTimer !== null) {
        window.clearInterval(runPollTimer)
        runPollTimer = null
      }
    })
  }, 3000)
}

function hasElectronBridge(): boolean {
  return typeof window !== 'undefined' && Boolean((window as unknown as { orca?: unknown }).orca)
}

function mapDaemonRun(raw: Record<string, unknown>): V2RunRecord | null {
  try {
    const id = String(raw.id ?? '')
    if (!id) return null
    const handoff = typeof raw.handoff_json === 'string' ? JSON.parse(raw.handoff_json) : {}
    return {
      id,
      project_id: String(raw.project_id ?? ''),
      project_name: String(handoff?.project_name ?? raw.project_id ?? 'project'),
      worktree_id: typeof handoff?.worktree_id === 'string' ? handoff.worktree_id : null,
      session_id: typeof raw.copilot_session_id === 'string' ? raw.copilot_session_id : (typeof handoff?.session_id === 'string' ? handoff.session_id : null),
      goal: String(handoff?.goal ?? id),
      dispatch_mode: String(raw.mode ?? 'linear'),
      difficulty: String(raw.difficulty ?? 'medium') as V2Difficulty,
      model: String(raw.model ?? 'auto'),
      kripke: String(raw.kripke ?? 'ungrounded') as V2RunRecord['kripke'],
      lifecycle: String(raw.lifecycle ?? 'staged') as V2RunRecord['lifecycle'],
      created_at: String(raw.created_at ?? new Date().toISOString()),
      sealed_at: typeof raw.sealed_at === 'string' ? raw.sealed_at : null,
    }
  } catch {
    return null
  }
}

function mapDaemonCard(raw: Record<string, unknown>): V2CardRecord | null {
  try {
    const id = String(raw.id ?? '')
    if (!id) return null
    const summaryRaw = typeof raw.summary_json === 'string' ? JSON.parse(raw.summary_json) : raw.summary
    const payloadRaw = typeof raw.payload_json === 'string' ? JSON.parse(raw.payload_json) : {}
    const summary = summaryRaw as V2CardSummary
    const createdAt = String(raw.created_at ?? new Date().toISOString())
    return {
      id,
      campaign_id: typeof raw.campaign_id === 'string' ? raw.campaign_id : null,
      project_id: String(raw.project_id ?? 'default'),
      project_name: typeof payloadRaw?.project_name === 'string' ? payloadRaw.project_name : undefined,
      run_id: typeof raw.run_id === 'string' ? raw.run_id : null,
      session_id: typeof payloadRaw?.session_id === 'string' ? payloadRaw.session_id : null,
      worktree_id: typeof payloadRaw?.worktree_id === 'string' ? payloadRaw.worktree_id : null,
      worktree_path: typeof payloadRaw?.worktree_path === 'string' ? payloadRaw.worktree_path : null,
      isolated_worktree: Boolean(payloadRaw?.isolated_worktree),
      task_branch: typeof payloadRaw?.task_branch === 'string' ? payloadRaw.task_branch : null,
      base_branch: typeof payloadRaw?.base_branch === 'string' ? payloadRaw.base_branch : null,
      resolution:
        payloadRaw?.resolution && typeof payloadRaw.resolution === 'object'
          ? (payloadRaw.resolution as V2CardRecord['resolution'])
          : null,
      checked_obligations: Array.isArray(payloadRaw?.checked_obligations)
        ? payloadRaw.checked_obligations.filter((x: unknown): x is number => typeof x === 'number')
        : [],
      mailbox_folder: (String(raw.mailbox_folder ?? 'inbox') as V2CardRecord['mailbox_folder']),
      card_type: String(raw.card_type ?? 'review_verdict') as V2CardRecord['card_type'],
      severity: String(raw.severity ?? 'gray') as V2CardRecord['severity'],
      title: String(raw.title ?? summary?.header?.title ?? id),
      summary,
      diff_preview: typeof payloadRaw?.diff_preview === 'string' ? payloadRaw.diff_preview : '',
      assistant_summary: typeof payloadRaw?.assistant_summary === 'string' ? payloadRaw.assistant_summary : undefined,
      raw_log: typeof payloadRaw?.raw_log === 'string' ? payloadRaw.raw_log : undefined,
      changed_files: Array.isArray(payloadRaw?.changed_files) ? payloadRaw.changed_files : undefined,
      changed_file_stats: Array.isArray(payloadRaw?.changed_file_stats) ? payloadRaw.changed_file_stats : undefined,
      archetype:
        payloadRaw?.archetype === 'merge' || payloadRaw?.archetype === 'decision' || payloadRaw?.archetype === 'note'
          ? payloadRaw.archetype
          : undefined,
      story: payloadRaw?.story && typeof payloadRaw.story === 'object' ? payloadRaw.story : undefined,
      risk_profile: Array.isArray(payloadRaw?.risk_profile) ? payloadRaw.risk_profile : undefined,
      verification_rows: Array.isArray(payloadRaw?.verification_rows) ? payloadRaw.verification_rows : undefined,
      visual_proof: Array.isArray(payloadRaw?.visual_proof) ? payloadRaw.visual_proof : undefined,
      choices: Array.isArray(payloadRaw?.choices) ? payloadRaw.choices : undefined,
      obligations: Array.isArray(payloadRaw?.obligations) ? payloadRaw.obligations : undefined,
      time_breakdown:
        payloadRaw?.time_breakdown && typeof payloadRaw.time_breakdown === 'object'
          ? payloadRaw.time_breakdown
          : undefined,
      living_handoff: makeHandoff(`ws:${id}`, String(raw.title ?? id), [], [], [], 'Inspect', 1),
      replies: Array.isArray(payloadRaw?.replies) ? payloadRaw.replies : [],
      is_read: Boolean(raw.is_read),
      is_flagged: Boolean(raw.is_flagged),
      remind_at: typeof raw.remind_at === 'string' ? raw.remind_at : null,
      status: String(raw.status ?? 'inbox') as V2CardRecord['status'],
      created_at: createdAt,
      updated_at: String(raw.updated_at ?? createdAt),
    }
  } catch {
    return null
  }
}

function makeHandoff(ws: string, goal: string, done: string[], prog: string[], blockers: string[], next: string, ver = 2) {
  return {
    version: ver,
    workstream_id: ws,
    goal,
    completed: done,
    in_progress: prog,
    blockers,
    open_questions: [],
    next_step: next,
  }
}

// Seeded dev/fixture data (never real user data) so standalone browser preview & visual-check render cleanly.
const SEED_CARDS: V2CardRecord[] = [
  {
    id: 'card-pilot-login',
    campaign_id: 'camp-blazor',
    project_id: 'portal-web',
    run_id: 'run-p1',
    mailbox_folder: 'inbox',
    card_type: 'pilot_review',
    severity: 'blue',
    title: 'Pilot #1 — Login.vue migrated to Blazor component',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'pilot_review',
      severity: 'blue',
      header: {
        title: 'Pilot #1 — Login.vue migrated to Blazor component',
        breadcrumb: 'Campaign: Blazor > Portal > Run #1 (Sonnet)',
        executor_model: 'claude-sonnet-4.5',
        reviewer_model: 'auto-orthogonal',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Migrated Login.vue to Login.razor with state parity & SSO redirect intact.',
        proof: 'dotnet test 14/14 green [fails-on-base ok] · Orthogonal Review: HOLDS',
        unproven: ['none'],
        silent_decisions: ['Kept legacy cookie path /auth/callback for rolling deploys'],
      },
      gates: {
        kripke: 'true',
        danger_flags: [],
        unchecked_paths: [],
        can_quick_approve: true,
      },
      compressed_milestones: [
        { phase: 'explore', label: 'Explored 38 read calls across 12 files', raw_tool_count: 38, status: 'ok' },
        { phase: 'edit', label: 'Edited 3 files (+142 / -38)', raw_tool_count: 3, status: 'ok' },
        { phase: 'verify', label: 'dotnet test 14/14 green [fails-on-base ok]', raw_tool_count: 2, status: 'ok' },
        { phase: 'stage', label: 'Cross-family review (gpt-5-codex): HOLDS', raw_tool_count: 1, status: 'ok' },
      ],
      attachments: {
        review_html_path: null,
        diff_ref: 'main...orca/pilot-login',
        tournament_gems: [],
        second_opinion: {
          reviewer_model: 'auto-orthogonal',
          reviewer_family: 'orthogonal',
          verdict: 'holds',
          note: 'Redirect URI validation and error boundaries match base behavior.',
          requested_at: '2026-12-27T10:20:00Z',
        },
      },
      actions: ['approve', 'approve_as_precedent', 'reject', 'ask_second_model', 'remind_later'],
    },
    diff_preview: `--- a/src/pages/Login.vue\n+++ b/src/pages/Login.razor\n@@ -1,6 +1,8 @@\n+@page "/login"\n+@inject AuthService Auth\n <div class="login-card">\n-  <button @click="signIn">Sign in</button>\n+  <button @onclick="SignInAsync">Sign in</button>\n </div>`,
    isolated_worktree: true,
    task_branch: 'helm/run-p1',
    base_branch: 'main',
    checked_obligations: [],
    archetype: 'merge',
    changed_file_stats: [
      { path: 'src/pages/Login.razor', added: 118, removed: 30 },
      { path: 'src/services/AuthService.cs', added: 24, removed: 8 },
    ],
    story: {
      why: 'Migrates the legacy Vue login screen to Blazor with session cookie and SSO redirect parity intact.',
      what_changed: [
        'Converted Login.vue template and click handlers to Login.razor with injected AuthService',
        'Preserved legacy /auth/callback cookie path for zero-downtime rolling deploys',
        'Verified 14/14 LoginTests pass with fails-on-base red confirmed',
      ],
      not_checked: ['Multi-tab SSO timeout edge case', '100k-row PROD load test'],
      obligations: ['Confirm SSO callback URL allowlist in UAT before merging batch #2–#10'],
    },
    verification_rows: [
      {
        command: 'dotnet test --filter LoginTests',
        label: '.NET Tests',
        passed: true,
        summary: '14/14 passed (fails-on-base red verified)',
        output_excerpt: 'Passed! - Failed: 0, Passed: 14, Skipped: 0, Total: 14, Duration: 1.8 s',
      },
      {
        command: 'npm --prefix portal-web run build',
        label: 'Frontend Build',
        passed: true,
        summary: 'built in 4.2s',
        output_excerpt: 'vite build complete: 0 warnings, 0 errors.',
      },
    ],
    risk_profile: [
      { id: 'blast_radius', label: 'Blast radius', rating: 'low', reason: 'Scoped to 2 files (180 lines changed).' },
      { id: 'behavior', label: 'Behavior', rating: 'medium', reason: 'Updates login redirect handler.' },
      { id: 'undo', label: 'Undo', rating: 'low', reason: 'Cleanly reversible with a single git revert.' },
      { id: 'evidence', label: 'Evidence', rating: 'low', reason: '2 checks passed with fails-on-base red verified.' },
      { id: 'sensitivity', label: 'Sensitivity', rating: 'high', reason: 'Touches auth/login flow and session cookies.' },
      { id: 'novelty', label: 'Novelty', rating: 'low', reason: 'Pilot #1 pattern matching Blazor template guidelines.' },
      { id: 'dependencies', label: 'Dependencies', rating: 'low', reason: 'No new external dependencies introduced.' },
    ],
    time_breakdown: { working_sec: 32, checks_sec: 14, waiting_sec: 2, total_sec: 48 },
    living_handoff: makeHandoff(
      'ws:camp-blazor:p1',
      'Migrate 10 legacy Vue pages to Blazor starting with Pilot #1',
      ['Mapped auth callback contract', 'Migrated Login.razor', 'Verified 14/14 unit tests'],
      ['Awaiting precedent approval [P]'],
      [],
      'Approve precedent to auto-run pages #2-#10',
      4,
    ),
    replies: [],
    is_read: false,
    is_flagged: true,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T10:15:00Z',
    updated_at: '2026-12-27T10:20:00Z',
  },
  {
    id: 'card-ungrounded-guard',
    campaign_id: 'camp-blazor',
    project_id: 'portal-web',
    run_id: 'run-w2',
    mailbox_folder: 'inbox',
    card_type: 'guard_ask',
    severity: 'red',
    title: 'Guard Lock — Assertion count dropped in AuthMiddleware test',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'guard_ask',
      severity: 'red',
      header: {
        title: 'Guard Lock — Assertion count dropped in AuthMiddleware test',
        breadcrumb: 'Campaign: Blazor > API > Run #W2',
        executor_model: 'claude-sonnet-4.5',
        reviewer_model: 'gpt-5-codex',
        difficulty: 'difficult',
      },
      ten_second_box: {
        done: 'Blocked before merge by Matzinger differential detector.',
        proof: '1 assertion removed in tests/auth_middleware.spec.ts; [A] physically locked.',
        unproven: ['SSO timeout boundary untested', 'Missing negative claim assertion'],
        silent_decisions: ['Paused W5 downstream node to prevent wasted credits'],
      },
      gates: {
        kripke: 'ungrounded',
        danger_flags: ['assertion_count_dropped: -1'],
        unchecked_paths: ['src/middleware/auth.ts'],
        can_quick_approve: false,
      },
      compressed_milestones: [
        { phase: 'explore', label: 'Explored 64 read calls across 19 files', raw_tool_count: 64, status: 'ok' },
        { phase: 'edit', label: 'Edited 2 files (+45 / -22)', raw_tool_count: 2, status: 'ok' },
        { phase: 'guard', label: 'Guard [matzinger]: assertion_count_dropped: -1', raw_tool_count: 1, status: 'blocked' },
      ],
      attachments: {
        review_html_path: null,
        diff_ref: 'main...orca/w2-auth',
        tournament_gems: [],
        second_opinion: null,
      },
      actions: ['reject', 'ask_second_model', 'remind_later'],
    },
    diff_preview: `--- a/tests/auth_middleware.spec.ts\n+++ b/tests/auth_middleware.spec.ts\n@@ -12,4 +12,3 @@\n-  expect(res.headers['x-sso-state']).toBe('valid')\n   expect(res.status).toBe(200)`,
    living_handoff: makeHandoff(
      'ws:camp-blazor:w2',
      'Upgrade AuthMiddleware token refresh',
      ['Refactored refresh path'],
      ['Blocked by Matzinger gate'],
      ['Assertion removed without waiver'],
      'Restore assertion or press [2] for cross-family review',
      2,
    ),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T10:12:00Z',
    updated_at: '2026-12-27T10:12:00Z',
  },
  {
    id: 'card-tournament-1',
    campaign_id: null,
    project_id: 'orca-slim',
    run_id: 'run-t1',
    mailbox_folder: 'inbox',
    card_type: 'tournament',
    severity: 'purple',
    title: '3-Way Tournament — Streaming JSONL parser winner ready',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'tournament',
      severity: 'purple',
      header: {
        title: '3-Way Tournament — Streaming JSONL parser winner ready',
        breadcrumb: 'orca-slim > Tournament > grp-jsonl',
        executor_model: 'claude-sonnet-4.5',
        reviewer_model: 'gpt-5-codex',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Picked claude-sonnet-4.5 over GPT-5 Codex and Gemini 2.5 Pro.',
        proof: '4 assets harvested before discarding 2 loser worktrees (2 dead_ends pinned).',
        unproven: ['none'],
        silent_decisions: ['Taste: smallest zero-copy diff'],
      },
      gates: {
        kripke: 'true',
        danger_flags: [],
        unchecked_paths: [],
        can_quick_approve: true,
      },
      compressed_milestones: [
        { phase: 'explore', label: 'Explored 112 read calls across 3 candidates', raw_tool_count: 112, status: 'ok' },
        { phase: 'stage', label: 'Harvested taste tag, 2 dead_ends & 1 gem', raw_tool_count: 4, status: 'ok' },
      ],
      attachments: {
        review_html_path: null,
        diff_ref: 'main...orca/t-jsonl',
        tournament_gems: ['[gpt-5-codex] Strip leading UTF-8 BOM on PowerShell-exported JSONL files.'],
        second_opinion: null,
      },
      actions: ['approve', 'reject', 'ask_second_model', 'remind_later'],
    },
    diff_preview: `--- a/src/parser.rs\n+++ b/src/parser.rs\n@@ -4,3 +4,4 @@\n+  let line = line.trim_start_matches('\\u{feff}');`,
    living_handoff: makeHandoff(
      'ws:tourn:jsonl',
      'Compare 3 models on streaming JSONL recovery',
      ['Ran 3 isolated worktrees', 'Harvested 4 assets', 'Cleaned loser worktrees'],
      ['Waiting human sign-off'],
      [],
      'Approve winner merge',
      3,
    ),
    replies: [],
    is_read: true,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T09:50:00Z',
    updated_at: '2026-12-27T09:55:00Z',
  },
  {
    id: 'card-auto-billing',
    campaign_id: 'camp-blazor',
    project_id: 'portal-web',
    run_id: 'run-p2',
    mailbox_folder: 'auto_approved',
    card_type: 'auto_approved_audit',
    severity: 'green',
    title: 'Auto-Approved — Billing.razor matched Pilot #1 precedent',
    summary: {
      mailbox_folder: 'auto_approved',
      card_type: 'auto_approved_audit',
      severity: 'green',
      header: {
        title: 'Auto-Approved — Billing.razor matched Pilot #1 precedent',
        breadcrumb: 'Campaign: Blazor > Billing > Auto-Approved',
        executor_model: 'claude-sonnet-4.5',
        reviewer_model: '0x-grader',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'All 4 precedent conditions passed; merged silently into feat/blazor.',
        proof: 'paths ok · Kripke=true · 0 guard violations · 0x structural match',
        unproven: ['none'],
        silent_decisions: ['Precedent prec-blazor-01 (expires in 12d)'],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [
        { phase: 'edit', label: 'Edited 2 files (+98 / -44)', raw_tool_count: 2, status: 'ok' },
        { phase: 'verify', label: 'dotnet test 11/11 green', raw_tool_count: 1, status: 'ok' },
      ],
      attachments: { review_html_path: null, diff_ref: 'main...orca/billing', tournament_gems: [], second_opinion: null },
      actions: ['reject'],
    },
    diff_preview: `--- a/src/pages/Billing.vue\n+++ b/src/pages/Billing.razor`,
    isolated_worktree: true,
    task_branch: 'helm/run-p2',
    base_branch: 'feat/blazor',
    resolution: {
      status: 'merged',
      action: 'approve',
      at: '2026-12-27T09:10:00Z',
      task_branch: 'helm/run-p2',
      target_branch: 'feat/blazor',
      commit_sha: 'a4c91f2',
      files_merged: ['src/pages/Billing.razor'],
      worktree_cleaned: true,
      summary: 'Merged helm/run-p2 into feat/blazor @ a4c91f2 (1 file(s)); worktree cleaned.',
    },
    living_handoff: makeHandoff('ws:billing', 'Auto-run Billing page', ['Passed all 4 precedent checks'], [], [], 'Done', 2),
    replies: [],
    is_read: true,
    is_flagged: false,
    remind_at: null,
    status: 'approved',
    created_at: '2026-12-27T09:10:00Z',
    updated_at: '2026-12-27T09:10:00Z',
  },
  {
    id: 'card-ea-sleep',
    campaign_id: null,
    project_id: 'orca-slim',
    run_id: null,
    mailbox_folder: 'ea_maintenance',
    card_type: 'sleep_proposal',
    severity: 'gray',
    title: 'Sleep Proposal — Add pipe reconnect jitter lesson (3x seen)',
    summary: {
      mailbox_folder: 'ea_maintenance',
      card_type: 'sleep_proposal',
      severity: 'gray',
      header: {
        title: 'Sleep Proposal — Add pipe reconnect jitter lesson (3x seen)',
        breadcrumb: 'EA Maintenance > Sleep Proposal > pipe_jitter',
        executor_model: '0x-included',
        reviewer_model: null,
        difficulty: 'easy',
      },
      ten_second_box: {
        done: 'Clustered 3 grader_miss signals into a native lessons.md candidate.',
        proof: 'Proposal only — lessons.md untouched until you press [A].',
        unproven: ['none'],
        silent_decisions: ['Will append to C:\\WorkSpace\\wiki\\ledger\\lessons.md'],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [
        { phase: 'stage', label: 'Applied Ebbinghaus decay (0.85x) to 14 unpinned notes', raw_tool_count: 14, status: 'ok' },
      ],
      attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
      actions: ['approve', 'reject', 'remind_later'],
    },
    diff_preview: `+ - [collab] Always add jitter on Windows Named Pipe reconnect (seen: 3; last: 2026-12-27; repos: orca-slim)`,
    living_handoff: makeHandoff('ws:sleep', '11 PM Sleep synthesis', ['Clustered recurring friction'], ['Pending human [A]'], [], 'Approve to write lessons.md', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: '2026-12-28T09:00:00Z',
    status: 'inbox',
    created_at: '2026-12-27T07:00:00Z',
    updated_at: '2026-12-27T07:00:00Z',
  },
  {
    id: 'card-zpd-today',
    campaign_id: null,
    project_id: 'orca-slim',
    run_id: null,
    mailbox_folder: 'zpd_digest',
    card_type: 'zpd_digest',
    severity: 'gray',
    title: 'ZPD Daily Digest — 5 recurring verification blind spots',
    summary: {
      mailbox_folder: 'zpd_digest',
      card_type: 'zpd_digest',
      severity: 'gray',
      header: {
        title: 'ZPD Daily Digest — 5 recurring verification blind spots',
        breadcrumb: 'ZPD Digest > Daily Synthesis',
        executor_model: 'claude-sonnet-4.5',
        reviewer_model: null,
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Read-only synthesis across 30 days of friction & grader_miss notes.',
        proof: 'friction: 3, grader_miss: 1, dead_end: 1',
        unproven: ['Read-only digest; no repo changes'],
        silent_decisions: [],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [],
      attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
      actions: ['approve', 'remind_later'],
    },
    diff_preview: '',
    archetype: 'decision',
    story: {
      why: 'Multiple recurring friction signals suggest updating verification defaults before running the next campaign.',
      what_changed: [
        'Observed 3 friction notes on missing negative assertions',
        'Observed 1 grader_miss on silent fallback code',
      ],
      not_checked: ['Read-only synthesis; no repo changes'],
      obligations: [],
    },
    choices: [
      {
        id: 'opt-1',
        label: 'Strict verification preset',
        summary: 'Require fails-on-base check on all medium/difficult runs automatically.',
        gets: 'Catches weak tests before cards reach your inbox.',
        gives_up: 'Adds ~15s per worker run.',
        recommended: true,
        is_default: true,
      },
      {
        id: 'opt-2',
        label: 'Keep current defaults',
        summary: 'Keep current verification checks only on difficult/auth runs.',
        gets: 'Fastest iteration speed on small UI edits.',
        gives_up: 'Higher risk of ungrounded cards on medium tasks.',
        recommended: false,
        is_default: false,
      },
    ],
    living_handoff: makeHandoff('ws:zpd', 'Daily ZPD digest', ['Scanned read-only notes'], [], [], 'Review insight', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T07:30:00Z',
    updated_at: '2026-12-27T07:30:00Z',
  },
]

const SEED_DAG: V2DagNode[] = [
  {
    id: 'W1',
    label: 'Plan & Schema',
    depends_on: [],
    est_minutes: 8,
    model: 'claude-sonnet-4.5',
    role: 'planner',
    is_critical_path: true,
    status: 'sealed',
    kripke: 'true',
    latest_milestone: 'Schema generated',
    handoff: makeHandoff('ws:w1', 'Plan migration graph and DTO schema', ['Generated Blazor route map', 'Validated auth schema'], [], [], 'Unlocked W2, W3, W6', 2),
    milestones: [
      { phase: 'explore', label: '22 files searched across portal-web', raw_tool_count: 22, status: 'ok' },
      { phase: 'verify', label: 'Schema validation passed', raw_tool_count: 1, status: 'ok' },
    ],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'W2',
    label: 'Auth Middlewares',
    depends_on: ['W1'],
    est_minutes: 10,
    model: 'claude-haiku-4.5',
    role: 'worker',
    is_critical_path: false,
    status: 'sealed',
    kripke: 'true',
    latest_milestone: '12/12 passed',
    handoff: makeHandoff('ws:w2', 'Migrate Auth middlewares', ['Ported cookie handler', '12/12 tests green'], [], [], 'Unlocked R1', 2),
    milestones: [{ phase: 'verify', label: 'dotnet test 12/12 passed', raw_tool_count: 2, status: 'ok' }],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'W3',
    label: 'Shared DTO Contracts',
    depends_on: ['W1'],
    est_minutes: 12,
    model: 'claude-sonnet-4.5',
    role: 'worker',
    is_critical_path: true,
    status: 'sealed',
    kripke: 'true',
    latest_milestone: 'fails-on-base verified',
    handoff: makeHandoff('ws:w3', 'Shared DTO contract layer', ['Migrated LoginRequest/SessionDto', 'fails-on-base red confirmed'], [], [], 'Unlocked R2', 2),
    milestones: [{ phase: 'verify', label: 'fails-on-base verified', raw_tool_count: 1, status: 'ok' }],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'W6',
    label: 'API Endpoints',
    depends_on: ['W1'],
    est_minutes: 9,
    model: 'claude-haiku-4.5',
    role: 'worker',
    is_critical_path: false,
    status: 'sealed',
    kripke: 'true',
    latest_milestone: '6/6 passed',
    handoff: makeHandoff('ws:w6', 'Align API endpoints with Blazor client', ['Mapped 6 endpoints', '6/6 integration tests passed'], [], [], 'Unlocked W7', 1),
    milestones: [{ phase: 'verify', label: '6/6 endpoint tests passed', raw_tool_count: 6, status: 'ok' }],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'R1',
    label: 'Cross-Family Review',
    depends_on: ['W2'],
    est_minutes: 4,
    model: 'gpt-5-codex',
    role: 'critic',
    is_critical_path: false,
    status: 'sealed',
    kripke: 'true',
    latest_milestone: 'STATUS: APPROVED',
    handoff: makeHandoff('ws:r1', 'Zero-history cross-family audit for W2', ['No correlated blind spots found'], [], [], 'Unlocked W4', 1),
    milestones: [{ phase: 'review', label: 'GPT cross-family audit approved', raw_tool_count: 1, status: 'ok' }],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'R2',
    label: 'Cross-Family Review',
    depends_on: ['W3'],
    est_minutes: 5,
    model: 'gpt-5-codex',
    role: 'critic',
    is_critical_path: true,
    status: 'sealed',
    kripke: 'true',
    latest_milestone: 'STATUS: APPROVED',
    handoff: makeHandoff('ws:r2', 'Zero-history cross-family audit for W3', ['DTO contracts match base behavior'], [], [], 'Unlocked W5', 1),
    milestones: [{ phase: 'review', label: 'GPT cross-family audit approved', raw_tool_count: 1, status: 'ok' }],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'W4',
    label: 'Repository & DB',
    depends_on: ['R1'],
    est_minutes: 11,
    model: 'claude-sonnet-4.5',
    role: 'worker',
    is_critical_path: false,
    status: 'running',
    kripke: 'true',
    latest_milestone: 'Edit: AuthService.cs (+142, -38)',
    handoff: makeHandoff('ws:w4', 'Repository layer adaptation', ['Read repository contracts'], ['Updating AuthService.cs'], [], 'Run repository tests', 2),
    milestones: [{ phase: 'edit', label: 'AuthService.cs (+142, -38)', raw_tool_count: 4, status: 'ok' }],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'W5',
    label: 'Blazor Login & UI',
    depends_on: ['R2'],
    est_minutes: 13,
    model: 'claude-sonnet-4.5',
    role: 'worker',
    is_critical_path: true,
    status: 'running',
    kripke: 'true',
    latest_milestone: 'dotnet test: 14/14 passed',
    handoff: makeHandoff(
      'ws:w5',
      'Migrate Vue login component to Blazor with session state parity',
      ['Vue login component migrated to Blazor', 'Session state verified', 'dotnet test --filter LoginTests → 14 passed (fails-on-base red verified)'],
      ['Cross-family review in progress'],
      [],
      'Await critic sign-off to unlock W8',
      3,
    ),
    milestones: [
      { phase: 'explore', label: '38 files searched, 12 files viewed (122 tool calls collapsed)', raw_tool_count: 122, status: 'ok' },
      { phase: 'edit', label: 'AuthService.cs, Login.razor (+142, -38 lines)', raw_tool_count: 3, status: 'ok' },
      { phase: 'verify', label: 'dotnet test → 14/14 PASSED', raw_tool_count: 2, status: 'ok' },
      { phase: 'review', label: 'Cross-family review in progress…', raw_tool_count: 1, status: 'running' },
    ],
    danger_flags: [],
    steering_notes: [],
  },
  {
    id: 'W7',
    label: 'Front-End Routing',
    depends_on: ['W6'],
    est_minutes: 8,
    model: 'gpt-5-codex',
    role: 'worker',
    is_critical_path: false,
    status: 'blocked',
    kripke: 'ungrounded',
    latest_milestone: 'UNGROUNDED: 2 untested files',
    handoff: makeHandoff('ws:w7', 'Update Blazor fallback routing', ['Updated RouteMap.cs'], [], ['2 modified files lack test coverage'], 'Add route tests before unblocking', 2),
    milestones: [{ phase: 'guard', label: 'Matzinger: 2 untested files', raw_tool_count: 1, status: 'blocked' }],
    danger_flags: ['untested_files: 2'],
    steering_notes: [],
  },
  {
    id: 'W8',
    label: 'Integration & E2E',
    depends_on: ['W4', 'W5', 'W7'],
    est_minutes: 7,
    model: 'claude-opus-4.5',
    role: 'eval',
    is_critical_path: true,
    status: 'pending',
    kripke: 'ungrounded',
    latest_milestone: 'Waiting for W4, W5, W7',
    handoff: makeHandoff('ws:w8', 'Integration and E2E validation suite', [], [], ['Waiting on W4, W5, W7'], 'Run golden E2E suite', 1),
    milestones: [],
    danger_flags: [],
    steering_notes: [],
  },
]

const SEED_BOTS: V2BotManifest[] = [
  {
    id: 'lead',
    name: 'Team Lead (Helm)',
    icon: 'compass',
    color: 'blue',
    enabled: true,
    trigger: 'chat',
    mailbox_folder: 'inbox',
    default_difficulty: 'medium',
    model_override: null,
    permission: 'worktree-write',
    allowed_skills: ['frontend-design-system', 'investigate'],
    allowed_mcps: ['orca-work', 'orca-memory'],
    soul_md: '# Team Lead (Helm)\nSingle front door for planning, DAG scheduling, and cross-family review.\n',
    memory_md: '# Memory\nScope: `bot:lead`.\n',
  },
  {
    id: 'ea',
    name: 'EA (Ops Steward)',
    icon: 'wrench',
    color: 'gray',
    enabled: true,
    trigger: 'cron+event',
    mailbox_folder: 'ea_maintenance',
    default_difficulty: 'easy',
    model_override: '0x-included',
    permission: 'proposal-only',
    allowed_skills: [],
    allowed_mcps: ['orca-memory'],
    soul_md: '# EA\nStateless 0x Living Handoff clerk, worktree hygiene, and Sleep proposal steward.\n',
    memory_md: '# Memory\nScope: `bot:ea`.\n',
  },
  {
    id: 'support',
    name: 'Support Bot',
    icon: 'life-buoy',
    color: 'yellow',
    enabled: false,
    trigger: 'manual_toggle',
    mailbox_folder: 'support_queue',
    default_difficulty: 'medium',
    model_override: null,
    permission: 'read-only',
    allowed_skills: ['investigate'],
    allowed_mcps: ['jira', 'confluence'],
    soul_md: '# Support Bot\nRead-only on-call triage active only during 5-week support rotation.\n',
    memory_md: '# Memory\nScope: `bot:support`.\n',
  },
  {
    id: 'zpd_digest',
    name: 'ZPD Daily Digest',
    icon: 'sparkles',
    color: 'gray',
    enabled: true,
    trigger: 'cron:07:30',
    mailbox_folder: 'zpd_digest',
    default_difficulty: 'medium',
    model_override: null,
    permission: 'read-only',
    allowed_skills: [],
    allowed_mcps: ['orca-memory'],
    soul_md: '# ZPD Daily Digest\nRead-only daily scan of recurring friction and grader_miss signals.\n',
    memory_md: '# Memory\nScope: `bot:zpd_digest`.\n',
  },
]

interface V2State {
  cards: V2CardRecord[]
  runs: V2RunRecord[]
  dagNodes: V2DagNode[]
  bots: V2BotManifest[]
  health: V2MorningHealth
  modelCatalog: V2LiveModelCatalog | null
  modelsLoading: boolean
  dispatching: boolean
  dispatchError: string | null
  actionPendingByCard: Record<string, boolean>
  selectedFolder: V2MailboxFolder
  selectedCampaignId: string | null
  selectedProjectId: string | null
  mailboxSubView: 'cards' | 'dag'
  selectedCardId: string | null
  selectedDagNodeId: string | null
  detailTab: V2DetailTab
  searchQuery: string
  dispatchMode: V2DispatchMode
  dispatchDifficulty: V2Difficulty
  dispatchProject: string
  selectedBotId: string

  setSelectedFolder: (folder: V2MailboxFolder) => void
  setSelectedCampaign: (campaignId: string | null, subView?: 'cards' | 'dag') => void
  setSelectedProject: (projectId: string | null) => void
  setMailboxSubView: (subView: 'cards' | 'dag') => void
  selectCard: (id: string | null) => void
  selectDagNode: (id: string | null) => void
  setDetailTab: (tab: V2DetailTab) => void
  setSearchQuery: (q: string) => void
  setDispatchMode: (m: V2DispatchMode) => void
  setDispatchDifficulty: (d: V2Difficulty) => void
  setDispatchProject: (p: string) => void
  setSelectedBotId: (id: string) => void

  dispatchHelm: (
    prompt: string,
    opts?: {
      projectId?: string | null
      projectName?: string
      worktreeId?: string | null
      images?: Array<{ data: string; mime_type: string }>
    },
  ) => Promise<V2RunRecord | V2CardRecord | null>
  openSessionInLiveChat: (projectId: string | null, worktreeId: string | null, sessionId: string | null) => Promise<void>
  clearDispatchError: () => void
  performCardAction: (
    id: string,
    action:
      | 'approve'
      | 'approve_as_precedent'
      | 'reject'
      | 'archive'
      | 'flag'
      | 'remind_later'
      | 'ask_second_model'
      | 'revert'
      | 'reopen'
      | 'toggle_obligation'
      | 'run_obligation',
    opts?: {
      remindAt?: string
      choiceId?: string
      choiceText?: string
      index?: number
      indices?: number[]
    },
  ) => Promise<boolean>
  replyToCard: (id: string, text: string) => void
  pauseDagNode: (id: string) => void
  pauseDagDownstream: (id: string) => void
  pauseCampaign: () => void
  resumeCampaign: () => void
  steerDagNode: (id: string, instruction: string) => void
  toggleBot: (id: string, enabled: boolean) => void
  saveBot: (bot: V2BotManifest) => void
  refreshModelCatalog: (force?: boolean) => Promise<void>
  refreshFromDaemon: () => Promise<void>
}

function isApproveBlocked(card: V2CardRecord): boolean {
  return (
    card.summary.gates.kripke === 'ungrounded' ||
    card.summary.gates.danger_flags.length > 0 ||
    !card.summary.gates.can_quick_approve
  )
}

function isPreviewDagMode(): boolean {
  if (hasElectronBridge()) return false
  if (typeof window === 'undefined') return false
  return new URLSearchParams(window.location.search).get('v2view') === 'dag'
}

export const useV2Store = create<V2State>((set, get) => ({
  cards: hasElectronBridge() ? [] : SEED_CARDS,
  runs: [],
  dagNodes: hasElectronBridge() ? [] : SEED_DAG,
  bots: SEED_BOTS,
  health: {
    daemon_ok: true,
    expired_waivers: 0,
    sleep_pending: hasElectronBridge() ? 0 : 1,
    orphan_worktrees: 0,
  },
  modelCatalog: null,
  modelsLoading: false,
  dispatching: false,
  dispatchError: null,
  actionPendingByCard: {},
  selectedFolder: 'inbox',
  selectedCampaignId: isPreviewDagMode() ? 'camp-blazor' : null,
  selectedProjectId: null,
  mailboxSubView: isPreviewDagMode() ? 'dag' : 'cards',
  selectedCardId: hasElectronBridge() ? null : SEED_CARDS[0].id,
  selectedDagNodeId: hasElectronBridge() ? null : 'W5',
  detailTab: 'summary',
  searchQuery: '',
  dispatchMode: 'direct',
  dispatchDifficulty: 'medium',
  dispatchProject: 'portal-web',
  selectedBotId: 'lead',

  setSelectedFolder: (folder) => set({ selectedFolder: folder, selectedCampaignId: null, selectedProjectId: null, mailboxSubView: 'cards' }),
  setSelectedCampaign: (campaignId, subView = 'cards') => set({ selectedCampaignId: campaignId, selectedProjectId: null, mailboxSubView: subView }),
  setSelectedProject: (projectId) => set({ selectedProjectId: projectId, selectedCampaignId: null, mailboxSubView: 'cards' }),
  setMailboxSubView: (mailboxSubView) => set({ mailboxSubView }),
  selectCard: (id) =>
    set((s) => ({
      selectedCardId: id,
      cards: id ? s.cards.map((c) => (c.id === id ? { ...c, is_read: true } : c)) : s.cards,
    })),
  selectDagNode: (selectedDagNodeId) => set({ selectedDagNodeId }),
  setDetailTab: (detailTab) => set({ detailTab }),
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  setDispatchMode: (dispatchMode) => set({ dispatchMode }),
  setDispatchDifficulty: (dispatchDifficulty) => set({ dispatchDifficulty }),
  setDispatchProject: (dispatchProject) => set({ dispatchProject }),
  setSelectedBotId: (selectedBotId) => set({ selectedBotId }),

  clearDispatchError: () => set({ dispatchError: null }),

  dispatchHelm: async (rawPrompt, opts) => {
    const prompt = rawPrompt.trim()
    const images = opts?.images ?? []
    if (!prompt && images.length === 0) return null
    const { dispatchDifficulty, dispatchMode, dispatchProject, modelCatalog } = get()
    const targetProjectId = opts?.projectId ?? dispatchProject
    const liveRoute = modelCatalog?.routes?.[dispatchDifficulty]

    if (hasElectronBridge()) {
      set({ dispatching: true, dispatchError: null })
      try {
        const res = await v2HelmDispatch({
          prompt,
          project_id: targetProjectId,
          worktree_id: opts?.worktreeId ?? undefined,
          dispatch_mode: dispatchMode,
          difficulty: dispatchDifficulty,
          images: images.length > 0 ? images : undefined,
        })
        const mappedRun = mapDaemonRun(res.run) ?? {
          id: String(res.run?.id ?? `run-${Date.now()}`),
          project_id: res.project_id ?? targetProjectId,
          project_name: res.project_name ?? opts?.projectName ?? targetProjectId,
          worktree_id: res.worktree_id ?? opts?.worktreeId ?? null,
          session_id: res.session_id ?? null,
          goal: prompt || '(image attachment)',
          dispatch_mode: dispatchMode,
          difficulty: dispatchDifficulty,
          model: liveRoute?.executor_id ?? 'auto',
          kripke: 'ungrounded',
          lifecycle: 'staged',
          created_at: new Date().toISOString(),
          sealed_at: null,
        }
        set((s) => ({
          runs: [mappedRun, ...s.runs.filter((r) => r.id !== mappedRun.id)],
          dispatching: false,
          dispatchError: null,
        }))
        // Poll daemon while any worker run or card revision is active so updates appear automatically.
        ensureDaemonPolling(get)
        return mappedRun
      } catch (err) {
        set({
          dispatching: false,
          dispatchError: err instanceof Error ? err.message : String(err),
        })
        return null
      }
    }

    const executor = liveRoute?.executor_id ?? `auto:${dispatchDifficulty}`
    const reviewer = liveRoute?.reviewer_id ?? 'auto:orthogonal'
    const now = new Date().toISOString()
    const id = `card-disp-${Date.now()}`
    const card: V2CardRecord = {
      id,
      campaign_id: dispatchMode === 'campaign_pilot' ? 'camp-blazor' : null,
      project_id: targetProjectId,
      project_name: opts?.projectName ?? targetProjectId,
      run_id: `run-${Date.now()}`,
      isolated_worktree: true,
      task_branch: `helm/run-${Date.now().toString(36)}`,
      base_branch: 'main',
      mailbox_folder: 'inbox',
      card_type: dispatchMode === 'campaign_pilot' ? 'pilot_review' : dispatchMode === 'tournament' ? 'tournament' : 'review_verdict',
      severity: dispatchMode === 'campaign_pilot' ? 'blue' : dispatchMode === 'tournament' ? 'purple' : 'green',
      title: (prompt || 'Attached image task').slice(0, 72),
      summary: {
        mailbox_folder: 'inbox',
        card_type: dispatchMode === 'campaign_pilot' ? 'pilot_review' : dispatchMode === 'tournament' ? 'tournament' : 'review_verdict',
        severity: dispatchMode === 'campaign_pilot' ? 'blue' : dispatchMode === 'tournament' ? 'purple' : 'green',
        header: {
          title: (prompt || 'Attached image task').slice(0, 72),
          breadcrumb: `${opts?.projectName ?? targetProjectId} > Helm > ${dispatchMode}`,
          executor_model: executor,
          reviewer_model: reviewer,
          difficulty: dispatchDifficulty,
        },
        ten_second_box: {
          done: `Dispatched (${dispatchMode}) to ${liveRoute?.executor_name ?? executor}.`,
          proof: `Orthogonal reviewer locked: ${liveRoute?.reviewer_name ?? reviewer} (preview).`,
          unproven: ['Standalone preview mode (run inside Electron to execute Copilot)'],
          silent_decisions: [],
        },
        gates: {
          kripke: 'ungrounded',
          danger_flags: [],
          unchecked_paths: [],
          can_quick_approve: false,
        },
        compressed_milestones: [],
        attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
        actions: ['reject', 'ask_second_model', 'remind_later'],
      },
      diff_preview: '',
      living_handoff: makeHandoff(`ws:${id}`, prompt, [], ['Queued with Helm'], [], 'Execute run', 1),
      replies: [],
      is_read: false,
      is_flagged: false,
      remind_at: null,
      status: 'inbox',
      created_at: now,
      updated_at: now,
    }
    set((s) => ({ cards: [card, ...s.cards], selectedCardId: id, selectedFolder: 'inbox', mailboxSubView: 'cards' }))
    return card
  },

  openSessionInLiveChat: async (projectId, worktreeId, sessionId) => {
    if (hasElectronBridge()) {
      const ws = useWorkspaceStore.getState()
      if (projectId && projectId !== ws.activeProjectId) {
        await ws.selectProject(projectId)
      }
      if (worktreeId) {
        useWorkspaceStore.getState().selectWorktree(worktreeId)
      }
      const targetWt = worktreeId ?? useWorkspaceStore.getState().activeWorktreeId
      if (targetWt) {
        await useSessionStore.getState().loadForWorktree(targetWt)
      }
      if (sessionId) {
        await useSessionStore.getState().selectSession(sessionId)
      }
    }
    useLayoutStore.getState().setActiveWorkspace('build')
  },

  performCardAction: async (id, action, opts) => {
    const card = get().cards.find((c) => c.id === id)
    if (!card) return false
    if ((action === 'approve' || action === 'approve_as_precedent') && isApproveBlocked(card)) {
      return false
    }
    const now = new Date().toISOString()

    if (hasElectronBridge()) {
      set((s) => ({ actionPendingByCard: { ...s.actionPendingByCard, [id]: true } }))
      try {
        const res = await v2CardsAction({
          id,
          action,
          remind_at: opts?.remindAt,
          choice_id: opts?.choiceId,
          choice_text: opts?.choiceText,
          index: opts?.index,
          indices: opts?.indices,
        })
        const updatedRaw = res.card as Record<string, unknown> | undefined
        const mapped = updatedRaw ? mapDaemonCard(updatedRaw) : null
        if (mapped) {
          set((s) => ({
            cards: s.cards.map((c) => (c.id === id ? mapped : c)),
            detailTab: action === 'ask_second_model' ? 'second_opinion' : s.detailTab,
            actionPendingByCard: { ...s.actionPendingByCard, [id]: false },
          }))
          if (mapped.resolution?.status === 'revising') {
            ensureDaemonPolling(get)
          }
        } else {
          set((s) => ({
            actionPendingByCard: { ...s.actionPendingByCard, [id]: false },
          }))
          void get().refreshFromDaemon()
        }
        return Boolean(res.ok !== false)
      } catch {
        set((s) => ({
          actionPendingByCard: { ...s.actionPendingByCard, [id]: false },
        }))
        return false
      }
    }

    set((s) => ({
      cards: s.cards.map((c) => {
        if (c.id !== id) return c
        if (action === 'flag') return { ...c, is_flagged: !c.is_flagged, updated_at: now }
        if (action === 'remind_later') return { ...c, remind_at: opts?.remindAt ?? new Date(Date.now() + 3600_000).toISOString(), updated_at: now }
        if (action === 'toggle_obligation' && typeof opts?.index === 'number') {
          const prev = c.checked_obligations ?? []
          const next = prev.includes(opts.index) ? prev.filter((i) => i !== opts.index) : [...prev, opts.index]
          return { ...c, checked_obligations: next, updated_at: now }
        }
        if (action === 'run_obligation') {
          const targetIdx = opts?.indices ?? (typeof opts?.index === 'number' ? [opts.index] : [])
          const obList = c.obligations ?? c.story?.obligations ?? []
          const label = targetIdx.map((i) => obList[i]).filter(Boolean).join('; ')
          return {
            ...c,
            replies: [
              ...c.replies,
              { text: `Approved — execute follow-up: ${label || 'selected item(s)'}`, at: now, from: 'human' },
            ],
            resolution: {
              status: 'revising',
              action: 'run_obligation',
              at: now,
              summary: 'Helm is executing the selected follow-up action(s)…',
              task_branch: c.task_branch,
              target_branch: c.base_branch,
            },
            updated_at: now,
          }
        }
        if (action === 'reopen') {
          return {
            ...c,
            mailbox_folder: 'inbox',
            status: 'inbox',
            resolution: c.resolution ? { ...c.resolution, reopened_at: now } : null,
            updated_at: now,
          }
        }
        if (action === 'revert') {
          return {
            ...c,
            resolution: c.resolution
              ? {
                  ...c.resolution,
                  status: 'reverted',
                  action: 'revert',
                  revert_sha: 'b7e20c4',
                  at: now,
                  summary: `Reverted merge ${c.resolution.commit_sha ?? ''} via b7e20c4.`,
                }
              : null,
            updated_at: now,
          }
        }
        if (action === 'reject') {
          return {
            ...c,
            mailbox_folder: 'archive',
            status: 'rejected',
            is_read: true,
            resolution: {
              status: 'discarded',
              action: 'reject',
              at: now,
              task_branch: c.task_branch,
              worktree_cleaned: Boolean(c.isolated_worktree),
              summary: c.isolated_worktree
                ? `Discarded ${c.task_branch ?? 'branch'} and removed isolated worktree.`
                : 'Declined / discarded.',
            },
            updated_at: now,
          }
        }
        if (action === 'archive') {
          return {
            ...c,
            mailbox_folder: 'archive',
            status: 'archived',
            is_read: true,
            resolution: c.resolution ?? {
              status: 'archived',
              action: 'archive',
              at: now,
              summary: 'Archived without merging.',
            },
            updated_at: now,
          }
        }
        if (action === 'approve' || action === 'approve_as_precedent') {
          if (c.archetype === 'decision' && (opts?.choiceId || opts?.choiceText)) {
            return {
              ...c,
              replies: [...c.replies, { text: `Decision: ${opts.choiceText ?? opts.choiceId}`, at: now, from: 'human' }],
              resolution: {
                status: 'revising',
                action: 'approve_decision',
                at: now,
                summary: 'Decision sent to Helm — building in isolated worktree…',
              },
              updated_at: now,
            }
          }
          return {
            ...c,
            mailbox_folder: 'archive',
            status: 'approved',
            is_read: true,
            resolution: c.isolated_worktree
              ? {
                  status: 'merged',
                  action,
                  at: now,
                  task_branch: c.task_branch,
                  target_branch: c.base_branch ?? 'main',
                  commit_sha: 'd91a4f8',
                  worktree_cleaned: true,
                  summary: `Merged ${c.task_branch ?? 'task branch'} into ${c.base_branch ?? 'main'} @ d91a4f8; worktree cleaned.`,
                }
              : {
                  status: 'approved',
                  action,
                  at: now,
                  worktree_cleaned: false,
                  summary: 'Approved.',
                },
            updated_at: now,
          }
        }
        if (action === 'ask_second_model') {
          const liveRoute = get().modelCatalog?.routes?.[c.summary.header.difficulty]
          const reviewerModel = liveRoute?.reviewer_id ?? c.summary.header.reviewer_model ?? 'auto:orthogonal'
          const reviewerFamily = liveRoute?.reviewer_family ?? 'orthogonal'
          return {
            ...c,
            updated_at: now,
            summary: {
              ...c.summary,
              attachments: {
                ...c.summary.attachments,
                second_opinion: {
                  reviewer_model: reviewerModel,
                  reviewer_family: reviewerFamily,
                  verdict: 'holds',
                  note: 'Orthogonal zero-history /critic review completed (no correlated blind spots found).',
                  requested_at: now,
                },
              },
            },
          }
        }
        return c
      }),
      detailTab: action === 'ask_second_model' ? 'second_opinion' : s.detailTab,
    }))
    return true
  },

  replyToCard: (id, text) => {
    const clean = text.trim()
    if (!clean) return
    const now = new Date().toISOString()
    set((s) => ({
      cards: s.cards.map((c) =>
        c.id === id
          ? {
              ...c,
              replies: [...c.replies, { text: clean, at: now, from: 'human' }],
              resolution: {
                status: 'revising',
                action: 'reply',
                at: now,
                summary: 'Helm is revising this card in place…',
                task_branch: c.task_branch,
                target_branch: c.base_branch,
              },
              is_read: true,
              updated_at: now,
            }
          : c,
      ),
    }))
    if (hasElectronBridge()) {
      void v2CardsReply({ id, text: clean })
        .then((res) => {
          const mapped = res.card ? mapDaemonCard(res.card) : null
          if (mapped) {
            set((s) => ({ cards: s.cards.map((c) => (c.id === id ? mapped : c)) }))
          }
          ensureDaemonPolling(get)
        })
        .catch(() => {})
    }
  },

  pauseDagNode: (id) => {
    set((s) => ({
      dagNodes: s.dagNodes.map((n) => (n.id === id ? { ...n, status: 'paused', latest_milestone: 'Paused by human' } : n)),
    }))
    if (hasElectronBridge()) {
      void v2CampaignPauseNode(id).catch(() => {})
    }
  },

  pauseDagDownstream: (id) => {
    set((s) => {
      const affected = new Set<string>()
      const queue = [id]
      while (queue.length > 0) {
        const cur = queue.shift()!
        for (const node of s.dagNodes) {
          if (node.depends_on.includes(cur) && !affected.has(node.id)) {
            affected.add(node.id)
            queue.push(node.id)
          }
        }
      }
      return {
        dagNodes: s.dagNodes.map((n) =>
          affected.has(n.id) && n.status !== 'sealed'
            ? { ...n, status: 'paused', latest_milestone: `Paused downstream of ${id}` }
            : n,
        ),
      }
    })
    if (hasElectronBridge()) {
      void v2CampaignPauseDownstream(id).catch(() => {})
    }
  },

  pauseCampaign: () => {
    const targets = get().dagNodes.filter((n) => n.status === 'running' || n.status === 'pending' || n.status === 'ready')
    set((s) => ({
      dagNodes: s.dagNodes.map((n) =>
        n.status === 'running' || n.status === 'pending' || n.status === 'ready'
          ? { ...n, status: 'paused', latest_milestone: 'Campaign paused by human' }
          : n,
      ),
    }))
    if (hasElectronBridge()) {
      for (const n of targets) {
        void v2CampaignPauseNode(n.id).catch(() => {})
      }
    }
  },

  resumeCampaign: () => {
    set((s) => ({
      dagNodes: s.dagNodes.map((n) =>
        n.status === 'paused'
          ? { ...n, status: 'running', latest_milestone: 'Resumed by human' }
          : n,
      ),
    }))
  },

  steerDagNode: (id, instruction) => {
    const clean = instruction.trim()
    if (!clean) return
    set((s) => ({
      dagNodes: s.dagNodes.map((n) =>
        n.id === id
          ? { ...n, steering_notes: [...n.steering_notes, clean], latest_milestone: `Steered: ${clean.slice(0, 32)}` }
          : n,
      ),
    }))
    if (hasElectronBridge()) {
      void v2CampaignSteer({ node_id: id, project_id: get().dispatchProject, instruction: clean }).catch(() => {})
    }
  },

  toggleBot: (id, enabled) => {
    set((s) => ({
      bots: s.bots.map((b) => (b.id === id ? { ...b, enabled } : b)),
    }))
    if (hasElectronBridge()) {
      void v2BotsToggle(id, enabled).catch(() => {})
    }
  },

  saveBot: (bot) => {
    set((s) => {
      const exists = s.bots.some((b) => b.id === bot.id)
      return {
        bots: exists ? s.bots.map((b) => (b.id === bot.id ? bot : b)) : [...s.bots, bot],
        selectedBotId: bot.id,
      }
    })
    if (hasElectronBridge()) {
      void v2BotsSave(bot).catch(() => {})
    }
  },

  refreshModelCatalog: async (force = false) => {
    if (!hasElectronBridge()) return
    set({ modelsLoading: true })
    try {
      const catalog = await v2ModelsCatalog(force)
      if (catalog && catalog.routes) {
        set({ modelCatalog: catalog, modelsLoading: false })
        return
      }
    } catch {
      // Keep previous catalog gracefully.
    }
    set({ modelsLoading: false })
  },

  refreshFromDaemon: async () => {
    if (!hasElectronBridge()) return
    void get().refreshModelCatalog(false)
    try {
      const [botsRes, dashRes, cardsRes, runsRes] = await Promise.all([
        v2BotsList(),
        v2DashboardGet(),
        v2CardsList(),
        v2RunsList(),
      ])
      set((s) => {
        const nextBots = Array.isArray(botsRes.bots) && botsRes.bots.length > 0 ? botsRes.bots : s.bots
        const nextHealth: V2MorningHealth = {
          daemon_ok: Boolean(dashRes.health?.daemon_ok),
          expired_waivers: s.health.expired_waivers,
          sleep_pending: Number(dashRes.health?.sleep_pending ?? 0),
          orphan_worktrees: s.health.orphan_worktrees,
        }
        const mappedCards = Array.isArray(cardsRes.cards)
          ? cardsRes.cards.map(mapDaemonCard).filter((c): c is V2CardRecord => Boolean(c))
          : []
        const mappedRuns = Array.isArray(runsRes.runs)
          ? runsRes.runs.map(mapDaemonRun).filter((r): r is V2RunRecord => Boolean(r))
          : []
        return {
          bots: nextBots,
          health: nextHealth,
          cards: mappedCards,
          runs: mappedRuns,
          selectedCardId:
            s.selectedCardId && mappedCards.some((c) => c.id === s.selectedCardId)
              ? s.selectedCardId
              : (mappedCards[0]?.id ?? null),
        }
      })
    } catch {
      // Keep current store state gracefully if daemon v2 RPC is unavailable.
    }
  },
}))

export { isApproveBlocked }
