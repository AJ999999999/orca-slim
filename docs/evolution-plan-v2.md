# Orca Slim Evolution Plan v2 (Canonical Merged — Plan B: Ledger-First)

> **Status:** Historical Design Baseline (Dec 21, 2026) — Core runtime, dual-mode Copilot sync, 3-role org model, and the 3-phase Experience Compiler are now documented in [`ARCHITECTURE.md`](./ARCHITECTURE.md), [`EXPERIENCE-COMPILER.md`](./EXPERIENCE-COMPILER.md), and [`DUAL-MODE-COPILOT.md`](./DUAL-MODE-COPILOT.md).  
> **Baseline:** `orca-slim` `main` at **`a05f39e`** (Phase 1 governance storage committed) + Phase 1.5 pack (`orca-copilot-phase15-pack-fixed.zip`, 20/20 tests green with `-W error`)  
> **Supersedes:** `implementation_plan.md` (v1), English draft `implementation_plan_v2.md`, and Chinese draft `orca_slim_evolution_plan_v2_ledger_first.md`

---

## 1. Canonical Names & Contracts (Reconciled Across Rust, Python & JSON)

| Concept | Canonical Name / Values | Notes |
| :--- | :--- | :--- |
| **App Lifecycle Tier** | `app_tier`: `'A' \| 'B' \| 'C'` (default `'C'`) | `A` = Core Evolving (~3–5 apps); `B` = Fade-out / Maintenance (~5–7 apps); `C` = L1/L2 Support (~10–40 apps). Matches `app-contract.json`, `inbox.schema.json`, `bot-soul.md`, and `copilot_hook_guard.py`. |
| **Outbox Action Kind** | `target_type`: `'jira_reply' \| 'mr_note' \| 'mr_create' \| 'deploy_promote' \| 'agent_dispatch' \| 'ledger_write'` | Matches `wiki-ledger/schemas/outbox.schema.json`. Replaces draft `action_kind`. |
| **Outbox Payload Fields** | `preview_md`, `payload_json` | Matches both `outbox.schema.json` and SQLite `action_outbox`. |
| **`knowledge_entries` PK** | `id TEXT PRIMARY KEY` (keep Phase 1 `kn-<uuid>`) | Never replace PK in-place. Add `source_file` + `source_hash` (unique index when non-null) as additive columns. |
| **Stack Traits (Atomic)** | `dotnet-framework-iis`, `dotnet-core`, `docker`, `gitlab-ci`, `openshift`, `helm`, `vue`, `python-web`, `python-etl` | Kept strictly orthogonal. Plain `Dockerfile`/`deploy/`/`templates/` must **not** trigger `openshift`. |

---

## 2. Executive Summary (Why Plan B: Ledger-First)

