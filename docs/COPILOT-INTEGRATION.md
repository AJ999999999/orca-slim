# Base Copilot Setup & Orca Slim Integration

> **Repos covered:**
> - **`d:\Workspace\copilot`** (branch `orca-slim-v2`) — Base GitHub Copilot v7 setup, skills, Layer-0 guardrails, `platform/1.0.129/` snapshots, validation, and deployment tooling.
> - **`d:\Workspace\orca-slim`** (branch `orca-slim-v2`) — Native Rust daemon (`orca-daemon`), CLI/MCP bridge (`orca-cli`), and frameless Windows 11 Mica **Minimalist Duoasa Liquid Glass** Electron shell (`desktop/`).

This document explains how the base Copilot repository is structured, how it deploys to `~/.copilot/`, and how **Copilot CLI `1.0.129+`** and **Orca Slim v2.2 (Helm)** operate together as one unified system across both autonomous worker runs and interactive Chat/Terminal sessions.

---

## 1. Two-Repo Architecture & Ownership

```mermaid
flowchart TB
  subgraph CopilotRepo["Base Copilot Repo (d:/Workspace/copilot)"]
    INST["copilot-instructions.md (v7 core rules)"]
    SET["settings.json (hy4.1-flash, medium effort, PTC, subagent tiers)"]
    SKILLS_SRC["skills/ (7 daily-job + 3 disabled/orthogonal packs)"]
    HOOKS_SRC["hooks/ (guardrails.json, copilot_hook_guard.py, guard_rules/)"]
    DEPLOY["tools/validate_setup.py & tools/deploy.py"]
  end

  subgraph CopilotHome["Live Copilot Home (~/.copilot/)"]
    C_INST["copilot-instructions.md (+ <!-- orca-soul --> tail, max 12)"]
    C_SKILLS["skills/ (+ Orca-activated skills)"]
    C_HOOKS["hooks/ (Layer-0 guards; orca.json.disabled)"]
    C_MCP["mcp-config.json (orca-memory, workspaceIndependent: true)"]
    C_SESS["session-state/<native_id>/events.jsonl & workspace.yaml"]
  end

  subgraph OrcaRepo["Orca Slim Repo (d:/Workspace/orca-slim)"]
    TOML["orca-daemon.toml (Helm routing & orthogonal review)"]
    DAEMON["orca-daemon (dispatch, card_synthesis, flow_hydration, native_sync, v2_rpc, copilot_brain)"]
    CLI["orca-cli (CLI + mcp-serve + mcp-memory + chaos-drill)"]
    UI["desktop/ (3-Stage: Helm Command, Flow Deck, Focus Workbench + 2 Overlays)"]
  end

  subgraph OrcaHome["Orca Slim Runtime State (~/.orca-slim/)"]
    CORE_DB[("orca-core.db (WAL SSOT + v2_runs, v2_notes, v2_cards <- events.jsonl)")]
    IDX_DB[("orca-index.db (Rebuildable Vault FTS5 + signals)")]
    MEM["memory/ (lessons.md, envs/<domain>.md, proposals/, rules/, projects/*/STATE.md)"]
  end

  DEPLOY -->|"--apply (merge-safe + manifest + backup + canary)"| CopilotHome
  UI <-->|"JSON-RPC 2.0 Named Pipe / Socket"| DAEMON
  DAEMON -->|"copilot --acp (_session/steering, ORCA_BOT_ROLE)"| C_SESS
  DAEMON <-->|"native_sync (share_mode(0) locks, byte watermark)"| C_SESS
  DAEMON -->|"<!-- orca-soul --> & skill activation"| C_INST
  DAEMON -->|"skill.save / activate"| C_SKILLS
  C_MCP -. "stdio MCP" .-> CLI
  CLI <-->|"orca-memory"| DAEMON
  C_HOOKS -. "PreToolUse / PostToolUse (bot short-circuit) / Stop" .-> DAEMON
  TOML --> DAEMON
  DAEMON <--> CORE_DB
  DAEMON <--> IDX_DB
  DAEMON <--> MEM
```

