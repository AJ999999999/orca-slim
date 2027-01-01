# Native MindTree Architecture & Implementation Spec (`orca-slim`)

> **Status:** SHIPPED on `orca-slim-v2` (Wave 1 backend + Wave 2 minimalist UI verified)  
> **Reference Audited:** [`WorgenZhang/orca-mindtree`](https://github.com/WorgenZhang/orca-mindtree) (`脉络 · MindTree`, v0.1.6, MIT)  
> **Target Stack:** `orca-core.db` (event-sourced 2-DB split) + `orca-protocol` (`OrcaEnvelope` / `FlowCard`) + `PromptIR` `TurnDelta` + `orca-memory` MCP + Minimalist Duoasa Liquid Glass UI

MindTree solves **linear chat sprawl** during complex engineering discussions: instead of mixing exploration, trade-off comparisons, and code changes inside a 300-message scrollback thread, it organizes a topic into a visual decision tree with **3 branch roles** (`explore` / `decision` / `implement`), dispatches isolated workers in parallel, distills crisp 1-line conclusions that converge 1:1 up to the parent, and feeds locked decisions (and rejected dead ends) back into Orca Slim's Main Loop and Experience Compiler.

---

## 1. Reference Audit: How `WorgenZhang/orca-mindtree` Works & Why

`orca-mindtree` is an external `trusted-worker` plugin for upstream Orca (`>= 1.4.291`). Its architecture (`~1 MB` of plugin code across 56 files) is well-engineered **within plugin sandbox boundaries**:

| Layer in `orca-mindtree` | What It Does | Why It Had to Be Built That Way |
| :--- | :--- | :--- |
| **Single JSON KV Blob** (`src/core/types.ts`, `tree.ts`) | Stores all trees, nodes, prefs, and history in one `mindtree.state.v1` JSON object (`storage:own`). | Plugins have no access to Orca's SQLite database. |
| **Loopback HTTP + SSE Server** (`src/server.ts`, `src/mainview/app.js` 316 KB) | Runs a token-authenticated `127.0.0.1:<port>/mindtree` server opened in a browser tab, synced with the narrow sidebar panel. | Plugins cannot mount full-window native shell overlays directly. |
| **Optimistic Write Lock** (`src/core/concurrency.ts`) | Serializes writes with field-level conflict detection (`WRITE_CONFLICT`). | Sidebar, browser tab, and background sync all mutate one JSON blob. |
| **CLI Shelling & Polling** (`src/cli.ts`, `src/worker.ts` 178 KB) | Invokes the `orca` CLI binary (`execFile`), heuristically matches chat IDs (`matchChatForNode`), serializes per-bot dispatches, and polls chat/queue/automation state with `dispatchBaselineVersion`. | Plugins lack daemon foreign keys and live `EventBus` push subscriptions. |
| **120 KB Cleaner + Subprocess AI** (`src/core/distill.ts`, `src/ai.ts`) | Strips dispatch shells/mail headers/cron noise via regex, then spawns stateless `claude`/`codex` CLI processes (`--effort low --strict-mcp-config`, with `heuristics.ts` fallback) to summarize each reply into 1 plain-language line. | Plain chat replies have no structured `Final` capsule contract or 3-channel split. |
| **Near-Neighbor Context** (`src/core/prompts.ts`) | Prioritizes locked conclusions (`ancestors → own descendants → immediate siblings`, `≤ 12` items / `≤ 2,400` chars) and attaches up to 8 reference sessions as IDs + CLI read commands. | Avoids dumping raw transcripts or bloated root summaries into every branch prompt. |
| **Root Markdown Plan & Merge** (`src/core/mainPlan.ts`) | Optional 2-step root plan wizard + unified "Send Back to Mainline" modal. | Decisions remain trapped inside the plugin JSON unless pasted back into a chat. |

---

## 2. Native Advantage Matrix (`orca-mindtree` vs. Native `orca-slim`)

Because `orca-slim` owns the daemon, database, ACP transport, Git worktrees, Harmony envelope, and Experience Compiler, it eliminates the plugin glue while adding **executable roles** and **compounding memory**:

| Capability | `orca-mindtree` (Plugin) | Native `orca-slim` (Optimal) |
| :--- | :--- | :--- |
| **Storage & Sync** | 1 JSON blob + loopback HTTP/SSE + `WRITE_CONFLICT` | **`v2_mind_trees` + `v2_mind_nodes`** in `orca-core.db` projected from `events.jsonl` + existing **`EventBus`** push stream. Zero HTTP server, zero polling, zero JSON races. |
| **Execution Binding** | CLI shelling + heuristic chat matching | Exact foreign keys: `node_id ↔ run_id ↔ card_id ↔ session_id ↔ worktree_id` via `v2.helm.dispatch`, `WarmAcpPool`, and `_session/steering`. |
| **Distillation Cost** | 120 KB regex cleaner + `claude`/`codex` subprocess per turn | **0 extra LLM calls on the happy path.** `OrcaEnvelope` (`Analysis` / `Commentary` / `Final` + `auto_drop_analysis`) blocks thinking noise, and `FlowCard` directly supplies the 1-line leaf conclusion. Optional `hy4.1-flash` (`max_tokens: 120`) reserved strictly for manual **Re-distill**. |
| **Context Injection** | Raw prompt prefix + CLI session-read commands | **PromptIR `TurnDelta` block** (keeps `ImmutableKernel` & `SessionStable` caches warm) + referenced nodes passed as `{ node_key, session_id, 1-line summary }` for on-demand `orca_vault_search` / `orca_state_get` via `workspaceIndependent` **`orca-memory` MCP**. |
| **Role Semantics** | All 3 roles are plain chat windows | **True executable semantics:** `explore` = Read-Only `briefing`; `decision` = `decision_fork` w/ Trade-Off Matrix; `implement` = isolated `helm/<run_id>` worktree + `merge_lite`/`benchmark_perf`/`visual_ui` + fail-closed `git merge --no-ff`. |
| **Memory & Anti-Patterns** | Locked decisions & rejection reasons stay trapped in plugin JSON | **Decided** → `v2_notes(decision)` + `STATE.md` + Weekly Review ADR candidate. **Rejected** → `v2_notes(dead_end)` + scoped project anti-pattern preventing future agents from re-proposing dead ends. |
| **Mainline Convergence** | Formatted message pasted into a chat | One-click **Merge to Project Main Loop** (`session.get_or_start_project_main`) **or** promote locked `implement` leaves directly into parallel **Campaign DAG** execution. |

---

## 3. Data Model & Event-Sourced Storage (`orca-core.db`)

Add two tables to `V2_SCHEMA_SQL` in [`crates/orca-daemon/src/store.rs`](../crates/orca-daemon/src/store.rs) (keeping the clean **2-DB split** — no separate database file). Every mutation appends to `~/.orca-slim/projects/<id>/events.jsonl` and projects deterministically into `orca-core.db`, rebuilt in-place by `orca-daemon --rebuild-db`.

```sql
CREATE TABLE IF NOT EXISTS v2_mind_trees (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    campaign_id TEXT,
    title TEXT NOT NULL,
    root_node_id TEXT NOT NULL,
    main_plan_md TEXT NOT NULL DEFAULT '',
    main_plan_summary TEXT NOT NULL DEFAULT '',
    main_session_id TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','archived')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_v2_mind_trees_proj ON v2_mind_trees(project_id, status, updated_at DESC);

CREATE TABLE IF NOT EXISTS v2_mind_nodes (
    id TEXT PRIMARY KEY,
    tree_id TEXT NOT NULL REFERENCES v2_mind_trees(id) ON DELETE CASCADE,
    parent_id TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    role TEXT NOT NULL CHECK (role IN ('root','explore','decision','implement')),
    status TEXT NOT NULL DEFAULT 'todo'
        CHECK (status IN ('todo','queued','running','waiting','decided','rejected')),
    title TEXT NOT NULL,
    prompt TEXT NOT NULL DEFAULT '',
    bot_id TEXT,
    difficulty TEXT NOT NULL DEFAULT 'medium' CHECK (difficulty IN ('easy','medium','difficult')),
    conclusion TEXT NOT NULL DEFAULT '',
    conclusion_edited_by_user INTEGER NOT NULL DEFAULT 0,
    pending_auto_conclusion TEXT,
    reject_reason TEXT NOT NULL DEFAULT '',
    ref_node_ids_json TEXT NOT NULL DEFAULT '[]',
    run_id TEXT REFERENCES v2_runs(id),
    card_id TEXT REFERENCES v2_cards(id),
    session_id TEXT,
    worktree_id TEXT,
    dispatch_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_v2_mind_nodes_tree ON v2_mind_nodes(tree_id, parent_id, sort_order);
CREATE INDEX IF NOT EXISTS idx_v2_mind_nodes_run ON v2_mind_nodes(run_id);
CREATE INDEX IF NOT EXISTS idx_v2_mind_nodes_card ON v2_mind_nodes(card_id);
```

### Mandatory Tree Invariants (`crates/orca-daemon/src/mindtree.rs`)
1. **Finalize guard:** Cannot set a parent node to `decided` or `rejected` while any descendant is in `todo | queued | running | waiting`. Return a structured error listing blocking child IDs/titles.
2. **Auto-unlock ancestors:** Adding a child under a `decided`/`rejected` node, or running `node.continue` on a finalized node, automatically resets affected terminal ancestors back to `waiting` (or `todo` if never dispatched) while **preserving** their existing `conclusion` drafts.
3. **Human-edit protection:** When `conclusion_edited_by_user = 1`, automated distillation writes to `pending_auto_conclusion` instead of overwriting `conclusion`; the UI surfaces an inline **Adopt / Dismiss** strip.
4. **Cycle prevention:** `node.reparent` rejects moving a node under itself or any of its own descendants.
5. **1-to-1 leaf rollup:** A parent's auto-summary maps each effective decided/rejected leaf **exactly once** (keyed by leaf `id`, replaced in place on updates — never accumulating intermediate layers).

---

## 4. Message System, Context Injection & 0-LLM Distillation

### 4.1 Role-Aware Execution
| Branch Role | Worktree Policy | `--available-tools` Profile | Expected Flow Card | Default Lock Criterion |
| :--- | :--- | :--- | :--- | :--- |
| **`explore`** *(問明白)* | None (project root, read-only) | Read-only (`run_program` optional) | **`briefing`** | Finding confirmed by user |
| **`decision`** *(定方案)* | None (or optional spike) | Read-only | **`decision_fork`** | Option chosen in Trade-Off Matrix |
| **`implement`** *(改功能)* | Isolated `helm/<run_id>` worktree | Full worker + Layer-0 `PreToolUse` | **`merge_lite` / `benchmark_perf` / `visual_ui`** | Checks green + `Approve & Merge` |

### 4.2 PromptIR `TurnDelta` Lineage Block (Cache-Safe)
On dispatch or continue-dispatch, build a compact context suffix appended inside `CacheTier::TurnDelta` (never mutating `ImmutableKernel` or `SessionStable` prefix caches):

```text
<!-- orca-mindtree-context:start -->
MindTree: <tree.title> | Node: <node.role> "<node.title>"
Ancestors (direct):
- [decision] <parent.title>: <1-line conclusion>
Own Decided Descendants:
- [explore] <child.title>: <1-line conclusion>
Immediate Siblings (decided/rejected):
- [rejected] <sibling.title>: <reason>
Reference Nodes (pull details via orca_vault_search / orca_state_get):
- <node_key> session=<session_id> — <1-line summary>
<!-- orca-mindtree-context:end -->
```

* **Budget:** Hard-cap at **`≤ 12` lineage items / `≤ 1,800` chars** + **`≤ 8` reference nodes** (`ref_node_ids`).
* **Anti-noise:** Strip `<!-- orca-mindtree-context:... -->` from Chat UI bubbles, Vault FTS5 indexing, and Trajectory Harvester signals.
* **Deep read on demand:** Instead of stuffing transcripts or shelling out to a CLI, workers call **`orca_vault_search`** or **`orca_state_get`** directly over the existing `workspaceIndependent: true` `orca-memory` MCP server.

### 4.3 0-LLM Leaf Distillation (`FlowCard → 1-Line Conclusion`)
Because `orca-protocol`'s `OrcaEnvelope` already isolates `Analysis` / `Commentary` / `Final` (`auto_drop_analysis`), derive each leaf's 1-line conclusion deterministically from its structured `FlowCard`:
* **`merge_lite`:** `capsule.impact`
* **`briefing`:** `capsule.headline`
* **`decision_fork`:** Chosen option label + `gets` (or `capsule.discovery` while unanswered)
* **`benchmark_perf`:** Primary KPI delta + `change_chips[0]`
* **`visual_ui`:** Passed viewport summary + touched surface
* **`outbox_action`:** Executed target refs + status

Reserve an optional **`hy4.1-flash` (`max_tokens: 120`, low effort)** call strictly for user-clicked **`Re-distill / Merge Multi-Turn`** when a branch has accumulated multiple follow-up turns.

### 4.4 Continue Dispatch (Zero Duplicate Sessions)
Calling `v2.mindtree.node.continue` on any previously dispatched node:
1. If the bound session is actively streaming, injects the instruction via native **`_session/steering` (`session.steer`)**.
2. Otherwise resumes via **`spawn_card_followup_turn`** (auto-recovering stale native sessions with continuity seeding if needed).
3. Increments `dispatch_count`, keeps the same `node_id` / `session_id` / `worktree_id`, and unlocks terminal ancestors if the node was previously `decided` or `rejected`.

---

## 5. Memory & Governance Integration

| MindTree Action | Side Effect in `orca-slim` |
| :--- | :--- |
| **Lock Node (`decided`)** | Appends `v2_notes` (`kind = 'decision'`, `scope = project_id`, `kripke = 'true'`), updates project **`STATE.md`**, and stages a quote-gated `ruling` (`status = 'candidate'`, `scope = 'app'`) in `knowledge_entries` for **Weekly Review**. |
| **Reject Node (`rejected` + reason)** | Appends `v2_notes` (`kind = 'dead_end'`, `subject = node.title`, `body = reject_reason`) and creates a scoped `anti_pattern` (`status = 'active'`, `scope = 'app'`, 45-day TTL) in `knowledge_entries` so future Copilot turns don't re-propose dead ends. |
| **Merge to Main Loop** | Formats checked `main_plan_md` + decided leaves + rejected guardrails + reference session IDs and dispatches into **`session.get_or_start_project_main`**. |
| **Promote `implement` Leaves** | Converts locked/ready `implement` nodes into parallel Campaign DAG nodes inside isolated `helm/*` worktrees (sharing the same `campaign_id`). |

---

## 6. JSON-RPC Surface & Minimalist UI Design

### 6.1 RPC Methods (`crates/orca-daemon/src/v2_rpc.rs`)
* **Trees:** `v2.mindtree.list`, `v2.mindtree.get`, `v2.mindtree.create`, `v2.mindtree.update`, `v2.mindtree.archive`, `v2.mindtree.fork_from_card`
* **Nodes:** `v2.mindtree.node.add`, `v2.mindtree.node.split_options`, `v2.mindtree.node.update`, `v2.mindtree.node.reparent`, `v2.mindtree.node.delete`
* **Execution:** `v2.mindtree.node.dispatch`, `v2.mindtree.node.continue`, `v2.mindtree.node.finalize` (`decided` | `rejected`), `v2.mindtree.node.reset`, `v2.mindtree.node.adopt_pending`, `v2.mindtree.node.dismiss_pending`, `v2.mindtree.node.redestill`
* **Convergence:** `v2.mindtree.merge_to_main`, `v2.mindtree.promote_campaign`
* **Live Push:** Broadcast `v2.mindtree.updated` (`{ tree_id, node_id? }`) over `EventBus` whenever a node, linked `v2_run`, or linked `v2_card` changes state.

### 6.2 Minimalist Duoasa Liquid Glass UI Rules
* **Zero permanent topbar bloat:** Keep the 3 permanent topbar stages (`Helm | Flow Deck | Workbench`) untouched.
* **Contextual entry points:**
  1. **`/tree <topic>`** in Helm Command (creates/opens a MindTree and seeds the root node).
  2. **`Fork to MindTree`** action on any `decision_fork` or `briefing` Flow Card (turns Options A/B/C into parallel child branches automatically).
  3. **`Ctrl+Shift+T`** / Command Palette (*"Open MindTree"*).
* **Unified Graph Overlay:** Share the canvas overlay shell with **Campaign Live DAG** (no two competing graph UIs) with a simple **`MindMap | Outline`** view toggle, arrow-key navigation, `Space + Drag` pan, and zoom preservation on node add/delete.
* **Slim Right Node Inspector:** Editable 1-line conclusion (with `Adopt / Dismiss` strip for `pending_auto_conclusion`), `@bot` + `Easy | Med | Hard` dispatch/continue controls, embedded **Flow Card** proof/merge actions (merge `implement` branches right from the tree), `Lock` / `Reject` buttons, and **`Open Live Chat`** (jumps to Focus Workbench with a `Back to MindTree` return bar).
* **Design System Gate:** Strictly follow [`DESIGN.md`](../DESIGN.md) (`tokens.css` only, `.dark` / `.light`, zero glass-on-glass `nestedGlass === 0`, 1-Primary-CTA hierarchy, verified via `scripts/visual-check.mjs`).

---

## 7. 2-Wave Implementation Roadmap & Verification Gates

### Wave 1 — Backend & Protocol
1. Add `MindTree`, `MindNode`, `MindNodeRole`, and `MindNodeStatus` DTOs to `orca-protocol`.
2. Add `v2_mind_trees` and `v2_mind_nodes` DDL + JSONL projection + `rebuild_db()` support in `crates/orca-daemon/src/store.rs`.
3. Create `crates/orca-daemon/src/mindtree.rs`: invariants (finalize guard, ancestor auto-unlock, cycle check, human-edit protection), near-neighbor `TurnDelta` builder, 0-LLM `FlowCard → 1-line` extractor + 1:1 leaf rollup, and `v2_notes` (`decision` / `dead_end`) + `STATE.md` hooks.
4. Wire `v2.mindtree.*` in `v2_rpc.rs` and `dispatch.rs` (role-based `read_only` / worktree dispatch, `node.continue` via `_session/steering` or `spawn_card_followup_turn`, `merge_to_main` via `session.get_or_start_project_main`).
5. **Gate:** `cargo test -p orca-protocol -p orca-daemon` covering all 5 invariants, 1:1 leaf rollup, `TurnDelta` char budget, `dead_end` persistence, and `rebuild_db()` round-trip parity.

### Wave 2 — Minimalist UI & Packaging
1. Add `desktop/src/stores/mindTreeStore.ts` subscribed to `v2.mindtree.updated`.
2. Build `MindTreeOverlay` (`MindMap | Outline` toggle, right Node Inspector, `Fork Options` dialog, `Merge to Main Loop` dialog) using only `tokens.css` variables.
3. Wire `/tree` in `HelmCommandWorkspace.tsx`, `Fork to MindTree` in `FlowCardRenderer.tsx`, and `Ctrl+Shift+T` in `App.tsx`.
4. Add dark + light + mobile scenarios to `scripts/visual-check.mjs`.
5. **Gate:** `npm --prefix desktop run build`, `node --test desktop/test/*.test.mjs`, `node scripts/guardrails.mjs --diff`, `node scripts/visual-check.mjs` (`nestedGlass === 0`, `docOverflow: 0`), visual PNG inspection, and `scripts/build.ps1`.