`orca-slim` is already strong at **execution, isolation, and verification** (Rust daemon, dual WAL SQLite, `PromptIR`, session-isolated cross-model critic, SHA-256-pinned `pre_review` hooks, read-only headless executor, offline `review.html` packs, Phase 1 governance tables). Meanwhile, interactive work uses the **`C:\WorkSpace\wiki\ledger\` + `copilot_hook_guard.py`** ecosystem.

**Plan B eliminates split-brain by separating slow-changing human knowledge from fast-changing runtime state:**

| Layer | Authoritative Store | Role |
| :--- | :--- | :--- |
| **Long-Term Knowledge (Slow, Human-Owned, Portable)** | `C:\WorkSpace\wiki\ledger\` (Git + Markdown) + `skills/<app>/app-contract.json` | SSOT for `lessons.md`, `decisions/*.md`, `proposals.md`, `CHARTER.md`, `rulings.md`, `bot-soul.md`, `apps/*.md`, `stacks/*.md`. Readable directly by Copilot CLI, Antigravity, VS Code, and Orca. |
| **Real-Time Reflexes & Hard Red Lines** | `~/.copilot/hooks/copilot_hook_guard.py` + `guard_rules/` (`__init__.py` + `ledger_write.py` + `modes.py`) | 0-LLM deterministic guardrails during live tool calls (blocks TLS bypasses, unrequested fallbacks, test skips, PROD mutations, unauthorized ledger edits; logs heartbeats). |
| **Runtime State, Sync, Watchdog & Control Plane UI** | `orca-core.db` + `orca-index.db` (FTS5) + `orca-daemon` + Electron Desktop UI | Authoritative for operational state (`work_items`, `decision_gates`, `waivers`, `bot_schedules`, `workday_briefings`, `project_state_cards`, `governance_events`, and Phase 3 `action_outbox` + `watchdog_runs`). Syncs `wiki\ledger\` into `knowledge_fts`, runs 0-LLM Watchdog, and writes back UI approvals with `.orca-ledger.lock` + `SelfWriteRegistry` + Git commit. |

---

## 3. Explicit Non-Goals

| Rejected Idea | Reason |
| :--- | :--- |
| Build a separate `work-assistant/` Git repo alongside `wiki\ledger\` | Creates a third competing source of truth. |
| Treat `orca-core.db.knowledge_entries` as an independent write master once `wiki\ledger\` sync lands | Causes split-brain between naked terminal Copilot CLI and Orca Desktop. |
| Let bots or `distill_episode()` write directly to `lessons.md`, `decisions/`, `CHARTER.md`, `rulings.md`, or `TrustedKernel` | Violates Ostrom commons governance; drives memory rot & normalization of deviance. |
| Add 24/7 cloud VMs, webhooks, NAT tunneling, or persisted enterprise SSO browser cookies | Unnecessary enterprise attack surface (`git worktree` does not isolate cookies). |
| Run 4–5 model blind councils on routine changes | High credit cost ("peacock tail"); revisit only if single-critic metrics prove blind spots. |
| Auto-delete dirty worktrees, `scratch/`, or caches unattended | Irreversible local data loss; cleanup stays 0-LLM read-only dry-run. |

---

## 4. Target Architecture & 9 Hard Invariants

```mermaid
flowchart TB
  subgraph Truth["1. Human-Owned Long-Term Truth (Git + Markdown)"]
    LG["C:\WorkSpace\wiki\ledger\ (lessons, decisions, proposals, CHARTER, rulings, bot-soul, stacks)"]
    AC["skills/<app>/app-contract.json (tier A/B/C, active_epoch, traits)"]
  end

  subgraph Reflex["2. Real-Time Reflex Layer (Copilot CLI Hooks)"]
    HG["copilot_hook_guard.py + guard_rules/ (PreToolUse, Stop, Heartbeats)"]
    LA["ledger.py auto (Post-Commit / SessionEnd)"]
  end

  subgraph Orca["3. Orca Slim Core (orca-daemon)"]
    WTC["watchers.rs + Locked MD Writer (.orca-ledger.lock + SelfWriteRegistry + git commit)"]
    WD["0-LLM Watchdog (5 checks, quiet when clean)"]
    CORE[("orca-core.db (Runtime SSOT)")]
    IDX[("orca-index.db (Rebuildable FTS5 + STC Tags)")]
    EXC["work_executor.rs + EvalRunning + 3 Circuit Breakers"]
  end

  subgraph UI["4. Desktop Control Plane (Electron)"]
    IN["Decision Inbox"]
    OUT["Action Outbox"]
    MEM["Memory & App Workbench"]
    HLT["Setup Health & Reflect"]
  end

  HG <--> LG
  HG --> AC
  LA --> LG
  WTC <--> LG
  WTC <--> AC
  WTC --> IDX
  WD --> HG
  WD --> LG
  WD --> CORE
  EXC --> IDX
  EXC --> CORE
  CORE <--> UI
  IDX <--> UI
```

### 9 Non-Negotiable Invariants
1. **Single authoritative write path for long-term memory:** Once Phase 2 ledger sync is enabled, UI Promote/Pin/Retire edits `wiki\ledger\` via `.orca-ledger.lock` + `SelfWriteRegistry` + local Git commit — never SQLite-only state.
2. **STC anti-noise funnel:** Raw `distill_episode()` extractions stay as 30-day synaptic tags in `orca-index.db.insights_decisions` and are promoted to `proposals.md` / Inbox **only** on 4 salience gates (`seen >= 2`, human `verdict.submit`/`[collab]`, rollback/2-strike/`PremisesOverturned`, or security/data-loss/PROD incident).
3. **Decision authority ceiling:** `[workaround]` entries bind strictly to single-app `repos:` — **never** `pinned`, **never** `traits:`, decaying out of hot injection after 45 days. Exploratory refactor hypotheses stay in `STATE.md`/`sessions/`.
4. **Active Epoch baseline:** Agents ignore git commits prior to declared `active_epoch_sha` as design precedent (keeping only explicit `DEAD_END` notes in `decisions/`).
5. **Cache-tier purity:** `CHARTER.md` and `pinned` global rules live in `SessionStable`; dynamic top-N FTS retrievals always append in `CacheTier::TurnDelta` (prompt tail).
6. **Deterministic veto:** One failing deterministic check (`oxlint`, `ruff`, `ty`, `dotnet format`, `ast-grep`, `glab ci lint`, `trivy`, `hadolint`, `parity.py check`, or unauthorized test tampering) vetoes any number of approving AI reviews.
7. **Read-only headless execution + two-stage Outbox:** Background bots stay `PermissionMode::Ask` (auto-deny `-32001`); external side effects stage in `action_outbox` and execute only after explicit human approval.
8. **`manual_override` always wins:** Locked owner notes and human-overridden entries can never be overwritten by Boot, Wrap-up, or Dreaming automation.
9. **Zero silent green (Anti-Grice):** Missing external verification is explicitly labeled `not_verified`; Watchdog surfaces silent hook/ledger/index/waiver failures as Inbox alert cards.

---

## 5. Storage Schema Plan (`orca-core.db` & `orca-index.db`)

### 5.1 Already Committed in Phase 1 (`a05f39e`)
- `orca-core.db`: `knowledge_entries` (`id TEXT PRIMARY KEY`), `waivers`, `bot_schedules`, `workday_briefings`, `project_state_cards`, `governance_events`.
- `orca-index.db`: `knowledge_index` + `knowledge_fts` (FTS5 with sync triggers + `rebuild_knowledge_fts_from`).

### 5.2 Phase 2 Additive Migration (Must Guard Every `ALTER TABLE` via `PRAGMA table_info(...)`)
Before enabling bidirectional `wiki\ledger\` sync, export any existing Phase 1 `knowledge_entries` rows to `proposals.md` (preserving `citation_count`, `distinct_projects`, `promoted_by`).

```sql
-- Extend project_state_cards (canonical app_tier: 'A' | 'B' | 'C')
ALTER TABLE project_state_cards ADD COLUMN app_tier TEXT NOT NULL DEFAULT 'C'
  CHECK(app_tier IN ('A', 'B', 'C'));
ALTER TABLE project_state_cards ADD COLUMN active_epoch_sha TEXT;

-- Extend knowledge_entries (keep id TEXT PRIMARY KEY; reposition as synced projection + telemetry)
ALTER TABLE knowledge_entries ADD COLUMN source_file TEXT;
ALTER TABLE knowledge_entries ADD COLUMN source_hash TEXT;
ALTER TABLE knowledge_entries ADD COLUMN trigger_traits_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE knowledge_entries ADD COLUMN authority_level TEXT NOT NULL DEFAULT 'project_adr'
  CHECK(authority_level IN ('workaround', 'project_adr', 'stack_rule', 'global_standard'));
ALTER TABLE knowledge_entries ADD COLUMN superseded_by TEXT;
ALTER TABLE knowledge_entries ADD COLUMN invalidates_when TEXT;
ALTER TABLE knowledge_entries ADD COLUMN last_verified_at INTEGER;
CREATE UNIQUE INDEX IF NOT EXISTS idx_knowledge_source_hash
  ON knowledge_entries(source_file, source_hash) WHERE source_hash IS NOT NULL;
```

### 5.3 Phase 3 Tables (Add Only When Readers/Writers Land)
- **`governance_events` `CHECK` expansion:** SQLite cannot `ALTER TABLE` a `CHECK` constraint — use a **table-rebuild migration** (create new → copy rows → drop → rename, matching `index_db.rs`'s v0→v1 migration) to add `'watchdog_alert'`, `'circuit_breaker_tripped'`, `'outbox_approved'`, `'outbox_edited'`, `'outbox_rejected'`.
- **`action_outbox` (canonical `target_type` + full audit columns):**

```sql
CREATE TABLE IF NOT EXISTS action_outbox (
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL,
  project_id TEXT,
  work_item_id TEXT,
  app_name TEXT NOT NULL,
  target_type TEXT NOT NULL CHECK(target_type IN (
    'jira_reply', 'mr_note', 'mr_create', 'deploy_promote', 'agent_dispatch', 'ledger_write'
  )),
  target_ref TEXT,
  title TEXT NOT NULL,
  preview_md TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  evidence_status TEXT NOT NULL CHECK(evidence_status IN ('verified', 'partial_verified', 'not_verified')),
  likely_failure_point TEXT,
  status TEXT NOT NULL CHECK(status IN ('pending', 'approved', 'executed', 'rejected', 'failed')),
  edited_by_human INTEGER NOT NULL DEFAULT 0,
  decided_by TEXT,
  decided_at INTEGER,
  execution_receipt TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  executed_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_outbox_status_created ON action_outbox(status, created_at DESC);

CREATE TABLE IF NOT EXISTS watchdog_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  overall_status TEXT NOT NULL CHECK(overall_status IN ('quiet', 'warn', 'alert')),
  report_json TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
```

---

## 6. Deterministic Toolchain, Watchdog & 3 Circuit Breakers

### 6.1 3 Daemon-Owned Circuit Breakers (Phase 2, `work_executor.rs`)
1. **Inventory Spillover:** Tier-A changes touching `auth` or `shared_contract` require a deterministic caller census (`runs/<id>/inventory.json`); editing callers outside the census halts and escalates.
2. **Blast Radius Breach:** `git diff --stat` > 2× planned files, or Tier-B/C touching dependency/project files (`.csproj`, `packages.config`, `package.json`, `pyproject.toml`), halts and escalates.
3. **2-Strike Thrashing:** Two consecutive `eval_report.json` failures with the same normalized error signature stop auto-requeue and escalate with a zero-history Escape Hatch option.

### 6.2 Deterministic Toolchain (`EvalRunning` + Helm-Ready Pipeline)
- **Code checks:** `oxlint --type-aware` (JS/TS/Vue), `ruff check` + `ty check` (Python), `dotnet format --verify-no-changes` / Roslyn (`.NET`), `ast-grep` (cross-language rules).
- **OpenShift + GitLab CI (4-stage):** `oc process --local` (drop-in `helm template` later) → `glab ci lint` + `trivy config` + `hadolint` → `oc apply --dry-run=server` + `oc diff` + `parity.py check` → manual `deploy-apply` / `action_outbox(target_type='deploy_promote')`.
- **Dual-profile LSP:** Default `lsp-config.lite.json` (`pyright` + `typescript` + `vue` `hybridMode: true`); on-demand `lsp-config.dotnet-refactor.json` adding Roslyn for heavy Tier-A `.NET Core` refactors.

### 6.3 5-Check 0-LLM Watchdog (`scripts/watchdog_check.py` + Phase 3 `scheduler_loop.rs`)
1. Hook heartbeats & failure rate (`guard-runs-*.jsonl` vs `session-store.db`, including `first_day` sessions).
2. Ledger commit ingestion freshness & undistilled backlog.
3. `lessons.md` contract lint (ghost lines, missing `verified:`, 45-day decay cliff).
4. Hook config hygiene (wrong casing **and** unknown event names in `hooks/*.json`).
5. Index sync & expiry (`orca-index.db` mtime vs `lessons.md`, overdue `waivers`, due `project_state_cards.follow_up_date`).
- All clean → `[quiet]`. Alerts dedupe via `.orca-ledger.lock` + `dedupe_key`.

---

## 7. Phased Rollout Roadmap

| Phase | Status | Scope | Done Criteria |
| :--- | :--- | :--- | :--- |
| **Phase 1** | **Done (`a05f39e`)** | `orca-core.db` governance tables, `knowledge_fts`, persistent `bot_schedules`, candidate-only `verdict.submit`, Phase 1 RPCs. | 42/42 Rust tests passed (`orca-storage` 21, `orca-daemon` 21). |
| **Phase 1.5** | **Code-complete (deploy pending) (`orca-copilot-phase15-pack-fixed.zip`)** | `guard_rules/__init__.py`, default-deny `ledger_write.py` (incl. `git -C`/`--git-dir`), `cmd_code == 0` fix, orthogonal `detect_stack_traits`, expanded auth census, shell TLS deny, locked/deduped `append_bot_inbox`, 5-check `watchdog_check.py`, `bot-soul.md`, aligned schemas. | 20/20 tests passed with `python -W error` (zero warnings). Deploy & live-verify pending on work laptop where `C:\WorkSpace\wiki\ledger` lives. |
| **Phase 2** | **Code-complete** | Additive `PRAGMA table_info` migration on `knowledge_entries` & `project_state_cards`; `wiki\ledger\` watcher + locked Markdown write-back (`SelfWriteRegistry` + Git commit); anti-Gricean `handoff.schema.json`; real `EvalRunning` checks + 3 circuit breakers; `CacheTier::TurnDelta` top-N FTS retrieval. | Upgrade test on Phase 1 DB passes; failing lint/test-skip vetoes critic; missing check records `not_verified`; prefix cache hash unchanged across varying top-N retrievals. 72 Rust tests pass (`orca-storage` 23, `orca-daemon` 46, `orca-protocol` 3); live ledger deployment & UI Pin/Retire wiring remain in Phase 3. |
| **Phase 3** | **Code-complete (execution adapters pending)** | `action_outbox` + `watchdog_runs` + `governance_events` table-rebuild migration; 9–5 Boot/Wrap-up/Dreaming + `[quiet]` + record-before-notify; STC capture funnel; Desktop UI (`ActionOutboxPanel`, `MemoryWorkbenchPanel`, existing `DecisionInboxPanel`); human Pin/Retire ledger write-back. | 120 workspace tests pass (`orca-daemon` 53, `orca-storage` 28, `orca-protocol` 3); broken hook / ghost lesson triggers red Watchdog card (pack code-complete, deploy pending); Outbox approval stores execution receipt via `outbox.mark_executed` (target-specific execution adapters pending); UI Pin/Retire commits cleanly to `wiki\ledger\`. |
| **Phase 4** | **Code-complete (`setup_metrics.py` pending)** | 5 Lauren Tan guardrails (unsolicited `.md` gate, diff-only inline suppression ban + Tier-A opt-in URL-only comments, Promote-to-Lint `superseded_by: rule:*`, `import-linter` boundary check, instruction-edit warning check); 30s Approve friction banner (`DecisionSummary.likely_failure_point` + `strongest_counter_argument`); executable 2-strike Escape Hatch (`work_item.escape_hatch` RPC + `DecisionInboxPanel` button); `BotScorecardPanel` (`ignore / undo / reuse` governance strip); `orca-cli chaos-drill` (calls daemon `governance.chaos_drill` against real production guards) & read-only `cleanup-audit`. | Real chaos drill catches 5/5 injected faults in isolated temp dir; cleanup audit flags dirty worktrees and deletes 0 files; Rust tests & desktop `tsc`/`vite` build pass. External `setup_metrics.py` & `copilot_hook_guard.py` mirroring remain pending. |

---

## 8. Resolved Decisions (All 8 v1 Open Questions)

| # | Question | Final Decision |
| :--- | :--- | :--- |
| **1** | `auto_promote_min_clean_streak: 20` | Governs `ergodic_sandbox` execution autonomy only (rename to `auto_approve_sandbox_after_clean_streak`); never auto-promotes memory to `TrustedKernel`. |
| **2** | Legacy `bots/*/MEMORY.md` migration | Import as `status='active', trust_tier='advisory', scope='bot'` (into `TurnDelta`); promote to `trusted_kernel` only via human Dreaming review. |
| **3** | `distinct_projects >= 2` for `global` | Soft warning with human override allowed when `applies_when` + `failure_boundary` + `invalidates_when` are filled. |
| **4** | Windows wake catch-up | `orca-daemon` owns idempotent catch-up via `last_date_key` on startup/timer tick (optional Task Scheduler auto-start for daemon). |
| **5** | Test-tampering check | **Hard veto:** deleted test files, net drop in assertion count, newly added `.skip`/`[Ignore]`/`Skip=`/`xit`/`.only`. **Top banner warning:** normal test additions/edits. |
| **6** | `blind_panel` (2–3 model panel) | Deferred until scorecard metrics prove single-critic blind spots. |
| **7** | Browser / SSO ambient authority | No browser automation; use Jira/GitLab/OpenShift MCP & CLI. Future browser tools must use isolated non-SSO profiles. |
| **8** | Headless write mode (`PermissionMode::Ask`) | Keep read-only + `action_outbox` through Phase 2–3. In Phase 4, optionally evaluate `AcceptEdits` strictly inside disposable non-main git worktrees. |
