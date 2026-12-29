# Dual-Mode Copilot Architecture (Chat ↔ Terminal CLI)

> **Implemented across:** `fa314a9`, `601806e`

Orca Slim treats **Orca Chat (`copilot --acp`)** and **Terminal Copilot CLI (`copilot --resume <id>`)** as two views over the same underlying Copilot session in `~/.copilot/session-state/<native_session_id>/`.

---

## 1. Safety & Concurrency Invariants (`crates/orca-daemon/src/native_sync.rs`)

| Risk | Protection Implemented |
| :--- | :--- |
| **Chat vs. CLI concurrent writes** | Before reviving an ACP process (`ensure_live_session`), `is_copilot_cli_session_locked()` opens `~/.copilot/session-state/.session-operation-locks/<id>.lock` with Windows `share_mode(0)`. Active CLI locks fail fast with RPC `-32009` asking you to `/exit` CLI first; stale 0-byte leftover lockfiles are ignored. |
| **Duplicate `journal_events` on concurrent sync** | Every session sync acquires a per-session async mutex (`session_sync_lock`) and commits imported events + `native_synced_events` + `native_session_sync` byte-offset & `(last_interaction_id, last_interaction_is_acp)` checkpoint in **one atomic `IMMEDIATE` SQLite transaction** (`commit_native_sync_batch`). |
| **Sync colliding with an active ACP stream** | `AcpTurnGuard` (`begin_acp_turn`) suppresses background sync & stale-ACP detachment while a turn streams, and unconditionally refreshes the `events.jsonl` file-size watermark on `Drop` (even on error or cancel). |
| **Stale in-memory ACP process after CLI turns** | When external CLI turns grow `events.jsonl` past the recorded ACP watermark, Orca imports the new CLI turns, closes the stale ACP child, marks DB status `"detached"`, and transparently resumes with `--resume` on the next Chat prompt — never silently overwriting `native_session_id` with a fresh session. |
| **Live terminal-to-chat visibility** | `CopilotNativeObserver` (`notify::RecommendedWatcher`, 250 ms debounce) watches `events.jsonl` while a session is open in the docked Terminal and streams `native_user_prompt` + assistant/tool events live over `EventBus`. |
| **Re-injecting 10–44 KB instructions on resume** | `AcpTransportSession` initializes `sent_instructions = resume_native_id.is_some()` and uses collision-free `ORCA_PROMPT_BOUNDARY` (`<!-- orca-prompt-boundary -->`), preventing instruction bloat across CLI ↔ Chat handoffs. |

---

## 2. Recovery, Metadata & Performance

* **Dangling Tool & Crashed-Turn Healing:**
  * Historical reloads settle stale running timers cleanly (`sessionStore.ts` + `ToolActivityRun.tsx`) instead of counting upwards indefinitely.
  * `sync_copilot_native_session` heals dangling running tools/subagents from `events.jsonl` and recovers replies for trailing unanswered ACP prompts if the daemon crashed or timed out mid-turn.
* **`workspace.yaml` Parsing & Naming:**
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
* **All Copilot Sessions Catalog (`CopilotSessionsModal.tsx`):** Unified view across Orca DB and `~/.copilot/session-state/` with search, inline rename & custom labels, `Register & Open` for unregistered folders (preventing cross-worktree attachment), and default filtering (`isNoiseCopilotSession`) hiding empty `< 4 KB` and temp/scratchpad clutter behind a `Show empty & temp (N)` toggle.
* **Last-Message Edit & Resend:** Bottom-of-bubble `Edit` and `Resend` on the final user turn call `session.supersede_last_user_turn` to delete any unanswered trailing `user.prompt` row before re-sending, avoiding ghost duplicate bubbles.

---

## 4. Helm ACP Workers, Card-Bound Live Chat & Follow-Up Auto-Recovery

Helm (`v2.helm.dispatch`) builds directly on the same dual-mode Copilot session layer. For the full base Copilot repo (`d:\Workspace\copilot`) and hook/MCP contract, see [COPILOT-INTEGRATION.md](COPILOT-INTEGRATION.md).

* **Headless Worker Launch Policy:** Helm tasks launch `copilot --acp` with `PermissionMode::FullAccess`, `ORCA_BOT_ROLE=worker`, `ORCA_AGENT_SESSION_ID`, tier effort mapping (`easy: low`, `medium: medium`, `difficult: high`), and an isolated linked Git worktree (`<repo-parent>/.orca-task-worktrees/<proj-slug>-<hash8>/<run_id>`, branch `helm/<run_id>`). Layer-0 guardrails in `~/.copilot/hooks/guardrails.json` stay active while read-only tools skip hook execution via the host-level `matcher`.
* **Card-Bound Live Chat:** Every Decision Card persists its exact `session_id` and `worktree_id`. Clicking **Live Chat** inside a card or **Watch Live →** in Launch Home switches directly to that bound session (and worktree) instead of opening a default or unrelated Copilot session.
* **Follow-Up Auto-Recovery (`spawn_card_followup_turn`):** When replying to a card, approving a decision option (**Approve & Build**), or clicking **Ask Helm** on a post-merge obligation (`run_obligation`):
  * If `ensure_live_session` succeeds, the turn continues seamlessly in the original ACP session.
  * If resuming an older native session fails (for example after a daemon restart), Orca automatically starts a **fresh Copilot ACP session** on the card's worktree, seeds it with concise continuity context (`card.title` + `done`), updates `payload.session_id`, and redraws the card in place on completion (`resynthesize_card_in_place`).
  * Any session-start or prompt error is never swallowed — it persists `resolution.status = "error"` with the exact failure reason on the card.
