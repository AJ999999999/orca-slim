# Orca Slim

A lean, local-first, high-performance engineering workbench for **GitHub Copilot** and **Antigravity** — built on a single Rust core daemon (`orca-daemon`), a Fluent 2 + Apple HIG Electron desktop shell (`desktop/`), and a slim CLI / MCP bridge (`orca-cli`).

Orca Slim turns everyday interactive **Chat + Terminal Copilot CLI** work into compounding **Soul, Working State, Memory, and Skills** shared across both interfaces.

## Core Capabilities

* **Helm Orchestration Deck (`Launch Home`):** Single front door for dispatching **Direct Tasks**, **Campaign Pilot #1** runs, **3-Way Tournaments**, or **Live Terminal** sessions — with image/file paste (`Ctrl+V`), live Copilot model auto-detection & version-aware tier upgrade mapping (`orca-daemon.toml`), and a 1-click **Model Routing** shortcut (`DeepSeek → MiniMax` default on Medium/Difficult, hot-reloadable in Settings).
* **Ask Helm / Helm Chat Attachments:** Every Helm input — the **Flow Deck Ask Helm** bar, the **Launch Home** composer, and the **Focus Workbench chat** composer — accepts screenshots and files by **paste (`Ctrl+V`)**, **drag-and-drop**, or the **paperclip upload** button (up to 6 attachments; images ≤ 8 MB are sent as ACP image blocks, text/code files ≤ 64 KB are inlined into the prompt).
* **Isolated Git Worktrees & Real Merge/Discard:** Every Helm task on a Git repo runs in its own linked worktree (`<repo-parent>/.orca-task-worktrees/<proj>-<hash8>/<run_id>`, branch `helm/<run_id>`) with `node_modules` auto-junctioned. **Approve / Merge** runs fail-closed pre-merge checks (`git diff --cached`, overlapping dirty files, `git merge-tree --write-tree`), performs `git merge --no-ff`, records the commit SHA, safely unlinks Windows junctions, and cleans up the worktree/branch. Conflicts preserve the worktree; **Discard** deletes it cleanly; resolved cards support **Revert Merge** and **Reopen**.
* **Email Mailbox & Infinitary-Inspired Decision Cards:** 3-pane triage workbench with Smart Mailboxes, Campaign Live DAG, and deterministic `card_synthesis.rs` summaries: 5-part narrative (`Why`, `What Changed`, `Visual Proof` lightbox, expandable `Verification Proof` rows, explicit `Not checked` gaps), compact **7-axis Risk Chart**, off-card collapsed raw agent logs, persistent post-action Resolution Banners & status pills, deduplicated actionable obligations (manual checkbox **or** **`Ask Helm`** push-to-action), and in-place revisions with stale-session auto-recovery.
* **Dual-Mode Copilot (Chat ↔ Terminal CLI):** Seamlessly switch any session between Orca’s native Chat (`copilot --acp`) and an embedded or external Terminal (`copilot --resume <id>`), with live `events.jsonl` tailing, OS lock conflict protection, automatic dangling-tool/crash healing, and unified session naming & labeling (`All Copilot Sessions`).
* **Experience Compiler (Soul · Working State · Memory · Skills):**
  * **0-LLM Trajectory Harvester** incrementally indexes Copilot CLI & Orca sessions into **AI Vault FTS5** and mines 6 deterministic signals (human corrections, tool Fail→Fix recoveries, skill usage, verified on-disk outputs, 429/stall blockers, and recurring workflows).
  * **Working State (`STATE.md`)** tracks each project’s active goal, verified output file paths/sizes, blockers, and resume next step — injected on session start and preserved across context compaction.
  * **Quote-Gated Consolidator** turns signals into deduplicated, skeleton-first memories (`MaterialFact` + verbatim `check_quote_gate()`), Soul candidates, and pitfall-enriched `SKILL.md` drafts.
  * **One Shared Brain (`~/.orca-slim/memory/` ↔ `~/.copilot/`):** Human-approved Soul rules sync into a bounded `<!-- orca-soul -->` block in `~/.copilot/copilot-instructions.md`, skills activate directly into `~/.copilot/skills/`, and `orca-cli mcp-memory` exposes Orca memory/state/vault directly to terminal Copilot CLI via `~/.copilot/mcp-config.json`.
  * **10-Second Experience Pulse & Self-Pruning GC:** Non-blocking swipe bar in Chat (`Approve to Soul`, `Pin`, `Keep`, `Activate to Copilot`, `Graduate to Rule`, `Dismiss`) backed by implicit session outcome telemetry and daily stale/falsified/expired lifecycle GC.
