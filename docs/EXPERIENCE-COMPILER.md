# Experience Compiler: Turning Daily Work Into Agent Soul, Memory & Skills

> **Current as of:** branch `orca-slim-v2` (Phases 1–4 shipped: 3-Axis Semantic Memory Graph, `workspace_domain` isolation, CJK-weighted human-only quote gate, event-driven First Mate extraction, `auto_drop_analysis`, Weekly Review 4-tier promotion, `workspaceIndependent` `orca-memory` MCP)

Naive transcript RAG retrieves 95% dead ends, and append-only `MEMORY.md` dumps cause attention dilution and prompt-cache rot. Orca Slim instead runs a **closed-loop Experience Compiler** that distills daily interactive Chat and Copilot CLI work into **four strictly separated faculties** — synced across **one shared brain** (`~/.orca-slim/memory/` ↔ `~/.copilot/`).

---

## 1. The Four Faculties

| Faculty | Purpose | Storage & Shared Sync | Governance & Cadence | Prompt Budget |
| :--- | :--- | :--- | :--- | :--- |
| **1. SOUL** *(Taste, Red Lines, Reflexes)* | How the agent thinks, communicates, and refuses to fail with you. | Bounded `<!-- orca-soul:start --> ... <!-- orca-soul:end -->` block at the tail of `~/.copilot/copilot-instructions.md` + pinned in `~/.orca-slim/memory/lessons.md`. | **Human approval only + 3-Question Placement Gate.** Repo-specific signals never qualify for global Soul. Capped at 12 rules. | Native Copilot load (`SessionStable`, 100% cached). |
| **2. WORKING STATE** *(Episode Continuity)* | Where each project stands right now: active goal, verified on-disk output paths & byte sizes, blockers, and exact resume next step. | `~/.orca-slim/memory/projects/<slug>/STATE.md` + `project_state_cards` (preserving locked human `owner_note`). | **Silent auto-update** on harvest, session close, and pre-compaction. Skips ephemeral worktree slices and trivial 1-turn probes. | ≤ 1,400 bytes (~350 tok) in `SessionStable` + injected into `acp.compact(...)`. |
| **3. MEMORY** *(3-Axis Isolation)* | **Personal Taste** (`scope='global'`, `scope_id=NULL`, `lessons.md` + bounded `<!-- orca-soul -->`), **Work Environment** (`scope='global'`, `scope_id='env:<domain>'`, `~/.orca-slim/memory/envs/<domain>.md`, active only when `ProjectConfig.workspace_domain` matches and blocked from Global Soul), and **Project Decisions** (`scope='app'`, `scope_id=project_slug`, `AGENTS.md` + `STATE.md` + `v2_notes`). | `orca-core.db` (`knowledge_entries`) + `orca-index.db` (`knowledge_fts`) + `~/.orca-slim/memory/` (`lessons.md`, `envs/<domain>.md`). | **Central `knowledge_entry_matches_project()` gate across all readers** + **CJK-weighted human-only `check_quote_gate`** (≥ 8 CJK ideographs or ≥ 16 ASCII chars). Verified `fail_fix` recoveries auto-activate (45-day TTL); daily GC retires stale/falsified/expired entries. | Pinned: ≤ 1.6 KB (`SessionStable`); Advisory: Top-3 matched skeletons ≤ 1.2 KB (`TurnDelta`). |
| **4. SKILLS** *(Executable Muscle Memory)* | Parameterized `SKILL.md` playbooks enriched with project scar-tissue pitfalls. | Drafted to `~/.orca-slim/memory/proposals/skills/<id>/SKILL.md` → activated to `~/.copilot/skills/<id>/SKILL.md` + `skill_registry`. | Auto-drafted when coarse workflow signatures repeat `>= 2×`; activated to Copilot or promoted via **Weekly Review**. | ~25 tok/skill in catalog; full body on invocation. |

---

## 2. End-to-End Pipeline

