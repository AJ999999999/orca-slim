import { create } from 'zustand'
import {
  type AgentSessionRecord,
  daemonRpc,
  v2BotsList,
  v2BotsSave,
  v2BotsToggle,
  v2CampaignPauseDownstream,
  v2CampaignPauseNode,
  v2CampaignSteer,
  v2CardsAction,
  v2CardsList,
  v2CardsReclassify,
  v2CardsReply,
  v2CardsResynthesize,
  v2CardsVerify,
  v2DashboardGet,
  v2HelmDispatch,
  v2ModelsCatalog,
  v2OpsWorktreeAudit,
  v2RunsList,
} from '../rpc'
import { useLayoutStore, type ReturnContext } from './layoutStore'
import { useMindTreeStore } from './mindTreeStore'
import { useSessionStore } from './sessionStore'
import { useWorkspaceStore } from './workspaceStore'
import type {
  FlowCard,
  PinnedAnnotation,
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
        s.cards.some(
          (c) =>
            c.resolution?.status === 'revising' ||
            c.flow_card?.status === 'revising' ||
            c.flow_card?.hydrated?.verificationReview?.status === 'running',
        )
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
      bot_id: typeof raw.bot_id === 'string' ? raw.bot_id : (typeof handoff?.bot_id === 'string' ? handoff.bot_id : null),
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
      flow_card:
        payloadRaw?.flow_card && typeof payloadRaw.flow_card === 'object'
          ? (payloadRaw.flow_card as FlowCard)
          : undefined,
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

// Seeded dev/fixture data (never real user data) covering all 6 Flow Card templates for standalone preview & visual-check.
const SEED_CARDS: V2CardRecord[] = [
  {
    id: 'card-pilot-login',
    campaign_id: 'camp-blazor',
    project_id: 'portal-web',
    project_name: 'portal-web',
    run_id: 'run-p1',
    mailbox_folder: 'inbox',
    card_type: 'pilot_review',
    severity: 'blue',
    title: 'Migrate Login.vue to Blazor with SSO parity',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'pilot_review',
      severity: 'blue',
      header: {
        title: 'Migrate Login.vue to Blazor with SSO parity',
        breadcrumb: 'portal-web > Helm > direct',
        executor_model: 'deepseek-v4.1',
        reviewer_model: 'minimax-m4',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Converted Login.vue to Login.razor with AuthService injection and /auth/callback cookie parity intact.',
        proof: 'dotnet test 14/14 green [fails-on-base ok] · Orthogonal Review: HOLDS',
        unproven: ['Multi-tab SSO timeout edge case'],
        silent_decisions: ['Kept legacy /auth/callback cookie path for rolling deploys'],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [
        { phase: 'explore', label: 'Explored 38 read calls across 12 files', raw_tool_count: 38, status: 'ok' },
        { phase: 'edit', label: 'Edited 2 files (+142 / -38)', raw_tool_count: 2, status: 'ok' },
        { phase: 'verify', label: 'dotnet test 14/14 green', raw_tool_count: 2, status: 'ok' },
      ],
      attachments: { review_html_path: null, diff_ref: 'main...helm/run-p1', tournament_gems: [], second_opinion: null },
      actions: ['approve', 'reject', 'remind_later'],
    },
    diff_preview: `--- a/src/pages/Login.vue\n+++ b/src/pages/Login.razor\n+@page "/login"\n+@inject AuthService Auth\n+  <button @onclick="SignInAsync">Sign in</button>`,
    isolated_worktree: true,
    task_branch: 'helm/run-p1',
    base_branch: 'main',
    checked_obligations: [],
    archetype: 'merge',
    flow_card: {
      id: 'card-pilot-login',
      taskKey: 'WEB-142',
      projectId: 'portal-web',
      projectName: 'portal-web',
      branch: 'helm/run-p1',
      isolatedWorktree: true,
      kind: 'merge_lite',
      priority: 'normal',
      status: 'needs_you',
      title: 'Migrate Login.vue to Blazor with SSO parity',
      subtitle: 'DeepSeek V4.1 → MiniMax M4 · +142 −38 across 2 file(s) · 55s',
      createdAt: Date.parse('2026-12-27T10:15:00Z'),
      capsule: {
        kind: 'merge_lite',
        impact: 'Replaces Login.vue with Login.razor while keeping legacy /auth/callback SSO cookies and redirect validation intact.',
        silent_decision: 'Preserved legacy /auth/callback cookie path so rolling deploys stay zero-downtime.',
        unchecked: 'Multi-tab SSO idle timeout boundary under 100k concurrent sessions.',
        after_merge: 'Confirm UAT SSO redirect URI allowlist before queuing batch #2–#10.',
      },
      obligations: [
        { id: 'obl-1', text: 'Confirm UAT SSO redirect URI allowlist', checked: false },
      ],
      pinnedAnnotations: [],
      thread: [],
      hydrated: {
        touchedFiles: [
          { path: 'src/pages/Login.razor', added: 118, removed: 30 },
          { path: 'src/services/AuthService.cs', added: 24, removed: 8 },
        ],
        whatChanged: [
          'Converted `src/pages/Login.vue` template and handlers to `Login.razor` with injected `AuthService`',
          'Preserved legacy `/auth/callback` cookie path in `AuthService.cs` for zero-downtime rolling deploys',
          'Added redirect URI allowlist validation matching base SSO behavior',
        ],
        diffPeek: '--- src/pages/Login.razor\n@@ -1,6 +1,8 @@\n+@page "/login"\n+@inject AuthService Auth\n <div class="login-card">\n-  <button @click="signIn">Sign in</button>\n+  <button @onclick="SignInAsync">Sign in</button>\n </div>',
        diffFull: [
          'diff --git a/src/pages/Login.razor b/src/pages/Login.razor',
          '--- a/src/pages/Login.vue',
          '+++ b/src/pages/Login.razor',
          '@@ -1,6 +1,8 @@',
          '+@page "/login"',
          '+@inject AuthService Auth',
          ' <div class="login-card">',
          '-  <button @click="signIn">Sign in</button>',
          '+  <button @onclick="SignInAsync">Sign in</button>',
          ' </div>',
          'diff --git a/src/services/AuthService.cs b/src/services/AuthService.cs',
          '--- a/src/services/AuthService.cs',
          '+++ b/src/services/AuthService.cs',
          '@@ -40,4 +40,6 @@',
          ' public async Task SignInAsync(string returnUrl)',
          ' {',
          '-    Redirect(returnUrl);',
          '+    ValidateCallbackPath(returnUrl);',
          '+    Redirect("/auth/callback?next=" + Uri.EscapeDataString(returnUrl));',
          ' }',
        ].join('\n'),
        proofPills: [
          {
            label: '.NET Tests 14/14',
            status: 'passed',
            command: 'dotnet test --filter LoginTests',
            summary: '14/14 passed (fails-on-base red confirmed)',
            rawOutput: 'Passed! - Failed: 0, Passed: 14, Skipped: 0, Total: 14, Duration: 1.8 s',
          },
          {
            label: 'Frontend Build',
            status: 'passed',
            command: 'npm --prefix portal-web run build',
            summary: 'vite build complete (0 errors)',
            rawOutput: 'built in 4.2s',
          },
          { label: 'critic: HOLDS', status: 'passed', summary: 'Cross-family review approved' },
          { label: 'PROD load test', status: 'not_verified', summary: 'Pending UAT/PROD traffic check' },
        ],
        riskRadar: {
          level: 'medium',
          score: 8,
          axes: [
            { axis: 'Blast radius', score: 1, reason: 'Scoped to 2 files in login path.' },
            { axis: 'Behavior', score: 2, reason: 'Updates login redirect handler.' },
            { axis: 'Undo', score: 1, reason: 'Cleanly reversible with a single git revert.' },
            { axis: 'Evidence', score: 1, reason: '2 checks passed with fails-on-base red verified.' },
            { axis: 'Sensitivity', score: 3, reason: 'Touches auth/login flow and SSO cookies.' },
          ],
        },
        telemetry: { workSec: 32, checksSec: 14, reviewSec: 9, credits: 0.14, criticBadge: 'MiniMax M4: HOLDS' },
      },
    },
    living_handoff: makeHandoff('ws:camp-blazor:p1', 'Migrate Login.vue to Blazor', ['Migrated Login.razor', 'Verified 14/14 tests'], [], [], 'Merge to main', 3),
    replies: [],
    is_read: false,
    is_flagged: true,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T10:15:00Z',
    updated_at: '2026-12-27T10:20:00Z',
  },
  {
    id: 'card-fork-retry',
    campaign_id: null,
    project_id: 'orca-slim',
    project_name: 'orca-slim',
    run_id: 'run-fork-1',
    mailbox_folder: 'inbox',
    card_type: 'guard_ask',
    severity: 'yellow',
    title: 'Choose pipe reconnect backoff strategy on Windows EPIPE',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'guard_ask',
      severity: 'yellow',
      header: {
        title: 'Choose pipe reconnect backoff strategy on Windows EPIPE',
        breadcrumb: 'orca-slim > Helm > decision_fork',
        executor_model: 'deepseek-v4.1',
        reviewer_model: 'minimax-m4',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Paused before editing reconnect loop; 3 strategies framed with exact trade-offs.',
        proof: 'Anchored at crates/orca-acp/src/transport.rs:214',
        unproven: ['Waiting on human architectural call'],
        silent_decisions: [],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [
        { phase: 'explore', label: 'Located 3 reconnect callers', raw_tool_count: 14, status: 'ok' },
      ],
      attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
      actions: ['approve', 'reject'],
    },
    diff_preview: '',
    isolated_worktree: true,
    task_branch: 'helm/run-fork-1',
    base_branch: 'main',
    archetype: 'decision',
    flow_card: {
      id: 'card-fork-retry',
      taskKey: 'ORCA-209',
      projectId: 'orca-slim',
      projectName: 'orca-slim',
      branch: 'helm/run-fork-1',
      isolatedWorktree: true,
      kind: 'decision_fork',
      priority: 'urgent',
      status: 'needs_you',
      title: 'Choose pipe reconnect backoff strategy on Windows EPIPE',
      subtitle: 'orca-slim · Suspended turn ready to resume · 0s cold start',
      createdAt: Date.parse('2026-12-27T10:12:00Z'),
      capsule: {
        kind: 'decision_fork',
        anchor: 'crates/orca-acp/src/transport.rs:214',
        discovery: 'Two concurrent reconnect loops hit ERROR_PIPE_BUSY under burst load when daemon restarts on Windows.',
        options: [
          {
            title: 'Jittered exponential + mutex',
            recommended: true,
            gets: 'Eliminates thundering herd with deterministic cap (2s max).',
            trade_off: 'Adds ~80ms median reconnect latency on transient blips.',
            risk: 'low',
            scope: '1-crate',
            reversible: 'yes',
          },
          {
            title: 'Fixed 250ms retry loop',
            gets: 'Minimal code delta (12 lines) and predictable timing.',
            trade_off: 'Still collides if >4 tabs reconnect simultaneously.',
            risk: 'med',
            scope: '1-file',
            reversible: 'yes',
          },
          {
            title: 'Defer to OS wait-named-pipe',
            gets: 'Zero polling CPU while daemon restarts.',
            trade_off: 'Windows-only FFI; diverges from Unix socket path.',
            risk: 'high',
            scope: '2-crates',
            reversible: 'partial',
          },
        ],
      },
      obligations: [],
      pinnedAnnotations: [],
      thread: [],
      hydrated: {
        codeAnchorSnippet: {
          path: 'crates/orca-acp/src/transport.rs',
          startLine: 211,
          highlightLine: 214,
          lines: [
            'let mut attempts = 0u32;',
            'loop {',
            '    match connect_named_pipe(&path).await {',
            '        Err(e) if is_pipe_busy(&e) && attempts < 8 => {',
            '            attempts += 1;',
            '            tokio::time::sleep(backoff_ms(attempts)).await;',
            '        }',
          ],
        },
        proofPills: [
          { label: 'Suspended Session Live', status: 'passed' },
          { label: 'cargo check', status: 'passed' },
        ],
        telemetry: { workSec: 18, checksSec: 6, reviewSec: 0, credits: 0.05 },
      },
    },
    living_handoff: makeHandoff('ws:fork', 'Resolve EPIPE retry loop', ['Identified burst contention'], ['Waiting on fork choice'], [], 'Answer fork', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T10:12:00Z',
    updated_at: '2026-12-27T10:12:00Z',
  },
  {
    id: 'card-bench-startup',
    campaign_id: null,
    project_id: 'orca-slim',
    project_name: 'orca-slim',
    run_id: 'run-bench-1',
    mailbox_folder: 'inbox',
    card_type: 'review_verdict',
    severity: 'green',
    title: 'Perf: Lazy DAG drawer trims cold Flow Deck TTI by 38%',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'review_verdict',
      severity: 'green',
      header: {
        title: 'Perf: Lazy DAG drawer trims cold Flow Deck TTI by 38%',
        breadcrumb: 'orca-slim > Helm > benchmark_perf',
        executor_model: 'deepseek-v4.1',
        reviewer_model: 'minimax-m4',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Moved CampaignDagView and legacy routes behind lazy drawer boundaries.',
        proof: 'Host-owned baseline vs candidate benchmark (10 runs each).',
        unproven: ['Cold boot on low-power ARM laptops'],
        silent_decisions: [],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [],
      attachments: { review_html_path: null, diff_ref: 'main...helm/perf-tti', tournament_gems: [], second_opinion: null },
      actions: ['approve', 'reject'],
    },
    diff_preview: '',
    isolated_worktree: true,
    task_branch: 'helm/perf-tti',
    base_branch: 'main',
    flow_card: {
      id: 'card-bench-startup',
      taskKey: 'ORCA-211',
      projectId: 'orca-slim',
      projectName: 'orca-slim',
      branch: 'helm/perf-tti',
      isolatedWorktree: true,
      kind: 'benchmark_perf',
      priority: 'normal',
      status: 'needs_you',
      title: 'Lazy DAG drawer trims cold Flow Deck TTI by 38%',
      subtitle: 'Host-owned base_sha af4c530 · 10 samples · Win11 x64',
      createdAt: Date.parse('2026-12-27T10:05:00Z'),
      capsule: {
        kind: 'benchmark_perf',
        baseline_path: 'artifacts/bench/baseline.json',
        candidate_path: 'artifacts/bench/candidate.json',
        change_chips: ['lazy DAG chunk', '-Sanguo assets', 'single SQLite handle'],
        unchecked: 'ARM64 cold start latency not yet sampled.',
      },
      obligations: [],
      pinnedAnnotations: [],
      thread: [],
      hydrated: {
        benchmark: {
          baseSha: 'af4c530',
          cliVersion: 'copilot 1.0.129',
          samples: 10,
          host: 'win11-x64',
          kpis: [
            { label: 'TTI p50', before: '412ms', after: '254ms', delta: '-38%' },
            { label: 'JS Bundle', before: '892KB', after: '614KB', delta: '-31%' },
            { label: 'RSS Peak', before: '186MB', after: '149MB', delta: '-20%' },
          ],
          bars: [
            { label: 'Cold Paint', beforeMs: 280, afterMs: 172 },
            { label: 'Queue Hydrate', beforeMs: 132, afterMs: 82 },
          ],
        },
        proofPills: [
          { label: 'bench verified', status: 'passed' },
          { label: '0 regressions', status: 'passed' },
        ],
        telemetry: { workSec: 44, checksSec: 28, reviewSec: 8, credits: 0.16, criticBadge: 'MiniMax M4: HOLDS' },
      },
    },
    living_handoff: makeHandoff('ws:bench', 'Benchmark Flow Deck TTI', ['Baseline cached', 'Candidate measured'], [], [], 'Approve & Merge', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T10:05:00Z',
    updated_at: '2026-12-27T10:05:00Z',
  },
  {
    id: 'card-visual-topbar',
    campaign_id: null,
    project_id: 'orca-slim',
    project_name: 'orca-slim',
    run_id: 'run-vis-1',
    mailbox_folder: 'inbox',
    card_type: 'review_verdict',
    severity: 'blue',
    title: 'Visual UI: Duoasa Liquid Glass topbar & zero glass-on-glass',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'review_verdict',
      severity: 'blue',
      header: {
        title: 'Visual UI: Duoasa Liquid Glass topbar & zero glass-on-glass',
        breadcrumb: 'orca-slim > Helm > visual_ui',
        executor_model: 'deepseek-v4.1',
        reviewer_model: 'minimax-m4',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Unified 38px glass switcher capsule with matte reading surfaces.',
        proof: 'visual-check passed Desktop/Compact/Mobile in Dark & Light.',
        unproven: ['High-contrast Windows theme'],
        silent_decisions: [],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [],
      attachments: { review_html_path: null, diff_ref: 'main...helm/visual-glass', tournament_gems: [], second_opinion: null },
      actions: ['approve', 'reject'],
    },
    diff_preview: '',
    isolated_worktree: true,
    task_branch: 'helm/visual-glass',
    base_branch: 'main',
    flow_card: {
      id: 'card-visual-topbar',
      taskKey: 'ORCA-214',
      projectId: 'orca-slim',
      projectName: 'orca-slim',
      branch: 'helm/visual-glass',
      isolatedWorktree: true,
      kind: 'visual_ui',
      priority: 'normal',
      status: 'needs_you',
      title: 'Duoasa Liquid Glass topbar & zero glass-on-glass',
      subtitle: '3 viewports · Dark + Light · 0 console errors · 0px overflow',
      createdAt: Date.parse('2026-12-27T09:55:00Z'),
      capsule: {
        kind: 'visual_ui',
        report_path: 'artifacts/visual-check/report.json',
        unchecked: 'Windows Forced Colors high-contrast pass pending manual spot-check.',
      },
      obligations: [],
      pinnedAnnotations: [],
      thread: [],
      hydrated: {
        visualReport: {
          viewports: [
            { size: '1440×900', darkPassed: true, lightPassed: true, beforePng: '', afterPng: '', pixelDeltaPct: 4.2 },
            { size: '1024×768', darkPassed: true, lightPassed: true, beforePng: '', afterPng: '', pixelDeltaPct: 3.1 },
            { size: '390×844', darkPassed: true, lightPassed: true, beforePng: '', afterPng: '', pixelDeltaPct: 5.4 },
          ],
          consoleErrors: 0,
          overflowPx: 0,
          tokensValid: true,
          note: 'Click anywhere on the viewport stage to drop a pinned annotation before requesting revisions.',
        },
        proofPills: [
          { label: 'tokens valid', status: 'passed' },
          { label: '0px overflow', status: 'passed' },
          { label: '0 console errors', status: 'passed' },
        ],
        telemetry: { workSec: 36, checksSec: 19, reviewSec: 7, credits: 0.12 },
      },
    },
    living_handoff: makeHandoff('ws:vis', 'Liquid Glass topbar verification', ['All viewports captured'], [], [], 'Approve & Merge', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T09:55:00Z',
    updated_at: '2026-12-27T09:55:00Z',
  },
  {
    id: 'card-outbox-promote',
    campaign_id: null,
    project_id: 'portal-web',
    project_name: 'portal-web',
    run_id: 'run-out-1',
    mailbox_folder: 'inbox',
    card_type: 'guard_ask',
    severity: 'purple',
    title: 'Outbox: Promote portal-web v2.14.0 to staging & comment MR',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'guard_ask',
      severity: 'purple',
      header: {
        title: 'Outbox: Promote portal-web v2.14.0 to staging & comment MR',
        breadcrumb: 'portal-web > Helm > outbox_action',
        executor_model: 'deepseek-v4.1',
        reviewer_model: 'minimax-m4',
        difficulty: 'medium',
      },
      ten_second_box: {
        done: 'Staged idempotent promotion payload and rollback command.',
        proof: 'SHA-256 payload locked in action_outbox.',
        unproven: ['External staging health probe'],
        silent_decisions: [],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [],
      attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
      actions: ['approve', 'reject'],
    },
    diff_preview: '',
    isolated_worktree: false,
    flow_card: {
      id: 'card-outbox-promote',
      taskKey: 'REL-088',
      projectId: 'portal-web',
      projectName: 'portal-web',
      isolatedWorktree: false,
      kind: 'outbox_action',
      priority: 'urgent',
      status: 'needs_you',
      title: 'Promote portal-web v2.14.0 to staging & update MR !412',
      subtitle: 'Idempotent action_outbox · SHA-256 verified · Editable before execute',
      createdAt: Date.parse('2026-12-27T09:50:00Z'),
      capsule: {
        kind: 'outbox_action',
        targets: [
          { type: 'deploy_promote', ref: 'portal-web:staging@v2.14.0', status: 'pending' },
          { type: 'gitlab_mr', ref: 'MR !412', status: 'pending' },
        ],
        command: 'oc rollout restart deploy/portal-web -n staging && oc rollout status deploy/portal-web -n staging',
        message_md: 'Promoted `v2.14.0` to `staging` after 14/14 LoginTests green.',
        likely_failure_point: 'SSO callback secret rotation mismatch on staging pod startup.',
        rollback_cmd: 'oc rollout undo deploy/portal-web -n staging',
        edited_by_human: false,
      },
      obligations: [],
      pinnedAnnotations: [],
      thread: [],
      hydrated: {
        payloadSha256: '9d2e71a8f3b0c4128e11a65d',
        proofPills: [
          { label: 'idempotency key locked', status: 'passed' },
          { label: 'guardrails clear', status: 'passed' },
        ],
        telemetry: { workSec: 12, checksSec: 5, reviewSec: 0, credits: 0.04 },
      },
    },
    living_handoff: makeHandoff('ws:outbox', 'Promote staging build', ['Built release artifact'], ['Awaiting human Execute'], [], 'Execute Outbox', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T09:50:00Z',
    updated_at: '2026-12-27T09:50:00Z',
  },
  {
    id: 'card-watchdog-2strike',
    campaign_id: null,
    project_id: 'orca-slim',
    project_name: 'orca-slim',
    run_id: null,
    mailbox_folder: 'inbox',
    card_type: 'guard_ask',
    severity: 'yellow',
    title: '2-Strike Watchdog: Worker stalled after 2 cargo test retries',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'guard_ask',
      severity: 'yellow',
      header: {
        title: '2-Strike Watchdog: Worker stalled after 2 cargo test retries',
        breadcrumb: 'orca-slim > Watchdog > 2-strike',
        executor_model: 'deepseek-v4.1',
        reviewer_model: null,
        difficulty: 'easy',
      },
      ten_second_box: {
        done: 'Halted retry loop automatically before burning credits.',
        proof: 'Same linker lock error on Windows target dir twice in a row.',
        unproven: ['Stale cargo lock owner'],
        silent_decisions: [],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [],
      attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
      actions: ['approve', 'reject'],
    },
    diff_preview: '',
    isolated_worktree: false,
    flow_card: {
      id: 'card-watchdog-2strike',
      taskKey: 'WD-019',
      projectId: 'orca-slim',
      projectName: 'orca-slim',
      isolatedWorktree: false,
      kind: 'watchdog',
      priority: 'normal',
      status: 'needs_you',
      title: 'Worker stalled after 2 identical linker lock failures',
      subtitle: '2-Strike guardrail halted retries · Review & dismiss or open Live Chat',
      createdAt: Date.parse('2026-12-27T09:40:00Z'),
      capsule: {
        kind: 'watchdog',
        severity: 'warn',
        trigger: 'os error 32: The process cannot access the file target/debug/orca-daemon.exe because it is being used by another process (2 consecutive runs).',
        recommended_action: 'Stop the lingering background daemon before re-running cargo test --workspace, or switch to Focus Workbench.',
      },
      obligations: [],
      pinnedAnnotations: [],
      thread: [],
      hydrated: {
        proofPills: [{ label: 'retries halted at 2', status: 'passed' }],
        telemetry: { workSec: 9, checksSec: 0, reviewSec: 0, credits: 0.02 },
      },
    },
    living_handoff: makeHandoff('ws:wd', '2-Strike Watchdog', ['Halted retry loop'], [], [], 'Inspect or dismiss', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-27T09:40:00Z',
    updated_at: '2026-12-27T09:40:00Z',
  },
  {
    id: 'card-briefing-status',
    campaign_id: null,
    project_id: 'localLLM',
    project_name: 'localLLM',
    run_id: null,
    mailbox_folder: 'inbox',
    card_type: 'review_verdict',
    severity: 'green',
    title: 'analyze the codebase and give me status update',
    summary: {
      mailbox_folder: 'inbox',
      card_type: 'review_verdict',
      severity: 'green',
      header: {
        title: 'analyze the codebase and give me status update',
        breadcrumb: 'localLLM > Briefing > read-only',
        executor_model: 'Hy4.1 flash',
        reviewer_model: 'DeepSeek V4.1 Flash',
        difficulty: 'easy',
      },
      ten_second_box: {
        done: 'Read-only workspace audit completed with no files modified.',
        proof: 'No repository files modified; pure status briefing.',
        unproven: [],
        silent_decisions: [],
      },
      gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
      compressed_milestones: [],
      attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
      actions: ['approve'],
    },
    diff_preview: '',
    archetype: 'note',
    isolated_worktree: false,
    flow_card: {
      id: 'card-briefing-status',
      taskKey: 'LOCA-1C26',
      projectId: 'localLLM',
      projectName: 'localLLM',
      isolatedWorktree: false,
      kind: 'briefing',
      priority: 'normal',
      status: 'needs_you',
      title: 'analyze the codebase and give me status update',
      subtitle: 'Hy4.1 flash · Read-only Briefing · 0 files changed · 1m 13s',
      createdAt: Date.parse('2026-12-29T17:15:00Z'),
      capsule: {
        kind: 'briefing',
        headline: 'Workspace holds two active lines (Tianshen style rewrite v2 and novel_writer/); no files modified.',
        highlights: [
          'Tianshen rewrite v2 keeps 14 chapters (50,513 chars) with 94% sentence-length match.',
          'Comma, conjunction, and dialogue ratios still diverge from the reference baseline.',
          'novel_writer/ is at HEAD 4904f62 with 9/18 scenes approved and README status outdated.',
        ],
        recommendation: 'Define explicit acceptance thresholds before starting another rewrite pass.',
        suggested_next: [
          'Draft style acceptance threshold table',
          'Update outdated novel_writer README status',
          'Run mechanical punctuation calibration on v2',
        ],
      },
      obligations: [],
      pinnedAnnotations: [],
      thread: [],
      hydrated: {
        fullReportMd:
          'Inspected the entire workspace. This is a **local LLM inference + novel style** research folder; only `novel_writer/` is a Git repo. **No files were modified.**\n\n### 1. Active Mainline (`STATE.md` 2026-12-26)\n- **Goal:** Match 《天神下凡》 style across Preface + Chapters 1–13.\n- **Latest output:** `Novel_Project_Vol1_Rewrite_TianshenStyle_v2/` (14 chapters, 50,513 chars) and `00_Style_Match_Report_v2.md`.\n- **Metrics:** Average sentence length `57.0` vs `60.5` (`94%`), `0` 18-char overlaps, while comma density (`63.7` vs `53.4`) and dialogue ratio (`32.3%` vs `24.7%`) still diverge.\n\n### 2. Corpora & Local Inference\n- Clean corpora under `extract_tianshenxiafan/`, `extract_ouzhou/`, `extract_laoshiren/` (`685` world model files).\n- Local stack: `llama-cpp b13369`, 3 GGUF models, and `15` finetuning scripts. No `llama-server` currently running.\n\n### 3. Secondary Line (`novel_writer/`)\n- HEAD `4904f62` with 2 untracked files (`output/notebook_upload/`, `output/stage1_story_bible.md`).\n- Live `--status`: `18` beats, `9/18` scenes approved (`11,840` chars); `README.md:131-132` still claims `30/30` scenes.\n\n**Recommendation:** Lock quantitative acceptance thresholds first, then run one mechanical calibration pass on v2.',
        riskRadar: {
          level: 'low',
          score: 7,
          axes: [
            { axis: 'Blast radius', score: 1, reason: 'Read-only session; no repository files modified.' },
            { axis: 'Behavior', score: 1, reason: 'No behavioral change to code.' },
            { axis: 'Undo', score: 1, reason: 'Nothing to revert.' },
            { axis: 'Evidence', score: 1, reason: 'Read-only session; no code changes require verification.' },
            { axis: 'Sensitivity', score: 1, reason: 'No auth, crypto, or security-boundary files touched.' },
            { axis: 'Novelty', score: 1, reason: 'Follows existing repository patterns and tokens.' },
            { axis: 'Dependencies', score: 1, reason: 'No new external dependencies introduced.' },
          ],
        },
        verificationReview: {
          status: 'done',
          verdict: 'aligned',
          answeredPrompt: true,
          reviewerModel: 'DeepSeek V4.1 Flash',
          reviewerFamily: 'deepseek',
          summary: 'Directly answered your status update ask with concrete workspace metrics and file paths. Correctly classified as Briefing with no code risk.',
          gaps: [],
          suggestedKind: 'briefing',
          verifiedAt: '2026-12-29T17:16:30Z',
        },
        telemetry: {
          workSec: 73,
          checksSec: 0,
          reviewSec: 8,
          credits: 0.4,
          criticBadge: 'DeepSeek V4.1 Flash',
        },
      },
    },
    living_handoff: makeHandoff('ws:briefing', 'Status update briefing', ['Audited workspace'], [], [], 'Review findings', 1),
    replies: [],
    is_read: false,
    is_flagged: false,
    remind_at: null,
    status: 'inbox',
    created_at: '2026-12-29T17:15:00Z',
    updated_at: '2026-12-29T17:16:30Z',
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
  activeFlowCardId: string | null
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
  setActiveFlowCardId: (id: string | null) => void
  openFlowCard: (id: string) => void
  selectDagNode: (id: string | null) => void
  setDetailTab: (tab: V2DetailTab) => void
  setSearchQuery: (q: string) => void
  setDispatchMode: (m: V2DispatchMode) => void
  setDispatchDifficulty: (d: V2Difficulty) => void
  setDispatchProject: (p: string) => void
  setSelectedBotId: (id: string) => void

  dispatchHelm: (
    prompt: string,
    opts?:
      | string
      | {
          projectId?: string | null
          projectName?: string
          worktreeId?: string | null
          readOnly?: boolean
          pinnedSkills?: string[]
          botId?: 'ea' | 'lead' | 'worker'
          images?: Array<{ data: string; mime_type: string }>
          explicitShortcut?: boolean
        },
  ) => Promise<V2RunRecord | V2CardRecord | null>
  runWorktreeAudit: (projectId?: string) => Promise<string | null>
  openSessionInLiveChat: (
    projectId: string | null,
    worktreeId: string | null,
    sessionId: string | null,
    returnCtx?: ReturnContext | null,
  ) => Promise<void>
  openLiveChatForCard: (id: string) => void
  actOnCard: (id: string, action: 'approve' | 'reject' | 'revert' | 'reopen') => void
  answerForkCard: (id: string, optionIndex?: number, customText?: string) => Promise<void>
  putAsideCard: (
    id: string,
    opts?: { untilIso?: string; draftReply?: string; selectedOptionId?: string },
  ) => Promise<void>
  saveCardPins: (id: string, pins: PinnedAnnotation[]) => Promise<void>
  executeOutboxCard: (
    id: string,
    editedCommand?: string,
    editedMessageMd?: string,
    editedByHuman?: boolean,
  ) => Promise<void>
  rerunBenchCard: (id: string) => Promise<void>
  resynthesizeCard: (id: string) => Promise<void>
  verifyCard: (id: string) => Promise<void>
  reclassifyCard: (id: string, targetKind: 'briefing') => Promise<void>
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
  activeFlowCardId: null,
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
  setActiveFlowCardId: (activeFlowCardId) => set({ activeFlowCardId }),
  openFlowCard: (id) => {
    set((s) => ({
      activeFlowCardId: id,
      selectedCardId: id,
      cards: s.cards.map((c) => (c.id === id ? { ...c, is_read: true } : c)),
    }))
    useLayoutStore.getState().setActiveWorkspace('flow')
  },
  selectDagNode: (selectedDagNodeId) => set({ selectedDagNodeId }),
  setDetailTab: (detailTab) => set({ detailTab }),
  setSearchQuery: (searchQuery) => set({ searchQuery }),
  setDispatchMode: (dispatchMode) => set({ dispatchMode }),
  setDispatchDifficulty: (dispatchDifficulty) => set({ dispatchDifficulty }),
  setDispatchProject: (dispatchProject) => set({ dispatchProject }),
  setSelectedBotId: (selectedBotId) => set({ selectedBotId }),

  clearDispatchError: () => set({ dispatchError: null }),

  runWorktreeAudit: async (projectId) => {
    if (hasElectronBridge()) {
      set({ dispatching: true, dispatchError: null })
      try {
        const res = await v2OpsWorktreeAudit(projectId ? { project_id: projectId } : {})
        const mapped = res.card ? mapDaemonCard(res.card) : null
        if (mapped) {
          set((s) => ({
            cards: [mapped, ...s.cards.filter((c) => c.id !== mapped.id)],
            dispatching: false,
            activeFlowCardId: mapped.id,
          }))
          useLayoutStore.getState().setActiveWorkspace('flow')
          return mapped.id
        }
        await get().refreshFromDaemon()
        set({ dispatching: false })
        return res.card_id ?? null
      } catch (err) {
        set({
          dispatching: false,
          dispatchError: err instanceof Error ? err.message : String(err),
        })
        return null
      }
    }
    const now = new Date().toISOString()
    const id = `card-wt-audit-${Date.now()}`
    const mockCard: V2CardRecord = {
      id,
      campaign_id: null,
      project_id: projectId ?? 'all-projects',
      project_name: 'All Projects',
      run_id: null,
      mailbox_folder: 'inbox',
      card_type: 'review_verdict',
      severity: 'green',
      title: 'Worktree audit clean (preview)',
      summary: {
        mailbox_folder: 'inbox',
        card_type: 'review_verdict',
        severity: 'green',
        header: {
          title: 'Worktree audit clean (preview)',
          breadcrumb: 'All Projects > ops > worktree_audit',
          executor_model: 'deterministic',
          reviewer_model: null,
          difficulty: 'easy',
        },
        ten_second_box: {
          done: '0 stale merged worktrees found in preview mode.',
          proof: 'Connect daemon for live multi-project git scan.',
          unproven: [],
          silent_decisions: [],
        },
        gates: { kripke: 'true', danger_flags: [], unchecked_paths: [], can_quick_approve: true },
        compressed_milestones: [],
        attachments: { review_html_path: null, diff_ref: null, tournament_gems: [], second_opinion: null },
        actions: ['approve'],
      },
      diff_preview: '',
      archetype: 'note',
      isolated_worktree: false,
      flow_card: {
        id,
        taskKey: 'OPS-0001',
        projectId: 'all-projects',
        projectName: 'All Projects',
        isolatedWorktree: false,
        kind: 'briefing',
        priority: 'normal',
        status: 'needs_you',
        title: 'Worktree audit clean (preview)',
        subtitle: 'Deterministic Worktree Audit · preview',
        createdAt: Date.now(),
        capsule: {
          kind: 'briefing',
          headline: '0 stale merged worktrees to prune across registered workspaces.',
        },
        obligations: [],
        pinnedAnnotations: [],
        thread: [],
        hydrated: {},
      },
      living_handoff: makeHandoff('ws:wt-audit', 'Worktree audit', [], [], [], 'Done', 1),
      replies: [],
      is_read: false,
      is_flagged: false,
      remind_at: null,
      status: 'inbox',
      created_at: now,
      updated_at: now,
    }
    set((s) => ({
      cards: [mockCard, ...s.cards],
      activeFlowCardId: mockCard.id,
    }))
    useLayoutStore.getState().setActiveWorkspace('flow')
    return mockCard.id
  },

  dispatchHelm: async (rawPrompt, rawOpts) => {
    const prompt = rawPrompt.trim()
    const opts = typeof rawOpts === 'string' ? { projectId: rawOpts } : rawOpts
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
          read_only: opts?.readOnly || undefined,
          pinned_skills:
            opts?.pinnedSkills && opts.pinnedSkills.length > 0 ? opts.pinnedSkills : undefined,
          bot_id: opts?.botId || undefined,
          images: images.length > 0 ? images : undefined,
          explicit_shortcut: opts?.explicitShortcut || undefined,
        })
        if (res.status === 'open_mindtree' && res.mindtree) {
          const snap = res.mindtree
          useMindTreeStore.setState((s) => ({
            trees: [snap.tree, ...s.trees.filter((t) => t.id !== snap.tree.id)],
            activeTreeId: snap.tree.id,
            snapshot: snap,
            selectedNodeId: snap.tree.root_node_id,
          }))
          useLayoutStore.getState().setMindTreeOverlayOpen(true)
          set({ dispatching: false, dispatchError: null })
          return null
        }

        const mappedRuns: V2RunRecord[] = []
        if (Array.isArray(res.runs) && res.runs.length > 0) {
          for (const rr of res.runs) {
            const mr = mapDaemonRun(rr)
            if (mr) mappedRuns.push(mr)
          }
        }
        const primaryRun =
          (res.run ? mapDaemonRun(res.run) : null) ??
          mappedRuns[0] ?? {
            id: String(res.run?.id ?? `run-${Date.now()}`),
            project_id: res.project_id ?? targetProjectId,
            project_name: res.project_name ?? opts?.projectName ?? targetProjectId,
            worktree_id: res.worktree_id ?? opts?.worktreeId ?? null,
            session_id: res.session_id ?? null,
            bot_id: opts?.botId ?? null,
            goal: prompt || '(image attachment)',
            dispatch_mode: dispatchMode,
            difficulty: dispatchDifficulty,
            model: liveRoute?.executor_id ?? 'auto',
            kripke: 'ungrounded',
            lifecycle: 'staged',
            created_at: new Date().toISOString(),
            sealed_at: null,
          }
        const allNewRuns =
          mappedRuns.length > 0 ? mappedRuns : [primaryRun]
        const newRunIds = new Set(allNewRuns.map((r) => r.id))

        const instantCard = res.card ? mapDaemonCard(res.card) : null
        set((s) => ({
          runs: [...allNewRuns, ...s.runs.filter((r) => !newRunIds.has(r.id))],
          cards: instantCard
            ? [instantCard, ...s.cards.filter((c) => c.id !== instantCard.id)]
            : s.cards,
          ...(instantCard ? { activeFlowCardId: instantCard.id } : {}),
          dispatching: false,
          dispatchError: null,
        }))
        if (!instantCard) {
          // Poll daemon while background worker run(s) are active so updates appear automatically.
          ensureDaemonPolling(get)
        }
        return instantCard ?? primaryRun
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

  openSessionInLiveChat: async (projectId, worktreeId, sessionId, returnCtx) => {
    if (returnCtx !== undefined) {
      useLayoutStore.getState().setReturnContext(returnCtx)
    }
    if (hasElectronBridge()) {
      let resolvedProjectId = projectId
      let resolvedWorktreeId = worktreeId
      if (sessionId) {
        try {
          const allSessions = await daemonRpc<AgentSessionRecord[]>('session.list', {})
          const match = allSessions.find((s) => s.id === sessionId)
          if (match) {
            resolvedProjectId = match.project_id || resolvedProjectId
            resolvedWorktreeId = match.worktree_id || resolvedWorktreeId
          }
        } catch {
          // Best-effort lookup; fall back to provided project/worktree IDs.
        }
      }
      const ws = useWorkspaceStore.getState()
      if (resolvedProjectId && resolvedProjectId !== ws.activeProjectId) {
        await ws.selectProject(resolvedProjectId)
      }
      if (resolvedWorktreeId) {
        useWorkspaceStore.getState().selectWorktree(resolvedWorktreeId)
      }
      const targetWt = resolvedWorktreeId ?? useWorkspaceStore.getState().activeWorktreeId
      if (targetWt) {
        await useSessionStore.getState().loadForWorktree(targetWt)
      }
      if (sessionId) {
        await useSessionStore.getState().selectSession(sessionId)
      }
    }
    useLayoutStore.getState().setActiveWorkspace('build')
  },

  openLiveChatForCard: (id) => {
    const card = get().cards.find((c) => c.id === id)
    if (!card) return
    void get().openSessionInLiveChat(
      card.project_id,
      card.worktree_id ?? null,
      card.session_id ?? null,
      {
        from: 'flow',
        cardId: card.id,
        taskKey: card.flow_card?.taskKey ?? card.id.slice(0, 8).toUpperCase(),
        title: card.title,
      },
    )
  },

  actOnCard: (id, action) => {
    void get().performCardAction(id, action)
  },

  answerForkCard: async (id, optionIndex, customText) => {
    const now = new Date().toISOString()
    const answerText = customText?.trim() || `Selected option #${optionIndex ?? 1}`
    set((s) => ({
      cards: s.cards.map((c) => {
        if (c.id !== id) return c
        const nextFlow = c.flow_card
          ? {
              ...c.flow_card,
              status: 'revising',
              putAside: undefined,
              thread: [...c.flow_card.thread, { role: 'human', text: answerText, createdAt: now }],
            }
          : undefined
        return {
          ...c,
          flow_card: nextFlow,
          replies: [...c.replies, { text: answerText, at: now, from: 'human' }],
          resolution: { status: 'revising', action: 'answer_fork', at: now, summary: answerText },
          updated_at: now,
        }
      }),
    }))
    if (hasElectronBridge()) {
      try {
        const res = await v2CardsAction({
          id,
          action: 'answer_fork',
          option_index: optionIndex,
          custom_text: customText,
        })
        const mapped = res.card ? mapDaemonCard(res.card as Record<string, unknown>) : null
        if (mapped) {
          set((s) => ({ cards: s.cards.map((c) => (c.id === id ? mapped : c)) }))
        }
        ensureDaemonPolling(get)
      } catch {
        // leave optimistic revising state visible until refresh
      }
    }
  },

  putAsideCard: async (id, opts) => {
    const now = new Date().toISOString()
    const putAside = {
      untilIso: opts?.untilIso,
      draftReply: opts?.draftReply,
      selectedOptionId: opts?.selectedOptionId,
    }
    set((s) => ({
      cards: s.cards.map((c) => {
        if (c.id !== id) return c
        return {
          ...c,
          remind_at: opts?.untilIso ?? c.remind_at,
          flow_card: c.flow_card ? { ...c.flow_card, status: 'put_aside', putAside } : undefined,
          updated_at: now,
        }
      }),
    }))
    if (hasElectronBridge()) {
      try {
        const res = await v2CardsAction({
          id,
          action: 'put_aside',
          until_iso: opts?.untilIso,
          draft_reply: opts?.draftReply,
          selected_option_id: opts?.selectedOptionId,
        })
        const mapped = res.card ? mapDaemonCard(res.card as Record<string, unknown>) : null
        if (mapped) {
          set((s) => ({ cards: s.cards.map((c) => (c.id === id ? mapped : c)) }))
        }
      } catch {
        // keep optimistic local state
      }
    }
  },

  saveCardPins: async (id, pins) => {
    const now = new Date().toISOString()
    set((s) => ({
      cards: s.cards.map((c) =>
        c.id === id && c.flow_card
          ? { ...c, flow_card: { ...c.flow_card, pinnedAnnotations: pins }, updated_at: now }
          : c,
      ),
    }))
    if (hasElectronBridge()) {
      try {
        const res = await v2CardsAction({
          id,
          action: 'save_pins',
          pinned_annotations: pins,
        })
        const mapped = res.card ? mapDaemonCard(res.card as Record<string, unknown>) : null
        if (mapped) {
          set((s) => ({ cards: s.cards.map((c) => (c.id === id ? mapped : c)) }))
        }
      } catch {
        // keep optimistic pins
      }
    }
  },

  executeOutboxCard: async (id, editedCommand, editedMessageMd, editedByHuman) => {
    const now = new Date().toISOString()
    set((s) => ({
      cards: s.cards.map((c) => {
        if (c.id !== id) return c
        return {
          ...c,
          status: 'approved',
          flow_card: c.flow_card
            ? {
                ...c.flow_card,
                status: 'merged',
                resolution: { action: 'execute_outbox', resolvedAt: now },
              }
            : undefined,
          updated_at: now,
        }
      }),
    }))
    if (hasElectronBridge()) {
      try {
        const res = await v2CardsAction({
          id,
          action: 'execute_outbox',
          edited_command: editedCommand,
          edited_message_md: editedMessageMd,
          edited_by_human: editedByHuman,
          run_command: true,
        })
        const mapped = res.card ? mapDaemonCard(res.card as Record<string, unknown>) : null
        if (mapped) {
          set((s) => ({ cards: s.cards.map((c) => (c.id === id ? mapped : c)) }))
        }
      } catch {
        // surface via refresh
        void get().refreshFromDaemon()
      }
    }
  },

  rerunBenchCard: async (id) => {
    if (!hasElectronBridge()) return
    try {
      const res = await v2CardsAction({ id, action: 'rerun_bench' })
      const mapped = res.card ? mapDaemonCard(res.card as Record<string, unknown>) : null
      if (mapped) {
        set((s) => ({ cards: s.cards.map((c) => (c.id === id ? mapped : c)) }))
      }
    } catch {
      // ignore gracefully
    }
  },

  resynthesizeCard: async (id) => {
    if (!hasElectronBridge()) return
    try {
      await v2CardsResynthesize({ card_id: id })
      await get().refreshFromDaemon()
    } catch {
      // keep existing card state if daemon cannot resynthesize right now
    }
  },

  verifyCard: async (id) => {
    const now = new Date().toISOString()
    set((s) => ({
      cards: s.cards.map((c) => {
        if (c.id !== id || !c.flow_card) return c
        return {
          ...c,
          flow_card: {
            ...c.flow_card,
            hydrated: {
              ...c.flow_card.hydrated,
              verificationReview: {
                status: 'running',
                verdict: 'pending',
                answeredPrompt: false,
                reviewerModel: c.summary.header.reviewer_model ?? 'orthogonal reviewer',
                reviewerFamily: 'orthogonal',
                summary: 'Independently checking worker output against your prompt…',
                gaps: [],
                verifiedAt: now,
              },
            },
          },
        }
      }),
    }))

    if (!hasElectronBridge()) {
      window.setTimeout(() => {
        set((s) => ({
          cards: s.cards.map((c) => {
            if (c.id !== id || !c.flow_card) return c
            const isForkNoDiff =
              c.flow_card.kind === 'decision_fork' && (c.changed_file_stats?.length ?? 0) === 0
            return {
              ...c,
              flow_card: {
                ...c.flow_card,
                hydrated: {
                  ...c.flow_card.hydrated,
                  verificationReview: {
                    status: 'done',
                    verdict: isForkNoDiff ? 'misaligned' : 'aligned',
                    answeredPrompt: true,
                    reviewerModel: 'DeepSeek V4.1 Flash',
                    reviewerFamily: 'deepseek',
                    summary: isForkNoDiff
                      ? 'Worker answered your question without modifying files; Briefing is a better fit than Decision Fork.'
                      : 'Independent check confirms the card summary aligns with the worker report and evidence.',
                    gaps: isForkNoDiff ? ['Card kind was decision_fork on a read-only run'] : [],
                    suggestedKind: isForkNoDiff ? 'briefing' : undefined,
                    verifiedAt: new Date().toISOString(),
                  },
                },
              },
            }
          }),
        }))
      }, 350)
      return
    }

    try {
      await v2CardsVerify({ card_id: id, auto_reclassify: true })
      await get().refreshFromDaemon()
      ensureDaemonPolling(get)
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Verification request failed.'
      set((s) => ({
        cards: s.cards.map((c) => {
          if (c.id !== id || !c.flow_card) return c
          return {
            ...c,
            flow_card: {
              ...c.flow_card,
              hydrated: {
                ...c.flow_card.hydrated,
                verificationReview: {
                  status: 'error',
                  verdict: 'error',
                  answeredPrompt: false,
                  reviewerModel: c.summary.header.reviewer_model ?? 'reviewer',
                  reviewerFamily: 'orthogonal',
                  summary: msg,
                  gaps: [],
                  verifiedAt: new Date().toISOString(),
                },
              },
            },
          }
        }),
      }))
    }
  },

  reclassifyCard: async (id, targetKind) => {
    set((s) => ({
      cards: s.cards.map((c) => {
        if (c.id !== id || !c.flow_card) return c
        const fc = c.flow_card
        const headline =
          fc.capsule.kind === 'decision_fork'
            ? fc.capsule.discovery || fc.title
            : fc.capsule.kind === 'merge_lite'
              ? fc.capsule.impact || fc.title
              : fc.title
        const suggestedNext =
          fc.capsule.kind === 'decision_fork'
            ? fc.capsule.options.slice(0, 4).map((o) => o.title)
            : []
        return {
          ...c,
          archetype: 'note',
          severity: 'green',
          flow_card: {
            ...fc,
            kind: targetKind,
            capsule: {
              kind: 'briefing',
              headline,
              highlights: fc.hydrated.whatChanged ?? [],
              suggested_next: suggestedNext,
            },
          },
        }
      }),
    }))

    if (!hasElectronBridge()) return
    try {
      await v2CardsReclassify({ card_id: id, target_kind: targetKind })
      await get().refreshFromDaemon()
    } catch {
      void get().refreshFromDaemon()
    }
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
            flow_card: c.flow_card ? { ...c.flow_card, status: 'discarded' } : undefined,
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
            flow_card: c.flow_card
              ? {
                  ...c.flow_card,
                  status: 'merged',
                  resolution: {
                    action: c.isolated_worktree ? 'merge' : 'mark_done',
                    commitSha: c.isolated_worktree ? 'd91a4f8' : undefined,
                    resolvedAt: now,
                  },
                }
              : undefined,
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
              flow_card: c.flow_card
                ? {
                    ...c.flow_card,
                    status: 'revising',
                    thread: [...c.flow_card.thread, { role: 'human', text: clean, createdAt: now }],
                  }
                : undefined,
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
