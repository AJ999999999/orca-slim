# Orca Slim

A lean, local-first, minimalist engineering workbench for **GitHub Copilot CLI `1.0.129+`** and **Antigravity** — built on a single native Rust core daemon (`orca-daemon`), a frameless Windows 11 Mica **Duoasa Liquid Glass** Electron desktop shell (`desktop/`), and a slim CLI / MCP bridge (`orca-cli`).

Orca Slim turns everyday interactive **Chat + Terminal Copilot CLI** work into compounding **Soul, Working State, Memory, and Skills** shared across both interfaces — keeping UI chrome minimal so you get straight into flow.

## Core Capabilities (v2.2)

* **Minimalist Duoasa Liquid Glass Shell:** Frameless Windows 11 `mica` window (`titleBarStyle: 'hidden'`, theme-synced `titleBarOverlay`, `38px` integrated topbar with `138px` caption reserve; macOS `hiddenInset` + `vibrancy`). Calm atmospheric wash, breathable translucent single-layer panes (`rgba(12,16,26,0.66)` dark / `rgba(255,255,255,0.72)` light), Duoasa `rgba(0,0,0,0.24)` inset cards, `0.5px` HiDPI hairlines, zero glass-on-glass (`nestedGlass === 0`), and a clear 1-Primary-CTA hierarchy.
* **3-Stage Spatial Navigation:** Smooth horizontal workspace track connecting **Helm Command** ↔ **Flow Deck** ↔ **Focus Workbench** (`Ctrl+Tab` scrolling Stage Ribbon, adaptive AGY-style `HistoryTickRail` with 1 anchor + 16-turn buckets + last 15 dots), plus 2 lazy overlays: **Campaign Live DAG** drawer (contextual `Inspect DAG` button hidden when idle) and **Settings & All Copilot Sessions** split modal.
* **Conversational Helm Command (`v2.helm.dispatch`):** Auto-focused driver-seat composer on empty-queue startup. Plain natural language routes through the stateless **First Mate Copilot** intent router (`answer_direct`, `run_heuristic`, `open_mindtree`, or `dispatch_workers` for 1–3 parallel non-serializing workers isolated off the `FullAccess` project main-session lock), while explicit shortcuts (`/project`, `@ea` / `@lead` / `@worker`, `/ask`, `/jira KEY`, `/tree`, `/all`, `pinned_skills`, `model_override`, images) bypass the router at 0 latency. Read-only tasks (`@ea` / `/ask`) run with `PermissionMode::Ask` and `copilot_strict_readonly_tools()` (excluding `web_fetch`, shell, and write/edit tools).
* **AI-Authored Flow Deck (6 Polymorphic Templates + `watchdog`):**
  * **Stateless First Mate + Rust Fact-Locking:** A dedicated 1-slot warm ACP process (`[first_mate]` TOML config, hard zero-tool isolation) authors natural-language Flow Cards (`First Mate` / `Fallback` badge, real single-card `Re-synthesize`) while Rust locks objective facts, `danger_flags`, `kripke`, and `can_quick_approve` across **`merge_lite`**, **`decision_fork`** (`Confirm #N & Resume` with warm-session resume & duplicate-click protection), **`benchmark_perf`**, **`visual_ui`** (0 vision tokens), **`outbox_action`** (real editable `action_outbox` execution with direct-human IPC capability token checks), and **`briefing`** (read-only analysis).
  * **Drill-down & verification:** `Card | Full Report` toggle, orthogonal **Re-Verify** (`v2.cards.verify`), template **Reclassify** (`v2.cards.reclassify`), compact **7-axis Risk Radar**, clickable **Visual Proof** lightbox, expandable proof rows, and off-card raw agent logs.
  * **Weekly Review & 3-Axis Memory:** Filter pills (**`All | Personal | Work Env | Project`**) for promoting learnings to `L1 STATE.md`, `L2 Repo AGENTS.md`, `Env Memory` (`~/.orca-slim/memory/envs/<domain>.md`), `L3 SKILL.md`, or `L4 Global Soul / Guard Rule`.
