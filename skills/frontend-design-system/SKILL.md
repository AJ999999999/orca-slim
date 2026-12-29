---
name: frontend-design-system
description: Orca Slim Duoasa Liquid Glass design system rules, CSS token enforcement, and mandatory headless screenshot visual verification workflow
traits: [web, desktop, ui, frontend, css, react, design-system, responsive]
bot_roles: [worker, lead, code-builder]
path_globs: ["desktop/src/**", "desktop/index.html", "DESIGN.md"]
applies_when: Creating or modifying any frontend page, component, layout, or stylesheet in desktop/src
failure_boundary: Never introduce hardcoded px font-size/border-radius/spacing values outside tokens.css, never stack glass-on-glass on reading surfaces, never add [data-theme] or retired .sanguo rules, and never complete UI edits without rendered desktop + mobile screenshot verification
status: active
---

# Skill: `frontend-design-system`

> Mandatory design-system compliance and visual self-check loop for all `orca-slim` frontend work.

## 1. Mandatory Pre-Read (Before Any Frontend Edit)
1. Read [`DESIGN.md`](../../DESIGN.md) at the repository root (amended to [`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec)).
2. Read [`desktop/src/styles/tokens.css`](../../desktop/src/styles/tokens.css) to confirm exact active variable names before adding styles. (During pre-Phase-4 work, keep existing token names intact until Phase 4 swaps `tokens.css` and `scripts/visual-check.mjs` together.)

## 2. Hard Design-Token & Optical Rules
- **Primary System:** Duoasa Liquid Glass Design Spec (High-Density Electron Adaptation) — concentric continuous radii ($R_{\text{inner}} = \max(0, R_{\text{outer}} - \text{inset})$: `8/10/12/14/16/22/24/9999px`; `0px` when `data-window-maximized="true"`), 4-tier control heights (`20/28/36/44px`), spacing (`4/8/10/12/16/20/24/32px` + `10px` glass group spacing).
- **Theme Classes:** Use `.dark` and `.light` on `<html>` only (NEVER `:root[data-theme="..."]`). The hidden `Sanguo` theme is retired (removed in Phase 4).
- **Optical Glass Boundary (Section 4.2.5):** Refractive glass (`backdrop-filter` + specular top rim) is permitted **only** on outer window chrome, top navigation switcher, grouped interactive capsules, micro-badges, and floating Layer-2 overlays (cap `<= 2` composited `backdrop-filter` layers). Reading, Queue, Decision Card, Forensic, Chat, Diff, and Terminal surfaces MUST use single-layer matte insets with **zero glass-on-glass**.
- **Hairlines & DPI:** Default borders to `1px`; gate `0.5px` hairlines inside `@media (min-resolution: 1.5dppx)`.
- **Tabular Numerals:** Apply `font-variant-numeric: tabular-nums` to all deltas, timings, percentages, credit counters, and diff line numbers.
- **Accessibility Fallbacks:** Preserve `prefers-reduced-transparency: reduce` (solid matte fill) and `prefers-reduced-motion: reduce` (no scale/transitions).
- **No Raw Magic Numbers:** Only reference `tokens.css` custom properties in CSS and inline dynamic styles.

## 3. Mandatory Render, Screenshot & Visual Audit Loop
After finishing code edits, **always** execute this closed loop before reporting done:

1. **Build & Typecheck:**
   ```bash
   npm --prefix desktop run build
   ```
2. **Run Automated Token + Rendered Screenshot Audit (hidden headless browser, never steals focus):**
   ```bash
   node scripts/visual-check.mjs
   ```
   This verifies:
   - Static CSS token compliance across `desktop/src/styles*.css` (0 hardcoded font-size/border-radius/spacing values).
   - Live rendered app at **Desktop (`1440x900` dark & light)**, **Compact Desktop (`1024x768`)**, and **Mobile (`390x844` dark & light)**.
   - Zero console/page errors, zero horizontal overflow (`scrollWidth <= innerWidth`), non-zero shell/panel geometry, mobile bottom navigation adaptation (`<= 639px`).
3. **Inspect Every Captured Screenshot Visually:**
   - Open the generated PNGs in `artifacts/visual-check/` (or `--out`).
   - Check 4 dimensions explicitly:
     1. **Alignment:** Shared leading axis, uniform row heights, icon+label vertical centering.
     2. **Whitespace & Optics:** Proximity law (`padding >= gap`), crisp specular control rims, zero glass-on-glass blur on reading panes.
     3. **Visual Hierarchy:** Clear separation between micro-aurora chrome, matte insets, primary titles, body, and muted metadata.
     4. **Mobile Adaptation (`390x844`):** Single-pane flow, bottom safe-area nav, `44px` touch targets, zero horizontal overflow.
4. **Auto-Fix & Re-Verify:**
   - Fix any visual defect, overflow, misalignment, or token violation immediately, rebuild, re-run `node scripts/visual-check.mjs`, and re-inspect updated PNGs until every check passes.
