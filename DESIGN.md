# Orca Slim Design System (`DESIGN.md`)

> **Single Source of Truth** for every UI surface in `d:\Workspace\orca-slim\desktop`.
> Formally amended to **[`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec)** (High-Density Electron Adaptation, Windows 11 Desktop First with macOS/Linux & Mobile parity).
> All CSS stylesheets and React components **must** reference CSS custom properties in [`desktop/src/styles/tokens.css`](desktop/src/styles/tokens.css). Arbitrary spacing, font sizes, border radii, or component heights are forbidden.

> [!NOTE]
> **Migration Note (Phase 4 Lockstep):** Existing `tokens.css` variable names remain active until **Phase 4** swaps the shell tokens to the canonical Duoasa ramp, removes the retired `Sanguo` theme, and updates `scripts/visual-check.mjs` in the same PR. Do not mix partial token renames before Phase 4 so interim builds keep passing `node scripts/visual-check.mjs`.

---

## 1. Design System Choice & Optical Architecture

### Primary System: **Duoasa Liquid Glass Design Spec** (High-Density Electron Adaptation)
Adapted from [`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec) (`tokens.json`, `liquid-glass.md`, `components.md`) for an 8-hour/day engineering orchestration shell:

```text
Layer 4 · Interactive Glass Controls (top capsule switcher, grouped action capsules, status pills)
          → Specular top rim + backdrop-filter blur (capped at <= 2 composited layers)
Layer 3 · Reading & Forensic Content Containers (queue rail, decision card, diff, chat, terminal)
          → Single-layer matte inset (rgba(0,0,0,0.22) dark / high-opacity light) + hairline divider
Layer 2 · Controlled Ambient Micro-Aurora (obsidian-sapphire radial sheen; amber on alerts)
          → Supplies low-frequency color refraction source so glass rims stay luminous
Layer 1 · Window Shell Base (dark/light frosted backing + top-lit perimeter stroke)
          → Isolates desktop noise and guarantees stable text contrast
```

### Three Golden Rules
1. **Glass Needs a Refraction Source:** Never place glass over dead pure black or flat gray; pair outer chrome with a low-saturation dark micro-aurora (`brandBlue`, `substageIndigo`, `activeEmerald`, `warningAmber` at `radialOpacity: 0.15`).
2. **Zero Glass-on-Glass:** Never nest translucent blurred surfaces inside other glass containers. Reading areas, code snippets, diffs, lists, and terminals MUST sit on single-layer opaque/matte insets.
3. **Clear vs Regular Division:** High-clarity specular glass is reserved for navigation capsules, primary/secondary action groups (spaced `10px` apart), semantic micro-badges, and floating Layer-2 overlays (DAG Drawer, Settings Modal, Command Palette).

### Theme Modes (Decision #4)
- **Active Themes:** **`.dark`** and **`.light`** classes on `<html>` (matching `desktop/src/stores/layoutStore.ts` and `scripts/visual-check.mjs`). Never use `:root[data-theme="dark"]` selectors.
- **Retired Theme:** The hidden `Sanguo` theme (`.sanguo`, `SanguoArt.tsx`, `toggleSanguoTheme`) is **deprecated** and scheduled for full removal in Phase 4.

---

## 2. Shell & Layout Architecture (v2.2 4-Screen Model)

- **Top Chrome (`38px`):** Orca icon, centered floating glass switcher (`Flow Deck` | `Focus Workbench`), quiet `Copilot 1.0.129` status pill, and Settings icon. **No project switcher or Add Project in the top chrome** — project change and adding a new project live only in the Helm Command composer (target-project chip + `Add Project Folder…`).
- **No `44px` Left Activity Rail:** Reclaims horizontal width on desktop; replaced on mobile (`<= 639px`) by a safe-area bottom segmented nav (`Flow | Focus | Sessions`).
- **Flow Deck (Default):** `260px` Priority Queue Rail | `62%` Primary Decision Stage | `38%` Forensic Rail (`gap: 10px`).
- **Focus Workbench:** `42%` Agent Chat | `58%` Changed Files + Unified Diff Inspector above a docked `30%` Dual-Mode Terminal.
- **Overlays:** Lazy **Campaign Live DAG Drawer** and **Settings & All Copilot Sessions Modal** (`Project Config`, `Hooks & Guardrails`, `Model Routing`, `Skills & Bots`).

---

## 3. Canonical Design Tokens Reference (`Duoasa tokens.json`)

### 3.1 Semantic Accents (Luminous Pastels on Dark Surfaces)
| Token Role | Value | Usage |
|---|---|---|
| `accent.blue` | `#5C94FA` | Primary brand glow, active focus, version dot, decision cards |
| `accent.emerald` | `#4CDB90` | Success, merged, approved, proof passed, perf improvement |
| `accent.emeraldGlassTint` | `rgba(46, 219, 122, 0.40)` (fallback `#29B86B`) | Luminous glass micro-badge (`Primary` / `Passed`) |
| `accent.amber` | `#FABE52` | Warning, `UNCHECKED` gaps, 2-Strike Watchdog, friction box |
| `accent.violet` | `#AD8FFF` | `outbox_action` badges, secondary aurora highlight |
| `accent.cyan` | `#52D1EB` | `visual_ui` cards, live background worker pulse |
| `accent.coral` | `#FF7A75` | Errors, destructive actions, discard/reject |