* **Heuristic Learning Compiler (System 2 → System 1):** Recurring workflows (`seen >= 2`) stage draft Golden Fixtures under `~/.orca-slim/heuristics/<slug>/` or `<repo>/.orca/heuristics/<slug>/` (`manifest.toml` + `solve.py`/`solve.mjs` + `fixtures/case-NNN.json`, zero `.md` inside repo dirs). Approved SHA-256-verified heuristics execute at 0 tokens inside a hardened sandbox (strict minimal env allowlist, `WindowsApps`-skipping runtime probing, Win32 Job Object tree-kill + memory cap), with seamless Worker fallback and 1-click **`Recompile vN+1`** on regression fixtures.
* **Isolated Git Worktrees & Real Merge/Discard:** Every Helm write task on a Git repo runs in its own linked worktree (`<repo-parent>/.orca-task-worktrees/<proj>-<hash8>/<run_id>`, branch `helm/<run_id>`) with `node_modules` auto-junctioned. **Approve & Merge** runs fail-closed pre-merge checks (`git diff --cached`, overlapping dirty files, `git merge-tree --write-tree`), performs `git merge --no-ff`, records the commit SHA, safely unlinks Windows junctions, and cleans up the worktree/branch. Conflicts preserve the worktree; **Discard** deletes it cleanly; resolved cards support **Revert Merge** and **Reopen**.
* **Dual-Mode Copilot `1.0.129+` (Chat ↔ Terminal CLI):** Seamless switching between Orca Chat (`copilot --acp`) and Terminal (`copilot --resume <id>`), native `_session/steering` mid-turn nudges (`session.steer`), per-project **Main Loop** (`session.get_or_start_project_main`) with dynamic runtime skills, clickable **Running** status pills jumping directly into Focus Workbench, OS lock conflict protection (`share_mode(0)`), session **Hide** (`session.set_hidden`) and **Real Delete** (`session.delete`), atomic `workspace.yaml` naming, and SQLite delta compaction.
* **3-Axis Semantic Memory Graph & Experience Compiler (Soul · Work Env · Project · Skills):**
  * **Strict Domain Isolation:** Partitions memories into **Personal Taste** (`scope='global', scope_id=NULL`, `lessons.md` + bounded 12-rule `<!-- orca-soul -->` tail), **Work Environment** (`scope='global', scope_id='env:<domain>'`, `~/.orca-slim/memory/envs/<domain>.md`, gated on `ProjectConfig.workspace_domain` across every reader and blocked from Global Soul), and **Project Decisions** (`scope='app', scope_id=project_slug`, `AGENTS.md` + `STATE.md` + `v2_notes`).
  * **Event-Driven Extraction & Human-Only Quote Gate:** First Mate extracts durable preferences from human-authored replies, fork overrides, reject reasons, and MindTree conclusions, gated by CJK-weighted `check_quote_gate()` (≥ 8 CJK ideographs or ≥ 16 ASCII chars) matching human text only.
  * **Harmony Hygiene & 0-LLM Harvester:** Enforces `Analysis` / `Commentary` / `Final` channels (`auto_drop_analysis`), `StreamableCardParser` fallback, **AI Vault FTS5**, silenced `ExperiencePulseBar`, and `workspaceIndependent: true` **`orca-memory` MCP**.
* **3-Role Multi-Bot Org & 4-Tab Settings:** Canonical permanent bots (`lead`, `worker`, `ea`) configured declaratively under `bots/{id}/` and natively addressable via `@bot` in Helm. Split **Settings & All Copilot Sessions** modal houses **Project Config** (with **Workspace Domain** isolation tag), **Hooks & Guardrails**, **Model Routing**, and **Skills & Bots** (including the **`Heuristics`** tab and `SchedulesTab`) beside the searchable Copilot session catalog. Protected mutating/approval RPCs require a 256-bit in-memory local Named Pipe UI capability token (`ORCA_UI_CAPABILITY_TOKEN`).

