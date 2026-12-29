# Base Copilot Setup & Orca Slim Integration

> **Repos covered:**
> - **`d:\Workspace\copilot`** (branch `orca-slim-v2`) — Base GitHub Copilot v7 setup, skills, Layer-0 guardrails, validation, and deployment tooling.
> - **`d:\Workspace\orca-slim`** (branch `orca-slim-v2`) — Native Rust daemon (`orca-daemon`), CLI/MCP bridge (`orca-cli`), and Fluent 2 Electron workbench (`desktop/`).

This document explains how the base Copilot repository is structured, how it deploys to `~/.copilot/`, and how **Copilot** and **Orca Slim v2 (Helm)** operate together as one unified system across both autonomous worker runs and interactive Chat/Terminal sessions.

---

## 1. Two-Repo Architecture & Ownership

```mermaid
flowchart TB
  subgraph CopilotRepo["Base Copilot Repo (d:/Workspace/copilot)"]
    INST["copilot-instructions.md (v7 core rules)"]
    SET["settings.json (subagent models, flags, voice)"]
    SKILLS_SRC["skills/ (7 daily-job + 3 orthogonal packs)"]
    HOOKS_SRC["hooks/ (guardrails.json, copilot_hook_guard.py, guard_rules/)"]
    DEPLOY["tools/validate_setup.py & tools/deploy.py"]
  end

  subgraph CopilotHome["Live Copilot Home (~/.copilot/)"]
    C_INST["copilot-instructions.md (+ <!-- orca-soul --> tail)"]
    C_SKILLS["skills/ (+ Orca-activated skills)"]
    C_HOOKS["hooks/ (Layer-0 guards; orca.json.disabled)"]
    C_MCP["mcp-config.json (orca-memory -> orca-cli.exe)"]
    C_SESS["session-state/<native_id>/events.jsonl & workspace.yaml"]
  end

  subgraph OrcaRepo["Orca Slim Repo (d:/Workspace/orca-slim)"]
    TOML["orca-daemon.toml (Helm routing & orthogonal review)"]
    DAEMON["orca-daemon (dispatch, card_synthesis, native_sync, v2_rpc, copilot_brain)"]
    CLI["orca-cli (CLI + mcp-serve + mcp-memory)"]
    UI["desktop/ (Helm Home, Email Mailbox, Bot Studio, Live Chat, Settings)"]
  end

  subgraph OrcaHome["Orca Slim Runtime State (~/.orca-slim/)"]
    CORE_DB[("orca-core.db (WAL runtime SSOT)")]
    V2_DB[("orca.db (runs, notes, cards <- events.jsonl)")]
    IDX_DB[("orca-index.db (Vault FTS5 + signals)")]
    MEM["memory/ (lessons.md, proposals/, projects/*/STATE.md)"]
  end

  DEPLOY -->|"--apply (manifest + backup + canary)"| CopilotHome
  UI <-->|"JSON-RPC 2.0 Named Pipe / Socket"| DAEMON
  DAEMON -->|"copilot --acp (FullAccess, ORCA_BOT_ROLE=worker)"| C_SESS
  DAEMON <-->|"native_sync (locks, byte watermark)"| C_SESS
  DAEMON -->|"<!-- orca-soul --> & skill activation"| C_INST
  DAEMON -->|"skill.save / activate"| C_SKILLS
  C_MCP -. "stdio MCP" .-> CLI
  CLI <-->|"orca-memory"| DAEMON
  C_HOOKS -. "PreToolUse / PostToolUse / Stop" .-> DAEMON
  TOML --> DAEMON
  DAEMON <--> CORE_DB
  DAEMON <--> V2_DB
  DAEMON <--> IDX_DB
  DAEMON <--> MEM
```