```mermaid
flowchart LR
  subgraph Work["1. Daily Work (Zero Friction)"]
    CHAT["Orca Chat / Helm (copilot --acp / agy)"]
    CLI["Terminal Copilot CLI (~/.copilot/session-state/)"]
  end

  subgraph Harvest["2. 0-LLM Trajectory Harvester (trajectory_harvester.rs)"]
    HV["Byte-Offset Scanner (auto_drop_analysis aware)"]
    VAULT["AI Vault FTS5 (vault_messages_fts)"]
    SIG["6 Signal Detectors (harvested_signals + skill_events)"]
  end

  subgraph Compile["3. State & Quote-Gated Consolidator"]
    STATE["Working State Updater (working_state.rs -> STATE.md)"]
    CONS["Consolidator (check_quote_gate + 3-Q Placement Gate + Dedup)"]
  end

  subgraph Brain["4. One Shared Brain (copilot_brain.rs)"]
    SOUL["~/.copilot/copilot-instructions.md (<!-- orca-soul -->, max 12)"]
    REPO["Repo AGENTS.md / .github/skills/ (via Weekly Review)"]
    MEM["knowledge_entries + knowledge_fts + lessons.md"]
    SKL["~/.copilot/skills/<id>/SKILL.md"]
    MCP["orca-cli mcp-memory (workspaceIndependent: true)"]
  end

  subgraph Loop["5. Minimal Interrupts & Weekly Review"]
    PULSE["Silenced ExperiencePulseBar (Approve to Soul | Graduate to Rule)"]
    WEEKLY["Flow Deck · Weekly Review (4-Tier Promotion)"]
    GC["Implicit Outcome Telemetry + Daily memory_lifecycle GC"]
  end

  CHAT --> HV
  CLI --> HV
  HV --> VAULT
  HV --> SIG
  SIG --> STATE
  SIG --> CONS
  CONS --> MEM
  CONS --> PULSE
  CONS --> WEEKLY
  PULSE -->|"Approve to Soul"| SOUL
  PULSE -->|"Graduate to Rule"| GC
  WEEKLY -->|"L2 Repo AGENTS.md"| REPO
  WEEKLY -->|"L3 Skill"| SKL
  WEEKLY -->|"L4 Soul / Rule"| SOUL
  STATE -->|"SessionStable + pre-compact"| CHAT
  MEM -->|"TurnDelta Top-3"| CHAT
  MEM <--> MCP
  STATE <--> MCP
  VAULT <--> MCP
  MCP --> CLI
  MCP --> CHAT
  CHAT -->|"impressed / used / helped"| GC
  GC -->|"retire stale/falsified/expired"| MEM
```

---

## 3. Subsystem Details

### 3.1 Local Ledger Standardization (`crates/orca-daemon/src/ledger.rs`)
* `resolve_ledger_dir()` prioritizes `ORCA_LEDGER_DIR` / `LEDGER_HOME` and standardizes on **`~/.orca-slim/memory/`** (no split-brain docs pointing to legacy paths).
* `ensure_ledger_bootstrapped()` runs on startup and auto-creates `decisions/`, `stacks/`, `apps/`, `projects/`, `proposals/skills/`, `rules/`, `lessons.md`, and `proposals.md` without overwriting existing files.

### 3.2 0-LLM Trajectory Harvester & Harmony `auto_drop_analysis` (`trajectory_harvester.rs`)
* Runs 3 seconds after daemon startup, every 5 minutes in the background, on `session.close`, and on demand via `memory.harvest`.
* Respects Harmony `OrcaChannel` boundaries: `Analysis` rows marked `droppable_after_final` are skipped during Vault FTS5 indexing and compaction handoffs, while `Commentary` continues yielding deterministic `fail_fix` signals.
* Checkpointed per source in `harvester_checkpoints` (`HARVEST_LOCK` serialized) — extracts **6 deterministic signals** at zero LLM cost: `correction`, `fail_fix`, `skill` invocations, verified on-disk output artifacts, `stall` / `429`, and coarse `workflow` signatures.

### 3.3 Quote-Gated Consolidator & 3-Question Placement Gate (`consolidator.rs`)
* Runs automatically after any harvest producing new signals (or via `memory.consolidate`).
* Enforces `orca_protocol::check_quote_gate()` (CJK-weighted: ≥ 8 CJK ideographs or ≥ 16 ASCII chars) on every `MaterialFact`.
* **Event-Driven First Mate 3-Axis Extractor (`first_mate.rs`):** Runs asynchronously on human card replies, `answer_fork` custom overrides, card rejections with reason, and MindTree human conclusion edits / non-empty `reject_reason` (skipping bare 0-text rejects). For `personal` and `env:<domain>` candidates, the quote gate accepts **human-authored text only** (never AI card prose or worker diffs), and `env` drafts on untagged repos (`workspace_domain == None`) downgrade safely to `app` scope.
* **Domain Isolation & `memory.promote_env`:** Every reader (`memory.search`, `memory.weekly_digest`, `memory.pulse`, `memory.state_get`, `interactive_entry_in_scope`, and `work_executor::knowledge_hit_in_scope`) enforces `knowledge_entry_matches_project()`. `approve_soul_rule()` and `knowledge.promote` refuse to promote `env:<domain>` rules into Global Soul. Use `memory.promote_env` (Weekly Review → **`Env Memory`**) to persist corporate rules atomically into `~/.orca-slim/memory/envs/<domain>.md`.
* **3-Question Soul Placement Gate** *(adopted from `multica-playbook` audit)* prevents single-repo quirks from hijacking the 12-rule global `<!-- orca-soul -->` block:
  1. *Who does it apply to?* (All repos vs. single repo — repo-confined signals never qualify for global `Approve to Soul`.)
  2. *One-off or recurring?* (`seen >= 2` required.)
  3. *Does violating it cause real loss?* (Critical invariant → deterministic `guard_rules/` or Soul; procedural how-to → `SKILL.md`.)
