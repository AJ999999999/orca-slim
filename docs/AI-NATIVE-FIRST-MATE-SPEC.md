# AI-Native First Mate, 3-Axis Memory & Heuristic Learning Spec (`orca-slim`)

> **Status:** Draft Architecture Spec v2 (hardened after **Gemini Carbon (High)** codebase audit — ready for user sign-off before Phase 1 coding)  
> **Target Branch:** `orca-slim-v2`  
> **Core Thesis:** Flip the current inverted architecture. Let **Rust own un-fakeable ground-truth facts, artifact pointers & safety redlines** (0 tokens), let an **event-driven, stateless-per-turn First Mate Copilot (System 2)** on a dedicated warm stdio process own semantic understanding, human-readable Flow Cards, 3-axis memory classification, and Helm orchestration, and let a **Heuristic Learning Compiler (System 1)** distill proven recurring work into audited, fixture-tested, sandboxed 0-token code with automatic fallback.

---

## 1. Current State Audit: Why Orca Slim Feels "Scripted"

Direct inspection of `orca-daemon` and `orca-protocol` confirms that core intelligence loops currently run on hardcoded deterministic rules rather than semantic AI understanding:

| Subsystem | Current File & Mechanism | Failure Mode |
| :--- | :--- | :--- |
| **Flow Card Synthesis** | `crates/orca-daemon/src/card_synthesis.rs` (2,013 lines of keyword/regex rules matching `"i'll start by"`, `"末将领命"`, `1./2.` lists) | Misreads Chinese, Sanguo prose, or nuanced trade-offs; fabricates awkward 3-option splits on read-only status updates. |
| **Capsule Rescue & Truncation** | `crates/orca-daemon/src/flow_hydration.rs` (`PROSE_RESCUE_MODEL` marked `#[allow(dead_code)]`, `reclassify_card_to_briefing:914`); `crates/orca-protocol/src/flow_card.rs:117` (`WorkerCardCapsule::sanitize_word_caps`); `crates/orca-daemon/src/store.rs:212` (`CardSummary::normalize`) | Never calls an LLM; hard-slices `impact` to 15 words, option `title` to 7 words, `gets`/`trade_off` to 8 words, and `done` to 120 chars, producing choppy cards. *(Also: `store.rs:234` checks `kripke == "ungrounded" \|\| !danger_flags.is_empty()` and misses `kripke == "false"`!)* |
| **Memory & Preference Compiler** | `crates/orca-daemon/src/trajectory_harvester.rs` + `consolidator.rs` (0-LLM keyword scanning + word-overlap clustering `>= 0.35`) | Cannot separate **personal taste** (e.g., minimalist Duoasa Liquid Glass) from **company/work-domain norms** (Jira/GitLab/OpenShift) or **single-repo decisions**. |
| **Helm Routing & Dispatch** | `crates/orca-daemon/src/dispatch.rs` (`parse_helm_bot_and_prompt`, `use_project_main_session` lock at `:4555, :4706`) | Stateless regex prefix router; all `"direct"` tasks serialize onto one `FullAccess` project main session (even `@ea` / `/ask` read-only tasks only get a soft prompt string at `:4757`). |
| **Zero-LLM Solvers** | `crates/orca-daemon/src/solver.rs` (3 hardcoded built-ins wired **only** at `work_executor.rs:2204`, never in `v2.helm.dispatch`) | Clean SHA-256 execution & fallback foundation, but disconnected from Helm and lacks a learning/compilation loop. |

**Existing silent CHECK bugs to fix during Phase 2 prep:**
- `crates/orca-daemon/src/dispatch.rs:3146` writes `target_scope = "project"` (violates `knowledge_entries` `CHECK(scope IN ('bot','app','global'))`). Fix → `"app"`.
- `crates/orca-daemon/src/mindtree.rs:957` writes `authority_level = "advisory"` (violates `CHECK(authority_level IN ('workaround','project_adr','stack_rule','global_standard'))` at `crates/orca-storage/src/governance.rs:219`). Fix → `"project_adr"`.

---

## 2. Target 3-Layer Architecture