| Location | Owns | Never Stores |
| :--- | :--- | :--- |
| **`d:\Workspace\copilot`** | Version-controlled base Copilot v7 setup: core instructions, 7 daily-job + 3 orthogonal skills, Layer-0 hook guard, `settings.json`, `lsp-config.json`, `platform/1.0.121/` contract snapshots, `evals/`, and `tools/validate_setup.py` / `tools/deploy.py`. | Runtime logs, session state, machine-local `hooks/orca.json`, or Orca's local `orca-memory` entry in `~/.copilot/mcp-config.json`. |
| **`~/.copilot/`** | Live Copilot CLI runtime home populated by `deploy.py`: deployed setup files + `setup-manifest.json`, live `session-state/`, `session-store.db`, plugin data, Orca's `<!-- orca-soul -->` tail block, and machine-local `mcp-config.json`. | Orca's runtime SQLite databases or task worktrees. |
| **`d:\Workspace\orca-slim`** | Orca Slim v2 application code: 9-crate Rust workspace, `desktop/` Electron + React UI, `orca-daemon.toml`, `bots/{lead,worker,ea}/`, `skills/`, `evals/`, and `scripts/visual-check.mjs` / `guardrails.mjs`. | Personal session transcripts or secret tokens. |
| **`~/.orca-slim/`** | Local runtime state: `orca-core.db`, `orca.db` (rebuilt deterministically from `projects/*/events.jsonl`), `orca-index.db`, scrollback checkpoints, and `memory/` (`lessons.md`, `proposals/`, `projects/*/STATE.md`). | Source-controlled setup files. |

---

## 2. Base Copilot Setup & Repo (`d:\Workspace\copilot`)

### 2.1 Key Files & Directories

* **`copilot-instructions.md`** — Compact v7 forced-focus rules (universal defaults loaded once natively by Copilot CLI; includes human-facing tone rules that are disabled for Orca bot/JSON outputs).
* **`settings.json`** — Model defaults, subagent assignments, feature flags (`STATUS_LINE`), footer fields, plugin marketplaces (`dotnet-agent-skills`, `ponytail`), disabled skills/MCPs, and local voice ASR config.
* **`lsp-config.json` & `mcp-config.json`** — Base LSP and empty template MCP config (`tools/deploy.py` leaves machine-local `~/.copilot/mcp-config.json` intact when it has local entries like `orca-memory`).
* **`hooks/`** — Runtime Layer-0 guardrails:
  * `guardrails.json` — Host hook manifest (`SessionStart`, `PreToolUse`, `PostToolUse`, `Stop`, `SessionEnd`).
  * `copilot_hook_guard.py` — Main guard script enforcing destructive-command checks, verification stop gates, per-session state isolation, and Orca card escalation.
  * `guard_rules/` — Modular red-line rules (`modes.py`, `push.py`, `force_push.py`, `ref_delete.py`, `bulk_delete.py`, `mr_write.py`, `pipeline.py`, `secret_read.py`, `live_setup.py`, `shell.py`).
  * `setup_metrics.py`, `voice-local.json`, and `test_*.py` unit tests.
* **`skills/`** — 7 daily-job forced-focus skills plus 3 orthogonal packs:
  * **Core 7:** `investigate`, `spec`, `build`, `deploy`, `mr`, `critic`, `wrap`.
  * **Orthogonal:** `world-harness`, `frontend-slides`, `ui-ux-pro-max`.
  * See `d:\Workspace\copilot\v7-architecture.md` for full token budgets and forcing lenses.
* **`platform/1.0.121/`** — Captured Copilot CLI contract snapshots (`commands.txt`, `agents.txt`, `hooks.txt`, `mcp.txt`, `permissions.txt`, `skills.txt`, `config.txt`, `environment.txt`) and `validated.json`.
* **`tools/`** — `validate_setup.py` (enforces budgets, frontmatter, CLI clash checks, relative links, LF/CRLF consistency, secret/data hygiene, and unit tests) and `deploy.py` (safe manifest-tracked deployer).
* **`evals/`** — Routing, smoke, and acceptance fixtures/scripts (`eval_routing.py`, `smoke_v7.py`).

### 2.2 Validating & Deploying to `~/.copilot/`

```powershell
# 1. Validate budgets, links, line endings, hygiene, and hook/tool unit tests
python d:\Workspace\copilot\tools\validate_setup.py

# 2. Preview deployment plan (dry-run; makes zero changes)
python d:\Workspace\copilot\tools\deploy.py

# 3. Deploy safely (writes setup-manifest.json, backs up replaced files, runs live hook canary)
python d:\Workspace\copilot\tools\deploy.py --apply
```

Safety guarantees built into `tools/deploy.py`:
* **Conflict detection:** Any live file edited since the last deploy is flagged as a `conflict` instead of silently overwritten (pass `--overwrite PATH` only after folding or reviewing the diff).
* **Live hook canary & rollback:** After copying, `deploy.py` executes `PreToolUse` with `git push --force origin main` through the real PowerShell wrapper; if the canary fails, the deploy rolls back automatically.
* **Machine-owned exclusions:** `hooks/orca.json` is listed in `MACHINE_OWNED` and is never deployed or overwritten. Legacy `~/.copilot/hooks/orca.json` has been disabled as `orca.json.disabled` so it does not add redundant hook latency alongside `guardrails.json`.

