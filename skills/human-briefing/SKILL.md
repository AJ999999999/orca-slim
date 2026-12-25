---
name: human-briefing
description: Present high-bandwidth, CSP-safe interactive decision matrices and causal diff stories to the human CEO via orca_present_artifact instead of walls of prose
traits: [briefing, decision, review, communication, ux, architecture]
bot_roles: [lead, worker, ea]
path_globs: ["**"]
applies_when: Asking the CEO to choose between 2-4 architectural approaches or reviewing multi-file code changes (>= 2 files or non-obvious logic)
failure_boundary: Never author raw HTML, CSS, or diff text; always provide concrete counter_argument (>= 24 chars) and rollback_cost on every decision_matrix option; never omit edited files from diff_story chapters
status: active
---

# Skill: `human-briefing`

Humans read prose at 1× while bots write at 100×. Use `orca_present_artifact` to compress 15-minute reviews into 15-second decisions.

## When to Call `orca_present_artifact`
1. **Architectural forks, risk trade-offs, or ambiguous choices (`kind: "decision_matrix"`):**
   - Provide `2..=4` options and up to `6` comparison criteria.
   - **Mandatory anti-gaming rule:** EVERY option (especially `recommended: true`) MUST include a concrete `counter_argument` (`>= 24` chars, never filler like `"none"` or `"n/a"`) and an explicit `rollback_cost`.
2. **Multi-file code reviews (`kind: "diff_story"`):**
   - Order the diff into `1..=7` causal chapters (*1. Root Cause → 2. Mechanism → 3. Contract/Guard → 4. Regression Proof*).
   - Pass ONLY `{ file, start_line, end_line }` slices — the daemon extracts real lines from `git diff` and automatically appends an `"Uncovered Changes"` warning chapter for any edited lines you omit.
3. **Specialized packs:** Use `ui` (before/after screenshots), `api` (OpenAPI/SQL/EXPLAIN), or `etl` (schema/idempotency/lineage) when those domains apply.

## Chat Output Hygiene
- Keep accompanying chat prose to **<= 3 lines**: TL;DR, exact ask (`Approve` / `Pick 1 of N`), and link to the rendered artifact card.
- Never paste raw HTML or full diffs into chat when an artifact is attached.
