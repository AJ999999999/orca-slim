# Experience Compiler: Turning Daily Work Into Agent Soul, Memory & Skills

> **Implemented across:** Phases 1–3 (`56af652`, `ee6fa26`, `876a0df`)

Naive transcript RAG retrieves 95% dead ends, and append-only `MEMORY.md` dumps cause attention dilution and prompt-cache rot. Orca Slim instead runs a **closed-loop Experience Compiler** that distills daily interactive Chat and Copilot CLI work into **four strictly separated faculties** — synced across **one shared brain** (`~/.orca-slim/memory/` ↔ `~/.copilot/`).

---

## 1. The Four Faculties

| Faculty | Purpose | Storage & Shared Sync | Governance & Cadence | Prompt Budget |
| :--- | :--- | :--- | :--- | :--- |
| **1. SOUL** *(Taste, Red Lines, Reflexes)* | How the agent thinks, communicates, and refuses to fail with you. | Bounded `<!-- orca-soul:start --> ... <!-- orca-soul:end -->` block at the tail of `~/.copilot/copilot-instructions.md` (preserving existing persona untouched above) + pinned in `~/.orca-slim/memory/lessons.md`. | **Human approval only.** Surfaced when mid-session human corrections repeat across `>= 2` sessions (`seen >= 2`). Capped at 12 rules. | Native Copilot load (`SessionStable`, 100% cached). |
| **2. WORKING STATE** *(Episode Continuity)* | Where each project stands right now: active goal, verified on-disk output paths & byte sizes, blockers, and exact resume next step. | `~/.orca-slim/memory/projects/<slug>/STATE.md` + `project_state_cards` (preserving locked human `owner_note`). | **Silent auto-update** on harvest, session close, and pre-compaction. Skips ephemeral benchmark worktree slices and trivial 1-turn probes. | ≤ 1,400 bytes (~350 tok) in `SessionStable` + injected into `acp.compact(...)`. |
| **3. MEMORY** *(Invariants & Scar Tissue)* | Project ADRs and verified **Tool Failure → Recovery** gotchas, stored **skeleton-first** (`MaterialFact { claim, quote, evidence_ref }`). | `orca-core.db` (`knowledge_entries`) + `orca-index.db` (`knowledge_fts`) + `~/.orca-slim/memory/lessons.md`. | **Quote-gated (`check_quote_gate` ≥ 16 verbatim chars).** Verified `fail_fix` recoveries auto-activate as scoped advisory (45-day TTL); 1-click Pin/Dismiss in Chat; auto-retired if stale, falsified, expired, or graduated. | Pinned: ≤ 1.6 KB (`SessionStable`); Advisory: Top-3 matched skeletons ≤ 1.2 KB (`TurnDelta`). |
| **4. SKILLS** *(Executable Muscle Memory)* | Parameterized `SKILL.md` playbooks enriched with project scar-tissue pitfalls. | Drafted to `~/.orca-slim/memory/proposals/skills/<id>/SKILL.md` → activated to `~/.copilot/skills/<id>/SKILL.md` + `skill_registry`. | Auto-drafted when coarse workflow signatures repeat `>= 2×`; 1-click **Activate to Copilot** in Chat makes them immediately live in both CLI and Chat. | ~25 tok/skill in catalog; full body on invocation. |

---

## 2. End-to-End Pipeline