* **3-Role Multi-Bot Org, Bot Studio & Settings:** Canonical permanent roles (`lead` / Helm, `worker`, `ea`) configured declaratively under `bots/{id}/` with **Bot Studio** (grouped Skills/MCPs multi-select dropdowns and modal `SOUL.md`/`MEMORY.md` editors) plus 5-tab **Workspace Settings** (`Project Config`, `Model Routing`, `Skills`, `MCP Servers`, `Hooks`).
* **Unified Design System:** Microsoft Fluent 2 (`4px` grid, token ramp in `desktop/src/styles/tokens.css`) paired with Apple HIG hierarchy and responsive breakpoints, plus a hidden **Sanguo** war-campaign theme (click the top-left Orca app icon to toggle; normal toggle stays `Dark ↔ Light`).

## Documentation Map

* [docs/COPILOT-INTEGRATION.md](docs/COPILOT-INTEGRATION.md) — **Base Copilot v7 repo (`d:\Workspace\copilot`), Layer-0 guardrails, deployment (`deploy.py`), and the 5 integration bridges with Orca Slim v2 (Helm).**
* [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Rust 9-crate workspace, dual WAL SQLite storage + v2 `orca.db`, Helm orchestration runtime, 3-role org model, Prompt IR cache tiers, and desktop shell.
* [docs/DUAL-MODE-COPILOT.md](docs/DUAL-MODE-COPILOT.md) — Chat ↔ Copilot CLI synchronization, lock safety, YAML metadata, Helm card-bound Live Chat, follow-up auto-recovery, and SQLite delta compaction.
* [docs/EXPERIENCE-COMPILER.md](docs/EXPERIENCE-COMPILER.md) — End-to-end architecture, data flows, invariants, RPCs, and CLI reference for Soul, Working State, Memory, and Skills.
* [DESIGN.md](DESIGN.md) — Mandatory UI design tokens, layout rules, responsive breakpoints, and headless visual verification loop.
* [docs/evolution-plan-v2.md](docs/evolution-plan-v2.md) — Historical Ledger-First Plan B design baseline.

## Quick Start

```powershell
# 1. Run Rust tests across the workspace
cargo test

# 2. Build daemon and CLI release binaries
cargo build --release -p orca-daemon -p orca-cli

# 3. Build and test the Electron desktop renderer
npm --prefix desktop install
npm --prefix desktop run build
node --test desktop/test/*.test.mjs

# 4. Run mandatory design-token & headless visual check (1440 / 1024 / 390)
node scripts/visual-check.mjs

# 5. Package Windows portable executable (desktop/release/Orca-Slim-0.1.0-portable.exe)
npm --prefix desktop run pack:win
```

### Useful CLI Commands

```powershell
# Harvest all Copilot CLI + Orca sessions into Vault FTS5, signals, and STATE.md
orca-cli memory harvest

# Run quote-gated consolidation over unconsolidated signals
orca-cli memory consolidate

# Register `orca-memory` MCP server in ~/.copilot/mcp-config.json for terminal Copilot CLI
orca-cli memory sync-copilot-mcp

# Inspect a project's live Working State (STATE.md)
orca-cli memory state --project-name orca-slim

# Search indexed Chat + CLI transcripts via AI Vault FTS5
orca-cli vault search "world_models"
```
