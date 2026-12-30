# Orca Slim: v1 (`main`) vs. v2 (`orca-slim-v2`)

> **Comparison Baseline:**
> - **v1:** `main` @ `d4dcc5e` (*"chore: ignore desktop/release and video build artifacts"*)
> - **v2:** `orca-slim-v2` @ `3fbe2b2` (**40 commits** ahead of `main`, shipping v2.2 + Minimalist Win11 Mica Liquid Glass)

This guide compares **philosophy, design, functionality, implementation, and exact code diff** between Orca Slim v1 and v2, including an honest accounting of what was rebuilt vs. retained from v1.

---

## 1. Philosophy Shift

| Dimension | v1 (`main`) | v2 (`orca-slim-v2`) |
| :--- | :--- | :--- |
| **Core Mental Model** | **IDE & Multi-Bot Control Room:** Expose every subsystem as its own top-level workspace (`Build`, `Triage`, `Fleet`, `Memory`, `War Room`, `Review`, `Bot Scorecard`). | **Minimalist, Decision-First Orchestration:** *"UI serves you, reduce cognitive fatigue, get into flow faster."* Hide chrome when idle; pull you in only when a human call is genuinely needed. |
| **Primary Interaction** | Monitor raw Copilot chat/terminal streams, switch projects manually, triage raw review packs, and address bots inside a separate War Room sidebar. | Type once in **Helm Command** (`/project`, `@ea`/`@lead`/`@worker`, `Easy \| Med \| Hard`); let isolated `helm/*` workers execute; review compressed **Flow Cards** in ~10 seconds; drop into **Focus Workbench** only when hands-on steering is needed. |
| **Information Compression** | Full logs, diffs, review-pack HTML iframes, and multi-button panels compete for attention simultaneously. | **No walls of text, no raw logs on-card:** ~85% deterministic Rust host hydration (0 LLM tokens) + ~15% word-capped `WorkerCardCapsule`. Raw agent logs live strictly off-card. |
| **Memory & Governance** | Frequent manual `Pin` / `Keep` prompts in Chat and split-brain ledger references. | **Silence 95% of interrupts:** `STATE.md`, quote-gated `fail_fix` (45-day TTL), and daily GC run silently. Surface only binary **`Approve to Soul`** / **`Graduate to Rule`** interrupts, plus intentional **Weekly Review** 4-tier promotion. |
| **Visual Discipline** | Standard Win32 frame + dense Fluent 2 chrome + hidden 3rd `Sanguo` theme. | **Minimalist Duoasa Liquid Glass:** Subtract redundant chrome (`90px → 38px`), calm atmospheric wash, single-layer translucent panes (`nestedGlass === 0`), and **one** unmistakable Primary CTA per view. |

---

## 2. Design & Visual System Diff