| Location | Owns | Never Stores |
| :--- | :--- | :--- |
| **`d:\Workspace\copilot`** | Version-controlled base Copilot v7 setup: core instructions, 7 daily-job skills + 3 orthogonal packs, Layer-0 hook guard, tuned `settings.json`, `lsp-config.json`, `platform/1.0.129/` (plus historical `1.0.121/`) contract snapshots, `evals/`, and `tools/validate_setup.py` / `tools/deploy.py`. | Runtime logs, session state, machine-local `hooks/orca.json`, or Orca's local `orca-memory` entry in `~/.copilot/mcp-config.json`. |
| **`~/.copilot/`** | Live Copilot CLI runtime home populated by `deploy.py`: deployed setup files + `setup-manifest.json`, live `session-state/`, `session-store.db`, plugin data, Orca's `<!-- orca-soul -->` tail block, and machine-local `mcp-config.json`. | Orca's runtime SQLite databases or task worktrees. |
| **`d:\Workspace\orca-slim`** | Orca Slim v2.2 application code: 9-crate Rust workspace, `desktop/` Electron + React UI, `orca-daemon.toml`, `bots/{lead,worker,ea}/`, `skills/`, `evals/`, and `scripts/visual-check.mjs` / `guardrails.mjs` / `build.ps1`. | Personal session transcripts or secret tokens. |
| **`~/.orca-slim/`** | Local runtime state (**2-DB split**): `orca-core.db` (runtime SSOT including `v2_runs`/`v2_notes`/`v2_cards` projected from `projects/*/events.jsonl`), `orca-index.db` (rebuildable FTS5 + signals), scrollback checkpoints, `heuristics/<slug>/` compiled System-1 solvers, and `memory/` (`lessons.md`, `envs/<domain>.md`, `proposals/`, `rules/`, `projects/*/STATE.md`). | Source-controlled setup files. |

---

## 2. Base Copilot Setup & Repo (`d:\Workspace\copilot`)

### 2.1 Tuned `settings.json` (`1.0.129+`)

Replaces blanket `high`-effort burn with tiered effort and enables `1.0.123–1.0.129` optimizations:

* **Top-level:** `"memory": false` (single-brain isolation via `orca-memory` MCP), `"model": "magpie/workbuddy-ai/hy4.1-flash"`, `"effortLevel": "medium"`, `"reasoningSummary": "concise"`, `"programmaticToolCalling": true`, `"toolSearch": false` (keep `false` while only the 4-tool `orca-memory` MCP is mounted), `"dynamicRetrieval": { "skills": true }`, `"voice": { "enabled": true, "selectedModel": "nemotron-3.5-asr-streaming-0.6b-generic-cpu:3", "language": "en" }`.
* **Subagent orthogonal routing:**
  * `explore` / `task` → `hy4.1-flash` (`low` effort)
  * `general-purpose` / `research` → `deepseek-v4.1-flash` (`medium` effort)
  * `code-review` / `security-review` → `minimax-m4` (`high` effort; `long_context` on security review)
* **Orthogonal skills disabled globally:** `world-harness`, `frontend-slides`, and `ui-ux-pro-max` are listed in `disabledSkills` (relocate project-specific copies into repo-local `.github/skills/`, since Copilot `1.0.129` discovers `.github/skills/`, `.agents/skills/`, `.claude/skills/`, and personal `~/.copilot/skills/`).

### 2.2 Key Files & Tooling

* **`copilot-instructions.md`** — Compact v7 forced-focus rules (universal defaults loaded once natively by Copilot CLI; points to `orca-memory` MCP first and `~/.orca-slim/memory/`).
* **`hooks/`** — Runtime Layer-0 guardrails (`guardrails.json`, `copilot_hook_guard.py`, modular `guard_rules/`).
* **`platform/1.0.129/`** — Refreshed Copilot CLI `1.0.129` contract snapshot (alongside `1.0.121/`).
* **`tools/validate_setup.py`** — Enforces same-repo integrity as hard errors (skill existence, valid JSON, budgets, links, line endings, secret/data hygiene, unit tests) and runs cross-repo parity checks gracefully when `ORCA_SLIM_DIR` is detected.
* **`tools/deploy.py`** — Merge-safe, dependency-ordered (`skills → hooks → instructions`) deployer with `--dry-run`, `setup-manifest.json` conflict detection, backups, and live PowerShell `PreToolUse` canary + automatic rollback. Machine-owned `hooks/orca.json` is never overwritten (disabled as `orca.json.disabled`).