### 3.2 Dark Surface, Ink & Border Hierarchy
| Token Role | Regular Value | Reduced-Transparency Fallback | Role |
|---|---|---|---|
| `darkSurface.scrimTop -> scrimBottom` | `white 0.062 @ 0.84` -> `white 0.080 @ 0.90` | `0.98 -> 0.98` | Outer shell gradient veil |
| `darkSurface.insetCard` | `rgba(0, 0, 0, 0.22)` | `rgba(0, 0, 0, 0.40)` | Single-layer matte reading/card inset |
| `darkSurface.statusPill` | `rgba(0, 0, 0, 0.24)` | `rgba(0, 0, 0, 0.40)` | Topbar status/version pill |
| `darkSurface.segmentTrack` | `rgba(0, 0, 0, 0.28)` | `rgba(0, 0, 0, 0.44)` | Segmented switcher track |
| `darkSurface.inputField` | `rgba(0, 0, 0, 0.36)` | `rgba(0, 0, 0, 0.50)` | Command/code input fields |
| `darkInk.primary` | `rgba(255, 255, 255, 0.96)` | — | Titles, primary copy, capsule text |
| `darkInk.secondary` | `rgba(255, 255, 255, 0.62)` | — | Subtitles, descriptions |
| `darkInk.tertiary` | `rgba(255, 255, 255, 0.46)` | — | Weak metadata, secondary icons |
| `darkInk.onPrimaryGlassButton` | `#0F0F0F` (disabled `#424242`) | — | Primary white glass button text |
| `darkBorder.windowTopLitGradient` | `white 0.24 -> 0.08 -> 0.04` | High-contrast `0.44 -> 0.20 -> 0.04` | Top-lit window perimeter |
| `darkBorder.cardSubtle` / `hairlineDivider` | `rgba(255, 255, 255, 0.07)` | High-contrast `0.30` | Inset card border & hairline divider |
| `darkBorder.focusRing` | `rgba(255, 255, 255, 0.38)` | — | Active focus outline (`1px`) |

### 3.3 Aurora Presets
| Preset | `stop0` | `stop1` | `stop2` | Radial Accent (`0.15` alpha) |
|---|---|---|---|---|
| `brandBlue` | `(0.15, 0.39, 0.92)` | `(0.22, 0.74, 0.97)` | `(0.31, 0.27, 0.90)` | `accent.blue` |
| `substageIndigo` | `(0.26, 0.22, 0.79)` | `(0.51, 0.55, 0.97)` | `(0.43, 0.16, 0.85)` | `accent.blue` |
| `activeEmerald` | `(0.02, 0.59, 0.41)` | `(0.20, 0.83, 0.60)` | `(0.01, 0.52, 0.78)` | `accent.emerald` |
| `warningAmber` | `(0.76, 0.25, 0.05)` | `(0.98, 0.57, 0.24)` | `(0.75, 0.09, 0.36)` | `accent.amber` |

### 3.4 Concentric Continuous Corner Radii
**Mandatory formula:** $R_{\text{inner}} = \max(0,\ R_{\text{outer}} - \text{inset})$

| Token | Value | Use |
|---|---|---|
| `radius.xs` | `8px` | Selected sidebar/queue rows, thumbnail inner layer |
| `radius.sm` | `10px` | Compact buttons, status pills, segmented thumb, thumbnail frame |
| `radius.md` | `12px` | Inset cards, code/command inputs, segmented tracks |
| `radius.lg` | `14px` | Standard glass buttons, reading inset cards |
| `radius.xl` | `16px` | Floating window shell (`0px` when `data-window-maximized="true"`), card overlays |
| `radius.2xl` | `22px` | Floating aurora modal shells |
| `radius.3xl` | `24px` | Large settings modal shell |
| `radius.full` | `9999px` | Capsules, micro-badges, circular icon buttons |

### 3.5 Control Heights, Spacing & Hairlines
- **Control Heights (4 strict tiers):** `xs: 20px` (micro-badge) · `sm: 28px` (topbar pill, circular icon button) · `md: 36px` (compact action button, toolbar controls) · `lg: 44px` (primary CTA, mobile touch target, code inputs).
- **Spacing Scale (`space.*`):** `4 / 8 / 10 / 12 / 16 / 20 / 24 / 32px` (adjacent glass controls group spacing: **`10px`**).
- **Hairline Strokes (Windows DPI Rule):** Default borders and dividers to **`1px`** on standard 100% DPI displays; enable **`0.5px`** hairlines strictly inside `@media (min-resolution: 1.5dppx)`.

