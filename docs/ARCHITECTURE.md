# Orca Slim Architecture

> **Current as of:** branch `orca-slim-v2` (Helm orchestration, isolated worktrees, Decision Cards, Model Routing & Skills Settings, Experience Compiler, Dual-Mode Copilot)

Orca Slim is a **2-tier local-first system**: one native Rust daemon owns all state, processes, and intelligence loops; a thin Electron desktop shell and CLI connect over a single streaming JSON-RPC 2.0 transport. For full details on the base Copilot v7 repo (`d:\Workspace\copilot`) and hook/MCP/worktree integration, see [COPILOT-INTEGRATION.md](COPILOT-INTEGRATION.md).

```mermaid
flowchart TB
  subgraph Clients["Clients (Thin Presentation & CLI)"]
    UI["Electron 35 + React 19 + Vite 6 (desktop/: Home, Mailbox, Bot Studio, Build, Triage, Fleet, Memory)"]
    CLI["orca-cli (CLI + mcp-serve + mcp-memory)"]
    TERM["External Copilot CLI (~/.copilot/ + Layer-0 hooks)"]
  end

  subgraph Daemon["Single Native Core (orca-daemon)"]
    RPC["JSON-RPC 2.0 Server (Named Pipe / Unix Socket) + EventBus"]
    V2["Helm v2 Runtime (v2_rpc, card_synthesis, run, gate, clerk)"]
    ACP["ACP Supervisor (orca-acp: copilot --acp, agy acp, WarmAcpPool)"]
    SYNC["Dual-Mode Sync (native_sync.rs + CopilotNativeObserver)"]
    PTY["Native PTY Host (orca-pty + VT100 + LZ4 Scrollback)"]
    EXP["Experience Compiler (trajectory_harvester, working_state, consolidator, copilot_brain, memory_lifecycle)"]
    WORK["Work Engine & Autonomous Executor (work_engine, work_executor, autonomy, eval_toolchain)"]
  end

  subgraph Storage["Local State & Human-Owned Memory"]
    CORE[("orca-core.db (WAL Runtime SSOT)")]
    V2DB[("orca.db (runs, notes, cards <- events.jsonl)")]
    IDX[("orca-index.db (Rebuildable FTS5 + Signals)")]
    MEM["~/.orca-slim/memory/ (lessons.md, proposals.md, projects/*/STATE.md, rules/)"]
    COP["~/.copilot/ (copilot-instructions.md, hooks/, skills/, mcp-config.json, session-state/)"]
  end

  UI <--> RPC
  CLI <--> RPC
  TERM <--> COP
  TERM -. "orca-memory MCP" .-> CLI
  RPC --> V2
  RPC --> ACP
  RPC --> PTY
  RPC --> SYNC
  RPC --> EXP
  RPC --> WORK
  V2 <--> V2DB
  V2 --> ACP
  SYNC <--> COP
  EXP <--> MEM
  EXP <--> COP
  EXP --> CORE
  EXP --> IDX
  ACP --> CORE
  WORK --> CORE
  WORK --> IDX
```

---

## 1. Rust Workspace Crate Map (`Cargo.toml`)

