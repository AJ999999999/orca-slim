# Orca Slim Architecture

> **Current as of:** branch `orca-slim-v2` (v2.2 shipped: 2-DB `orca-core.db` + `orca-index.db`, Harmony protocol layer, 6-template Flow Deck, 3-stage Minimalist Duoasa Liquid Glass shell, Copilot CLI `1.0.129+`)

Orca Slim is a **2-tier local-first system**: one native Rust daemon owns all state, processes, and intelligence loops; a thin frameless Electron desktop shell and CLI connect over a single streaming JSON-RPC 2.0 transport. For full details on the base Copilot v7 repo (`d:\Workspace\copilot`) and hook/MCP/worktree integration, see [COPILOT-INTEGRATION.md](COPILOT-INTEGRATION.md).

```mermaid
flowchart TB
  subgraph Clients["Clients (Thin Presentation & CLI)"]
    UI["Electron 35 + React 19 + Vite 6 (Helm · Flow Deck · Focus Workbench + 2 Overlays)"]
    CLI["orca-cli (CLI + mcp-serve + mcp-memory + chaos-drill)"]
    TERM["External Copilot CLI 1.0.129+ (~/.copilot/ + Layer-0 hooks)"]
  end

  subgraph Daemon["Single Native Core (orca-daemon)"]
    RPC["JSON-RPC 2.0 Server (Named Pipe / Unix Socket) + EventBus"]
    V2["Helm v2.2 Runtime (v2_rpc, card_synthesis, flow_hydration, run, gate, clerk)"]
    ACP["ACP Supervisor (orca-acp: copilot --acp, _session/steering, agy acp, WarmAcpPool)"]
    SYNC["Dual-Mode Sync (native_sync.rs + CopilotNativeObserver)"]
    MAINLOOP["Project Main Loop (project_main_loop.rs)"]
    PTY["Native PTY Host (orca-pty + VT100 + LZ4 Scrollback)"]
    EXP["Experience Compiler (trajectory_harvester, working_state, consolidator, copilot_brain, memory_lifecycle)"]
    WORK["Work Engine & Autonomous Executor (work_engine, work_executor, autonomy, eval_toolchain)"]
  end

  subgraph Storage["2-DB Local State & Human-Owned Memory"]
    CORE[("orca-core.db (WAL SSOT + v2_runs, v2_notes, v2_cards <- events.jsonl)")]
    IDX[("orca-index.db (Rebuildable FTS5 + Signals)")]
    MEM["~/.orca-slim/memory/ (lessons.md, proposals/, rules/, projects/*/STATE.md)"]
    COP["~/.copilot/ (copilot-instructions.md, hooks/, skills/, mcp-config.json, session-state/)"]
  end

  UI <--> RPC
  CLI <--> RPC
  TERM <--> COP
  TERM -. "orca-memory MCP (workspaceIndependent)" .-> CLI
  RPC --> V2
  RPC --> ACP
  RPC --> MAINLOOP
  RPC --> PTY
  RPC --> SYNC
  RPC --> EXP
  RPC --> WORK
  V2 <--> CORE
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
| **`orca-protocol`** | Wire DTOs (`RpcRequest`/`RpcResponse`, `DaemonNotification`, `AgentSessionRecord`, `WorkItem`, `DecisionGate`), `MaterialFact` / `check_quote_gate()`, model catalog types, and the **Harmony-inspired protocol layer**: `OrcaEnvelope` (`OrcaRole`, `OrcaChannel`, `OrcaRecipient`, `droppable_after_final`), `WorkerCardCapsule` / `FlowCard`, and canonical `StreamableCardParser` (with lenient prose-rescue fallback). |
| **`orca-storage`** | **2-DB WAL SQLite architecture:** `CoreDb` (`orca-core.db` — projects, worktrees, sessions, `journal_events` with delta compaction, `knowledge_entries`, `knowledge_citations`, `project_state_cards`, `skill_registry`, work items, bot chats, **plus** event-sourced `v2_runs`, `v2_notes`, `v2_cards`) and `IndexDb` (`orca-index.db` — rebuildable FTS5 for `vault_messages`, `insights_decisions`, `knowledge_index`, `skills_index`, plus `harvester_checkpoints` & `harvested_signals`). |
| **`orca-workspace`** | Safe workspace file access (`open_contained_regular_file`, `SelfWriteRegistry`), Git worktree lifecycle (`add_worktree`, `archive_linked_worktree`, `remove_worktree`), and 3-tier materializer. |
| **`orca-pty`** | Direct-argv `portable-pty` host (`SpawnPtyOptions { shell, args, cwd, cols, rows }`), Windows `.cmd`/`.bat` resolution, VT100 terminal emulation, coalesced output streaming, and LZ4 binary scrollback checkpoints. |
| **`orca-context`** | Context Engineering Kernel: `build_sealed_child_env`, 4-tier `ProjectConfig`, cache-tier `PromptIR` compiler (`ImmutableKernel` → `SessionStable` → `TurnDelta`), TypeScript-namespace contract rendering, unified skill loader (`~/.copilot/skills` + `skills/` + `.github/skills`), bot registry, structured handoff packets, and live model reconciliation (`reconcile_bot_models_with_catalog`). |
| **`orca-acp`** | Single-protocol ACP transport (`copilot --acp`, retained **`agy acp`** + **`AgyBrainObserver`**), multimodal image prompts, `ORCA_PROMPT_BOUNDARY`, live capability & effort tier mapping, native Copilot `1.0.125+` **`_session/steering`**, turn-ID-keyed `IdleCompactionController`, and `WarmAcpPool`. (`RewindCheckpointService` removed.) |
| **`orca-mcp`** | MCP server registry, resolution, and `orca-work` tool specifications/translators. |
| **`orca-daemon`** | Main daemon binary orchestrating RPC dispatch (`dispatch.rs`, `dispatch_work.rs`, `dispatch_git.rs`, `dispatch_fs.rs`, `dispatch_mcp.rs`), Helm v2.2 orchestration (`v2_rpc.rs`, `store.rs`, `run.rs`, `gate.rs`, `clerk.rs`, `card_synthesis.rs`, `flow_hydration.rs`), per-project Main Loop (`project_main_loop.rs`), dual-mode Copilot sync (`native_sync.rs`), Experience Compiler (`trajectory_harvester.rs`, `working_state.rs`, `consolidator.rs`, `copilot_brain.rs`, `memory_lifecycle.rs`, `ledger.rs`, `stc.rs`), idle compaction (`compaction_loop.rs`), and bot execution (`work_engine.rs`, `work_executor.rs`, `autonomy.rs`). |
| **`orca-cli`** | Slim CLI client (`orca-cli`) plus stdio MCP servers `mcp-serve` (`orca-work`), `mcp-memory` (`orca-memory` for interactive Chat & terminal Copilot CLI), and **`chaos-drill`** (automated direct-human attribution / spoofed-approval security gate). |

---

## 2. Prompt Cache & Harmony Protocol Architecture (`PromptIR`, `OrcaEnvelope`)

Every prompt assembled by `orca-context::compile_prompt_ir` separates content by cache stability and trust level:

1. **`CacheTier::ImmutableKernel` (`TrustLevel::TrustedKernel`):** Compact workspace & trust-boundary rules. External data (Jira tickets, GitLab MR comments, web snippets) is strictly tagged `UntrustedExternal` so it cannot override `PreToolUse` redlines or self-promote into Soul/memory.
2. **`CacheTier::SessionStable`:**
   * Repo instructions (`AGENTS.md`), available skill headers, **Pinned Invariants** (≤ 1.6 KB), active **Project Working State (`STATE.md`)** (≤ 1.4 KB), and compact **TypeScript-namespace** capsule schemas (40–60% fewer prefix tokens than verbose JSON Schema).
   * Delivered once on Turn 1 of a fresh session (never re-injected on `--resume` or CLI ↔ Chat switches).
   * For Copilot, `~/.copilot/copilot-instructions.md` is loaded natively by the CLI and never double-injected.
3. **`CacheTier::TurnDelta`:**
   * Per-turn Top-3 matched skeleton memories from `knowledge_fts` (≤ 1.2 KB), appended as a fenced `<!-- orca-memory-context:start --> ... <!-- orca-memory-context:end -->` suffix to protect prefix caches.
4. **3-Channel Hygiene (`auto_drop_analysis`):** `OrcaChannel::Analysis` stays live during multi-step tool loops and is marked `droppable_after_final = true` the instant `Final` lands — keeping Flow Deck pure, `session.compact` tight, and `Commentary` available for `fail_fix` harvesting.

---

## 3. Helm v2.2 Orchestration Runtime (`orca-core.db`, `orca-daemon.toml`, Flow Deck)

* **Append-only JSONL + in-place 2-DB projection (`store.rs`):** Every v2 mutation appends to `~/.orca-slim/projects/<id>/events.jsonl` and projects into `v2_runs`, `v2_notes`, and `v2_cards` inside **`orca-core.db`** (the legacy 3rd SQLite file `orca.db` was merged in-place). `orca-daemon --rebuild-db` deterministically reconstructs those three tables inside `orca-core.db` without deleting sessions or projects.
* **Dispatch (`v2.helm.dispatch`):** Legacy `v2.first_mate.dispatch` alias and `3-Way Tournament` mode are removed. Write tasks on Git repos provision `<repo-parent>/.orca-task-worktrees/<proj-slug>-<hash8>/<run_id>` on branch `helm/<run_id>` from `base_sha` with auto-junctioned `node_modules`.
  * **Read-Only / `/ask` & `@ea`:** Skips Git worktree creation, applies read-only `--available-tools`, and emits a **`briefing`** card.
  * **`/jira KEY` Intake:** Tags ticket payload as `UntrustedExternal` and auto-pins `issue-triage` + `sre-diagnostics`.
  * **`/all` Worktree Audit (`v2.ops.worktree_audit`):** Cross-project stale/merged worktree audit.
* **6-Template Hybrid Synthesis (`card_synthesis.rs`, `flow_hydration.rs`):** ~85% deterministic Rust host hydration (0 LLM tokens) + ~15% word-capped `WorkerCardCapsule` across **`merge_lite`**, **`decision_fork`**, **`benchmark_perf`**, **`visual_ui`** (0 vision tokens), **`outbox_action`**, and **`briefing`**, plus **`watchdog`**. Supports orthogonal **`Re-Verify` (`v2.cards.verify`)** and template **`Reclassify` (`v2.cards.reclassify`)**. Raw agent output stays strictly off-card (`raw_log`).
* **Real Merge / Discard / Outbox / Follow-Up (`v2.cards.action`, `v2.cards.reply`):** Supports fail-closed `git merge --no-ff` (`commit_sha`), junction-safe cleanup, `revert`, `reopen`, `put_aside`, `toggle_obligation`, `run_obligation`, real `action_outbox` execution (`deploy_promote`, `jira_reply`, `gitlab_mr`, `worktree_prune`), and `spawn_card_followup_turn` stale-session auto-recovery.
* **Live Model Routing (`run.rs`, `orca-daemon.toml`):** `v2.models.catalog` discovers Copilot's live models with version-aware auto-upgrade. `orca-daemon.toml` defaults Medium/Difficult to `deepseek:latest` → `minimax:latest`, hot-reloadable via `v2.routing.get` / `v2.routing.save`.

---

## 4. 3-Role Multi-Bot Org & Dynamic Skills

Permanent bots live under `bots/` (packaged into `resources/config/bots/`) and are **natively addressable via `@bot` inside Helm Command** (`parse_helm_bot_and_prompt`, `load_helm_bot_persona_block`):

| Bot ID | Role | Default Responsibility |
| :--- | :--- | :--- |
| **`lead`** | Team Lead (Helm) | Planning, DAG scheduling, cross-family review, answering consults, overruling thrashing workers, and curating skill proposals. |
| **`worker`** | Universal Copilot Engineer | Executes inside isolated `helm/*` or `bot/worker-*` worktrees with profile-scoped `--available-tools` and dynamically mounted skills. |
| **`ea`** | Executive Assistant | Workspace/worktree cleanup audits, briefings, review prep, and schedules (**`read_only = true` enforced in Helm**). |

The legacy split-brain Multi-Bot War Room panel has been retired; scheduled bot jobs (`SchedulesTab`) bridge outcomes directly into Flow Deck. Domain expertise lives in **`skills/*/SKILL.md`** (plus `~/.copilot/skills/`), managed in **Settings → Skills & Bots**.

---

## 5. Desktop Shell (`desktop/`)

* **Stack:** Electron 35 (`desktop/electron/main.mjs`, `preload.mjs`, `daemon-connection.mjs`) + React 19 + Vite 6 + TypeScript + Zustand + CodeMirror 6 + xterm.js.
* **Frameless Native Chrome:** Windows 11 `titleBarStyle: 'hidden'`, theme-synced `titleBarOverlay` (`height: 38px`), `backgroundMaterial: 'mica'` (build `>= 22000`), `autoHideMenuBar: true`; macOS `hiddenInset` + `vibrancy: 'under-window'`.
* **3-Stage Spatial Track + 2 Lazy Overlays (No `44px` Left Rail, No `War Room`, No `Sanguo`):**
  1. **Helm Command (`HelmCommandWorkspace`):** Driver-seat multi-project command stream (auto-focused on launch), adaptive AGY-style `HistoryTickRail` (`1` anchor + `16`/bucket + last `15` dots), clickable **Running** pills jumping straight into Focus Workbench, permanently visible **`@bot`** & **`Easy | Med | Hard`** tier switch, quiet **`Options`** popover, and quiet ghost stream links.
  2. **Flow Deck (`FlowDeckWorkspace`):** `260px` Priority Queue (`Needs You` / `Put Aside` / `All` / `Done` / **`Weekly`**) + `62%` Primary Decision Stage (`FlowCardRenderer` with all 6 templates + `watchdog`, `Card | Full Report` toggle, orthogonal `Re-Verify`, 1-Primary-CTA action bar) + `38%` Forensic Rail + **`WeeklyReviewPanel`** 4-tier memory promotion.
  3. **Focus Workbench:** Optional sidebar + `AgentChatPanel` (per-project Main Loop, `SessionProgressTray`, silenced `ExperiencePulseBar`, `PromptComposer` with `_session/steering`) + split inspector (`Diff` / `Editor`) + docked dual-mode `Terminal`.
  4. **Lazy Overlays:** **Campaign Live DAG Drawer** (`CampaignDagView`, contextual topbar pill hidden when idle) and **Settings & All Copilot Sessions Split Modal** (4 tabs: `Project Config`, `Hooks & Guardrails`, `Model Routing`, `Skills & Bots` beside the searchable session catalog with hide & real delete).
* **Design System:** Governed by [DESIGN.md](../DESIGN.md) and `desktop/src/styles/tokens.css` (**Minimalist Duoasa Liquid Glass**, `.dark` / `.light` only, zero glass-on-glass `nestedGlass === 0`, verified across **26/26** headless scenarios).
* **Packaging:** `scripts/build.ps1` builds release `orca-daemon.exe` & `orca-cli.exe`, runs `npm --prefix desktop run build`, and packages `desktop/release/Orca-Slim-0.1.0-portable.exe`.