### 3.6 Typography & Tabular Numerals
- **UI Sans:** `'Geist', 'Segoe UI Variable', 'Segoe UI', -apple-system, BlinkMacSystemFont, sans-serif` (with system CJK cascade).
- **Mono:** `'Cascadia Mono', 'Cascadia Code', 'SF Mono', Menlo, Consolas, ui-monospace, monospace`.
- **8-Step Scale:** `micro 10px (600)` · `caption 11px (500)` · `bodySm 12px (400)` · `body 13px (500)` · `cta 14px (600)` · `titleSm 20px (600)` · `titleHero 24px (600)` · `priceHero 52px (600)`.
- **Mandatory `tabular-nums`:** Apply `font-variant-numeric: tabular-nums` to all file deltas (`+13 -2`), timings (`2m 14s`), background percentages (`62%`), credit counters (`18.4 / 40`), and diff line numbers.

### 3.7 Motion Tokens
| Interaction | Curve & Duration | Scale |
|---|---|---|
| `motion.hover` | `ease-out 140ms` | `1.01` |
| `motion.press` | `ease-out 90ms` | `0.985` |
| `motion.iconHover` / `iconPress` | `ease-out 120ms` / `80ms` | `1.04` / `0.96` |
| `motion.disclosure` | `cubic-bezier(0.22, 1, 0.36, 1) 240ms` | — |
| `motion.stageTransition` | `cubic-bezier(0.22, 1, 0.36, 1) 380ms` | — |

---

## 4. Component Alignment, Whitespace & Section 4.2.5 Optical Glass Boundary

### 4.1 Alignment & Whitespace Rules
1. **Shared Leading Axis:** Panel headers, list rows, and card titles share a single vertical left axis.
2. **Uniform Row Heights:** Adjacent controls on a horizontal row share one control-height token (`sm`, `md`, or `lg`) with `align-items: center`.
3. **Proximity Law:** Internal container padding `>=` child gap; inter-group spacing `>` intra-group spacing.
4. **Whitespace Before Borders:** Prefer spacing shifts or subtle matte tints before adding divider lines.

### 4.2.5 Optical Glass Boundary (Binding Governance Rule)
Refractive glass (`backdrop-filter` + `inset 0 1px 0` specular top rim) and capsule radii (`radius.full`) are permitted **strictly** on the outer window rim, top navigation switcher, grouped interactive action buttons (`10px` spacing), semantic micro-badges, and floating Layer-2 overlays. All reading surfaces (Queue rail, Decision Card body, Forensic rail, Chat, Diff Inspector, Terminal) **must** remain single-layer matte insets separated by `1px` (`0.5px` HiDPI) hairlines with **zero glass-on-glass stacking**. Maximum **2** simultaneously composited `backdrop-filter` layers per viewport.

### 4.3 4-Tier Accessibility & Performance Fallback Matrix
| Priority | Condition | Rendering Strategy |
|---|---|---|
| **1. Full Optical Glass** | Default (`.dark` / `.light`, GPU available) | Specular top rim + `backdrop-filter` (<= 2 layers) over ambient micro-aurora |
| **2. Lightweight Rim-Only** | Lower-tier software rendering | Translucent tinted surface + `1px` perimeter rim, no blur |
| **3. Reduced Transparency** | `prefers-reduced-transparency: reduce` | Solid high-contrast matte fills (`insetCard` alpha `0.40+`, scrim `0.98`, solid badge fallback `#29B86B`), stroke `rgba(255,255,255,0.30)` |
| **4. Reduced Motion** | `prefers-reduced-motion: reduce` | Hover/press scale locked to `1.0`, transitions/animations reduced to `0.01ms` |

---

## 5. Responsive Breakpoints
| Tier | Range | Required Layout Behavior |
|---|---|---|
| **Mobile (Compact)** | `320px – 639px` | Single-column stacked Flow Deck; docked bottom safe-area segmented nav (`Flow \| Focus \| Sessions`); `44px` touch targets; zero horizontal overflow (`scrollWidth <= clientWidth`). |
| **Compact Desktop / Tablet** | `640px – 1279px` | Flow Deck collapses `38%` Forensic rail into a toggleable slide-over drawer so Decision Card retains comfortable reading width. |
| **Desktop (Primary `1440x900`)** | `>= 1280px` | Full Flow Deck (`260px` / `62%` / `38%`) and Focus Workbench (`42%` / `58%` + `30%` terminal dock). |

---

## 6. Mandatory Enforcement & Visual Verification Workflow
Every frontend edit must follow this closed loop:
1. Read `DESIGN.md` and `desktop/src/styles/tokens.css`.
2. Use only semantic tokens from `tokens.css` (zero raw `px`/`rem` font-size, border-radius, or spacing magic numbers).
3. Run `npm --prefix desktop run build`.
4. Run `node scripts/visual-check.mjs` (hidden headless Chromium, never steals focus) across Desktop `1440x900`, Compact `1024x768`, and Mobile `390x844` (`.dark` & `.light`).
5. Inspect the rendered PNGs for alignment, whitespace, optical clarity (zero glass-on-glass), contrast, and mobile adaptation; auto-fix defects before finishing.