* Deduplicates via `knowledge_fts` (Jaccard ≥ 0.70) and flags opposing directives via `conflict_with`.

### 3.4 One Shared Brain & `workspaceIndependent` `orca-memory` MCP (`copilot_brain.rs`, `crates/orca-cli/src/mcp_memory.rs`)
* **`orca-cli mcp-memory`** exposes 4 focused stdio MCP tools: `orca_memory_search`, `orca_state_get`, `orca_vault_search`, and `orca_memory_capture` — hardened with FTS5 query sanitization (`sanitize_fts5_query`) and Named Pipe retry logic.
* Registered in `~/.copilot/mcp-config.json` with **`"workspaceIndependent": true`** (`1.0.122+`), keeping a single warm MCP process across linked worktrees.

### 3.5 Silenced `ExperiencePulseBar`, Weekly Review 4-Tier Promotion & Daily GC
* **Silenced `ExperiencePulseBar`:** Manual `Pin` / `Keep` noise has been removed; `STATE.md`, quote-gated `fail_fix` (45-day TTL), and daily GC run silently, surfacing only **2 binary interrupts**: **`Approve to Soul`** and **`Graduate to Rule`** (`helped >= 5` or `used >= 5`).
* **Weekly Review (`WeeklyReviewPanel.tsx` in Flow Deck → `Weekly`):** Gives full control to browse the week's tasks, decisions, and outcomes, and promote lessons explicitly across 4 tiers:
  * **L1:** Working State (`STATE.md`)
  * **L2:** Repo `AGENTS.md` (`memory.promote_to_repo`)
  * **L3:** Executable `SKILL.md` (`memory.activate_skill`)
  * **L4:** Global Soul / Guard Rule (`memory.approve_soul_rule` / `memory.graduate`)
* **Daily background GC (`memory_lifecycle.rs`):** Runs 60s after boot and every 24h via `evaluate_and_sync_fts`, retiring falsified (`harmed > helped`), stale (`impressed >= 10, used == 0, helped == 0`), and expired 45-day `[workaround]` entries from SQLite and `knowledge_fts`.

---

## 4. RPC & CLI Reference

| JSON-RPC Method | Purpose |
| :--- | :--- |
| `memory.harvest` | Incremental 0-LLM backfill + auto-consolidation; returns `HarvestReport` + `VaultStats`. |
| `memory.consolidate` | Run quote-gated consolidation + 3-Q placement gate over unconsolidated signals (`project_id?`). |
| `memory.pulse` | Single-call payload for Chat/Helm UI (`state_md`, counts, Soul & graduation interrupts, `copilot_mcp_synced`, `vault_stats`). |
| `memory.state_get` | Fetch `STATE.md`, `project_state_card`, active knowledge count, and Vault stats. |
| `memory.search` | Scoped skeleton-first search over active `knowledge_fts` (sanitized FTS5; records `"used"`). |
| `memory.capture` | Explicitly stage a quote-gated memory (`project_name`, `title`, `quote`, `kind?`). |
| `memory.approve_soul_rule` | Sync approved Soul rule to `~/.copilot/copilot-instructions.md` (`<!-- orca-soul -->`) + pin in `lessons.md`. |
| `memory.activate_skill` | Write `SKILL.md` to `~/.copilot/skills/<id>/SKILL.md` and activate in `skill_registry` + `skills_fts`. |
| `memory.promote_to_repo` | Promote a verified rule directly into the target project's `AGENTS.md` (L2 repo tier). |
| `memory.weekly_digest` | Fetch the weekly tasks, decisions, outcomes, and promotable memory candidates for **Weekly Review**. |
| `memory.sync_copilot_mcp` | Idempotently register `workspaceIndependent: true` `orca-memory` in `~/.copilot/mcp-config.json`. |
| `memory.lifecycle_run` | Run `memory_lifecycle::evaluate_and_sync_fts` on demand. |
| `memory.graduate` | Graduate a frequent prose rule to `~/.orca-slim/memory/rules/<slug>.md` and retire from FTS. |