### 2.3 Layer-0 Guardrails & Fast Execution

* **Mutating-tool `matcher`:** Both `PreToolUse` and `PostToolUse` scope execution to mutating tools (`Bash|Edit|Write|NotebookEdit|powershell|bash|shell|edit|create|apply_patch|edit_file|write_file`); read-only calls skip spawning Python (0 ms overhead).
* **`SessionStart`/`Stop` 0ms Fast-Exit for Stateless JSON Roles:** `guardrails.json` and `copilot_hook_guard.py` short-circuit immediately with `{}` when `ORCA_BOT_ROLE` is `critic`, `clerk`, or `first_mate`, eliminating Python startup latency and injected prose on stateless JSON-only calls.
* **`PostToolUse` Bot Short-Circuit:** Headless Orca workers (`ORCA_BOT_ROLE` set) skip `PostToolUse` overhead while interactive CLI sessions keep full `Stop` verification gates (`npm/pnpm/yarn --prefix ... build|test|lint`, `cargo build|check|test|clippy`, `dotnet build|test`, `pytest`, `visual-check.mjs`).
* **Platform-Boundary Attribution & Named Pipe Capability Token:** `orca-daemon` consumes `ORCA_UI_CAPABILITY_TOKEN` once on boot (removing it immediately from process env so ACP workers, PTYs, and heuristic scripts never inherit it; generating a 256-bit in-memory token if unset). Protected mutating/approval RPCs (`v2.cards.action`, `outbox.decide`/`outbox.approve`, `memory.{approve_soul_rule,promote_env,promote_to_repo,graduate}`, `v2.heuristics.{approve,deprecate,recompile}`, `daemon.shutdown`, and human/global/`trusted_kernel` `knowledge.promote`) require constant-time validation of `cap_token` — spoofed approval strings inside untrusted Jira/MR text or sandboxed scripts never execute. Electron probes `system.verify_cap` on startup and cleanly replaces any orphaned daemon holding a stale token.

| Rule | Default Mode | Behavior |
| :--- | :--- | :--- |
| `push` | `deny` | Allows normal feature branches; blocks protected branches, `--force`/`--force-with-lease`, `--delete`, `--no-verify`, and detached/unknown targets. |
| `force_push`, `ref_delete`, `bulk_delete`, `mr_write`, `pipeline`, `secret_read`, `live_setup` | `ask` | Requires approval (auto-denied / escalated to Flow Card in bot mode unless a single-use TOCTOU `ORCA_APPROVAL_FILE` token is present). |

---

## 3. How Copilot and Orca Slim Work Together (5 Integration Bridges)

### Bridge 1 — Headless Workers, `@bot` Personas & Intake (`v2.helm.dispatch`)

Dispatching from **Helm Command** (`v2.helm.dispatch`; legacy `v2.first_mate.dispatch` and `3-Way Tournament` removed) spawns a real `copilot --acp` session via `orca-acp` with:

* **`PermissionMode::FullAccess`** (no interactive stalls; Layer-0 guardrails in `guardrails.json` stay active).
* **Tier-mapped effort:** `Easy → low`, `Medium → medium`, `Difficult → high`.
* **Native `@bot` routing in Helm:** `@ea`, `@lead`, and `@worker` load persona blocks directly from `bots/{id}/SOUL.md` (`@ea` enforces `read_only = true` and skips worktree creation).
* **Profile-scoped `--available-tools` & Non-Serializing Concurrency:** Parallel dispatches (`N > 1`) and read-only tasks (`@ea` / `/ask`) always run on isolated pooled ACP sessions instead of serializing on the single `FullAccess` project main-session lock. Read-only workers enforce `PermissionMode::Ask` and **`copilot_strict_readonly_tools()`** (`view`, `grep`, `glob` — explicitly excluding `web_fetch`, shell, and write/edit tools). Stateless `first_mate` turns run with hard zero-tool isolation (`--no-custom-instructions`, `--disable-builtin-mcps`, `--disable-mcp-server orca-memory`, `--trust-folder`, `--excluded-tools`, `--deny-tool`, `COPILOT_PLUGIN_DIR_ONLY=true`, `ORCA_BOT_ROLE=clerk`).
* **Structured intake prefixes:**
  * **`/jira KEY ...`** — Tags ticket payload as `UntrustedExternal` and auto-pins `issue-triage` + `sre-diagnostics`.
  * **`/all ...`** — Triggers cross-project worktree audit (`v2.ops.worktree_audit`).
  * **`/ask ...`** — Forces Read-Only mode, skips worktree creation, emits a **`briefing`** Flow Card.