| Crate | Ownership & Responsibilities |
| :--- | :--- |
| **`orca-protocol`** | Wire DTOs (`RpcRequest`/`RpcResponse`, `DaemonNotification`, `AgentSessionRecord`, `WorkItem`, `DecisionGate`), `MaterialFact` / `NarrowingClause` / pure-Rust `check_quote_gate()`, and model catalog types. |
| **`orca-storage`** | Dual WAL SQLite databases: `CoreDb` (`orca-core.db` — projects, worktrees, sessions, `journal_events` with delta compaction, rewind checkpoints, `knowledge_entries`, `knowledge_citations`, `project_state_cards`, `skill_registry`, work items, bot chats) and `IndexDb` (`orca-index.db` — rebuildable FTS5 for `vault_messages`, `insights_decisions`, `knowledge_index`, `skills_index`, plus `harvester_checkpoints` & `harvested_signals`). |
| **`orca-workspace`** | Safe workspace file access (`open_contained_regular_file`, `SelfWriteRegistry`), Git worktree lifecycle (`add_worktree`, `archive_linked_worktree`, `remove_worktree`), and 3-tier materializer. |
| **`orca-pty`** | Direct-argv `portable-pty` host (`SpawnPtyOptions { shell, args, cwd, cols, rows }`), Windows `.cmd`/`.bat` resolution, VT100 terminal emulation, coalesced output streaming, and LZ4 binary scrollback checkpoints. |
| **`orca-context`** | Context Engineering Kernel: `build_sealed_child_env`, 4-tier `ProjectConfig`, cache-tier `PromptIR` compiler (`ImmutableKernel` → `SessionStable` → `TurnDelta`), unified skill loader (`~/.copilot/skills` + `skills/` + `.github/skills`), bot registry, structured handoff packets, and Copilot model reconciliation (`reconcile_bot_models_with_catalog`). |
| **`orca-acp`** | Single-protocol ACP transport (`copilot --acp`, `agy acp`), multimodal image prompts, `ORCA_PROMPT_BOUNDARY`, live capability & 5-to-3 effort tier mapping, turn-ID-keyed `IdleCompactionController`, `WarmAcpPool`, `AgyBrainObserver`, and Git-tree `RewindCheckpointService`. |
| **`orca-mcp`** | MCP server registry, resolution, and `orca-work` tool specifications/translators. |
| **`orca-daemon`** | Main daemon binary orchestrating RPC dispatch (`dispatch.rs`, `dispatch_work.rs`, `dispatch_git.rs`, `dispatch_fs.rs`, `dispatch_mcp.rs`), Helm v2 orchestration (`v2_rpc.rs`, `store.rs`, `run.rs`, `gate.rs`, `clerk.rs`, `card_synthesis.rs`), dual-mode Copilot sync (`native_sync.rs`), Experience Compiler (`trajectory_harvester.rs`, `working_state.rs`, `consolidator.rs`, `copilot_brain.rs`, `memory_lifecycle.rs`, `ledger.rs`, `stc.rs`), idle compaction (`compaction_loop.rs`), and bot execution (`work_engine.rs`, `work_executor.rs`, `autonomy.rs`). |
| **`orca-cli`** | Slim CLI client (`orca-cli`) plus two stdio MCP servers: `mcp-serve` (`orca-work` for autonomous bots) and `mcp-memory` (`orca-memory` for interactive Chat & terminal Copilot CLI). |

---

## 2. Prompt Cache Architecture (`PromptIR`)

Every prompt assembled by `orca-context::compile_prompt_ir` strictly separates content by cache stability and trust level:

1. **`CacheTier::ImmutableKernel` (`TrustLevel::TrustedKernel`):** Compact workspace & trust-boundary rules.
2. **`CacheTier::SessionStable`:**
   * Repo instructions (`AGENTS.md`), available skill headers, **Pinned Invariants** (`trust_tier = trusted_kernel`, ≤ 1.6 KB), and active **Project Working State (`STATE.md`)** (≤ 1.4 KB).
   * Delivered once on Turn 1 of a fresh session (never re-injected on `--resume` or CLI ↔ Chat switches).
   * For Copilot, `~/.copilot/copilot-instructions.md` is loaded natively by the CLI and never double-injected.
3. **`CacheTier::TurnDelta`:**
   * Per-turn Top-3 matched skeleton memories from `knowledge_fts` (≤ 1.2 KB), appended as a fenced `<!-- orca-memory-context:start --> ... <!-- orca-memory-context:end -->` suffix so prior-turn prompt prefix caches stay intact and UI/Vault display strips it cleanly.

---

## 3. Helm v2 Orchestration Runtime (`orca.db`, `orca-daemon.toml`, Decision Cards)

* **Append-only JSONL + 3-table projection (`store.rs`):** Every v2 mutation writes to `~/.orca-slim/projects/<id>/events.jsonl` and projects into `orca.db` (`runs`, `notes`, `cards`). `orca-daemon --rebuild-db` deterministically reconstructs `orca.db` from JSONL. Startup calls `V2Store::normalize_legacy_records` to normalize legacy name-keyed `project_id`s to registered UUIDs and update legacy `> First Mate >` breadcrumbs to `> Helm >`.
* **Isolated Git Worktree Dispatch (`dispatch.rs`):** `v2.helm.dispatch` (alias `v2.first_mate.dispatch`) provisions `<repo-parent>/.orca-task-worktrees/<proj-slug>-<hash8>/<run_id>` on branch `helm/<run_id>` from `base_sha`, auto-junctions `node_modules` / `desktop/node_modules` / `apps/web/node_modules`, and runs a `FullAccess` Copilot ACP worker with `ORCA_BOT_ROLE=worker` and tier effort mapping (`easy: low`, `medium: medium`, `difficult: high`).
* **Deterministic Decision Card Synthesis (`card_synthesis.rs`):** `collect_worktree_diff_and_stats` reads tracked + untracked diffs against `base_sha`; strips `<final_answer>` XML, Turn-0 narration, and duplicate `native_sync` blocks; deduplicates overlapping obligations; extracts bilingual structured fields, verification proof rows, and visual proof images (served via path-contained `v2.media.preview`); computes a 7-axis risk profile + `TimeBreakdown`; and stores raw output strictly off-card (`raw_log`).
* **Real Merge / Discard / Follow-Up (`v2.cards.action`, `v2.cards.reply`):** Supports `approve` / `approve_as_precedent` (fail-closed pre-merge checks + `git merge --no-ff` + junction-safe cleanup), `reject` (worktree/branch discard), `revert`, `reopen`, `toggle_obligation`, and `run_obligation`. Follow-up turns (`spawn_card_followup_turn`) auto-recover stale sessions and surface explicit errors in `payload.resolution` (`status: "error"`).
* **Live Model Routing (`run.rs`, `orca-daemon.toml`):** `v2.models.catalog` discovers Copilot's live model list with version-aware auto-upgrade. `orca-daemon.toml` defines per-tier executors & reviewers (defaulting Medium/Difficult to `deepseek:latest` → `minimax:latest`, hot-reloadable via `v2.routing.get` / `v2.routing.save`).

