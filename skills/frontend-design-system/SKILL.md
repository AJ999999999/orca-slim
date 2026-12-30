---
name: frontend-design-system
description: Orca Slim Minimalist Duoasa Liquid Glass design system rules, CSS token enforcement, and mandatory headless screenshot visual verification workflow
traits: [web, desktop, ui, frontend, css, react, design-system, responsive]
bot_roles: [worker, lead, code-builder]
path_globs: ["desktop/src/**", "desktop/index.html", "desktop/electron/main.mjs", "DESIGN.md"]
applies_when: Creating or modifying any frontend page, component, layout, or stylesheet in desktop/src
failure_boundary: Never introduce hardcoded px font-size/border-radius/spacing values outside tokens.css, never stack glass-on-glass on reading surfaces, never add [data-theme] or removed .sanguo rules, and never complete UI edits without rendered desktop + mobile screenshot verification
status: active
---

# Skill: `frontend-design-system`

> Mandatory design-system compliance and visual self-check loop for all `orca-slim` frontend work.

## 1. Mandatory Pre-Read (Before Any Frontend Edit)
1. Read [`DESIGN.md`](../../DESIGN.md) at the repository root (Minimalist High-Density adaptation of [`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec)).
2. Read [`desktop/src/styles/tokens.css`](../../desktop/src/styles/tokens.css) to confirm exact active variable names before adding styles.

## 2. Hard Design-Token & Optical Rules
- **Minimalist Duoasa Liquid Glass:** Frameless `38px` integrated topbar (Win11 `titleBarStyle: 'hidden'`, `titleBarOverlay`, `backgroundMaterial: 'mica'`, `138px` right caption reserve; macOS `hiddenInset` + `vibrancy`), calm atmospheric wash (no chromatic rainbow rims or SVG displacement warping), breathable single-layer panes (`--lg-inset-matte`: `rgba(12,16,26,0.66)` dark / `rgba(255,255,255,0.72)` light) + Duoasa `rgba(0,0,0,0.24)` inset cards, and 1-Primary-CTA hierarchy.
- **Concentric Radii & Sizing:** `8 / 10 / 12 / 14 / 16 / 22 / 24 / 9999px` (`0px` when `data-window-maximized="true"`), 4-tier control heights (`20 / 28 / 36 / 44px`), spacing (`4 / 8 / 10 / 12 / 16 / 20 / 24 / 32px` + `10px` glass group spacing).
- **Theme Classes:** Use `.dark` and `.light` on `<html>` only (NEVER `:root[data-theme="..."]`). The legacy `Sanguo` theme has been removed.
- **Optical Glass Boundary (`nestedGlass === 0`):** Refractive glass (`backdrop-filter` + specular top rim) is permitted **only** on topbar switcher capsules, contextual DAG capsule, and floating Layer-2 overlays (`<= 2–3` concurrent layers). Reading, Queue, Decision Card, Forensic, Chat, Diff, and Terminal surfaces MUST stay single-layer matte insets with **zero glass-on-glass**.
- **Hairlines & DPI:** Default borders to `1px`; gate `0.5px` hairlines inside `@media (min-resolution: 1.5dppx)`.
- **Tabular Numerals:** Apply `font-variant-numeric: tabular-nums` to all deltas, timings, percentages, credit counters, and diff line numbers.
- **Accessibility Fallbacks:** Preserve `prefers-reduced-transparency: reduce` (solid matte fill) and `prefers-reduced-motion: reduce` (no transitions/animations).
- **No Raw Magic Numbers:** Only reference `tokens.css` custom properties in CSS and inline dynamic styles.

## 3. Mandatory Render, Screenshot & Visual Audit Loop
After finishing code edits, **always** execute this closed loop before reporting done:

1. **Build & Typecheck:**
   ```bash
   npm --prefix desktop run build
   ```
2. **Guardrails Check:**
   ```bash
   node scripts/guardrails.mjs --diff
   ```
3. **Run Automated Token + Rendered Screenshot Audit (hidden headless browser, never steals focus):**
   ```bash
   node scripts/visual-check.mjs
   ```
   Verifies **26/26** scenarios across **Desktop (`1440x900` dark & light)**, **Compact Desktop (`1024x768`)**, and **Mobile (`390x844` dark & light)** — enforcing 0 raw CSS token violations, 0 console/page errors, `docOverflow: 0`, `nestedGlass: 0`, `clippedRight: []`, and mobile bottom navigation adaptation (`<= 639px`).
4. **Inspect Captured Screenshots Visually:**
   - Open key PNGs in `artifacts/visual-check/` (dark & light Helm, Flow Merge, Build, and mobile `390x844`).
   - Check: (1) Alignment, (2) Calm whitespace & zero glass-on-glass, (3) 1-Primary-CTA hierarchy & contrast, (4) Mobile adaptation with zero overflow.
5. **Auto-Fix & Re-Verify:** Fix any visual defect or token violation, rebuild, re-run `node scripts/visual-check.mjs`, and re-inspect updated PNGs until spotless.