| Environment Variable | Set By | Effect in `copilot_hook_guard.py` / `guardrails.json` |
| :--- | :--- | :--- |
| `ORCA_BOT_ROLE` | `orca-daemon` (`worker`, `lead`, `ea`, `critic`, `clerk`) | Activates bot rules (`ask` → card escalation) and short-circuits `PostToolUse` / interactive ledger hooks. |
| `ORCA_AGENT_SESSION_ID` | `orca-daemon` | Isolates hook state per session (`~/.copilot/state/tool-state-<sid>.json`). |
| `ORCA_DAEMON_MANAGED` | `orca-daemon` (`1`) | Emits `[ORCA_SUSPEND_FOR_CARD] <action_json> \| <reason>` so `orca-acp` immediately suspends the turn instead of hanging or burning retry turns. |
| `ORCA_RUN_ID`, `ORCA_WORKSTREAM_ID`, `ORCA_CAMPAIGN_ID` | `orca-daemon` | Attaches run provenance to hook diagnostics/state. |
| `ORCA_APPROVAL_FILE` | `orca-daemon` | Single-use TOCTOU approval token consumed atomically after human UI/CLI sign-off. |

### Bridge 2 — Isolated Git Worktrees & 6-Template Flow Deck

1. **Provisioning (`dispatch.rs`):** Git repos isolate every write task inside `<repo-parent>/.orca-task-worktrees/<proj-slug>-<hash8>/<run_id>` on branch `helm/<run_id>` from `base_sha`, auto-junctioning `node_modules`. Non-git **Folder Workspaces** run directly (`isolated_worktree: false`).
2. **Low-Token Hybrid Synthesis (`card_synthesis.rs`, `flow_hydration.rs`):**
   * ~85% deterministic Rust host hydration (0 LLM tokens: `git diff --stat`, 6-line `anchor` snippets, test/lint exits, benchmark JSON math, `visual-check.mjs` PNGs, 7-axis Risk Radar) + ~15% word-capped `WorkerCardCapsule` across 6 templates (**`merge_lite`**, **`decision_fork`**, **`benchmark_perf`**, **`visual_ui`**, **`outbox_action`**, **`briefing`**) plus **`watchdog`**.
   * Harmony's `StreamableCardParser` parses `<orca-card>` capsules with a lenient prose-rescue fallback (`hy4.1-flash`, `max_tokens: 180`).
3. **Actions, Verification & Outbox:**
   * **`Approve & Merge`:** Fail-closed pre-merge checks + `git merge --no-ff` + junction-safe cleanup (`commit_sha` recorded). Supports `Revert Merge` and `Reopen`.
   * **`Re-Verify` (`v2.cards.verify`)** runs an orthogonal model check against the card and user intent; **`Reclassify` (`v2.cards.reclassify`)** switches template kinds when needed.
   * **`outbox_action`** executes real approved `deploy_promote`, `jira_reply`, `gitlab_mr`, and `worktree_prune` targets with human-editable verbatim payloads (`edited_by_human: true`).

### Bridge 3 — Dynamic Model Discovery & Per-Tier Routing

* **Live catalog (`v2.models.catalog`):** Discovers Copilot's live model list, infers family + semver tuple, and auto-upgrades pinned selectors when `auto_upgrade_latest = true`.
* **Daemon config (`d:\Workspace\orca-slim\orca-daemon.toml`):** Defaults `easy = "auto:easy"`, `medium = "deepseek:latest"`, `difficult = "deepseek:latest"`, `medium_reviewer = "minimax:latest"`, `difficult_reviewer = "minimax:latest"` (aligned with `copilot/settings.json`).
* **UI Controls:** `Easy | Med | Hard` tier switch is **permanently visible** inside the Helm composer bar; **Settings → Model Routing** (`v2.routing.get` / `v2.routing.save`) hot-reloads TOML routing and supports **`Swap Exec ↔ Review`**.

### Bridge 4 — Shared Brain, Skills & `workspaceIndependent` `orca-memory` MCP