**Anti-patterns explicitly rejected:**
1. Polling every worker's raw JSONL stream every second with a background LLM (idle burn, compaction churn, hallucinated verdicts).
2. Keeping **one persistent 32-turn First Mate conversation** across multiple repos (causes cross-project prompt-injection bleed, dead-diff token drag, self-harvesting feedback loops, and contradicts `WarmAcpPool`'s per-turn `session/new` → `session/delete` contract).

```text
┌─────────────────────────────────────────────────────────────────────────┐
│  Layer 2 · Event-Driven First Mate Copilot (System 2 · Warm Stdio Pool) │
│  Dedicated 1-slot WarmAcpPool (max_idle=1, idle_ttl=30m)                │
│  Stateless 1-turn session/new → prompt → session/delete per event       │
│  Zero tools in Phases 1–2 · No Sanguo/global skills · No polling        │
│                                                                         │
│  Wakes strictly on 4 events:                                            │
│   1. User speaks in Helm (without 0-latency slash override)             │
│   2. Worker run finishes / suspends on decision / hits 2-Strike fault   │
│   3. Human approves / rejects / revises a Flow Card or writes a reason  │
│   4. Existing stc.rs/consolidator.rs detects N>=2 recurring workflows   │
└────────────────────────────────▲────────────────────────────────────────┘
                                 │ Compact Ground-Truth FactBundle
                                 │ (untrusted worker prose isolated)
┌────────────────────────────────┴────────────────────────────────────────┐
│  Layer 1 · Rust Ground-Truth, Safety & System-1 Runtime (0 Tokens)      │
│  • Locked facts: git diff --stat, exit codes, artifact paths, SHA-256   │
│  • Safety redlines: PreToolUse, isolated helm/* worktrees, merge-tree,  │
│    UI capability token on Named Pipe mutating/approval RPCs             │
│  • Dynamic Compiled Heuristic Registry (wired into Helm + work_exec)    │
└───────────────────▲─────────────────────────────────▲───────────────────┘
                    │                                 │
      ┌─────────────┴───────────────┐   ┌─────────────┴───────────────┐
      │ Layer 0a · Worker Copilots  │   │ Layer 0b · Heuristic Code   │
      │ (Focus on engineering;      │   │ (System 1 · 0 tokens · ms,  │
      │  optional thin artifact ref)│   │  Job Object + env allowlist)│
      └─────────────────────────────┘   └─────────────────────────────┘
```

---

## 3. Phase 1 — Warm Stateless First Mate & AI-Authored Flow Cards

### 3.1 Session Lifecycle, Hard Zero-Tool Isolation & Config Safety
- **Dedicated warm stdio pool (`crates/orca-acp/src/pool.rs`):** Instantiate a **separate** `WarmAcpPool::new(1, Duration::from_secs(1800))` dedicated to First Mate so worker/critic turns never FIFO-evict it (default pool is `max_idle = 2`, `idle_ttl = 120s`). Each event executes a **stateless 1-turn `checkout()` → `session/new` → `session/prompt` → `finish(true)`** (`session/delete` + `cleanup_copilot_session_state`), giving:
  - **~0ms stdio spawn overhead** (process stays warm).
  - **Zero cross-project prompt-injection bleed** (no prior repo's `<untrusted_worker_output>` carries over).
  - **Zero dead-diff token drag** (never re-sends 31 prior `FactBundle` payloads).
  - **Zero self-harvesting / zombie sessions** (add `/.orca-slim/` to `trajectory_harvester::is_noise_harvest_cwd` at `trajectory_harvester.rs:124` as defense-in-depth).
- **Hard isolation for `bot_role = "first_mate"`:**
  - Generalize `isolate_critic` in `crates/orca-acp/src/transport.rs:488` to `matches!(opts.bot_role.as_deref(), Some("critic" | "first_mate"))` so First Mate receives `--no-custom-instructions`, `COPILOT_PLUGIN_DIR_ONLY=true`, and `--trust-folder` — **blocking** `~/.copilot/copilot-instructions.md` (`<!-- orca-soul -->`, Sanguo persona) and all 7 global skills.
  - Short-circuit `SessionStart` and `Stop` hooks for `ORCA_BOT_ROLE -in @('critic','clerk','first_mate')` in `d:\Workspace\copilot\hooks\copilot_hook_guard.py:1718` and PowerShell wrappers in `guardrails.json:7, 38` (saves ~400–800ms per turn on Windows).
  - **Strictly zero tools in Phases 1–2:** Pass empty `--available-tools` (or `--excluded-tools=*`), **`--disable-builtin-mcps`**, and **`--disable-mcp-server orca-memory`**. Explicitly forbid `web_fetch` (outbound HTTP exfiltration vector when reading untrusted worker text) and `orca_memory_capture` (a write MCP in `crates/orca-cli/src/mcp_memory.rs:48-60` calling `upsert_ledger_knowledge_entry(..., is_human = true)` which would bypass `manual_override` locks!).
  - *(Phase 4 only, if read-only inspection is needed: use free function `orca_acp::copilot_readonly_tools(false)` with `web_fetch` stripped and explicit auto-deny on out-of-cwd `RequestPrompt` calls.)*
- **Config persistence without clobbering `orca-daemon.toml`:** Put settings under a dedicated **`[first_mate]`** TOML section (`model`, `timeout_ms = 12000`, `enabled = true`) — `RoutingConfig::save_to_path` (`crates/orca-daemon/src/run.rs:521-534`) preserves unknown top-level sections automatically so `ModelRoutingTab.tsx` / `v2.routing.save` cannot wipe it. Resolve `model` through `LiveModelCatalog` (preferring fast tier, respecting `auto_upgrade_latest`).
- **Concurrency & timeout:** Serialize via single-flight `AsyncMutex` (bounded queue depth; drop to deterministic fallback if queued > 2 or if turn exceeds `12s`).

### 3.2 Fact-Locking Split & Full 6-Template Fidelity
To keep all 6 Flow Card templates lossless (`merge_lite`, `decision_fork`, `benchmark_perf`, `visual_ui`, `outbox_action`, `briefing`), Rust extracts **both** objective facts **and** machine artifact pointers into an immutable `FactBundle` before invoking First Mate:
- `user_prompt` (verbatim), `project_name`, `isolated_worktree`, `task_branch`, `base_branch`
- `changed_file_stats` (exact `git diff --stat`), bounded `diff_excerpt`
- `verification_rows` (exact commands, exit codes, output tails)
- `visual_proof` + detected `report_path` (e.g., `artifacts/visual-check/report.json`)
- `benchmark_paths` (`baseline_path`, `candidate_path` detected from tool outputs/disk)
- `code_anchor` (`path:line` hydrated via `hydrate_code_anchor` in `flow_hydration.rs:185`)
- `outbox_payload` (`targets`, `command`, `message_md`, `likely_failure_point`, `rollback_cmd` captured from worker suspension/outbox staging)
- `matzinger_danger_flags` (`crate::gate::analyze_matzinger_diff`)
- `worker_final_answer` wrapped explicitly as `<untrusted_worker_output>` (`OrcaRole::UntrustedExternal`)

First Mate authors **`FirstMateCardDraft` (prose & classification only)**:
- `kind`: `briefing | decision_fork | merge_lite | benchmark_perf | visual_ui | outbox_action` + `reason`
- `headline`: clear natural-language summary in the **user's language**
- `why`: 1-sentence rationale tied to `user_prompt`
- `what_changed`: 2–5 concise bullets (zero raw tool dumps)
- `options` *(strictly for `decision_fork`)*: 2–4 real choices with `title`, `recommended`, `gets`, `trade_off`, `risk`, `scope`, `reversible`
- `silent_decisions`, `not_checked`, `after_merge_obligations`

**Unbypassable Rust post-overlay:** Rust maps `FirstMateCardDraft` into canonical `WorkerCardCapsule` (`crates/orca-protocol/src/flow_card.rs:47`), attaches locked artifact pointers (`baseline_path`, `candidate_path`, `report_path`, `anchor`, `outbox_payload`) from `FactBundle`, and **overwrites** `changed_file_stats`, `verification_rows`, `visual_proof`, `danger_flags`, `kripke`, `can_quick_approve` (fixing `store.rs:234` to require `kripke == "true" && danger_flags.is_empty()`), `task_branch`, and `isolated_worktree`.

### 3.3 Worker Simplification, CJK-Safe Caps & UI Plumbing
- **Worker prompt simplification:** Remove rigid prose formatting demands from `summary_contract_footer()` (`card_synthesis.rs:94`) and hardcoded `orca-card` directives in `dispatch.rs:4757` and `:5592`. Keep only an optional 1-line machine pointer convention (`<orca-artifacts>` JSON) for non-obvious benchmark/visual/outbox file paths.
- **Relax truncation across ALL 3 enforcement sites:**
  1. `WorkerCardCapsule::sanitize_word_caps()` (`crates/orca-protocol/src/flow_card.rs:117`) — replace 7/8/15 whitespace-word chops with generous CJK-safe character budgets (`240–320` chars for prose, `120` chars for option titles), updating `fixtures/harmony_codec_golden.jsonl`.
  2. `reclassify_card_to_briefing()` (`crates/orca-daemon/src/flow_hydration.rs:914`) — inherit relaxed budgets.
  3. `CardSummary::normalize()` (`crates/orca-daemon/src/store.rs:212`) — widen `done`/`unproven`/`silent_decisions` caps and fix `kripke != "true"` quick-approve lock at `:234`.
- **UI observability & real `Re-synthesize`:** Add `card_author: "first_mate" | "deterministic_fallback"`, `first_mate_model`, and `synthesis_latency_ms` onto `FlowTelemetry` / `FlowCardHydrated` (`crates/orca-protocol/src/flow_card.rs:433` + `desktop/src/types/v2.ts:485`) so `desktop/src/components/v2/FlowCardRenderer.tsx` can display the badge and replace the fake `800ms` `setTimeout` spinner at line `427` with real `await onResynthesize()`. Restrict First Mate LLM re-authoring in `handle_v2_cards_resynthesize` (`dispatch.rs:7466`) to **explicit single-`card_id` calls** so batch resynthesize never stalls for minutes.

---

## 4. Phase 2 — 3-Axis Semantic Memory Graph

Reuse existing memory artifacts (zero split-brain `personal.md`!) while introducing strict domain partitioning:

| Axis | Meaning & Examples | Existing Disk Artifact | Injection Scope | Budget |
| :--- | :--- | :--- | :--- | :--- |
| **Personal Taste** | Cross-project UI style (e.g., *Minimalist Duoasa Liquid Glass*), coding idioms, language/tone | `~/.orca-slim/memory/lessons.md` + bounded `<!-- orca-soul -->` tail (`copilot_brain.rs:278`) | All projects (`SessionStable`) | `≤ 12` rules / `≤ 1.2 KB` |
| **Work Environment** | Corporate terms, Jira/GitLab/OpenShift workflows, proxy/TLS rules, release freezes | `~/.orca-slim/memory/envs/<domain>.md` (registered in `ledger::sync_ledger` + `SelfWriteRegistry`) | Only projects with matching `ProjectConfig.workspace_domain` | `≤ 1.2 KB` |
| **Project Decisions** | Repo architecture, API contracts, MindTree locked `decision` / rejected `dead_end` | `<repo>/AGENTS.md` + `~/.orca-slim/memory/projects/<slug>/STATE.md` + `v2_notes` | Only that project (`project_slug`) | `≤ 1.4 KB` + FTS5 |

### 4.1 Mandatory Schema & Scope-Isolation Fixes
1. **Add `workspace_domain` to `ProjectConfig` in Phase 2** (`crates/orca-protocol/src/types.rs:255`, `#[serde(default, skip_serializing_if = "Option::is_none")] pub workspace_domain: Option<String>`) + field in `ProjectConfigTab.tsx` (so users tag repos as e.g. `"corp"`, `"personal"`, or unset).
2. **Non-breaking `knowledge_entries` encoding** (`crates/orca-storage/src/governance.rs:9-13` keeps `scope IN ('bot','app','global')`, `kind IN ('pattern','anti_pattern','ruling','judgment')`):
   - **Personal Taste:** `scope = 'global'`, `scope_id = NULL`, `kind = 'judgment'`, `trigger_traits` includes `"axis:personal"`.
   - **Work Environment:** `scope = 'global'`, `scope_id = 'env:<domain>'`, `kind = 'ruling' | 'pattern'`, `trigger_traits` includes `"axis:env"`, `"env:<domain>"`.
   - **Project Decisions:** `scope = 'app'`, `scope_id = project_slug(&project.name)` (**matches existing `consolidator.rs:252` & `ledger.rs`!**), `kind = 'ruling' | 'anti_pattern' | 'pattern'`, `trigger_traits` includes `"axis:project"`.
3. **Central `knowledge_entry_matches_project(entry, project)` gate (MANDATORY before storing any `env:<domain>` row!):**
   - `CoreDb::list_knowledge_entries(Some("global"), None, ...)` (`governance.rs:1402`) currently returns **all** `scope = 'global'` rows regardless of `scope_id`. Add `CoreDb::list_global_personal_entries()` (`WHERE scope = 'global' AND scope_id IS NULL`) and route **every** reader through `knowledge_entry_matches_project`:
     - `dispatch.rs:2955` (`memory.search` / `orca_memory_search`)
     - `dispatch.rs:3316` (`memory.weekly_digest` — **stop** marking `env:<domain>` rows as `is_soul_candidate = true`, preventing corporate leakage into `~/.copilot/copilot-instructions.md`!)
     - `dispatch.rs:3390, 3413` (`memory.pulse` / `ExperiencePulseBar` — surface eligible `env:<domain>` candidates, not just `global`+`judgment`)
     - `dispatch.rs:3512` (`memory.state_get`)
     - `dispatch.rs:3906, 3911` (`interactive_entry_in_scope` -> `build_interactive_pinned_invariants` & `build_interactive_turn_memory_suffix`)

### 4.2 Hardened Event-Driven Extraction & Human-Only Quote Gate
- **Trigger:** Human card reply/revision, reject with reason, or MindTree `conclusion` edit / `reject_reason`. *(Skip redundant First Mate calls on bare 0-text MindTree rejects because `mindtree.rs:920-976` already records deterministic `dead_end` notes at 0 tokens.)*
- **Anti-hallucination Quote Gate (fixed for security & CJK):**
  - **Source restriction:** For `personal` and `env:<domain>` candidates, `check_quote_gate()` (`crates/orca-protocol/src/knowledge_types.rs:93`) may match **ONLY human-authored inputs** (user prompt, card reply, reject reason, human-edited conclusion) — **never** AI card prose or repo diffs (prevents prompt-injected diffs from forging global rules).
  - **CJK-aware threshold:** Require either `>= 8` CJK ideographs **or** `>= 16` scalar chars so crisp Chinese rules (`"别加玻璃套玻璃"`, `"不要改主分支"`) pass without weakening English protection.

---

## 5. Phase 3 — Heuristic Learning Compiler (System 2 → System 1)

Generalizes `crates/orca-daemon/src/solver.rs` into a dynamic, auditable **Compiled Heuristic Registry** wired into **both** `handle_v2_helm_dispatch_live` (`dispatch.rs:4241`) **and** `work_executor.rs:2204`.

### 5.1 Directory Layout & Existing-Schema Card Type
Discovery roots (project-local overrides global):
1. `~/.orca-slim/heuristics/<slug>/`
2. `<repo>/.orca/heuristics/<slug>/` *(Note: `scripts/guardrails.mjs:96, 110` bans `.md` files and URL-less `# noqa` / `# type: ignore` / `eslint-disable` comments inside repo dirs — store specs as `manifest.toml` / `*.json`, never `.md`.)*

```text
<slug>/
├── manifest.toml      # id, version, scope, runtime (python|node), triggers, timeout_ms, sha256, status (draft|active|deprecated)
├── solve.py           # (or solve.mjs) pure transform / read-only analysis, JSON stdin -> JSON stdout
├── fixtures/
│   ├── case-001.json  # { input, expected_assertions | expected_json, source_run_id, approved_at }
│   └── case-002.json
└── eval_report.json   # pass rate, median_ms, tested_sha256
```

Use **existing** `v2_cards.card_type = "review_verdict"` and `WorkerCardCapsule::MergeLite` (avoiding SQLite `CHECK` crashes — no new `heuristic_review` card type needed).

### 5.2 The 5-Step Compilation Flywheel (Explicit Recompile First)
1. **Explore & Harvest (Reuse `stc.rs` + `consolidator.rs`):** Do **not** build a 3rd pattern detector. Extend `crates/orca-daemon/src/stc.rs:73` (`record_workflow_signature`, `seen_count >= 2`) and `consolidator.rs:236` so approved recurring runs also persist sanitized Golden Fixtures (`{ input, output, ground_truth }`).
2. **Propose Compilation:** Surface a lightweight proposal (or `/compile-heuristic <slug>`) once `seen_count >= 2`.
3. **Isolated Compile & Eval:** Worker writes `solve.py`/`solve.mjs` in an isolated worktree, runs 100% of Golden Fixtures + >= 1 boundary case, writes `eval_report.json` + `sha256`, and emits a `review_verdict` / `merge_lite` Flow Card showing code diff, fixture pass rate, and speedup. **No heuristic becomes `active` without direct-human approval.**
4. **System-1 Fast Path (0 Tokens) in Helm & `work_executor`:** On match, verify `manifest.status == "active"` **and** live SHA-256 == `manifest.sha256`, run sandboxed with `timeout_ms` (default `5,000ms`), record `v2_runs` + `v2_cards` with `solver:<slug>:v<N>:sha256:<hash>` evidence, and optionally invoke First Mate (~1s) for human prose summary.
5. **Runtime Fallback + Explicit `vN → vN+1` Recompile:** On non-zero exit, timeout, `{ "escalate": true }`, or human rejection in Flow Deck:
   - Seamlessly **fall back** to a Worker Copilot so the user's task completes reliably.
   - Append the failing case as `fixtures/case-NNN.json`.
   - Surface a **1-click `"Recompile vN+1 (1 new failing fixture)"`** action (defer automatic background recompilation until requested, avoiding wasteful token churn on one-off exceptions).

### 5.3 Hardened Windows Sandbox & Named Pipe Auth Invariants (Phase 3 Prerequisite)
1. **Strict minimal env allowlist** *(do **not** reuse `orca_context::seal_shared_tool_env`, which only strips `ORCA_*`/`REMOTE_*` and leaks `GITHUB_TOKEN`, `GH_TOKEN`, `GITLAB_TOKEN`, `JIRA_API_TOKEN`, `OPENAI_API_KEY`, `AWS_*`, `KUBECONFIG`)*: allow **only** `SystemRoot`, `COMSPEC`, `PATH`, `PATHEXT`, `TEMP`, `TMP`, `PYTHONIOENCODING=utf-8`, `PYTHONUTF8=1`, `NO_COLOR=1`.
2. **Win32 Job Object containment:** Assign child `python`/`node` processes to a Job Object with `JOB_OBJECT_LIMIT_PROCESS_MEMORY` + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (plain `Child::kill()` misses grandchild processes and enforces zero RAM cap on Windows).
3. **Explicit runtime probing:** Resolve real `python`/`node` binary paths at startup (skipping the `WindowsApps\python.exe` Microsoft Store stub that exits `9009`, matching `guardrails.json:7`).
4. **Local Named Pipe human capability token (`crates/orca-daemon/src/server.rs:146`):** Currently `\\.\pipe\orca-slim-daemon` trusts any same-user local process (`reject_remote_clients(true)` only blocks remote clients). Before executing dynamic heuristic scripts, require an in-memory daemon-generated UI/human capability token (passed to Electron/CLI parent, **never** present in scrubbed child envs) on human-only mutating/approval RPCs (`v2.cards.action`, `outbox.approve`, `memory.approve_soul_rule`, `v2.heuristics.approve`) so a compromised script cannot self-approve cards.
5. **Compile vs. Never Compile:** Good fits: Jira triage/field extraction, pod/log error signatures, corpus cleaning, worktree/lint audits, CSV/JSON validation. Never compile: `decision_fork` framing, prose/UX critique, unseen investigations, or any external mutating side effect (deploy, Jira write, MR merge).

---

## 6. Phase 4 — Conversational Helm Orchestrator

Plain natural-language Helm input (without explicit slash shortcuts) routes through First Mate returning one of:
1. `answer_direct` — read-only answer grounded in `STATE.md` / `orca_vault_search` (0 worker spin-up).
2. `run_heuristic` — runs matching `active` System-1 heuristic + concise briefing.
3. `open_mindtree` — initializes a MindTree for multi-branch trade-offs.
4. `dispatch_workers` — spawns `1..N` isolated `helm/*` worker worktrees with right-sized `@bot`, difficulty, and scoped 3-axis memory.
   - **Important concurrency fix (`dispatch.rs:4555, 4706`):** When `N > 1` **or** `read_only == true` (`@ea` / `/ask`), force `use_project_main_session = false` (isolated pooled ACP worker session; hard `copilot_readonly_tools` minus `web_fetch` for read-only) so parallel workers do **not** serialize on the single `FullAccess` `project_main_lock`!

Explicit shortcuts (`/project`, `@ea`/`@lead`/`@worker`, `/ask`, `/jira KEY`, `/tree`, `/all`) remain as **0-latency bypasses**.

---

## 7. Implementation Map, RPC Surface & Verification Gates

- **`crates/orca-acp/src/transport.rs` & `profiles.rs`:** Generalize `isolate_critic` → `isolate_headless_json_role` (`"critic" | "first_mate"`), zero-tool + `--disable-builtin-mcps` + `--disable-mcp-server orca-memory` + `--trust-folder` envelope; update `d:\Workspace\copilot\hooks\copilot_hook_guard.py:1718` & `guardrails.json:7, 38`.
- **`crates/orca-daemon/src/trajectory_harvester.rs:124`:** Skip `/.orca-slim/` in `is_noise_harvest_cwd`.
- **`crates/orca-protocol/src/flow_card.rs` & `crates/orca-daemon/src/store.rs`:** Relax `sanitize_word_caps` & `CardSummary::normalize` to CJK-safe char caps, update `fixtures/harmony_codec_golden.jsonl`, fix `kripke != "true"` at `store.rs:234`, add `card_author` / `first_mate_model` / `synthesis_latency_ms` to `FlowTelemetry`.
- **`crates/orca-protocol/src/types.rs:255` & `ProjectConfigTab.tsx`:** Add `workspace_domain: Option<String>`.
- **`crates/orca-storage/src/governance.rs` & `crates/orca-daemon/src/dispatch.rs`:** Add `list_global_personal_entries()` + central `knowledge_entry_matches_project` across all 6 reader sites (`:2955, :3316, :3390, :3413, :3512, :3906`); fix `dispatch.rs:3146` (`"project"`→`"app"`) and `mindtree.rs:957` (`"advisory"`→`"project_adr"`); add CJK-weighted human-only `check_quote_gate`.
- **`crates/orca-daemon/src/first_mate.rs` (new):** Dedicated 1-slot `WarmAcpPool`, `[first_mate]` TOML config, `FactBundle` extractor (including benchmark/visual/outbox/anchor pointers), `FirstMateCardDraft` parser + locked post-overlay, 3-axis memory classifier, Helm router.
- **`crates/orca-daemon/src/heuristics.rs` (new) + `solver.rs` + `server.rs`:** Dynamic registry wired into **both** `handle_v2_helm_dispatch_live` & `work_executor.rs:2204`, strict env allowlist, Win32 Job Object, binary probing, Named Pipe UI capability token, reuse `stc.rs` + `consolidator.rs` signature detection.
- **RPCs:** `v2.first_mate.status`, `v2.heuristics.{list,propose,compile,approve,deprecate,run}`.
- **UI (`tokens.css` only):** `AI` / `Fallback` badge + real single-card `Re-author` in `FlowCardRenderer.tsx`; `Personal | Work Env | Project` pills in Weekly Review; `Heuristics` list + 1-click `Recompile vN+1` in Settings (`Skills & Bots`).

### Verification Gates
- **Phase 1:** Post-overlay tamper test (cannot fake checks, clear `danger_flags`, or set `can_quick_approve` on `kripke = "false" | "ungrounded"`), 0-tool / disabled-MCP verification, timeout fallback, single-card `resynthesize` guard, Chinese/Sanguo `briefing` quality check.
- **Phase 2:** SQLite CHECK parity tests, cross-domain isolation test (corporate `env:corp` never appears in personal repo or `is_soul_candidate`), human-only CJK `check_quote_gate` test.
- **Phase 3:** SHA-256 tamper rejection, strict env allowlist test (no leaked tokens), Win32 Job Object memory/tree kill test, Named Pipe missing-token rejection test for human-only RPCs, `v1 → v2` fixture promotion test.
- **Phase 4 & UI:** Parallel `dispatch_workers` non-serialization test, `npm --prefix desktop run build`, `node scripts/guardrails.mjs --diff`, `node scripts/visual-check.mjs` (`nestedGlass === 0`, `docOverflow === 0`).

---

## Appendix A — Carbon Critic Review Delta (`Gemini Carbon (High)`)

| Severity | Finding Caught Against Live Codebase | Spec Fix Applied |
| :--- | :--- | :--- |
| **P0** | `WarmAcpPool` pools stdio process only (`session/new`→`session/delete` per turn); 32-turn persistent session causes cross-repo injection, dead-diff token drag & `trajectory_harvester` self-harvest loop | Switched to dedicated 1-slot `WarmAcpPool`, stateless 1-turn executions, and `/.orca-slim/` harvester exclusion (§3.1) |
| **P0** | Non-`critic` roles leak Sanguo persona, 7 skills, ~500ms hooks, `web_fetch` exfil, and write-capable `orca_memory_capture` (`is_human = true`) MCP | Extended `isolate_critic` to `"first_mate"`, zero tools, `--disable-builtin-mcps`, `--disable-mcp-server orca-memory`, `--trust-folder`, hook fast-exit (§3.1) |
| **P0** | Dropping `orca-card` drops `benchmark`/`visual`/`outbox`/`anchor` paths; missed `flow_card.rs:117` word caps & `store.rs:234` `kripke == "false"` bug; `FlowCardRenderer` can't read outer `payload_json`; batch `resynthesize` stalls | Rust extracts artifact pointers into `FactBundle`; relaxed CJK-safe caps in all 3 files + fixed `kripke != "true"`; moved badge fields onto `FlowTelemetry`; single-`card_id` LLM re-author (§3.2–3.3) |
| **P0** | `scope='global'` ignores `scope_id` across 6 readers -> corporate `env:<domain>` leaks into personal repos & `<!-- orca-soul -->`; live CHECK bugs at `dispatch.rs:3146` & `mindtree.rs:957`; missing `ProjectConfig.workspace_domain` | Added central `knowledge_entry_matches_project` + `list_global_personal_entries()`, required `workspace_domain` in Phase 2, normalized `app` `scope_id` to `project_slug`, logged both CHECK fixes (§1, §4.1) |
| **P0** | `check_quote_gate` (16 chars) rejects short CJK rules yet allowed quoting AI cards/diffs | Restricted `personal`/`env` quotes to human-authored text only + CJK-weighted length (`>= 8` CJK or `>= 16` scalar) (§4.2) |
| **P0** | `RoutingConfig::save_to_path` wipes unknown `[routing]` fields | Moved config to preserved `[first_mate]` TOML section (§3.1) |
| **P0** | `solver.rs` never called by `v2.helm.dispatch`; invalid `heuristic_review` `card_type`; `seal_shared_tool_env` leaks API keys; Named Pipe has no same-user auth; no Win32 Job Object / `WindowsApps` python guard | Wired into Helm + `work_executor`; reused `review_verdict`/`MergeLite`; strict env allowlist, Job Object, binary probe, Named Pipe UI capability token (§5) |
| **P0** | Parallel `dispatch_workers` serializes on `FullAccess` `project_main_lock`; `@ea`/`/ask` lacks hard read-only tool stripping | Forced `use_project_main_session = false` for `N > 1` or `read_only = true` with hard read-only tool profile (§6) |
| **P2** | Avoid `personal.md` split-brain, 3rd pattern detector, and noisy auto-recompile | Reused `lessons.md`/`<!-- orca-soul -->`, reused `stc.rs`/`consolidator.rs`, made `vN → vN+1` explicit 1-click (§4, §5.2) |
