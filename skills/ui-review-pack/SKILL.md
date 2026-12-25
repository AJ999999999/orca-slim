---
name: ui-review-pack
description: Generate self-contained ui-review.html before/after visual review packs with dual-viewport screenshots, diff heatmap, hotspots, and click-to-pin comments
traits: [web, ui, frontend, review-pack, playwright]
bot_roles: [worker, code-builder]
path_globs: ["desktop/src/**", "web/**", "src/**/*.tsx", "src/**/*.css"]
applies_when: Presenting visual frontend UI changes for CEO review with seeded desktop and mobile screenshots
failure_boundary: Never embed production data or external http/https URLs; require both 1440x900 and 390x844 data:image/* URIs
status: active
---

# Skill: `ui-review-pack`

Generate a 100% self-contained `ui-review.html` artifact for `web` WorkItems using deterministic seeded fixtures.

## Inputs
- `work_item_id`, `app_id`, `title`, `summary`
- Baseline & candidate screenshots as `data:image/*` URIs for both viewports (`1440x900` desktop, `390x844` mobile) captured from deterministic seeded fixtures (never production data).
- Auto-flagged hotspots (`{ id, viewport, x, y, w, h, severity, label }`, normalized `[0..1]`).
- Automated check results (`Playwright`, `axe-core`, pixel diff %) and optional `DecisionGate` options.

## Deterministic Seeded Fixture Steps
1. Start the app against its deterministic seeded fixture (e.g. `fixtures/*-seed.json`) with fixed clock/viewport (`1440x900` and `390x844`) and zero external network calls.
2. Capture baseline (base ref) and candidate (worktree HEAD) PNG/SVG screenshots and encode as `data:image/*` URIs.
3. Compute pixel diff % and bounding-box hotspots `[0..1]`; record console/network error counts.
4. Write the spec JSON and run:
   `node scripts/review-packs/generate_pack.mjs --kind ui --in <spec.json> --out <run_dir>/review.html`

## Outputs
- `<run_dir>/review.html` (`ui-review.html`) with interactive Slider / Side-by-Side / Diff Heatmap modes, viewport switcher, clickable hotspots, box-pin comments, and `orca:review:*` `postMessage` contract.

## Acceptance Criteria
- Both `1440x900` and `390x844` viewports are populated with valid `data:image/*` URIs.
- Zero `http://` or `https://` URLs appear in the generated HTML.
- All dynamic strings are HTML-escaped; `eval_report.json` records 0 console/network errors.

## Self-Checks
- Run `node --test scripts/review-packs/test_packs.mjs` after template changes.
- Verify `<run_dir>/review.html` size < 24 MiB and renders cleanly in both `html.dark` and `html.light`.