* **`~/.copilot/mcp-config.json`:** Registers `orca-memory` with **`"workspaceIndependent": true`** (`1.0.122+`), keeping a single warm `orca-cli.exe` instance across all linked worktrees:

  ```json
  {
    "mcpServers": {
      "orca-memory": {
        "type": "stdio",
        "command": "d:\\Workspace\\orca-slim\\target\\release\\orca-cli.exe",
        "args": ["--endpoint", "\\\\.\\pipe\\orca-slim-daemon", "mcp-memory"],
        "tools": ["*"],
        "workspaceIndependent": true
      }
    }
  }
  ```

* **Single Brain Sync (`copilot_brain.rs`):** Approved Soul rules (capped at 12, filtered by the 3-question placement gate) sync into `<!-- orca-soul:start --> ... <!-- orca-soul:end -->` in `~/.copilot/copilot-instructions.md`. Approved skills activate to `~/.copilot/skills/<id>/SKILL.md` and appear in **Settings → Skills & Bots**.

### Bridge 5 — Dual-Mode Chat ↔ CLI, Main Loop & Follow-Up Recovery

* Native `_session/steering` (`session.steer`) nudges active Copilot `1.0.125+` turns without canceling.
* Per-project **Main Loop** (`session.get_or_start_project_main`) keeps ongoing work organized with shared project context.
* Clickable **Running** pills in Helm and **`Live Chat`** in Flow Deck jump straight into the exact bound session/worktree in **Focus Workbench**.
* **Settings & All Copilot Sessions** supports tucking closed sessions, **Hide** (`session.set_hidden`), and **Real Delete** (`session.delete`, deleting the session folder from disk).
* See [DUAL-MODE-COPILOT.md](DUAL-MODE-COPILOT.md) for OS lock protection, `auto_drop_analysis`, and `spawn_card_followup_turn` recovery.

---

## 4. End-to-End Setup & Verification Checklist

```powershell
# 1. Validate and deploy base Copilot setup into ~/.copilot/
python d:\Workspace\copilot\tools\validate_setup.py
python d:\Workspace\copilot\tools\deploy.py
python d:\Workspace\copilot\tools\deploy.py --apply

# 2. Build Orca Slim release binaries + portable Windows .exe
powershell -NoProfile -ExecutionPolicy Bypass -File d:\Workspace\orca-slim\scripts\build.ps1

# 3. Sync workspaceIndependent `orca-memory` MCP into ~/.copilot/mcp-config.json (fresh machine)
d:\Workspace\orca-slim\target\release\orca-cli.exe memory sync-copilot-mcp

# 4. Run verification suite
cargo test --manifest-path d:\Workspace\orca-slim\Cargo.toml -p orca-daemon --bin orca-daemon
npm --prefix d:\Workspace\orca-slim\desktop run build
node --test d:\Workspace\orca-slim\desktop\test\*.test.mjs
node d:\Workspace\orca-slim\scripts\guardrails.mjs --diff
$env:ORCA_BACKGROUND_LAUNCH='1'; node d:\Workspace\orca-slim\scripts\visual-check.mjs
d:\Workspace\orca-slim\target\release\orca-cli.exe chaos-drill
```

### Quick Troubleshooting

* **Slow read-only or bot tool turns:** Verify `~/.copilot/hooks/guardrails.json` has the mutating-tool `matcher`, `PostToolUse` short-circuits when `ORCA_BOT_ROLE` is set, and legacy `~/.copilot/hooks/orca.json` remains `orca.json.disabled`.
* **`orca-memory` MCP fails to connect:** Confirm `~/.copilot/mcp-config.json` points to `d:\Workspace\orca-slim\target\release\orca-cli.exe` with `"workspaceIndependent": true` and `orca-daemon` is listening on `\\.\pipe\orca-slim-daemon`.
* **Rebuilding Flow Deck projection from JSONL:** Run `orca-daemon --rebuild-db` (rebuilds `v2_runs`, `v2_notes`, and `v2_cards` in-place inside `orca-core.db` from `events.jsonl` without touching sessions/projects).
* **Merge blocked with overlap conflict:** Commit or stash overlapping main-checkout edits, then retry merge in Flow Deck (the isolated `helm/<run_id>` worktree stays intact).