| Area | v1 (`main`) | v2 (`orca-slim-v2`) |
| :--- | :--- | :--- |
| **Design System** | Fluent 2 + Apple HIG + hidden 3rd `Sanguo` war-campaign theme (`SanguoArt.tsx`). | **Minimalist Duoasa Liquid Glass** ([DESIGN.md](../DESIGN.md)) adapted from [`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec). `.dark` and `.light` only — **`Sanguo` removed**. |
| **Window Chrome** | Opaque Win32 titlebar + `File / Edit / View / Window` menu bar (`52px`) + `38px` topbar (**`90px` total**). | **Frameless Windows 11 `mica` shell** (`titleBarStyle: 'hidden'`, theme-synced `titleBarOverlay` height `38px`, `138px` right caption reserve, `autoHideMenuBar: true`; macOS `hiddenInset` + `vibrancy: 'under-window'`). |
| **Surfaces & Optics** | Flat opaque surfaces (`0.88` dark / `0.90` light in early v2, flat cards in v1), nested borders, competing bordered buttons. | Calm whisper top wash (no SVG displacement warping or chromatic rainbow rims), breathable single-layer panes (`--lg-inset-matte`: `rgba(12,16,26,0.66)` dark / `rgba(255,255,255,0.72)` light), Duoasa `rgba(0,0,0,0.24)` inset cards, `0.5px` HiDPI hairlines, strict **`nestedGlass === 0`**. |
| **CTA Hierarchy** | Multiple equally weighted solid/bordered buttons per row. | **1-Primary-CTA hierarchy:** Duoasa frosted-white (`#0f0f0f` ink) in `.dark`, deep sapphire (`#2563eb → #1d4ed8`, `#ffffff` ink) in `.light`, `10px` group spacing, quiet ghost secondary actions (`Put Aside`, `Live Chat`, subtle coral `Discard`). |
| **Navigation & History** | `44px` left `ActivityRail` + 7 top-level views (`Build`, `Triage`, `Fleet`, `Memory`, `War Room`, `Review`, `Bot Scorecard`). | **3-stage horizontal spatial track** (**`Helm`** ↔ **`Flow Deck`** ↔ **`Workbench`**) + `Ctrl+Tab` scrolling `StageSwitcherRibbon` + adaptive AGY-style **`HistoryTickRail`** (`1` anchor + `16`/bucket + last `15` dots) + **2 lazy overlays** (`Campaign Live DAG` drawer — contextual topbar pill hidden when idle; `Settings & All Copilot Sessions` split modal). |
| **Mobile & Verification** | Fewer layout snapshots and looser shell checks. | Docked safe-area mobile bottom nav (`Helm \| Flow \| Focus \| Sessions`) at `≤ 639px`; `scripts/visual-check.mjs` enforces **26/26 scenarios** across `1440×900`, `1024×768`, and `390×844` (dark & light), 0 raw token violations, `docOverflow: 0`, `nestedGlass: 0`, and `clippedRight: []`. |

---

## 3. Functional Capabilities Diff

| Domain | v1 (`main`) | v2 (`orca-slim-v2`) |
| :--- | :--- | :--- |
| **Command & Routing** | Manual project dropdown switching; `@bot` only worked inside the separate War Room right-pane chat. | Auto-focused **Helm Command** (`v2.helm.dispatch`) with `/project` slash & natural-language routing, native **`@ea` / `@lead` / `@worker`** (`@ea` enforces read-only), permanently visible **`@bot`** & **`Easy \| Med \| Hard`** tier switch + quiet **`Options`** popover (`Direct \| Campaign`, `Read-Only (/ask)`, `Pin Skills (max 2)`, `Model Routing`), **`/jira KEY`** (`UntrustedExternal`), **`/all`** cross-project worktree audit (`v2.ops.worktree_audit`), and paste/drag-drop/paperclip attachments (images ≤ 8 MB, text/code ≤ 64 KB). |
| **Decision & Review UX** | Sandboxed `review.html` iframes (`ReviewPackFrame`), `DecisionInboxPanel`, `ActionOutboxPanel`, `ReviewQueuePanel`. | **Flow Deck** with 6 polymorphic low-token templates (**`merge_lite`**, **`decision_fork`** w/ `Confirm #N & Resume`, **`benchmark_perf`**, **`visual_ui`** 0 vision tokens, **`outbox_action`** real editable execution, **`briefing`**) + **`watchdog`**, `Card \| Full Report` toggle, orthogonal **`Re-Verify` (`v2.cards.verify`)**, **`Reclassify` (`v2.cards.reclassify`)**, **7-axis Risk Radar**, **Visual Proof** lightbox, and expandable proof rows. |
| **Worktrees & Merge** | Worktree management centered on manual Build workflows and bot tasks. | Every Helm write task on a Git repo runs in an isolated linked worktree (`helm/<run_id>`, `node_modules` auto-junctioned). **Approve & Merge** performs fail-closed pre-merge checks + `git merge --no-ff` + junction-safe cleanup (`commit_sha` recorded); conflicts preserve the worktree; **Discard** deletes cleanly; resolved cards support **Revert Merge** and **Reopen**. |
| **Copilot Runtime (`1.0.129+`)** | Targeted `1.0.121` with blanket `high` effort, cancel-and-restart steering, per-worktree MCP spawns, and no session deletion UI. | Tuned tiered effort (`hy4.1-flash` / `deepseek-v4.1-flash` / `minimax-m4`), native **`_session/steering`** (`session.steer`), **`workspaceIndependent: true`** `orca-memory` MCP, `PostToolUse` bot short-circuit, per-project **Main Loop** (`session.get_or_start_project_main`), session **Hide** (`session.set_hidden`) & **Real Delete** (`session.delete`), and clickable **Running** status pills jumping straight into Focus Workbench. |
| **Experience Compiler & Security** | Frequent `ExperiencePulseBar` prompts (`Pin` / `Keep`) and dual-path ledger references. | Harmony `auto_drop_analysis`, **3-question Soul placement gate** (repo-confined signals blocked from global Soul in `consolidator.rs`), silenced pulse (`Approve to Soul` & `Graduate to Rule` only), **Weekly Review** 4-tier memory promotion (`STATE.md` → repo `AGENTS.md` → `SKILL.md` → Soul/Rule via `memory.weekly_digest` & `memory.promote_to_repo`), and direct-human Named Pipe attribution verified by **`orca-cli chaos-drill`**. |
| **Settings & Multi-Bot Org** | Separate `Fleet`, `Bots`, `Memory`, `Triage` workspaces + `BotScorecardPanel` + `War Room`. | Unified **4-tab Settings & All Copilot Sessions** split modal (`Project Config`, `Hooks & Guardrails`, `Model Routing` w/ `Swap Exec ↔ Review`, `Skills & Bots` w/ `SchedulesTab` bridging runs into Flow Deck) beside searchable session catalog. |

---

## 4. Implementation, Storage & Protocol Diff

```mermaid
flowchart LR
  subgraph V1["v1 (main @ d4dcc5e)"]
    V1_UI["7 Workspaces + 44px ActivityRail + War Room + Sanguo"]
    V1_ACP["orca-acp (incl. RewindCheckpointService)"]
    V1_DB[("orca-core.db + orca-index.db")]
  end

  subgraph V2["v2.2 (orca-slim-v2 @ 3fbe2b2)"]
    V2_UI["3-Stage Frameless Win11 Mica (Helm · Flow Deck · Workbench) + 2 Lazy Overlays"]
    V2_PROTO["orca-protocol Harmony Layer (OrcaEnvelope + StreamableCardParser)"]
    V2_ACP["orca-acp (_session/steering + WarmAcpPool + retained agy acp)"]
    V2_DB[("2-DB Split: orca-core.db (+ v2_runs/v2_notes/v2_cards) + orca-index.db")]
  end

  V1_UI -. "replaced & pruned (27 files deleted)" .-> V2_UI
  V1_ACP -. "rewind.rs removed; steering added" .-> V2_ACP
  V1_DB -. "events.jsonl projected in-place" .-> V2_DB
  V2_PROTO --> V2_UI
  V2_PROTO --> V2_ACP
```

* **Storage (2-DB WAL SQLite Split):** Instead of keeping a 3rd `orca.db` file, v2 stores event-sourced **`v2_runs`**, **`v2_notes`**, and **`v2_cards`** inside **`orca-core.db`** (projected from append-only `events.jsonl`; rebuilt in-place via `orca-daemon --rebuild-db`), paired with rebuildable **`orca-index.db`** (Vault FTS5 + signals).
* **Harmony-Inspired Protocol Layer (`orca-protocol`):** Added `envelope.rs` and `flow_card.rs`:
  * `OrcaEnvelope` (`OrcaRole`, `OrcaChannel::{Analysis, Commentary, Final}`, `OrcaRecipient`, `droppable_after_final`) enforces `auto_drop_analysis` and structural `UntrustedExternal` isolation.
  * Canonical **`StreamableCardParser`** (lenient prose-rescue fallback to `hy4.1-flash`, `max_tokens: 180`) backed by cross-language parity tests (`desktop/test/harmony-codec-parity.test.mjs`).
  * Compact TypeScript-namespace contract rendering inside `PromptIR` (~40–60% fewer prefix tokens than verbose JSON Schema).
* **Retained v1 Moats (by design):** `WarmAcpPool`, Windows `share_mode(0)` dual-mode CLI lock arbitration, `orca-pty` LZ4 scrollback, **`agy acp` + `AgyBrainObserver`** (Decision #3), live model auto-discovery & routing (Decision #1), and Bot Studio / Skills Manager inside Settings (Decision #2).

---

## 5. Empirical Code Diff (`main..orca-slim-v2`) & Honest Accounting

Measured directly from `git diff --numstat d4dcc5e..3fbe2b2` (**40 commits**, **52 added**, **27 deleted**, **70 modified**):

| Area | Files Changed | Lines Added | Lines Deleted | Notable Changes |
| :--- | ---: | ---: | ---: | :--- |
| **`crates/orca-daemon`** | `24` | `+15,245` | `-121` | Added `card_synthesis.rs`, `flow_hydration.rs`, `store.rs`, `run.rs`, `v2_rpc.rs`, `project_main_loop.rs`, `gate.rs`, `clerk.rs` |
| **`crates/orca-protocol`** | `4` | `+1,223` | `0` | Added Harmony `envelope.rs` and `flow_card.rs` codec |
| **`crates/orca-acp`** | `5` | `+520` | `-229` | Deleted `rewind.rs`; added native `_session/steering` & `1.0.129` capability gating |
| **`crates/orca-storage`** | `2` | `+430` | `-14` | Schema extensions for v2/Main Loop/memory promotion |
| **`crates/orca-pty`** | `2` | `+93` | `-1` | Terminal runtime refinements |
| **`crates/orca-context`** | `2` | `+70` | `-3` | PromptIR TS-namespace rendering & unified skill/model glue |
| **`crates/orca-cli`** | `2` | `+61` | `-9` | `chaos-drill` & `mcp-memory` hardening |
| **`desktop/src`** | `73` | `+19,198` | `-9,567` | Full UI rebuild: Helm, Flow Deck, Weekly Review, `HistoryTickRail`, `StageSwitcherRibbon`, Minimalist Duoasa Liquid Glass; 26 legacy files deleted |
| **`desktop/electron`** | `2` | `+68` | `-6` | Frameless Win11 Mica, `titleBarOverlay`, `orca:setThemeChrome`, macOS vibrancy |
| **`desktop/test`** | `5` | `+360` | `-187` | Added `harmony-codec-parity`, `history-tick-rail`, `project-router`; removed `review_pack_security` |
| **`scripts`** | `3` | `+329` | `-48` | Expanded `visual-check.mjs` (26 scenarios, `nestedGlass === 0`), `guardrails.mjs`, `build.ps1` |
| **`docs` + `bots`/`skills`** | `17` | `+1,090` | `-314` | Synced v2.2 docs + `frontend-design-system` skill |

> **Note on scratch artifact:** `desktop/.tmp-verify/` (`4` files, `91,927` generated lines from `run-d8666d1d` when Layer-0 `bulk_delete` blocked cleanup) was excluded from real source LOC above, subsequently removed from `HEAD`, and added to `.gitignore` (`**/.tmp-verify/`).

### Deleted in v2 (`27` Files)
* **Backend (`1`):** `crates/orca-acp/src/rewind.rs` (`RewindCheckpointService`).
* **Frontend Workspaces & Chrome (`11`):** `ActivityRail.tsx`, `FleetWorkspace.tsx`, `MemoryWorkspace.tsx`, `TriageWorkspace.tsx`, `ActionOutboxPanel.tsx`, `MemoryWorkbenchPanel.tsx`, `ReviewQueuePanel.tsx`, `VaultInsightsPanel.tsx`, `SanguoArt.tsx`, `sanguoAssets.ts`, `review.css`.
* **Legacy Bot / Review / ACP UI (`10`):** `BotHomeChatPanel.tsx`, `BotScorecardPanel.tsx`, `BotStatusStrip.tsx`, `BuildWorkerStrip.tsx`, `DecisionInboxPanel.tsx`, `ReviewPackFrame.tsx`, `reviewPackSecurity.ts`, `ContextMeterBar.tsx`, `RewindTimeline.tsx`, `ToolCallCard.tsx`.
* **Legacy Stores & Tests (`5`):** `botChatStore.ts`, `botScorecardStore.ts`, `reviewInboxStore.ts`, `vaultStore.ts`, `desktop/test/review_pack_security.test.mjs`.

### Honest Greenfield vs. Evolutionary Assessment
Although early planning framed v2 as a greenfield architecture, **in practice v2 is a frontend rebuild + additive v2 orchestration layer built on top of the proven v1 Rust daemon**:
* **Truly rebuilt:** The entire desktop shell, navigation model, design system, card synthesis/hydration pipeline, and Harmony protocol codec.
* **Intentionally kept (moats):** Dual-mode Copilot sync (`native_sync.rs`), `WarmAcpPool`, `orca-pty`, Experience Compiler (`trajectory_harvester.rs`, `consolidator.rs`, `memory_lifecycle.rs`), `agy acp`, model auto-upgrade, and Bot Studio/Skills UI.
* **Remaining v1 backend modules (optional future Wave B cleanup):** `dispatch_work.rs` (`8,461L`), `work_executor.rs` (`5,528L`), `work_engine.rs` (`1,044L`), `dream_court.rs` (`872L`), `scheduler_loop.rs` (`674L`), `solver.rs` (`590L`), `autonomy.rs` (`359L`), and `stc.rs` (`250L`) still exist in `crates/orca-daemon/src/` to support scheduled bots, outbox execution, and eval toolchains.