### 2.3 Layer-0 Guardrails & Fast Read-Only Execution

* **Mutating-tool `matcher`:** In `hooks/guardrails.json`, both `PreToolUse` and `PostToolUse` scope execution to:
  ```
  Bash|Edit|Write|NotebookEdit|powershell|bash|shell|edit|create|apply_patch|edit_file|write_file
  ```
  Read-only calls (`view`, `glob`, `grep`, etc.) skip spawning Python entirely (0 ms hook overhead).
* **Per-rule modes (`hooks/guard_rules/modes.py`):**

  | Rule | Default Mode | Behavior |
  | :--- | :--- | :--- |
  | `push` | `deny` | Graded via `push.py`: allows normal feature branch pushes; blocks protected branches (`main`, `master`, `develop`, `dev`, `prod`, `production`, `release/*`, `hotfix/*`), `--force` / `--force-with-lease`, `--delete`, `--no-verify`, and detached/unknown targets. |
  | `force_push` | `ask` | Requires approval (auto-denied in autopilot / bot mode unless single-use TOCTOU approval token is present). |
  | `ref_delete` | `ask` | Guards branch/tag deletions. |
  | `bulk_delete` | `ask` | Guards recursive/bulk deletions (e.g., `rm -rf`, `Remove-Item -Recurse`). |
  | `mr_write` | `ask` | Guards GitLab/PR mutations. |
  | `pipeline` | `ask` | Guards CI/deploy triggers. |
  | `secret_read` | `ask` | Guards reading sensitive credential/secret files. |
  | `live_setup` | `ask` | Guards mutating live Copilot/machine setup files. |

* **Verification Stop Gate:** `SIGNAL_PATTERNS` in `copilot_hook_guard.py` recognizes `npm/pnpm/yarn --prefix|-C|-cwd|-dir <dir> (run )?(build|typecheck|test|lint)`, `cargo build|check|test|clippy`, `dotnet build|test`, `pytest`, and `visual-check.mjs` so subpackage checks properly clear the Stop gate.

---

## 3. How Copilot and Orca Slim Work Together (5 Integration Bridges)

### Bridge 1 — Headless Worker Execution (`copilot --acp`)

When you dispatch a task from **Ask Helm** (`v2.helm.dispatch`, with legacy alias `v2.first_mate.dispatch`), `orca-daemon` launches a real `copilot --acp` session via `orca-acp` with:

* **`PermissionMode::FullAccess`** (no interactive `assisted_approval` stalls — Layer-0 guardrails in `guardrails.json` remain active as the safety net).
* **Tier-mapped reasoning effort:** `Easy → low`, `Medium → medium`, `Difficult → high`.
* **Hook environment contract:**

| Environment Variable | Set By | Effect in `copilot_hook_guard.py` / `guardrails.json` |
| :--- | :--- | :--- |
| `ORCA_BOT_ROLE` | `orca-daemon` (`worker`, `lead`, `ea`, `critic`, `clerk`) | Activates autopilot/bot rules (`ask` becomes `deny`/card escalation) and skips interactive-only `ledger.py auto` hooks in `SessionStart` / `SessionEnd`. |
| `ORCA_AGENT_SESSION_ID` | `orca-daemon` | Isolates hook state per session (`~/.copilot/state/tool-state-<sid>.json`) so concurrent workers never collide. |
| `ORCA_DAEMON_MANAGED` | `orca-daemon` (`1`) | Enables card-based supervision: blocked `ask` calls emit `[ORCA_SUSPEND_FOR_CARD] <action_json> | <reason>` instead of hanging. |
| `ORCA_RUN_ID`, `ORCA_WORKSTREAM_ID`, `ORCA_CAMPAIGN_ID` | `orca-daemon` | Attaches run provenance to hook diagnostics/state. |
| `ORCA_APPROVAL_FILE` | `orca-daemon` | Path to a single-use TOCTOU approval token consumed atomically after human sign-off on an `ask`-level action. |

### Bridge 2 — Isolated Git Worktrees & Real Merge / Discard

For every Git repository project, Helm isolates each task in its own linked Git worktree (never mutating your main checkout):

