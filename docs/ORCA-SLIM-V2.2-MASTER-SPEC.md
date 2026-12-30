# Orca Slim v2 Master Specification: Minimal Flow Deck, Copilot CLI 1.0.129 & High-Density Liquid Glass UI

> **Status:** **SHIPPED (v2.2+)** on branch `orca-slim-v2` (through `c177252`) — Phases 1–5, Wave A pruning, and Minimalist Win11 Mica Liquid Glass UI are live.
> **Applies to:** `d:\Workspace\copilot` (Base Copilot v7) and `d:\Workspace\orca-slim` (Rust Daemon + Electron Desktop Shell)
> **Target Runtime:** GitHub Copilot CLI `v1.0.129+` via `orca-acp` (`copilot --acp`), Windows 11 Desktop First (macOS/Linux parity)
> **Design System Authority:** [`DESIGN.md`](../DESIGN.md) ([`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec) — Minimalist High-Density Electron Adaptation)

> [!NOTE]
> **Shipped v2.2+ Deltas (beyond the original spec below):**
> - **3-Stage Spatial Shell:** Added **Helm Command** as a full driver-seat stage beside **Flow Deck** and **Focus Workbench** (`Ctrl+Tab` Stage Ribbon, adaptive AGY-style `HistoryTickRail`, clickable Running pills). Project switching and `+ Add Project` live exclusively in Helm (not top chrome).
> - **6th Card Template & Verification:** Added **`briefing`** (for read-only `/ask` & `@ea` runs), **`Card | Full Report`** toggle, orthogonal **`Re-Verify` (`v2.cards.verify`)**, and template **`Reclassify` (`v2.cards.reclassify`)**.
> - **Intake & Native `@bot` Routing:** Added **`/jira KEY`** (`UntrustedExternal` + `issue-triage`/`sre-diagnostics`), **`/all`** cross-project worktree audit (`v2.ops.worktree_audit`), and native **`@ea`/`@lead`/`@worker`** persona routing in Helm (`@ea` forces `read_only = true`).
> - **Weekly Review & Dead-Code Pruning:** Added **`WeeklyReviewPanel`** (4-tier memory promotion: `STATE.md` → repo `AGENTS.md` → `SKILL.md` → Soul/Rule), retired the Multi-Bot War Room split-brain, merged `orca.db` into `orca-core.db` (`v2_runs`/`v2_notes`/`v2_cards`), removed `Sanguo`, `RewindCheckpointService`, `v2.first_mate.dispatch`, and `3-Way Tournament`, and pruned 11k+ lines of v1 dead code.
> - **Minimalist Win11 Mica Liquid Glass:** Frameless `38px` `titleBarOverlay` + `backgroundMaterial: 'mica'`, calm translucent panes (`0.66` dark / `0.72` light), 1-Primary-CTA hierarchy, permanently visible `@bot` & `Easy | Med | Hard` in Helm with quiet `Options` popover, contextual `Inspect DAG` capsule, and **26/26** passing headless visual checks (`nestedGlass === 0`).
> - See live reference docs: [README.md](../README.md) · [ARCHITECTURE.md](ARCHITECTURE.md) · [COPILOT-INTEGRATION.md](COPILOT-INTEGRATION.md) · [DUAL-MODE-COPILOT.md](DUAL-MODE-COPILOT.md) · [EXPERIENCE-COMPILER.md](EXPERIENCE-COMPILER.md).

---

## Locked Product Decisions (v2.2 Decision Record)

| # | Area | Decision | Rationale & Impact |
|---|---|---|---|
| **1** | Auto-detected models (`v2.models.catalog`) & Model Routing (`v2.routing.get/save`, `ModelRoutingTab`) | **KEEP** | Preserves live Copilot model auto-upgrade detection (`gpt-6.1-sol` -> newer releases) and UI routing overrides backed by `orca-daemon.toml`. |
| **2** | Bot Studio (`BotStudioPanel`, `bot.studio.*`) & Skills Manager (`SkillsTab`, `skill.save/set_status/load`) | **KEEP** | Preserves grouped Skills/MCPs multi-select, SOUL/MEMORY full editor modal, and live skill lifecycle editing inside Settings. |
| **3** | Antigravity (`agy acp` & `AgyBrainObserver`) | **KEEP** | Retains multi-provider ACP compatibility. Gate Copilot `1.0.129`-only features (`_session/steering`, `github.com/copilot/sessionEvent`, `fusionTier`, etc.) behind runtime capability checks (`initialize._meta`). |
| **4** | Hidden `Sanguo` Theme (`SanguoArt.tsx`, `.sanguo` CSS, `toggleSanguoTheme`) | **REMOVE** | Eliminates the 3rd theme branch from `layoutStore.ts`, `tokens.css`, `scripts/visual-check.mjs`, and `scripts/review-packs/`. Code removal lands in **Phase 4** alongside the Liquid Glass token swap. |
| **5** | Design System & Radius Grammar (`DESIGN.md`) | **AMEND** | Formally amends `DESIGN.md` from Fluent 2 to [`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec) (concentric continuous radii, zero glass-on-glass, single-layer matte insets, `.dark` / `.light` classes, 4-tier accessibility fallback). |

---

## Executive Summary & Architectural North Star

Orca Slim v2 already leads open-source multi-agent orchestrators on its core moats: single-brain memory isolation (`"memory": false` + `orca-memory` MCP + bounded `<!-- orca-soul -->` tail), cache-safe `PromptIR` tiers (`ImmutableKernel -> SessionStable -> TurnDelta`), closed-loop 0-LLM Experience Compilation with verbatim `check_quote_gate()` and self-pruning GC, Windows `share_mode(0)` dual-mode CLI lock arbitration, and deterministic worktree merge verification (`helm/<run_id>`).

This v2.2 spec targets **fluidity, lower token burn, and zero broken contracts** across four coordinated upgrades:

1. **Stay on `orca-acp` and exploit verified Copilot CLI `1.0.129` capabilities natively:** Do not migrate to GitHub Copilot SDK. Fix blanket `high`-effort token burn, enable `programmaticToolCalling`, tune subagent effort tiers, add `"workspaceIndependent": true` to `orca-memory`, short-circuit `PostToolUse` for headless bots while preserving interactive `Stop` gates, and capture `platform/1.0.129/`.
2. **Surgical pruning without losing kept capabilities:** Prune `RewindCheckpointService`, `V2Store::normalize_legacy_records`, `v2.first_mate.dispatch`, `3-Way Tournament`, legacy top-level views (`Triage`, `Fleet`, `War Room`, `BotScorecardPanel`, `Memory`), and the `Sanguo` theme. Merge `orca.db`'s 3 event-sourced tables safely into `orca-core.db` as `v2_runs`, `v2_notes`, `v2_cards` (avoiding collision with legacy `runs`). Retain `agy acp`, model catalog/routing, and Bot Studio / Skills UI per Decisions #1–#3.
3. **Collapse 7 workspaces into 4 coherent surfaces (2 primary + 2 on-demand overlays):** Merge Home, Mailbox, and Triage into **Flow Deck** (with a topbar Project Switcher + `+ Add Project` pill), evolve Build into **Focus Workbench**, demote **Campaign Live DAG** to a lazy right drawer, and house `Project Config`, `Hooks & Guardrails`, `Model Routing`, and `Skills & Bots` beside **All Copilot Sessions** inside the Settings & Sessions Modal.
4. **Standardize 5 polymorphic low-token Decision Card templates + durable `decision_fork` in High-Density Duoasa Liquid Glass:** Split card assembly into ~85% deterministic Rust host hydration (0 LLM tokens, path-confined) and ~15% word-capped `WorkerCardCapsule` outputs (0–160 tokens, 0 vision tokens, no extra summarizer call).

### Summary of Corrections Applied Over v2.1
- Replaced non-existent `--fusion-tier` CLI flag with verified `--auto-tier <preference>` and `settings.json` `fusionTier`.
- Documented `/add-dir <dir> --save` as an interactive slash command (not a CLI spawn flag).
- Fixed skill relocation path from invalid `.copilot/skills/` to Copilot `1.0.129`-discovered **`.github/skills/`** (or `.agents/skills/` / `.claude/skills/`).
- Preserved `PostToolUse` for interactive CLI `Stop` verification gates while adding an `ORCA_BOT_ROLE` zero-cost short-circuit for headless Orca bots.
- Renamed merged `orca.db` tables to `v2_runs`, `v2_notes`, `v2_cards` and rewrote `rebuild_db()` to run an in-place transaction inside `orca-core.db` instead of deleting the DB file.
- Kept `session/cancel` for hard stops/discards/timeouts; added `_session/steering` strictly for mid-turn nudges gated by `initialize._meta.steering.supported`.
- Added `github.com/copilot/sessionEvent` foreground-activity subscription so attached async shells do not stall card synthesis.
- Replaced long-lived `elicitation/create` for headless `decision_fork` with a durable `SuspendedSessionRegistry` + `--resume` / recovery-session fallback.
- Fixed `FlowCard` / `WorkerCardCapsule` `"watchdog"` type mismatch and added missing extension fields (`projectId`, `isolatedWorktree`, `status`, `resolution`, `putAside`, `obligations`, `pinnedAnnotations`, `thread`).
- Aligned all Liquid Glass CSS selectors with `.dark` / `.light` classes (matching `layoutStore.ts` & `visual-check.mjs`), added DPI-gated hairlines (`1px` / `0.5px @ >=1.5dppx`), `data-window-maximized="true"` radius handling, and mobile bottom-nav replacement.

---

## Part 1: Copilot CLI 1.0.129 Configuration & Runtime Optimization

### 1.1 Why Stay on `orca-acp` (Skip Copilot SDK Migration)
- `orca-acp` already implements `WarmAcpPool`, Windows `share_mode(0)` `.session-operation-locks` arbitration, `AcpTurnGuard`, `CopilotNativeObserver`, stale-session follow-up recovery, and dual-mode Chat `<->` `copilot --resume <id>` parity.
- `copilot --acp` natively accepts `--available-tools` / `--excluded-tools` at spawn time and exposes `_session/steering` when `initialize` returns `_meta.steering.supported: true`.
- Command `PreToolUse` hooks are fail-closed on errors/non-zero exits (reinforced by `tools/deploy.py`'s live canary test), so the remaining hook bottleneck is Windows process-spawn latency rather than fail-open risk.

### 1.2 Verified Copilot CLI 1.0.129 Flags & Config Keys
| Feature | Verified `1.0.129` Form | Notes |
|---|---|---|
| Auto routing profile | CLI `--auto-tier <preference>` or `COPILOT_AUTO_TIER` (`efficiency\|balance\|intelligence`) | Replaces v2.1's non-existent `--fusion-tier` flag. |
| Copilot Fusion tier | `settings.json` `"fusionTier": "standard" \| "high" \| "max"` (or `copilot config fusionTier <tier>`) | Managed org settings may override. |
| Programmatic tool calling | `settings.json` `"programmaticToolCalling": true` | Exposes `run_program` tool; include `run_program` in `--available-tools` when enabled. |
| Reasoning summaries | `settings.json` `"reasoningSummary": "concise"` | Supported in `1.0.129` (`copilot help config`). |
| Deferred tool search | `settings.json` `"toolSearch": false` | Keep `false` while only the 4-tool `orca-memory` MCP is mounted; flip to `true` only if large multi-tool MCP servers (Jira/OpenShift) are added. |
| Voice dictation hint | `settings.json` `"voice": { "enabled": true, "selectedModel": "...", "language": "en" }` | Omit `"language"` if dictating full sentences across Mandarin and English. |
| Project skill discovery | `.github/skills/`, `.agents/skills/`, `.claude/skills/` | Personal-only: `~/.copilot/skills/` (`$COPILOT_HOME/skills`). **`.copilot/skills/` is NOT discovered as a project skill folder.** |
| Persistent folder access | Interactive `/add-dir <dir> --save` | CLI spawn flag is `--add-dir <dir>` **without** `--save`. |
| Mid-turn steering | ACP `_session/steering` (`{ sessionId, prompt }`) | Returns `{ outcome: "injected" }` while a prompt is running, or `{ outcome: "promptRequired", reason: "noRunningTurn" }` when idle. |
| Foreground activity events | `initialize` opt-in `_meta["github.com/copilot"].events`: `["assistant.turn_start", "assistant.idle", "session.idle"]` | Emits `github.com/copilot/sessionEvent`. Subagent events carry `params.agentId`. |

### 1.3 Tuned `d:\Workspace\copilot\settings.json`
```json
{
  "autoUpdate": false,
  "memory": false,
  "model": "magpie/workbuddy-ai/hy4.1-flash",
  "effortLevel": "medium",
  "reasoningSummary": "concise",
  "contextTier": "default",
  "programmaticToolCalling": true,
  "toolSearch": false,
  "dynamicRetrieval": {
    "skills": true
  },
  "subagents": {
    "agents": {
      "explore": {
        "model": "magpie/workbuddy-ai/hy4.1-flash",
        "providerId": "copilot",
        "effortLevel": "low",
        "contextTier": "default"
      },
      "task": {
        "model": "magpie/workbuddy-ai/hy4.1-flash",
        "providerId": "copilot",
        "effortLevel": "low",
        "contextTier": "default"
      },
      "general-purpose": {
        "model": "magpie/workbuddy-ai/deepseek-v4.1-flash",
        "providerId": "copilot",
        "effortLevel": "medium",
        "contextTier": "default"
      },
      "research": {
        "model": "magpie/workbuddy-ai/deepseek-v4.1-flash",
        "providerId": "copilot",
        "effortLevel": "medium",
        "contextTier": "default"
      },
      "code-review": {
        "model": "magpie/workbuddy-ai/minimax-m4",
        "providerId": "copilot",
        "effortLevel": "high",
        "contextTier": "default"
      },
      "security-review": {
        "model": "magpie/workbuddy-ai/minimax-m4",
        "providerId": "copilot",
        "effortLevel": "high",
        "contextTier": "long_context"
      }
    }
  },
  "disabledSkills": [
    "setup-local-sdk",
    "customize-cloud-agent",
    "github-pr-media",
    "pr-stack",
    "msbuild",
    "world-harness",
    "frontend-slides",
    "ui-ux-pro-max"
  ],
  "disabledMcpServers": [
    "github-mcp-server",
    "io.modelcontextprotocol.anonymous/gitlab-com"
  ],
  "voice": {
    "enabled": true,
    "selectedModel": "nemotron-3.5-asr-streaming-0.6b-generic-cpu:3",
    "language": "en"
  }
}
```
> **Skill token savings:** Disabling `world-harness`, `frontend-slides`, and `ui-ux-pro-max` in `settings.json` `disabledSkills` shaves ~314 always-on frontmatter tokens from every session while keeping `d:\Workspace\copilot\tools\test_skill_scripts.py` green. When a specific repo needs one of those packs, install it into that repo's **`.github/skills/`** (or enable it explicitly).

### 1.4 Tuned Machine-Local `~/.copilot/mcp-config.json`
```json
{
  "mcpServers": {
    "orca-memory": {
      "type": "stdio",
      "command": "d:\\Workspace\\orca-slim\\target\\release\\orca-cli.exe",
      "args": ["--endpoint", "\\\\.\\pipe\\orca-slim-daemon", "mcp-memory"],
      "tools": ["*"],
      "workspaceIndependent": true
    }
  }
}
```
- Verified accepted cleanly by `copilot mcp list` and `copilot mcp get orca-memory` on `1.0.129` (exit 0).
- Note: `workspaceIndependent` is undocumented in `1.0.129`'s `copilot help mcp` / `help config`; monitor `orca-memory` process count across linked worktrees after enabling to confirm pooling behavior.

### 1.5 Runtime, Hook & Hygiene Rules
- **Safe `PostToolUse` optimization:** Do **not** delete `PostToolUse` from `hooks/guardrails.json`. Interactive CLI sessions depend on `post-tool` (`record_activity()` in `copilot_hook_guard.py`) to populate `tool-state-<sid>.json` for the interactive `Stop` verification gate. Instead, keep `PostToolUse` and short-circuit immediately when `ORCA_BOT_ROLE` is set (`if ($env:ORCA_BOT_ROLE) { '{}'; exit 0 }` / `if [ -n "${ORCA_BOT_ROLE:-}" ]; then echo '{}'; exit 0; fi`).
- **Single-source parity for optional Rust `orca-cli hook-guard` (Phase 2):** Porting `PreToolUse` from Python to Rust (`orca-cli.exe hook-guard`, ~310 ms -> <10 ms) must preserve all 8 rule modules in `hooks/guard_rules/`, `modes.py` parity, and `deploy.py` canary behavior. Either load a shared declarative JSON/TOML ruleset from both Python and Rust, or port the full `hooks/test_*.py` test-vector suite verbatim into Rust unit tests enforced in CI before deprecating the Python hot path.
- **Profile-scoped `--available-tools` (strict allowlist):** Before passing `--available-tools` for `readonly-diag`, `issue-triage`, or `Independent Critic`, run a live `copilot --acp` tool-manifest probe on `1.0.129` and snapshot the exact advertised tool names (including `run_program` and `orca-work` MCP tool names) under `d:\Workspace\copilot\platform\1.0.129\`. Misspelling a single tool name silently strips it from the worker. `WarmAcpPool`'s `cmd_sha256` already hashes full `bin + args`, partitioning pooled processes automatically; add an explicit `tool_profile: Option<String>` field on `WarmPoolKey` for debug logs and metrics.
- **Immediate ACP suspension on `[ORCA_SUSPEND_FOR_CARD]`:** Under `PermissionMode::FullAccess`, intercept `[ORCA_SUSPEND_FOR_CARD]` and move the session to `SuspendedSessionRegistry` (see §4.3) so the worker stops immediately instead of burning 2–3 retry turns.
- **Unified ledger & critic drift cleanup:**
  - Standardize on `orca-memory` MCP first and `ORCA_LEDGER_DIR` -> `~/.orca-slim/memory/` (removing split-brain default `C:\WorkSpace\wiki\ledger\`; `guardrails.json` checks `ORCA_LEDGER_DIR`, then `LEDGER_HOME`, then `~/.orca-slim/memory`, and skips cleanly when `ledger.py` is absent).
  - Replace lingering `gpt-6.2-sol` references in `d:\Workspace\copilot\skills\critic\SKILL.md` and `v7-architecture.md` with `minimax-m4`.
  - Capture the live platform snapshot with `python tools/validate_setup.py --platform --accept` (writes `platform/1.0.129/*.txt` and updates `platform/validated.json`).

---

## Part 2: Revised Surgical Pruning & Storage Architecture (`d:\Workspace\orca-slim`)

### 2.1 Kept Capabilities (Per Decisions #1–#3 + Core Moats)
| Capability | Status | Implementation Rule |
|---|---|---|
| `agy acp` & `AgyBrainObserver` | **KEEP** | Gate Copilot `1.0.129`-only protocol extensions (`_session/steering`, `github.com/copilot/sessionEvent`, `fusionTier`) behind `initialize._meta` capability checks / `AgentKind`. |
| `v2.models.catalog`, `v2.routing.get/save`, `ModelRoutingTab` | **KEEP** | Retain live Copilot model auto-discovery (handling `gpt-6.1-sol` -> newer upgrades and retired-model fallback) and UI routing overrides persisted to `orca-daemon.toml`. |
| `BotStudioPanel`, `SkillsTab`, `skill.save/set_status/load`, `bot.studio.*` | **KEEP** | Mount cleanly inside the Settings Modal (`Skills & Bots` tab) with live hot reload and existing grouped Skills/MCPs multi-select + SOUL/MEMORY modal. |
| `session/cancel` (`transport.rs:761`) | **KEEP** | Required for hard stops, user Discards, aborts, and timeouts. `_session/steering` only injects text into running turns and cannot cancel them. |
| Core Moats (`PromptIR`, `WarmAcpPool`, `card_synthesis.rs`, `trajectory_harvester.rs`, `consolidator.rs`, `memory_lifecycle.rs`, `orca-workspace`, `eval_toolchain`) | **KEEP** | Primary throughput, cache-efficiency, and anti-rot advantages. |

### 2.2 Pruned / Simplified Scope
| Target | Action | Rationale |
|---|---|---|
| `orca-acp`: `RewindCheckpointService` | **DELETE** | Replaced by disposable `helm/<run_id>` worktrees and Copilot CLI per-turn `/rewind`. |
| `orca-acp`: mid-turn cancel/restart steering helper | **SIMPLIFY** | When `initialize._meta.steering.supported == true`, route mid-turn nudges through `_session/steering`; keep cancel/restart fallback only for providers without steering support (e.g. `agy acp`). |
| `orca-daemon`: `V2Store::normalize_legacy_records` | **DELETE** (post-migration) | One-off migration for legacy name-keyed `project_id`s and `> First Mate >` breadcrumbs. |
| `orca-daemon`: `native_sync.rs` crash-healing heuristics | **SIMPLIFY (~50%)** | Keep Windows `share_mode(0)` lock check (`is_copilot_cli_session_locked`), `AcpTurnGuard`, and `events.jsonl` byte watermark. |
| `orca-daemon`: `ledger.rs` legacy dual-path fallback | **SIMPLIFY** | Standardize solely on `ORCA_LEDGER_DIR` -> `~/.orca-slim/memory/`. |
| `orca-context`: multi-path skill scanner | **SIMPLIFY** | Follow Copilot `1.0.129` project roots (`.github/skills/`, `.agents/skills/`, `.claude/skills/`) + `~/.copilot/skills/` + `skills_fts`. |
| `v2.first_mate.dispatch` alias | **DELETE** | Keep canonical `v2.helm.dispatch`. |
| `3-Way Tournament` dispatch mode | **DELETE** | Triples credit burn and human review load. |
| Top-level `Triage`, `Fleet`, `War Room`, `BotScorecardPanel`, `Memory` tabs | **DELETE** | All actionable items converge into Flow Deck; bot/skill editing lives inside Settings. |
| Hidden `Sanguo` theme (`SanguoArt.tsx`, `.sanguo` CSS, `toggleSanguoTheme`, `review-packs` branch) | **DELETE** (Phase 4) | Decision #4: standardize strictly on `.dark` and `.light`. |
| `CampaignDagView` | **DEMOTE** to Overlay Drawer | Lazy-mount only from `Inspect DAG` or clicking a tripped 2-Strike Watchdog card. |
| `ExperiencePulseBar` manual `Pin` / `Keep` | **SILENCE** | Let `STATE.md`, quote-gated `fail_fix` (45d TTL), and daily GC run silently; surface only `Approve to Soul` and `Graduate to Rule`. |

### 2.3 Safe `orca.db` -> `orca-core.db` Merge & Non-Destructive `--rebuild-db`
> **Critical collision fixed from v2.1:** `crates/orca-storage/src/core_db.rs:85` **already defines** `CREATE TABLE IF NOT EXISTS runs (id, project_id, worktree_id, goal_text, status, created_at)`, which is incompatible with `crates/orca-daemon/src/store.rs:15`'s 27-column `runs` table. Furthermore, `store::rebuild_db()` currently deletes and replaces the entire DB file — pointing it at `orca-core.db` would wipe `projects`, `worktrees`, `agent_sessions`, and `action_outbox`.

**Required Merge Contract:**
1. Create the 3 event-sourced tables inside `orca-core.db` using non-colliding names: **`v2_runs`**, **`v2_notes`**, and **`v2_cards`** (plus matching `idx_v2_*` indexes).
2. Add a one-time idempotent migration that detects an existing `orca.db`, copies `runs -> v2_runs`, `notes -> v2_notes`, `cards -> v2_cards` in a single transaction, verifies row counts, and renames `orca.db` to `orca.db.migrated.bak`.
3. Rewrite `rebuild_db()` to execute strictly **in place** inside `orca-core.db`:
   ```sql
   BEGIN IMMEDIATE;
   DELETE FROM v2_cards;
   DELETE FROM v2_notes;
   DELETE FROM v2_runs;
   -- replay sorted projects/*/events.jsonl into v2_runs / v2_notes / v2_cards
   COMMIT;
   ```
   **NEVER** delete, unlink, or rename `orca-core.db` during `--rebuild-db`.
4. Final storage topology: **2 SQLite files** — `orca-core.db` (durable truth + `v2_*` projections) and rebuildable `orca-index.db` (FTS/vector index).

---

## Part 3: 4-Screen App Architecture & Interaction Model

The desktop app collapses to **2 primary workspaces** + **2 on-demand overlays**:

### Global Keyboard-First Flow
- `Ctrl+K` — Focus **Ask Helm** command bar from anywhere; paste screenshots/files (`Ctrl+V`), toggle `Direct | Campaign`, press `Enter` to dispatch an isolated `helm/<run_id>` worktree silently without stealing focus from the current card.
- `Ctrl+P` — Open **Project Switcher** popover (or jump to `+ Add Project`).
- `J` / `K` or `↑` / `↓` — Traverse Priority Queue. Newly arriving cards queue behind the active card sorted by urgency (`Watchdog` / `Gate` urgent first, then oldest first) so focus is never hijacked.
- `1`–`4` — Select option tiles on a mid-task `decision_fork` card (live-highlighting the corresponding row in the Forensic Trade-Off Matrix).
- `Ctrl+Enter` — Execute primary card action (`Approve & Merge`, `Confirm #N & Resume`, `Approve & Execute`, or `Acknowledge`).
- `Ctrl+Shift+M` — **Put Aside** (defers card while persisting `draftReply`, `selectedOptionId`, and optional `untilIso`).
- `Ctrl+L` — **Live Chat** (opens **Focus Workbench** bound directly to the card's `sessionId` and worktree).
- `Ctrl+Shift+E` — **Zero-History Escape Hatch** (available on halted 2-Strike Watchdog slices).
- `Esc` — Dismiss any active drawer/modal and restore focus cleanly.

### Screen 1: Flow Deck *(Default Surface — Replaces Home + Mailbox + Triage)*
- **Top Chrome (`38px`):** Orca icon, **Project Switcher pill** (`All Projects ▾` / active project name + count badge, popover footer includes **`+ Add Project`**), centered floating glass capsule switcher (`Flow Deck` | `Focus Workbench`), quiet `Copilot 1.0.129` status pill, and single Settings icon. **No `44px` Left Activity Rail.**
- **Mobile Bottom Segmented Nav (`<= 639px`):** Replaces the removed Activity Rail on compact viewports with a docked bottom safe-area capsule (`Flow | Focus | Sessions`, `44px` touch targets, `env(safe-area-inset-bottom)`).
- **Ask Helm Bar:** Compact full-width dispatch input directly under top chrome with `Direct | Campaign` toggle and active routing tier pill (clickable to jump straight to Settings -> `Model Routing`).
- **Left Priority Queue Rail (`260px`):** Single-layer matte inset column separated by hairlines displaying color-coded items (`Merge` emerald, `Perf` cyan/emerald, `Visual UI` cyan, `Outbox` violet, `Decision/Gate` blue, `Watchdog` amber) plus a quiet **`RUNNING IN BACKGROUND (N)`** footer with tabular progress percentages.
- **Right Decision Stage (`62%` Primary Left / `38%` Forensic Right):** Renders one active card at a time across the 5 polymorphic templates (+ `watchdog`). Raw logs stay strictly off-card.
- **Bottom Experience Pulse Strip:** Hidden when idle; surfaces only **`Approve to Soul`** (capped at 12 rules) or **`Graduate to Rule`** (`helped >= 5` / `used >= 5`).

### Screen 2: Focus Workbench *(On-Demand Hands-On Surface — Evolved Build)*
- **Asymmetric `42% / 58%` Split:**
  - **Left (`42%`):** `AgentChatPanel` bound to the active card's `sessionId` and worktree, showing single-line expandable tool pills (`grep`, `edit`, `dotnet test`, `fails-on-base`), `STATE.md` status pill, and bottom **`Steer active turn without restarting...`** composer powered by `_session/steering` (when advertised by provider).
  - **Right (`58%`):** Slim `Changed Files` list beside a tall Unified Diff Inspector with tabular line numbers and inline review comments.
- **Bottom Docked Dual-Mode Terminal:** Compact PTY running `copilot --resume <native_id>` with `Dual-Mode Synced` pill, guarded by Windows `share_mode(0)` lock arbitration and live `CopilotNativeObserver` tailing.
- **Header Extra:** **`Inspect DAG`** glass pill when the session belongs to a multi-slice Campaign.

### Screen 3: Campaign Live DAG Inspect Drawer *(On-Demand Overlay)*
- Lazy-mounted right-side drawer opened from `Inspect DAG` or clicking a **2-Strike Watchdog** card.
- Displays Campaign title, tabular Credit meter (`18.4 / 40 Credits`), horizontal node graph (`Completed`, `Running`, `Halted — 2-Strike`), repeated error signature, **`Zero-History Escape Hatch`** (`Ctrl+Shift+E`), and **`Open Worktree Chat`** (`Ctrl+L`).

### Screen 4: Settings & All Copilot Sessions Modal *(On-Demand Overlay)*
- **Left Half (4 Concise Tabs — Updated for Decisions #1–#2):**
  1. `Project Config`: Workspace root, `app_tier` (`A`/`B`/`C`), `active_epoch_sha`, `orca-memory` MCP health, `+ Add Project` / Folder Workspace flag.
  2. `Hooks & Guardrails`: `PreToolUse` Layer-0 rule modes (`push`, `force_push`, `bulk_delete`, `mr_write`, `secret_read`), `deploy.py` **`Canary Verified`** badge, **`PostToolUse` bot short-circuit** status, and read-only config links (`orca-daemon.toml`, `~/.orca-slim/memory/`).
  3. `Model Routing` *(kept `ModelRoutingTab`)*: Live auto-detected Copilot model catalog (`v2.models.catalog`), auto-upgrade tracking, and role routing overrides (`v2.routing.get/save`).
  4. `Skills & Bots` *(kept `SkillsTab` + `BotStudioPanel`)*: Grouped Skills/MCPs multi-select, SOUL/MEMORY full editor modal, and live skill lifecycle toggles.
- **Right Half (`All Copilot Sessions`):** Unified searchable catalog across `orca-core.db` and `~/.copilot/session-state/`, hiding `< 4 KB` empty/temp sessions behind `Show empty & temp`, with inline atomic `workspace.yaml` renaming and instant Focus Workbench switching.

### First-Class Environment Degradation Rules
- **Non-Git Folder Workspaces (`isolatedWorktree: false`):** Hide `helm/<run_id>` branch, merge-SHA, and `Approve & Merge` chrome; present **`Mark Done`** / **`Inspect Changes`** instead of attempting `git worktree` / `git diff base..head`.
- **Remote Hosts:** Never assume local `fs::read_to_string` for `anchor` snippets, diffs, PNGs, or benchmark JSONs. Route all host hydration reads through the existing workspace/host transport abstraction.

---

## Part 4: Polymorphic 5-Template Flow Cards & Durable `decision_fork`

### 4.1 Core Principles: Management by Exception & Zero Extra Summarizer Calls
1. **Collapse green, amplify exceptions:** Passing checks compress into clickable 1-line pills (`3 files (+64 -2)`, `14/14 Tests Passed (fails-on-base)`, `Critic: MiniMax Passed`). Failed checks, `SILENT DECISION`, amber `UNCHECKED` gaps (Kripke `Unknown`), and human-only `AFTER MERGE` obligations stay permanently visible.
2. **~85% Host-Hydrated (0 Tokens) / ~15% Worker Micro-Capsule (0–160 Tokens):** Rust reads diffs, test counts, benchmark math, screenshots, and code anchors directly from disk/git/SQLite. Never call a second summarizer LLM after a run finishes (reserve `hy4.1-flash` `low`-effort capped at `max_tokens: 180` strictly as a prose-rescue fallback).

### 4.2 The 5 Polymorphic Card Templates (+ Host Watchdog)
| Template Kind | Left `62%` Decision Stage | Right `38%` Forensic Rail | Host Hydration (0 Tokens) | Worker Micro-Capsule | Est. Tokens |
|---|---|---|---|---|---|
| **`merge_lite`** | Proof strip (3 clickable pills) + 1-line `IMPACT` + `SILENT DECISION` + amber `UNCHECKED` + `AFTER MERGE` (`Ask Helm`) + revise box + `Approve & Merge` (or `Mark Done` for non-git) | 7-Axis Risk Radar + Touched Files & 4-line diff peek + Run Telemetry | `git diff --stat`, hunk peek, exit codes, risk radar, timings & credits | `impact` (<=15w), `silent_decision` (<=15w), `unchecked` (<=15w), `after_merge` (<=12w) | ~70–100 |
| **`decision_fork`** | `Paused Mid-Task` pill + `FOUND AT file:line` + 2x2 option grid (`1`–`4`, `Recommended`, `+ gets`, `- trade_off`) + `Something else?` + `Confirm #N & Resume` | Ground-truth 6-line code snippet read from worktree disk at `file:line` + Trade-Off Matrix | Disk snippet (`<=256 KB` confined), session state, matrix | `anchor`, `discovery` (<=18w), 2–4 options | ~120–160 |
| **`benchmark_perf`** | 3 Hero KPI Delta Tiles + paired Before/After bars + 3 Change Chips + test regression pill + `UNCHECKED` + `Approve & Merge` / `Re-run Bench` | 7-Axis Risk Radar + `BENCHMARK HARNESS` metadata + Touched Files | Host-owned `base_sha` `baseline.json` vs `candidate.json`, % deltas, test count | `baseline_path`, `candidate_path`, `change_chips[3]`, `unchecked` | ~40–60 |
| **`visual_ui`** | Viewport/Theme/Mode bar + draggable Before/After split slider w/ click-to-pin `(x%, y%, viewport)` notes + Audit Pills + `UNCHECKED` | `VIEWPORT MATRIX` cell switcher + Touched UI Files + `0 Vision Tokens Used` | Cached `base_sha` before PNG vs `helm/<run_id>` after PNG, pixel diff %, console/overflow/token lint | `report_path`, optional `unchecked` | ~0–40 (0 vision) |
| **`outbox_action`** | Target badges + verbatim human-editable `EXACT OUTBOUND PAYLOAD` + amber 30s Friction Box (`LIKELY FAILURE POINT` + `ROLLBACK`) + `Approve & Execute` / `Edit Payload` / `Reject` | 7-Axis Risk Radar + `PRE-FLIGHT PROOF` + `OUTBOX AUDIT CONTRACT` | Bound `action_outbox` row, dry-run/parity/lint exit codes, `payload_sha256` | `targets`, verbatim `command`/`message_md`, `likely_failure_point`, `rollback_cmd` | ~60–110 |
| **`watchdog`** *(host-generated)* | Severity badge + repeated error signature + halted slice summary + `Zero-History Escape Hatch` (`Ctrl+Shift+E`) + `Inspect DAG` | Attempt history, elapsed time, credit budget consumed | Synthesized strictly by daemon Watchdog (no LLM call) | Host capsule `{ kind: "watchdog", ... }` | 0 |

### 4.3 Durable `decision_fork` State Machine & Foreground Activity Subscription
> **Fixes v2.1 conflict:** `WarmAcpPool::finish()` (`pool.rs:274-292`) calls `session/delete` + `cleanup_copilot_session_state()`, which would destroy any paused session. Also, `transport.rs:397-418` omits `elicitation.form` for headless bots (and Copilot `1.0.129` requires reconnecting clients to match form support).

**Canonical Protocol (Headless Workers):**
1. **Pause:** Worker calls `orca_question_ask` -> MCP persists the `decision_fork` capsule, `native_session_id`, and `worktree_path` into `v2_cards` (`status = 'needs_you'`), returning `[ORCA_SUSPEND_FOR_CARD]`.
2. **Suspend (Not Pool Checkin):** Daemon intercepts `[ORCA_SUSPEND_FOR_CARD]`, moves the live ACP session handle into a dedicated **`SuspendedSessionRegistry`** (NOT `WarmAcpPool`), and **skips `cleanup_copilot_session_state()`** so `~/.copilot/session-state/<native_id>` stays intact on disk.
3. **Resume (Seconds or Hours Later):**
   - **Fast path:** If the suspended handle is still alive in `SuspendedSessionRegistry`, send the human's typed answer as the next `session/prompt` (0 cold start).
   - **Durable fallback:** If evicted by idle TTL or after daemon restart, spawn a fresh ACP process with `--resume <native_session_id>`. If `--resume` fails (stale/missing session), fall back to a recovery prompt injecting the worktree diff + answered fork (matching commit `94bf1ba`).
4. **Foreground Activity Subscription (Copilot `1.0.129`):** During `initialize`, subscribe to `github.com/copilot/sessionEvent` for `["assistant.turn_start", "assistant.idle", "session.idle"]`. Ignore events carrying `params.agentId` (subagents). Synthesize completion cards on `assistant.idle` when background shells stay detached so async dev servers never hang `session/prompt`.

### 4.4 Host Hydration & Zero-Trust Security Contracts
- **Worktree Path Confinement (Mandatory):** Every path in `WorkerCardCapsule` (`anchor`, `baseline_path`, `candidate_path`, `report_path`) must be canonicalized and verified inside the run's `worktree_path`. Reject `..`, escaping symlinks, UNC/device paths, and files `> 256 KB`.
- **`benchmark_perf` Schema & Host-Owned Baseline:**
  ```json
  {
    "metric": "p95_export_ms",
    "unit": "ms",
    "lower_is_better": true,
    "p50": 612,
    "p95": 835,
    "throughput": 119.4,
    "mem_mb": 148,
    "sample_count": 30,
    "command": "cargo bench --bench export"
  }
  ```
  The host captures and caches `baseline.json` on `base_sha` keyed by `(repo, base_sha, bench_key)` so workers cannot self-report fabricated baselines.
- **`visual_ui` Before/After Pipeline:** Reuse cached `base_sha` screenshots from `artifacts/visual-check/base-<sha>/` (or capture once against a clean `base_sha` checkout when UI files change) paired with `afterPng` from `helm/<run_id>`. For projects without `scripts/visual-check.mjs`, degrade cleanly to diff-only card with `"No visual baseline configured"`.
- **`outbox_action` Security, Idempotency & Partial Failure:**
  - Bind directly to the existing `action_outbox` table (`crates/orca-storage/src/governance.rs:171`) — no parallel table.
  - Enforce `payload_sha256` + single-use idempotency key so retries/double-clicks cannot duplicate external side effects.
  - When `editedByHuman: true`, re-run Layer-0 guardrail validation on the edited payload before execution and store both `original_preview_md` and `edited_preview_md` in the receipt.
  - Track per-target status (`pending | succeeded | failed`) on multi-target actions so partial failures retry only failed targets.

### 4.5 Complete TypeScript Schemas (`WorkerCardCapsule` & `FlowCard`)
```ts
export type WorkerCardCapsule =
  | {
      kind: 'merge_lite';
      impact: string;                    // max 15 words
      silent_decision?: string;          // max 15 words
      unchecked?: string;                // max 15 words (Kripke Unknown)
      after_merge?: string;              // max 12 words (human-only obligation)
    }
  | {
      kind: 'decision_fork';
      anchor: `${string}:${number}`;     // Host reads exact 6-line snippet (path-confined)
      discovery: string;                 // max 18 words
      options: Array<{
        title: string;                   // max 7 words
        recommended?: boolean;
        gets: string;                    // max 8 words
        trade_off: string;               // max 8 words
        risk: 'low' | 'med' | 'high';
        scope: string;
        reversible: 'yes' | 'partial' | 'no';
      }>;                                // 2..4 items
    }
  | {
      kind: 'benchmark_perf';
      baseline_path: string;             // Verified against host-owned base_sha cache
      candidate_path: string;
      change_chips: [string, string?, string?];
      unchecked?: string;
    }
  | {
      kind: 'visual_ui';
      report_path: string;               // visual-check.mjs JSON + before/after PNG paths
      unchecked?: string;
    }
  | {
      kind: 'outbox_action';
      targets: Array<{
        type: 'deploy_promote' | 'jira_reply' | 'gitlab_mr';
        ref: string;
        status?: 'pending' | 'succeeded' | 'failed';
      }>;
      command?: string;
      message_md?: string;
      likely_failure_point: string;      // max 18 words
      rollback_cmd: string;
      edited_by_human?: boolean;
    }
  | {
      kind: 'watchdog';                  // Host-generated (0 LLM tokens)
      severity: 'info' | 'warn' | 'critical';
      trigger: string;
      recommended_action: string;
    };

export interface FlowCard {
  id: string;
  taskKey: string;                       // e.g. "ORCA-42"
  projectId: string;
  projectName: string;
  branch?: string;
  isolatedWorktree: boolean;             // false for non-git Folder Workspaces
  kind: WorkerCardCapsule['kind'];
  priority: 'urgent' | 'normal';
  status:
    | 'needs_you'
    | 'revising'
    | 'put_aside'
    | 'merged'
    | 'discarded'
    | 'reverted'
    | 'conflict'
    | 'failed';
  title: string;
  subtitle: string;
  createdAt: number;
  sessionId?: string;
  worktreeId?: string;
  capsule: WorkerCardCapsule;
  resolution?: {
    action: 'merge' | 'discard' | 'revert' | 'execute_outbox' | 'answer_fork' | 'mark_done';
    commitSha?: string;
    revertSha?: string;
    payloadSha256?: string;
    error?: string;
    resolvedAt: string;
  };
  putAside?: {
    untilIso?: string;
    draftReply?: string;
    selectedOptionId?: string;
  };
  obligations?: Array<{
    id: string;
    text: string;
    checked: boolean;
    runId?: string;                      // Set when dispatched via "Ask Helm"
  }>;
  /** Serialized into revision turns as: [Pin @ desktop (42%, 18%): "note"] */
  pinnedAnnotations?: Array<{
    id: string;
    viewport: 'desktop' | 'compact' | 'mobile';
    xPct: number;
    yPct: number;
    note: string;
  }>;
  thread: Array<{ role: 'human' | 'helm' | 'worker'; text: string; createdAt: string }>;
  hydrated: {
    touchedFiles?: Array<{ path: string; added: number; removed: number }>;
    diffPeek?: string;
    codeAnchorSnippet?: { path: string; startLine: number; highlightLine: number; lines: string[] };
    proofPills?: Array<{ label: string; status: 'passed' | 'failed' | 'not_verified'; rawOutput?: string }>;
    riskRadar?: {
      level: 'low' | 'medium' | 'high';
      score: number;
      axes: Array<{ axis: string; score: 0 | 1 | 2 | 3; reason: string }>;
    };
    benchmark?: {
      baseSha: string;
      cliVersion: string;
      samples: number;
      host: string;
      kpis: Array<{ label: string; before: string; after: string; delta: string }>;
      bars: Array<{ label: string; beforeMs: number; afterMs: number }>;
    };
    visualReport?: {
      viewports: Array<{
        size: string;
        darkPassed: boolean;
        lightPassed: boolean;
        beforePng: string;
        afterPng: string;
        pixelDeltaPct: number;
      }>;
      consoleErrors: number;
      overflowPx: number;
      tokensValid: boolean;
    };
    telemetry?: { workSec: number; checksSec: number; reviewSec: number; credits: number; criticBadge?: string };
    rawLogRef?: string;                  // Strictly off-card
  };
}
```

---

## Part 5: Duoasa Liquid Glass Design System (Electron Adaptation)

Amended directly from [`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec) (`tokens.json`, `liquid-glass.md`, `components.md`) and canonized in [`DESIGN.md`](../DESIGN.md).

### 5.1 Optical Architecture & Hard Rules
- **Single Source of Truth:** All Liquid Glass tokens fold directly into `desktop/src/styles/tokens.css` under **`.dark`** and **`.light`** root classes (matching `layoutStore.ts` and `scripts/visual-check.mjs`; `sanguo` removed in Phase 4). Never use `:root[data-theme="dark"]` selectors.
- **Zero Glass-on-Glass:** Refractive glass (`backdrop-filter` + inset top specular rim) is permitted **only** on the outer window rim, top navigation capsule switcher, grouped action capsules (spacing `10px`), semantic micro-badges, and floating Layer-2 overlays (DAG drawer, Settings modal, Command palette). Cap simultaneous composited `backdrop-filter` layers to **<= 2**.
- **Single-Layer Matte Insets:** Queue rail, Decision Card body, Forensic rail, Chat feed, Diff Inspector, and Terminal use opaque/matte `insetCard` surfaces separated by `1px` hairlines (`0.5px` strictly inside `@media (min-resolution: 1.5dppx)` so 100% DPI Windows monitors stay razor sharp).
- **Concentric Continuous Geometry:** $R_{\text{inner}} = \max(0, R_{\text{outer}} - \text{inset})$ using the canonical Duoasa ramp (`8 / 10 / 12 / 14 / 16 / 22 / 24 / 9999px`). Electron IPC forwards `BrowserWindow` `maximize`/`unmaximize` to toggle `data-window-maximized="true"` on `<html>`, switching window radius from `16px` (`--radius-xl`) to `0px`.
- **Canonical Tokens (`tokens.json` Highlights):**
  - Accents (Luminous Pastels): `blue #5C94FA`, `emerald #4CDB90`, `emeraldGlassTint rgba(46,219,122,0.40)` (solid fallback `#29B86B`), `amber #FABE52`, `violet #AD8FFF`, `cyan #52D1EB`, `coral #FF7A75`.
  - Aurora presets: `brandBlue`, `substageIndigo`, `activeEmerald`, `warningAmber` (radial accent opacity `0.15`).
  - Dark surfaces: `insetCard rgba(0,0,0,0.22)` (reduced-transparency `0.40`), `statusPill rgba(0,0,0,0.24)`, `segmentTrack rgba(0,0,0,0.28)`, `inputField rgba(0,0,0,0.36)`.
  - Control heights: `xs 20px`, `sm 28px`, `md 36px`, `lg 44px`.
  - Spacing: `4 / 8 / 10 / 12 / 16 / 20 / 24 / 32px` (glass group spacing `10px`).
  - Typography: 8-step scale (`10/11/12/13/14/20/24/52px`) with mandatory `font-variant-numeric: tabular-nums` on deltas, timings, percentages, credits, and line numbers.
- **4-Tier Accessibility Fallback:** (1) Full specular + `backdrop-filter` -> (2) Rim-only translucent fallback -> (3) Solid high-contrast matte fill under `prefers-reduced-transparency: reduce` -> (4) Zero transition/scale motion under `prefers-reduced-motion: reduce`.

### 5.2 Responsive Breakpoints
- **Desktop (`>= 1280px`, primary `1440x900`):** Flow Deck `260px minmax(460px, 1.55fr) minmax(300px, 1fr)`; Focus Workbench `42% / 58%` above `30%` terminal dock.
- **Compact Desktop (`1024x768`):** Flow Deck collapses the `38%` Forensic column into a toggleable slide-over drawer.
- **Mobile (`390x844`):** Single-column stacked Flow Deck, bottom safe-area segmented nav (`Flow | Focus | Sessions`), `44px` touch targets, `scrollWidth <= clientWidth`.

---

## Part 6: Phased Implementation & Verification Roadmap

| Phase | Scope | Verification Gate |
|---|---|---|
| **Phase 1** | **Copilot CLI `1.0.129` Config & Hook Cleanup (`d:\Workspace\copilot` + `~/.copilot/mcp-config.json`)**<br>• Tuned `settings.json` (`medium` effort, `reasoningSummary: "concise"`, `programmaticToolCalling: true`, `toolSearch: false`, tiered subagents, `disabledSkills` for orthogonal packs, `voice.language: "en"`).<br>• Add `"workspaceIndependent": true` to `orca-memory` in `~/.copilot/mcp-config.json`.<br>• Add `ORCA_BOT_ROLE` short-circuit to `PostToolUse` and unify ledger fallback (`ORCA_LEDGER_DIR` -> `~/.orca-slim/memory/`).<br>• Fix `critic` `gpt-6.2-sol` -> `minimax-m4`, update `copilot-instructions.md` & `wrap` ledger refs, capture `platform/1.0.129/`. | `python tools/validate_setup.py`, `python tools/validate_setup.py --machine`, `python tools/deploy.py --apply` (canary passed), `copilot mcp get orca-memory` (exit 0). |
| **Phase 2** | **Rust Backend Pruning, Safe DB Merge & Native `1.0.129` ACP Wiring (`d:\Workspace\orca-slim`)**<br>• Keep `agy acp`, `v2.models.catalog`, `v2.routing.*`, `skill.*`, `bot.studio.*`, `session/cancel`.<br>• Delete `RewindCheckpointService`, `normalize_legacy_records`, `v2.first_mate.dispatch`, `3-Way Tournament`.<br>• Merge `orca.db` -> `orca-core.db` as `v2_runs`/`v2_notes`/`v2_cards` with in-place transactional `rebuild_db()`.<br>• Add `SuspendedSessionRegistry`, `_session/steering` (capability-gated), `github.com/copilot/sessionEvent` subscription, and live-probed `--available-tools` profiles (+ `tool_profile` key on `WarmPoolKey`).<br>• Optional: single-source Rust `orca-cli.exe hook-guard` matching `hooks/guard_rules/` test vectors. | `cargo test` across all crates, `orca-daemon --rebuild-db` (asserting `projects`/`worktrees`/`action_outbox` intact!), live mid-turn `_session/steering` check on active Helm worker. |
| **Phase 3** | **Polymorphic 5-Template Card Synthesis (`orca-protocol` + `card_synthesis.rs` + MCP)**<br>• Implement `WorkerCardCapsule` (including `watchdog`) & extended `FlowCard`.<br>• Add path-confined host hydration for `decision_fork`, host-owned `base_sha` `benchmark_perf`, cached `visual_ui`, and `action_outbox`-backed `outbox_action` (`payload_sha256`, idempotency, human-edit re-validation, per-target retries).<br>• Wire `SuspendedSessionRegistry` resume + `--resume` stale fallback. | `cargo test -p orca-daemon` covering all 6 capsule variants, path-escape rejections, 0 extra LLM summarizer calls on structured capsules, and `<= 180` token rescue cap. |
| **Phase 4** | **4-Screen Duoasa Liquid Glass Desktop Shell (`desktop/` + `scripts/visual-check.mjs`)**<br>• Fold Duoasa tokens into `desktop/src/styles/tokens.css` (`.dark` / `.light`), remove `Sanguo` theme completely (`SanguoArt.tsx`, `.sanguo` CSS, `layoutStore.ts`, `review-packs`).<br>• Implement Electron `maximize`/`unmaximize` -> `data-window-maximized` IPC, topbar Project Switcher + `+ Add Project`, mobile bottom segmented nav, Flow Deck, Focus Workbench, DAG Drawer, and 4-tab Settings + Sessions Modal.<br>• Update `scripts/visual-check.mjs` in the same PR (remove `rail` & `sanguo` assertions; assert new tokens, bottom nav, and `<= 2` blurred layers). | `npm --prefix desktop run build`, `node --test desktop/test/*.test.mjs`, `node scripts/guardrails.mjs --diff`, `node scripts/visual-check.mjs` across `1440x900`, `1024x768`, `390x844` (Dark & Light) + visual screenshot review. |
| **Phase 5** | **Harmony-Inspired Protocol Layer (`orca-protocol`, `orca-context`, `orca-storage`, `orca-daemon`)**<br>• Skip literal `o200k_harmony` control tokens (`copilot --acp` abstracts wire tokenization).<br>• Add typed `OrcaEnvelope` (`OrcaRole` / `OrcaChannel` / `OrcaRecipient` / `droppable_after_final`) and `classify_journal_event()` in `orca-protocol/src/envelope.rs`.<br>• Add compact TypeScript contract renderer (`render_capsule_ts_contract()`, `render_tool_ts_namespace()`) and lenient stateful `StreamableCardParser` (no strict-PEG failure; strips `<final_answer>` to `analysis` and falls back to prose rescue) in `orca-protocol/src/flow_card.rs`; remove duplicate extractor from `flow_hydration.rs`.<br>• Wire `build_capsule_contract_block()` and `compile_envelope_to_block()` into `orca-context/src/prompt_ir.rs`.<br>• Add additive `channel`, `recipient`, `droppable_after_final` columns on `journal_events` with `drop_analysis_before_final()` (`auto_drop_analysis`) invoked after final synthesis and before compaction while preserving `commentary` for `trajectory_harvester`.<br>• Validate Rust and TS contract parity against shared `fixtures/harmony_codec_golden.jsonl`. | `cargo test --workspace`, `npm --prefix desktop run build`, `node --test desktop/test/*.test.mjs` (incl. `harmony-codec-parity.test.mjs`), `node scripts/guardrails.mjs --diff`. |
