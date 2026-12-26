# Orca Slim Design System (`DESIGN.md`)

> **Single Source of Truth** for every UI surface in `d:\Workspace\orca-slim\desktop`.
> All CSS stylesheets and React components **must** reference the CSS custom properties in [`desktop/src/styles/tokens.css`](desktop/src/styles/tokens.css). Arbitrary spacing, font sizes, border radii, or component heights are forbidden.

---

## 1. Design System Choice & Rationale

### Project Context
- **Positioning:** Local multi-bot engineering workbench (`Team Lead`, `Worker`, `Executive Assistant`, `Independent Critic`) for 100× development velocity.
- **Target Users:** Senior software engineers and technical leads spending 6–10 hours/day triaging Decision Gates, reviewing code diffs, chatting with bots, and monitoring live terminals.
- **Tech Stack:** Electron 35 + React 19 + Vite 6 + TypeScript + vanilla CSS custom-property tokens (`desktop/src/styles/tokens.css`), targeting **Windows desktop first** with full macOS/Linux and compact/mobile review-pack parity.

### Primary System: **Microsoft Fluent 2** (with Scoped Apple HIG Layout Principles)
After evaluating [Microsoft Fluent 2 Layout](https://fluent2.microsoft.design/layout) and [Apple Human Interface Guidelines — Layout](https://developer.apple.com/design/human-interface-guidelines/layout):

| Dimension | Adopted Standard | Source | Why |
|---|---|---|---|
| **Base Spatial Unit & Density** | **4px grid** (`4/8/12/16/20/24/32/40/48px` + deliberate `2/6/10px` icon-alignment steps) | **Fluent 2** | Fits dense multi-pane developer shells (activity rail, diff viewer, terminal dock, decision tables) on Windows without wasting viewport real estate. |
| **Corner Radius & Strokes** | **Fluent 2 Ramp** (`0 / 2 / 4 / 8 / 12 / 999px`) + **1px hairline strokes** | **Fluent 2** | Sharp, technical precision that harmonizes with Windows 11 desktop chrome and Orca's monochrome quiet aesthetic. |
| **Elevation** | **Surface tone + 1px border** for inline layers; diffused key/ambient shadows only for floating overlays | **Fluent 2** | Prevents muddy overlapping shadows in dark mode and dense split views. |
| **Responsive Breakpoints** | **Fluent 2 6-tier breakpoints** (`320 / 480 / 640 / 1024 / 1366 / 1920px`) | **Fluent 2** | Covers 400% zoom accessibility, mobile review, narrow split windows, laptops, and ultra-wide monitors. |
| **Visual Hierarchy & Scan Flow** | Top-to-bottom, leading-to-trailing reading order; progressive disclosure via chevrons/tabs/inspectors | **Apple HIG** | Reduces cognitive load in multi-bot orchestration so only the active decision commands attention. |
| **Whitespace & Grouping** | Group related controls with negative space and subtle surface shifts before adding divider lines; deliberate indentation signals hierarchy | **Apple HIG** | Keeps high-density views breathable and scannable instead of looking like bordered spreadsheets. |
| **Safe Areas & Size Classes** | `env(safe-area-inset-*)` support + Compact (`<640px`) vs Regular (`>=1024px`) layout adaptation | **Apple HIG** | Ensures mobile/narrow viewports collapse gracefully into touch-friendly single-column layouts. |

### Conflict-Resolution Rule (Zero Mixing)
- **Never** mix Apple consumer radii (`10px`, `14px`, `20px`) or loose 16pt-everywhere padding with Fluent 2's 4px/8px/12px ramp.
- When a rule could differ between systems, **Fluent 2 owns geometry/density/tokens** (`tokens.css`) and **Apple HIG owns hierarchy/progressive disclosure/whitespace restraint**.

---

## 2. Shell & Grid Layout

### 2.1 Desktop Workbench Shell (Layer 0 / Layer 1 / Layer 2)
```
┌──────────────────────────────────────────────────────────────────────┐
│ Topbar (--topbar-height: 36px, Layer 0 --shell-frame)                │
├────┬──────────────┬──────────────────────────────────────────────────┤
│Rail│ Sidebar      │ Floating Workspace Canvas (--shell-card-radius)  │
│44px│ 19% (min 14%)│ ┌─────────────────────────┬────────────────────┐ │
│    │ (collapsible)│ │ Primary Stage           │ Optional Inspector │ │
│    │              │ │ (Chat / Triage / Fleet) │ (Diff / Editor /   │ │
│    │              │ │                         │  War Room)         │ │
│    │              │ ├─────────────────────────┴────────────────────┤ │
│    │              │ │ Optional Bottom Terminal Dock (34% default)  │ │
│    │              │ └──────────────────────────────────────────────┘ │
├────┴──────────────┴──────────────────────────────────────────────────┤
│ StatusBar (--statusbar-height: 24px, Layer 0 --shell-frame)          │
└──────────────────────────────────────────────────────────────────────┘
```

### 2.2 Content Grid & Reading Measure
- **Fluid Multi-Column Card Grids** (Fleet Overview, Skills Registry, Memory Health, Triage):
  - `display: grid; grid-template-columns: repeat(auto-fill, minmax(var(--grid-card-min), 1fr)); gap: var(--space-3);`
  - Default `--grid-card-min: 280px` (collapses to `1fr` automatically below `640px`).
  - Page container gutter: `--space-4` (`16px`) on Large/X-Large, `--space-6` (`24px`) on XX-Large+.
- **Long-Form Reading & Chat Measure:**
  - Allocate **76%** of the chat stage width (`--chat-content-width: 76%`, `--chat-content-max-width: 76%`) centered between **12%** left and **12%** right breathing/flank margins (`--chat-flank-width: 12%`). Below `720px` container width (mobile and narrow split panes), collapse smoothly to `100%` width with `padding-inline: var(--space-3)`.
- **Split-Pane Minimums:**
  - Sidebar: `default 19%`, `min 14%`, `max 32%`.
  - Workspace Primary Stage: `min 42%` (center chat column `min 32%`).
  - Right Inspector: `default 40%`, `min 24%`, `max 62%`.

---

## 3. Design Tokens Reference (`desktop/src/styles/tokens.css`)

### 3.1 Spacing Scale (Fluent 2 4px Grid)
| Token | Value | Intended Use |
|---|---|---|
| `--space-0` | `0px` | Flush edges, reset |
| `--space-0-5` | `2px` | Micro icon/badge nudge (Fluent 2 icon alignment exception) |
| `--space-1` | `4px` | Tight inline gap (icon + label, chip padding-y, rail button gap) |
| `--space-1-5` | `6px` | Compact control padding, shell card inset, tight toolbar gap |
| `--space-2` | `8px` | Default component gap, compact card padding, sidebar row padding |
| `--space-2-5` | `10px` | Input horizontal padding, medium toolbar inset (Fluent 2 exception) |
| `--space-3` | `12px` | Standard panel padding, card gap, section inner spacing |
| `--space-4` | `16px` | Page gutter, card body padding, section separation |
| `--space-5` | `20px` | Modal padding, prominent header spacing |
| `--space-6` | `24px` | Major section break, desktop workspace margin |
| `--space-8` | `32px` | Empty-state vertical breathing room |
| `--space-10` | `40px` | Large empty-state / hero vertical rhythm |
| `--space-12` | `48px` | Maximum layout spacer |

### 3.2 Typography Scale (Paired Sizes & Line Heights)
- **Sans (`--font-sans`):** `'Geist', 'Segoe UI Variable', 'Segoe UI', -apple-system, BlinkMacSystemFont, sans-serif`
- **Mono (`--font-mono`):** `'Cascadia Mono', 'Cascadia Code', 'SF Mono', Menlo, Consolas, ui-monospace, monospace`

| Token | Size | Line Height Token | Role |
|---|---|---|---|
| `--text-3xs` | `10px` | `--leading-tight` (`1.25`) | Statusbar items, keyboard hints, rail badges |
| `--text-2xs` | `11px` | `--leading-tight` (`1.25`) | Micro badges, metadata timestamps, section kickers |
| `--text-xs` | `12px` | `--leading-snug` (`1.35`) | Dense UI labels, code/mono inline, secondary controls |
| `--text-sm` | `13px` | `--leading-normal` (`1.45`) | **Default workbench UI body**, sidebar rows, list items |
| `--text-base` | `14px` | `--leading-relaxed` (`1.55`) | Chat prose, review pack summaries, form inputs |
| `--text-md` | `15px` | `--leading-snug` (`1.35`) | Panel titles, card headings |
| `--text-lg` | `18px` | `--leading-tight` (`1.25`) | Workspace view headings, modal titles |
| `--text-xl` | `22px` | `--leading-tight` (`1.2`) | Empty-state hero titles, executive brief headers |

### 3.3 Corner Radius Ramp (Fluent 2)
| Token | Value | Use |
|---|---|---|
| `--radius-none` | `0px` | Edge-to-edge bars, split borders |
| `--radius-xs` | `2px` | Compact tags, micro badges (`<24px` tall), diff gutter markers |
| `--radius-sm` | `4px` | **Default** buttons, inputs, selects, tabs, dropdown items |
| `--radius-md` | `6px` | Medium cards, tool call blocks, rail icon buttons, composer inputs |
| `--radius-lg` | `8px` | Shell workspace canvas (`--shell-card-radius`), panels, standard cards |
| `--radius-xl` | `12px` | Modals, command palette, popovers, floating composer surface |
| `--radius-pill` | `999px` | Status pills, counters, scrollbars, avatars |

### 3.4 Stroke Widths & Control Heights
| Token | Value | Use |
|---|---|---|
| `--stroke-thin` | `1px` | Default borders, hairlines, card outlines |
| `--stroke-thick` | `2px` | Focus rings, active rail indicator bar, emphasis dividers |
| `--control-h-xs` | `22px` | Dense inline chip/badge buttons |
| `--control-h-sm` | `26px` | Toolbar pills (`--pill-height`), compact selects, tab triggers |
| `--control-h-md` | `32px` | Standard buttons, form inputs, rail icon targets |
| `--control-h-lg` | `36px` | Primary CTA buttons, Topbar height (`--topbar-height`), touch targets on mobile |
| `--rail-width` | `44px` | Left Activity Rail |
| `--statusbar-height` | `24px` | Bottom Status Bar |

---

## 4. Component Alignment, Visual Hierarchy & Whitespace Principles

### 4.1 Alignment Rules
1. **Shared Leading Axis:** Within any panel (Sidebar, Triage, Fleet, Memory), section headers, list items, and card titles MUST share a single vertical left alignment axis (`padding-inline: var(--space-3)` or `var(--space-4)`).
2. **Deliberate Indentation:** Indent child items (e.g., worktrees under a project, nested tool steps) by exactly `--space-3` (`12px`) or `--space-4` (`16px`) so nesting is unmistakable.
3. **Baseline / Vertical Center Rhythm:** Adjacent controls on a toolbar row MUST share a uniform height (`--control-h-sm` or `--control-h-md`) and `align-items: center`. Never mix `22px`, `28px`, and `34px` buttons on the same horizontal row.
4. **Icon + Label Pairing:** Always use `display: inline-flex; align-items: center; gap: var(--space-1)` (or `--space-1-5`) with `flex-shrink: 0` on icons.

### 4.2 Visual Hierarchy Rules (Monochrome Quiet First)
1. **3-Tier Surface Stack:**
   - **Layer 0 (`--shell-frame`):** App chrome (Topbar, Activity Rail, Sidebar, StatusBar) — receded.
   - **Layer 1 (`--background` / `--card`):** Active workspace canvas — crispest contrast.
   - **Layer 2 (`--popover` / `--dialog-surface` + `--shadow-md`):** Floating menus, modals, jump palette.
2. **Color Reserved Strictly for Semantics:** Never add decorative brand gradients or saturated accents to idle chrome. Reserve `--status-success`, `--status-warning`, `--destructive`, and `--unread` strictly for live state, diffs, and blockers.
3. **Typography Weight Contrast:** Primary title (`600` weight, `--foreground`), body (`400` weight, `--foreground`), metadata (`400`/`500` weight, `--muted-foreground`, smaller step). Never rely on font size alone when weight + opacity communicate hierarchy more cleanly.
4. **Progressive Disclosure:** Keep secondary controls (pin skills, profile override, model diagnostics, raw tool payloads) collapsed or inline-compact until invoked.

### 4.3 Whitespace Principles
1. **Proximity Law:** Internal padding of a container MUST be `>=` the gap between its child elements (`padding >= gap`), and spacing *between* sibling groups MUST be strictly larger than spacing *within* a group (e.g., `gap: var(--space-2)` inside a card vs `gap: var(--space-4)` between sections).
2. **No Cramped Edges:** Text or controls must NEVER touch viewport edges or card borders (`min padding: var(--space-2)` on compact strips, `var(--space-3)`–`var(--space-4)` on panels/cards).
3. **Whitespace Before Borders:** Prefer a `--space-4` gap or subtle surface tint (`--secondary`) to separate logical groups before adding a `1px` divider line.

---

## 5. Responsive Breakpoints (Fluent 2 + Apple Size Classes)

| Tier | Range | Apple Size Class | Required Layout Behavior |
|---|---|---|---|
| **Small (Mobile)** | `320px – 479px` | Compact | Bottom/horizontal compact nav bar (`--control-h-lg` touch targets); hide Desktop StatusBar secondary telemetry; Sidebar becomes an overlay drawer; Inspector replaces primary stage (full width, never side-by-side); card grids collapse to `1fr`; respect `env(safe-area-inset-*)`; **zero horizontal overflow (`scrollWidth <= clientWidth`)**. |
| **Medium** | `480px – 639px` | Compact | Same single-pane flow as Small; allow 2-column compact metric grids where cards fit `>= 200px`. |
| **Large (Tablet / Narrow Split)** | `640px – 1023px` | Compact/Regular | Keep 44px Activity Rail; Sidebar overlays or collapses by default; Inspector docks at full width or stacked vertically when open; Topbar secondary badges truncate cleanly. |
| **X-Large (Laptop)** | `1024px – 1365px` | Regular | Full desktop shell (Rail + collapsible Sidebar + Workspace Canvas); Inspector shares width with `min-width` guards. |
| **XX-Large (Desktop)** | `1366px – 1919px` | Regular | **Primary target (`1440×900`)**. Full multi-pane workbench with comfortable `--space-4` / `--space-6` gutters and 12% / 76% / 12% chat column. |
| **XXX-Large (Ultrawide)** | `>= 1920px` | Regular | Cap reading/form columns (`--chat-content-max-width`) so lines never stretch beyond readable length; card grids expand cleanly across available columns. |

---

## 6. Mandatory Enforcement & Visual Verification Workflow

Every time a frontend page, panel, or style is created or modified:

1. **Read First:** Load this `DESIGN.md` and `skills/frontend-design-system/SKILL.md` before writing UI code.
2. **Token Discipline:**
   - Use only `var(--space-*)`, `var(--text-*)`, `var(--leading-*)`, `var(--radius-*)`, `var(--stroke-*)`, `var(--control-h-*)`, and theme color tokens from `desktop/src/styles/tokens.css`.
   - Avoid inline `style={{ padding: ..., fontSize: ..., borderRadius: ..., gap: ... }}` magic numbers; use semantic classes or CSS custom properties (`var(--space-2)`, `var(--text-xs)`).
3. **Build & Render Check:**
   - Run `npm --prefix desktop run build`.
   - Run the automated visual & layout audit:
     ```bash
     node scripts/visual-check.mjs
     ```
   - This serves the built app locally, opens headless Chromium (background-only, never steals focus), captures screenshots across **Desktop (`1440×900`)**, **Compact Desktop (`1024×768`)**, and **Mobile (`390×844`)** (both Dark & Light modes), and checks:
     - Zero console errors / uncaught page errors
     - Zero horizontal overflow (`document.documentElement.scrollWidth <= window.innerWidth`)
     - Zero clipped/zero-height primary panels
     - Proper alignment, whitespace rhythm, visual hierarchy, and mobile adaptation
4. **Inspect & Auto-Fix:** Open the captured PNG screenshots, verify visual polish with your own eyes, and immediately fix any spacing, alignment, contrast, truncation, or mobile-layout defects before finishing.