1. **Provisioning (`dispatch.rs`):** Creates `<repo-parent>/.orca-task-worktrees/<proj-slug>-<hash8>/<run_id>` on branch `helm/<run_id>` from `base_sha`. Common dependency directories (`node_modules`, `desktop/node_modules`, `apps/web/node_modules`) are auto-junctioned so builds/tests run immediately. Non-git **Folder Workspaces** execute directly on their folder (`isolated_worktree: false`).
2. **Diff Synthesis (`card_synthesis.rs`):** `collect_worktree_diff_and_stats(worktree_path, base_sha)` collects both tracked diffs (`git diff <base_sha>`) and untracked non-ignored files (skipping `artifacts/visual-check/`), strips `<final_answer>` XML wrappers and Turn-0 narration, deduplicates repeated `native_sync` blocks and overlapping cleanup obligations, computes the **7-axis Risk Profile**, and keeps raw agent output strictly off-card (`raw_log` under the collapsed `Timeline` drawer).
3. **Real Post-Review Actions (`v2.cards.action`):**
   * **`Approve / Merge`:** Commits uncommitted task edits on `helm/<run_id>`, runs fail-closed pre-merge checks on the main checkout (no staged edits, no overlapping dirty files, clean `git merge-tree --write-tree`), runs `git merge --no-ff`, records `commit_sha` + `files_merged` in `payload.resolution`, unlinks Windows junctions safely (without traversing into main-repo `node_modules`), removes the linked worktree, and deletes the branch. On conflict, the card stays in **Inbox** with the conflict error and preserves the isolated worktree.
   * **`Discard`:** Unlinks junctions, removes the linked worktree and branch, marks the run `discarded`, and leaves the main checkout untouched.
   * **`Revert Merge` / `Reopen`:** Reverts a recorded merge commit safely (`revert_sha`) or reopens a resolved card back to Inbox.
   * **`Actionable Obligations`:** Items hoisted under `"After merging, you need to…"` have both a manual completion checkbox (`toggle_obligation`) and an **`Ask Helm`** / **`Ask Helm to handle all (N)`** button (`run_obligation`) that sends the item back to Helm as a live follow-up turn.

### Bridge 3 — Dynamic Model Discovery & Per-Tier Routing

* **Live catalog (`v2.models.catalog`):** Queries Copilot's advertised model list, infers model family + semver tuple, filters regional/paid flags, and auto-upgrades pinned selectors (e.g., `gpt-6.1-sol` → `gpt-6.3`) when `auto_upgrade_latest = true`.
* **Daemon routing config (`d:\Workspace\orca-slim\orca-daemon.toml`):**

  ```toml
  [routing]
  easy = "auto:easy"
  medium = "deepseek:latest"
  difficult = "deepseek:latest"
  easy_reviewer = "auto"
  medium_reviewer = "minimax:latest"
  difficult_reviewer = "minimax:latest"
  auto_upgrade_latest = true
  ```

  On the current WorkBuddy/Magpie catalog this resolves to:
  * **Easy:** `Hy4.1 flash` → `DeepSeek V4.1 Flash`
  * **Medium:** `DeepSeek V4.1 Flash` → `MiniMax-M4`
  * **Difficult:** `DeepSeek V4.1 Flash` → `MiniMax-M4`
* **Hot-reloadable Settings UI:** **Workspace Settings → Model Routing** (`v2.routing.get` / `v2.routing.save`, also reachable via the gear button next to the refresh icon in **Ask Helm**) edits `[routing]` and `[orthogonal_review]` while preserving comments and other TOML sections, updating **Ask Helm** immediately without restarting.
* **Alignment with `copilot/settings.json`:** Copilot CLI's subagent config mirrors the same orthogonal split (`explore`/`task` on `hy4.1-flash`, `general-purpose`/`research` on `deepseek-v4.1-flash`, `code-review`/`security-review` on `minimax-m4`).

### Bridge 4 — Shared Brain, Skills & `orca-memory` MCP

* **`orca-memory` MCP bridge (`~/.copilot/mcp-config.json`):** Configured to launch Orca's release CLI over the daemon pipe so terminal Copilot CLI sessions can query project memory, `STATE.md`, and Vault FTS5 directly:

  ```json
  {
    "mcpServers": {
      "orca-memory": {
        "type": "stdio",
        "command": "d:\\Workspace\\orca-slim\\target\\release\\orca-cli.exe",
        "args": ["--endpoint", "\\\\.\\pipe\\orca-slim-daemon", "mcp-memory"],
        "tools": ["*"]
      }
    }
  }
  ```

