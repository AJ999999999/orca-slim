# Dual-Mode Copilot Architecture (Chat ↔ Terminal CLI)

> **Current as of:** branch `orca-slim-v2` (Copilot CLI `1.0.129+`, native `_session/steering`, Harmony `auto_drop_analysis`, per-project Main Loop, session hide & real delete)

Orca Slim treats **Orca Chat (`copilot --acp`)** and **Terminal Copilot CLI (`copilot --resume <id>`)** as two live views over the same underlying Copilot session in `~/.copilot/session-state/<native_session_id>/`.

---

## 1. Safety, Steering & Concurrency Invariants (`crates/orca-daemon/src/native_sync.rs`, `orca-acp`, `orca-protocol`)

| Risk / Capability | Protection / Implementation |
| :--- | :--- |
| **Chat vs. CLI concurrent writes** | Before reviving an ACP process (`ensure_live_session`), `is_copilot_cli_session_locked()` opens `~/.copilot/session-state/.session-operation-locks/<id>.lock` with Windows `share_mode(0)`. Active CLI locks fail fast with RPC `-32009` asking you to `/exit` CLI first; stale 0-byte leftover lockfiles are ignored. |
| **Duplicate `journal_events` on concurrent sync** | Every session sync acquires a per-session async mutex (`session_sync_lock`) and commits imported events + `native_synced_events` + `native_session_sync` byte-offset & `(last_interaction_id, last_interaction_is_acp)` checkpoint in **one atomic `IMMEDIATE` SQLite transaction** (`commit_native_sync_batch`). |
| **Sync colliding with an active ACP stream** | `AcpTurnGuard` (`begin_acp_turn`) suppresses background sync & stale-ACP detachment while a turn streams, and unconditionally refreshes the `events.jsonl` file-size watermark on `Drop` (even on error or cancel). |
| **Native mid-turn steering (`session.steer`)** | On Copilot CLI `1.0.125+` (gated via `initialize._meta.steering.supported`), **`session.steer`** calls ACP `_session/steering` to inject live course-corrections into a running turn **without canceling or restarting** the session. `session.cancel` remains strictly for hard stops, discards, and timeouts. |
| **Harmony 3-channel hygiene (`auto_drop_analysis`)** | `orca-protocol`'s `OrcaEnvelope` separates `Analysis`, `Commentary`, and `Final` channels (`OrcaRole` / `OrcaRecipient`). Once a `Final` message lands, prior `Analysis` rows are marked `droppable_after_final = true` so `session.compact` and follow-up handoffs stay clean while `Commentary` still feeds `fail_fix` harvesting. |
| **Stale in-memory ACP process after CLI turns** | When external CLI turns grow `events.jsonl` past the recorded ACP watermark, Orca imports the new CLI turns, closes the stale ACP child, marks DB status `"detached"`, and transparently resumes with `--resume` on the next Chat prompt — never silently overwriting `native_session_id` with a fresh session. |
| **Live terminal-to-chat visibility** | `CopilotNativeObserver` (`notify::RecommendedWatcher`, 250 ms debounce) watches `events.jsonl` while a session is open in the docked Terminal and streams `native_user_prompt` + assistant/tool events live over `EventBus`. |
| **Re-injecting 10–44 KB instructions on resume** | `AcpTransportSession` initializes `sent_instructions = resume_native_id.is_some()` and uses collision-free `ORCA_PROMPT_BOUNDARY` (`<!-- orca-prompt-boundary -->`), preventing instruction bloat across CLI ↔ Chat handoffs. |

---

## 2. Recovery, Per-Project Main Loop & Performance

* **Per-Project Main Loop (`session.get_or_start_project_main`):**
  * Each registered project maintains a persistent **Main Loop** session (`project_main_loop.rs`) for continuous, organized project context rather than fragmenting every task into disconnected scratch sessions.
  * Domain expertise loads dynamically at runtime via pinned or retrieved `SKILL.md` playbooks (`skill.list` / `memory.activate_skill`).
* **Dangling Tool & Crashed-Turn Healing:**
  * Historical reloads settle stale running timers cleanly (`sessionStore.ts` + `ToolActivityRun.tsx`) instead of counting upwards indefinitely.
  * `sync_copilot_native_session` heals dangling running tools/subagents from `events.jsonl` and recovers replies for trailing unanswered ACP prompts if the daemon crashed or timed out mid-turn.
* **`workspace.yaml` Parsing & Atomic Naming:**
  * Supports multi-line YAML block scalars (`|-`, `|`, `>-`, `>`, `|+`, `>+`), strips `## Orca Workspace Context` prefixes, and returns `None` when Copilot truncated an auto-name inside the header.
  * Renaming a session in Orca (`session.update_meta`) atomically updates `workspace.yaml` via temp-file + `rename` using JSON-quoted YAML 1.2 scalars (`user_named: true/false`), syncing titles back to Copilot CLI.
