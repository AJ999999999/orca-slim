---
name: frontend-design-system
description: Orca Slim unified Fluent 2 + Apple HIG design system rules, CSS token enforcement, and mandatory headless screenshot visual verification workflow
traits: [web, desktop, ui, frontend, css, react, design-system, responsive]
bot_roles: [worker, lead, code-builder]
path_globs: ["desktop/src/**", "desktop/index.html", "DESIGN.md"]
applies_when: Creating or modifying any frontend page, component, layout, or stylesheet in desktop/src
failure_boundary: Never introduce hardcoded px font-size/border-radius/spacing values outside tokens.css, never mix conflicting design systems, and never complete UI edits without rendered desktop + mobile screenshot verification
status: active
---

# Skill: `frontend-design-system`

> Mandatory design-system compliance and visual self-check loop for all `orca-slim` frontend work.

## 1. Mandatory Pre-Read (Before Any Frontend Edit)
1. Read [`DESIGN.md`](../../DESIGN.md) at the repository root.
2. Read [`desktop/src/styles/tokens.css`](../../desktop/src/styles/tokens.css) to confirm exact variable names before adding styles.

## 2. Hard Design-Token Rules (Zero Conflicts)
- **Primary System:** Microsoft Fluent 2 (`4px` grid, `0/2/4/6/8/12/999px` radii, `1px` strokes, 6-tier breakpoints) paired with Apple HIG hierarchy, whitespace restraint, and compact safe-area adaptation.
- **Spacing:** ONLY use `var(--space-0)` through `var(--space-12)` (`--space-0-5`, `--space-1`, `--space-1-5`, `--space-2`, `--space-2-5`, `--space-3`, `--space-4`, `--space-5`, `--space-6`, `--space-8`, `--space-10`, `--space-12`).
- **Typography:** ONLY use `var(--text-3xs)`..`var(--text-xl)` paired with `var(--leading-tight|snug|normal|relaxed)`, `--font-sans`, and `--font-mono`.
- **Corner Radius:** ONLY use `var(--radius-none|xs|sm|md|lg|xl|pill)`. Never use `10px`, `14px`, `20px`, or `0.625rem`.
- **Control Heights:** Align controls on a row to a single height token (`--control-h-xs` 22px, `--control-h-sm` 26px, `--control-h-md` 32px, `--control-h-lg` 36px).
- **Color & Surface Discipline:** Monochrome quiet shell (`--shell-frame` -> `--background`/`--card` -> `--popover`). Reserve saturated colors strictly for live status, diffs, and blockers.
- **No Arbitrary Inline Styles:** Prefer CSS classes in `desktop/src/styles/*.css`. When inline `style` is unavoidable for dynamic state, reference CSS custom properties (`gap: 'var(--space-2)'`, `fontSize: 'var(--text-xs)'`).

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
   - Zero console/page errors, zero horizontal overflow (`scrollWidth <= innerWidth`), non-zero shell/panel geometry, bottom touch rail on mobile (`<= 639px`).
3. **Inspect Every Captured Screenshot Visually:**
   - Open the generated PNGs in `artifacts/visual-check/` (or the `--out` directory).
   - Check 4 dimensions explicitly:
     1. **Alignment:** Shared leading edge, uniform toolbar heights, icon+label vertical centering.
     2. **Whitespace:** Proximity law (`padding >= gap`), breathable empty states, no cramped borders.
     3. **Visual Hierarchy:** Clear contrast between Layer 0 chrome, Layer 1 canvas, primary titles, body, and muted metadata.
     4. **Mobile Adaptation (`390x844`):** Single-pane flow, bottom tab rail, no clipped buttons or horizontal scrollbar.
4. **Auto-Fix & Re-Verify:**
   - If ANY visual defect, overflow, misalignment, or token violation is found, fix it immediately, rebuild, re-run `node scripts/visual-check.mjs`, and re-inspect the updated screenshots until every check passes.