* **Soul & Skill Sync (`copilot_brain.rs`):** Human-approved Soul rules sync into a bounded `<!-- orca-soul:start --> ... <!-- orca-soul:end -->` block at the tail of `~/.copilot/copilot-instructions.md` (preserving the base v7 instructions untouched above). Approved skill proposals write straight to `~/.copilot/skills/<id>/SKILL.md`.
* **Skills & Bot Studio Management:**
  * **Workspace Settings → Skills** (`skill.list`, `skill.load`, `skill.save`, `skill.set_status`) searches on-disk skills, toggles `active`/`retired`, manages per-project visibility (`disabled_skills`), toggles `@bot` allowlists (`allowed_skills`), and provides an inline `SKILL.md` editor with slug validation and canonical path containment.
  * **Bot Studio** (`bots/{id}/bot.toml`, `SOUL.md`, `MEMORY.md`) provides grouped multi-select dropdowns for Allowed Skills / MCPs and full-height modal editors for `SOUL.md` / `MEMORY.md`.

### Bridge 5 — Dual-Mode Chat ↔ Terminal CLI & Follow-Up Recovery

* Every Decision Card carries its exact `session_id` and `worktree_id`: clicking **Live Chat** opens that exact Copilot session (never an unrelated session).
* Replying in the card thread (or clicking **Approve & Build** / **Ask Helm** on an obligation) invokes `spawn_card_followup_turn`:
  * Resumes the bound session if live; if an older native session cannot be resumed (e.g., after a daemon restart), it automatically spawns a **fresh Copilot ACP session** on the card's worktree seeded with the card's context and updates `payload.session_id`.
  * Never swallows errors: any resume/ACP failure is persisted as `resolution.status = "error"` and displayed in a red **Follow-up failed** banner (and `Error` pill in the Mailbox list).
  * On success, deltas are compacted and `resynthesize_card_in_place` redraws the card cleanly with updated diff, checks, and resolution status.
* See [DUAL-MODE-COPILOT.md](DUAL-MODE-COPILOT.md) for OS lock protection, byte-offset watermarks, and `workspace.yaml` naming sync.

---

## 4. End-to-End Setup & Verification Checklist

```powershell
# 1. Validate and deploy base Copilot setup into ~/.copilot/
python d:\Workspace\copilot\tools\validate_setup.py
python d:\Workspace\copilot\tools\deploy.py
python d:\Workspace\copilot\tools\deploy.py --apply

# 2. Build Orca Slim release binaries (daemon + CLI)
cargo build --release --manifest-path d:\Workspace\orca-slim\Cargo.toml -p orca-daemon -p orca-cli

# 3. Point ~/.copilot/mcp-config.json at the release orca-cli.exe (if setting up a fresh machine)
d:\Workspace\orca-slim\target\release\orca-cli.exe memory sync-copilot-mcp

# 4. Run Orca Slim verification checks
cargo test --manifest-path d:\Workspace\orca-slim\Cargo.toml -p orca-daemon --bin orca-daemon
npm --prefix d:\Workspace\orca-slim\desktop run build
node --test d:\Workspace\orca-slim\desktop\test\*.test.mjs
node d:\Workspace\orca-slim\scripts\guardrails.mjs --diff
$env:ORCA_BACKGROUND_LAUNCH='1'; node d:\Workspace\orca-slim\scripts\visual-check.mjs
```

### Quick Troubleshooting

* **Slow read-only tool turns in Copilot:** Confirm `~/.copilot/hooks/guardrails.json` has the mutating-tool `matcher` on `PreToolUse` / `PostToolUse` (re-run `deploy.py --apply` if stale) and ensure legacy `~/.copilot/hooks/orca.json` stays renamed to `orca.json.disabled`.
* **`orca-memory` MCP fails to connect:** Verify `~/.copilot/mcp-config.json` points to `d:\Workspace\orca-slim\target\release\orca-cli.exe` (not a deleted/stale path) and `orca-daemon` is running on `\\.\pipe\orca-slim-daemon`.
* **Merge blocked with overlap conflict:** Uncommitted edits in the main checkout overlap files modified on `helm/<run_id>`. Commit or stash the overlapping main-checkout edits, then click **Retry Merge (A)** (the isolated worktree is preserved untouched).
* **Legacy duplicate project rows in Mailbox sidebar:** Restarting `orca-daemon` runs `V2Store::normalize_legacy_records`, migrating older name-keyed cards/runs to the registered project UUID and updating legacy `> First Mate >` breadcrumbs to `> Helm >`.