## Documentation Map

* [docs/COPILOT-INTEGRATION.md](docs/COPILOT-INTEGRATION.md) — **Base Copilot v7 repo (`d:\Workspace\copilot`), Copilot `1.0.129` config, Layer-0 guardrails, deployment (`deploy.py`), and the 5 integration bridges with Orca Slim v2.2.**
* [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Rust 9-crate workspace, 2-DB WAL SQLite storage (`orca-core.db` + `orca-index.db`), Harmony protocol layer, Helm v2.2 runtime, 3-role org model, and desktop shell.
* [docs/DUAL-MODE-COPILOT.md](docs/DUAL-MODE-COPILOT.md) — Chat ↔ Copilot CLI synchronization, `_session/steering`, per-project Main Loop, session hide/real-delete, lock safety, and follow-up auto-recovery.
* [docs/EXPERIENCE-COMPILER.md](docs/EXPERIENCE-COMPILER.md) — End-to-end architecture, `auto_drop_analysis`, 3-question Soul placement gate, Weekly Review 4-tier promotion, RPCs, and CLI reference.
* [docs/ORCA-SLIM-V2.2-MASTER-SPEC.md](docs/ORCA-SLIM-V2.2-MASTER-SPEC.md) — Audited v2.2 master specification and shipped delta tracker.
* [docs/AI-NATIVE-FIRST-MATE-SPEC.md](docs/AI-NATIVE-FIRST-MATE-SPEC.md) — **Shipped (Phases 1–4, Carbon-audited) architecture for event-driven stateless First Mate Copilot, 3-axis semantic memory (`Personal` / `Work Env` / `Project`), Heuristic Learning Compiler, and Conversational Helm Orchestrator.**
* [docs/MINDTREE-SPEC.md](docs/MINDTREE-SPEC.md) — **Shipped native MindTree architecture (`v2_mind_trees`/`v2_mind_nodes`, 5 invariants, 0-LLM rollups, and minimalist overlay) using `orca-core.db`, `OrcaEnvelope`, `PromptIR`, and `orca-memory`.**
* [docs/V1-VS-V2.md](docs/V1-VS-V2.md) — Side-by-side comparison of v1 (`main`) vs. v2 (`orca-slim-v2`) across philosophy, design, features, implementation, and exact git diff.
* [DESIGN.md](DESIGN.md) — Canonical Minimalist Duoasa Liquid Glass tokens, layout rules, responsive breakpoints, and headless visual verification loop.
* [docs/evolution-plan-v2.md](docs/evolution-plan-v2.md) — Historical Ledger-First Plan B design baseline.

## Quick Start

```powershell
# 1. Run Rust tests across the workspace
cargo test

# 2. Build desktop bundle + release binaries + portable Windows .exe
#    (outputs desktop/release/Orca-Slim-0.1.0-portable.exe)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1

# 3. Renderer build, desktop tests, guardrails & visual audit (1440 / 1024 / 390)
npm --prefix desktop run build
node --test desktop/test/*.test.mjs
node scripts/guardrails.mjs --diff
node scripts/visual-check.mjs
```

### Useful CLI Commands

```powershell
# Harvest all Copilot CLI + Orca sessions into Vault FTS5, signals, and STATE.md
orca-cli memory harvest

# Run quote-gated consolidation over unconsolidated signals
orca-cli memory consolidate

# Register workspaceIndependent `orca-memory` MCP server in ~/.copilot/mcp-config.json
orca-cli memory sync-copilot-mcp

# Inspect a project's live Working State (STATE.md)
orca-cli memory state --project-name orca-slim

# Search indexed Chat + CLI transcripts via AI Vault FTS5
orca-cli vault search "world_models"

# Run automated direct-human attribution / spoofed-approval security chaos drill
orca-cli chaos-drill
```