---

## 4. 3-Role Multi-Bot Org & Dynamic Skills

Permanent bots live under `bots/` (and are packaged into `resources/config/bots/`):

| Bot ID | Role | Default Responsibility |
| :--- | :--- | :--- |
| **`lead`** | Team Lead (Helm) | Single front door for planning, DAG scheduling, cross-family review, answering worker consults, overruling thrashing workers, and curating skill proposals. |
| **`worker`** | Universal Copilot Engineer | Executes inside isolated `helm/*` or `bot/worker-*` worktrees with task-scoped execution profiles (`code-builder`, `data-builder`, `ci-builder`, `readonly-diag`, `issue-triage`) and dynamically mounted skills. |
| **`ea`** | Executive Assistant | Workspace/worktree cleanup audits, review prep, schedules, and briefings. |

Domain expertise lives in **`skills/*/SKILL.md`** (plus `~/.copilot/skills/`), discovered dynamically by `orca-context`, tracked in `skill_registry` + `skills_fts`, and editable in **Workspace Settings → Skills** (`skill.list`, `skill.load`, `skill.save`, `skill.set_status`). An **Independent Critic** runs on high-risk or escalated work items with session isolation (`--no-custom-instructions` + `COPILOT_PLUGIN_DIR_ONLY=true`).

---

## 5. Desktop Shell (`desktop/`)

* **Stack:** Electron 35 (`desktop/electron/main.mjs`, `preload.mjs`, `daemon-connection.mjs`) + React 19 + Vite 6 + TypeScript + Zustand + CodeMirror 6 + xterm.js.
* **Workspaces:**
  * **Home (`LaunchHomeView`):** **Ask Helm** command deck with image/file paste, dispatch modes (`Direct Task`, `Campaign Pilot #1`, `3-Way Tournament`, `Live Terminal`), live tier routing pills + Model Routing gear shortcut, priority inbox, and resume runs.
  * **Mailbox (`MailboxWorkspace`):** 3-pane Smart Mailboxes + Campaign Live DAG (`CampaignDagView`) + Infinitary-inspired Decision Cards (`ProofCardView`, `RiskChart`, `cardParser`, `v2-decision-card.css`) with Resolution Banners, branch chips, checkable + **`Ask Helm`** obligations, and session-bound **Live Chat**.
  * **Bots (`BotStudioPanel`):** Declarative `bots/{id}/` management with grouped Skills/MCPs multi-select dropdowns and modal `SOUL.md` / `MEMORY.md` editors.
  * **Build:** Primary interactive workbench — `AgentChatPanel` (12% / 76% / 12% centered layout, windowed `MessageList`, `SessionProgressTray`, `Memory` header pill, 10-second `ExperiencePulseBar`, `PromptComposer`), right-hand inspector (`Diff`, `Editor`, `War Room`), and bottom `Terminal` dock.
  * **Triage:** Decision Gates, Action Outbox, and Pending Questions.
  * **Fleet:** Bot Scorecard, Standing Bots (`@lead`, `@worker`, `@ea`), and Multi-Bot War Room.
  * **Memory:** Ledger Rules, Skills Registry, AI Vault FTS5 & Insights, Briefings, and Watchdog Health.
* **Workspace Settings (`SettingsModal`):** 5 tabs — **Project Config**, **Model Routing** (`ModelRoutingTab.tsx`), **Skills** (`SkillsTab.tsx`), **MCP Servers**, and **Hooks (`orca.yaml`)**.
* **Design System & Themes:** Governed strictly by [DESIGN.md](../DESIGN.md) and `desktop/src/styles/tokens.css` (zero arbitrary `px`/`rem` values; verified by `node scripts/visual-check.mjs` across `1440×900`, `1024×768`, and `390×844`). Standard theme toggle switches `Dark ↔ Light`; clicking the top-left Orca app icon toggles the hidden **Sanguo** war-campaign theme.
* **Packaging:** `npm --prefix desktop run pack:win` bundles `dist/`, `electron/`, release `orca-daemon.exe` & `orca-cli.exe`, and `bots/`/`skills/`/`evals/` configs into `desktop/release/Orca-Slim-0.1.0-portable.exe`.