```mermaid
flowchart LR
  subgraph Work["1. Daily Work (Zero Friction)"]
    CHAT["Orca Chat (copilot --acp / agy)"]
    CLI["Terminal Copilot CLI (~/.copilot/session-state/)"]
  end

  subgraph Harvest["2. 0-LLM Trajectory Harvester (trajectory_harvester.rs)"]
    HV["Byte-Offset Scanner (HARVEST_LOCK)"]
    VAULT["AI Vault FTS5 (vault_messages_fts)"]
    SIG["6 Signal Detectors (harvested_signals + skill_events)"]
  end

  subgraph Compile["3. State & Quote-Gated Consolidator"]
    STATE["Working State Updater (working_state.rs -> STATE.md)"]
    CONS["Consolidator (consolidator.rs + check_quote_gate + FTS Dedup/Conflict)"]
  end

  subgraph Brain["4. One Shared Brain (copilot_brain.rs)"]
    SOUL["~/.copilot/copilot-instructions.md (<!-- orca-soul -->)"]
    MEM["knowledge_entries + knowledge_fts + lessons.md"]
    SKL["~/.copilot/skills/<id>/SKILL.md"]
    MCP["orca-cli mcp-memory (~/.copilot/mcp-config.json)"]
  end

  subgraph Loop["5. Human Loop & Self-Pruning GC"]
    PULSE["ExperiencePulseBar & Memory Pill (10s Swipe)"]
    GC["Implicit Outcome Telemetry + Daily memory_lifecycle GC + Graduate->Rule"]
  end

  CHAT --> HV
  CLI --> HV
  HV --> VAULT
  HV --> SIG
  SIG --> STATE
  SIG --> CONS
  CONS --> MEM
  CONS --> PULSE
  PULSE -->|"Approve to Soul"| SOUL
  PULSE -->|"Pin / Keep / Dismiss"| MEM
  PULSE -->|"Activate to Copilot"| SKL
  PULSE -->|"Graduate to Rule"| GC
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

### 3.1 Local Ledger Bootstrap (`crates/orca-daemon/src/ledger.rs`)
* `resolve_ledger_dir()` checks `ORCA_LEDGER_DIR`, `LEDGER_HOME`, an existing legacy `C:/WorkSpace/wiki/ledger` (or `~/wiki/ledger`), and otherwise defaults to **`~/.orca-slim/memory/`**.
* `ensure_ledger_bootstrapped()` runs on daemon startup and before STC promotion, auto-creating `decisions/`, `stacks/`, `apps/`, `projects/`, `proposals/skills/`, `rules/`, `lessons.md`, and `proposals.md` without overwriting existing files.

### 3.2 0-LLM Trajectory Harvester (`crates/orca-daemon/src/trajectory_harvester.rs`)
* Runs 3 seconds after daemon startup, every 5 minutes in the background, on `session.close`, and on demand via `memory.harvest`.
* Serialized by `HARVEST_LOCK` and checkpointed per source (`copilot:<native_id>` byte offset, `orca:<session_id>` `last_seq`) in `harvester_checkpoints` — initial full backfill scans hundreds of megabytes in seconds; unchanged incremental passes finish in ~150 ms.
* Extracts **6 deterministic signals** at zero LLM cost:
  1. **Human Corrections (`correction`):** Mid-session user prompts (`user_turn >= 2`, `6..=280` chars, excluding automated `Stop gate:` and `.af/harness` task briefs) containing steering/correction markers.
  2. **Tool Failure → Recovery Pairs (`fail_fix`):** `tool.execution_complete(success=false)` followed within ≤ 4 completions by `success=true` in the same tool family, capturing the verbatim error quote and recovery command.
  3. **Skill Invocations:** `skill` tool calls, `SKILL.md` reads, and `/slash` commands recorded into `CoreDb::record_skill_event`.
  4. **Verified Output Artifacts:** Successful `create`/`edit`/`write`/`apply_patch` targets verified on disk with real byte sizes for `STATE.md`.
  5. **Stalls & Rate Limits (`stall`):** Repeated `"resume"` prompts (`>= 2`) and HTTP `429` rate-limit responses.
  6. **Coarse Workflow Signatures (`workflow`):** `multi-subagent-pipeline`, `iterative-build-verify`, and `deep-codebase-audit` for substantial sessions (`>= 10` tool calls).

### 3.3 Quote-Gated Consolidator (`crates/orca-daemon/src/consolidator.rs`)
* Automatically runs at the end of any harvest pass that produced new signals (and on demand via `memory.consolidate`).
* Enforces `orca_protocol::check_quote_gate()` (≥ 16 verbatim normalized chars) on every `MaterialFact`; ungrounded/short quotes are dropped.
* Deduplicates against `knowledge_fts` (Jaccard token overlap ≥ 0.70 updates existing entry instead of duplicating) and flags opposing directives in the same scope via `conflict_with` (holding as `candidate` for human resolution).
* Enriches drafted workflow `SKILL.md` proposals with verified active project scar-tissue pitfalls from `knowledge_entries`.

### 3.4 One Shared Brain & `orca-memory` MCP (`copilot_brain.rs`, `crates/orca-cli/src/mcp_memory.rs`)
* **`orca-cli mcp-memory`** runs a stdio JSON-RPC 2.0 MCP server exposing 4 focused tools:
  * `orca_memory_search` — search active skeleton facts (`claim`, `quote`, `evidence_ref`) and record `"used"` telemetry.
  * `orca_state_get` — fetch the project’s `STATE.md` capsule.
  * `orca_vault_search` — FTS5 search over indexed Chat & CLI transcripts.
  * `orca_memory_capture` — stage a quote-gated memory candidate.
* Mounted automatically into interactive Orca Chat sessions (`dispatch_mcp.rs::build_builtin_orca_memory_mcp_server`), and synced into `~/.copilot/mcp-config.json` with 1 click (**Sync CLI MCP**) or `orca-cli memory sync-copilot-mcp`.

### 3.5 Implicit Outcome Telemetry, Daily GC & Graduation (`memory_lifecycle.rs`)
* **Implicit attribution:**
  * `TurnDelta` injection records `"impressed"`.
  * `memory.search` MCP hits record `"used"`.
  * Clean `session.close` attributes `"used"` + `"helped"` idempotently to entries impressed during that session.
* **Daily background GC (`spawn_lifecycle_gc_loop`):** Runs 60 seconds after daemon boot and every 24 hours, calling `evaluate_and_sync_fts`:
  * Promotes verified candidates with `helped >= 2, harmed == 0` to `active` advisory.
  * Retires falsified (`harmed > helped`), stale (`impressed >= 10, used == 0, helped == 0`), and expired 45-day `[workaround]` entries from both SQLite and `knowledge_fts` (never touching `manual_override = 1`).
* **Rule Graduation (`memory.graduate`):** Active rules with `helped >= 5` or `used >= 5` surface in `ExperiencePulseBar` with **Graduate to Rule** — writing a deterministic guard stub to `~/.orca-slim/memory/rules/<slug>.md`, setting `superseded_by = rule:<slug>`, and retiring the prose rule from prompt tokens.

---

## 4. RPC & CLI Reference

| JSON-RPC Method | Purpose |
| :--- | :--- |
| `memory.harvest` | Incremental 0-LLM backfill + auto-consolidation; returns `HarvestReport` + `VaultStats`. |
| `memory.consolidate` | Run quote-gated consolidation over unconsolidated signals (`project_id?`). |
| `memory.pulse` | Single-call payload for Chat UI (`state_md`, counts, `pending_candidates`, `pending_skills`, `graduation_candidates`, `copilot_mcp_synced`, `vault_stats`). |
| `memory.state_get` | Fetch `STATE.md`, `project_state_card`, active knowledge count, and Vault stats. |
| `memory.search` | Scoped skeleton-first search over active `knowledge_fts` (records `"used"`). |
| `memory.capture` | Explicitly stage a quote-gated memory (`project_name`, `title`, `quote`, `kind?`). |
| `memory.approve_soul_rule` | Sync approved Soul rule to `~/.copilot/copilot-instructions.md` (`<!-- orca-soul -->`) + pin in `lessons.md`. |
| `memory.activate_skill` | Write `SKILL.md` to `~/.copilot/skills/<id>/SKILL.md` and activate in `skill_registry` + `skills_fts`. |
| `memory.sync_copilot_mcp` | Idempotently register `orca-memory` in `~/.copilot/mcp-config.json`. |
| `memory.lifecycle_run` | Run `memory_lifecycle::evaluate_and_sync_fts` on demand. |
| `memory.graduate` | Graduate a frequent prose rule to `~/.orca-slim/memory/rules/<slug>.md` and retire from FTS. |