* **SQLite Delta Compaction & Payload Bounds:**
  * `CoreDb::compact_session_deltas` coalesces consecutive `text_delta` / `thinking_delta` rows sharing `(epoch, turn_id)` inside one `IMMEDIATE` transaction — triggered 120 ms after turn completion and lazily on `session.events(since_seq: 0)` for sessions with `> 500` rows.
  * `spawn_acp_event_pump` caps live persisted `tool_update` blobs (`input` ≤ 8 KB, `output` ≤ 16 KB, `diff` ≤ 32 KB).
* **Frontend Rendering & Incremental Tail Sync:**
  * Single-pass O(N) `reduceJournalToView`, incremental `since_seq: lastSeq` tail fetches, and windowed `MessageList` (latest 60 turns with `Load earlier` / `Show all` and `content-visibility: auto`).

---

## 3. Interactive Dual-Mode Workflows

* **Open in Terminal CLI (`session.open_in_cli`):** Detaches any live ACP process, starts `copilot --resume <native_id>` via direct argv in `orca-pty` (zero shell string interpolation; passes `--yolo` **only** for `full-access` sessions), and starts `CopilotNativeObserver`.
* **Native Windows & macOS Terminal Clipboard:** In `TerminalPane.tsx`, `Ctrl+C` copies when text is selected and sends `SIGINT` when empty on Windows; `Ctrl+V` / `Ctrl+Shift+V` / `Shift+Insert` paste; right-click copies selection or pastes when empty (Windows QuickEdit parity).
* **All Copilot Sessions Catalog (inside Settings & All Copilot Sessions modal):**
  * Unified searchable catalog across `orca-core.db` and `~/.copilot/session-state/` with inline rename & custom labels and `Register & Open` for unregistered folders (preventing cross-worktree attachment).
  * Closed sessions are tucked by default and empty `< 4 KB` / temp sessions sit behind a `Show empty & temp` toggle.
  * **Hide Session (`session.set_hidden`):** Removes historical clutter from the Workbench sidebar without deleting disk files.
  * **Real Delete (`session.delete`):** Safely detaches any live ACP session and **permanently deletes** the `~/.copilot/session-state/<native_session_id>/` folder plus corresponding Orca records.
* **Last-Message Edit & Resend:** Bottom-of-bubble `Edit` and `Resend` on the final user turn call `session.supersede_last_user_turn` to delete any unanswered trailing `user.prompt` row before re-sending, avoiding ghost duplicate bubbles.

---

## 4. Helm ACP Workers, Card-Bound Live Chat & Follow-Up Auto-Recovery

Helm Command (`v2.helm.dispatch`) builds directly on this dual-mode Copilot session layer. For the full base Copilot repo (`d:\Workspace\copilot`) and hook/MCP contract, see [COPILOT-INTEGRATION.md](COPILOT-INTEGRATION.md).

* **Headless Worker Launch Policy:**
  * Write tasks launch `copilot --acp` with `PermissionMode::FullAccess`, `ORCA_BOT_ROLE` (`worker`, `lead`, or `ea`), `ORCA_AGENT_SESSION_ID`, tier effort mapping (`Easy → low`, `Medium → medium`, `Difficult → high`), and an isolated linked Git worktree (`<repo-parent>/.orca-task-worktrees/<proj-slug>-<hash8>/<run_id>`, branch `helm/<run_id>`).
  * **Read-Only / `/ask` & `@ea` Persona:** Skips Git worktree creation, strips write/shell tools via profile-scoped `--available-tools`, and emits a **`briefing`** Flow Card.
  * **`/jira KEY` Intake:** Wraps ticket text strictly as `UntrustedExternal` data and auto-pins `issue-triage` + `sre-diagnostics`.
  * Layer-0 guardrails in `~/.copilot/hooks/guardrails.json` stay active for `PreToolUse` while read-only tools skip hook execution via the host-level `matcher`, and `PostToolUse` short-circuits for `ORCA_BOT_ROLE` headless workers.
* **Card-Bound Live Chat & Clickable Status Pills:**
  * Every Flow Card persists its exact `session_id` and `worktree_id`. Clicking **`Live Chat`** in Flow Deck or clicking a **Running** / status pill in **Helm Command** opens **Focus Workbench** bound directly to that exact session and worktree (never an unrelated session).
* **Follow-Up Auto-Recovery (`spawn_card_followup_turn`):** When replying in a Flow Card thread, confirming a **`decision_fork`** option (**`Confirm #N & Resume`** — with live resuming state and duplicate-click guard), triggering **`v2.cards.verify`** (orthogonal re-verification), or clicking **`Ask Helm`** on a post-merge obligation (`run_obligation`):
  * If `ensure_live_session` succeeds, the turn continues seamlessly in the original warm ACP session.
  * If resuming an older native session fails (e.g., after a daemon restart), Orca automatically spawns a **fresh Copilot ACP session** on the card's worktree, seeds it with concise continuity context (`card.title` + `done`), updates `payload.session_id`, and redraws the card in place (`resynthesize_card_in_place`).
  * Any session-start or prompt error is never swallowed — it persists `resolution.status = "error"` with the exact failure reason on the card.
