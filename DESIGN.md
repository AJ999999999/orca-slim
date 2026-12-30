# Orca Slim Design System (`DESIGN.md`)

> **Single Source of Truth** for every UI surface in `d:\Workspace\orca-slim\desktop`.
> Formally aligned with **[`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec)** (Minimalist High-Density Electron Adaptation, Windows 11 Desktop First with macOS/Linux & Mobile parity).
> All CSS stylesheets and React components **must** reference CSS custom properties in [`desktop/src/styles/tokens.css`](desktop/src/styles/tokens.css). Arbitrary spacing, font sizes, border radii, or component heights are forbidden.

---

## 1. Design System Choice & Minimalist Optical Architecture

### Primary System: **Minimalist Duoasa Liquid Glass** (Windows 11 Electron Adaptation)
Adapted from [`Duoasa/Liquid-Glass-Design-Spec`](https://github.com/Duoasa/Liquid-Glass-Design-Spec) (`tokens.json`, `liquid-glass.md`, `components.md`) with a strict **minimalist, low-cognitive-fatigue** discipline (no chromatic rainbow rims, no SVG `<feDisplacementMap>` warping, no loud animated aurora behind reading areas):

```text
Layer 4 · Interactive Glass Controls (centered topbar switcher capsule, contextual DAG pill, overlays)
          → Specular top rim + backdrop-filter blur(18px) saturate(155%) (<= 2–3 concurrent layers)
Layer 3 · Reading & Forensic Content Containers (Helm stream, Queue rail, Decision Card, Diff, Chat, Terminal)
          → Single-layer breathable matte pane (--lg-inset-matte) + Duoasa inset cards (rgba(0,0,0,0.24) dark)
          → Zero backdrop-filter (Zero Glass-on-Glass) + single 1px / 0.5px HiDPI hairline
Layer 2 · Whisper-Quiet Atmospheric Wash (--lg-shell-bg / --lg-shell-bg-alert)
          → Soft obsidian-sapphire top sheen in .dark, calm sky mist in .light; amber tint on alerts
Layer 1 · Native Frameless OS Shell (desktop/electron/main.mjs)
          → Windows 11: titleBarStyle: 'hidden', titleBarOverlay (height 38px), backgroundMaterial: 'mica'
          → macOS: titleBarStyle: 'hiddenInset', trafficLightPosition, vibrancy: 'under-window'
          → Runtime orca:setThemeChrome syncs caption glyphs & nativeTheme.themeSource with .dark / .light
```

### Core Minimalist Rules
1. **Calm Background, Crisp Foreground:** Keep atmospheric aurora washes whisper-quiet so code, diffs, and decision trade-offs stay effortless to scan for 8 hours/day.
2. **Zero Glass-on-Glass:** Never nest blurred elements inside blurred containers (`nestedGlass === 0`, enforced by `scripts/visual-check.mjs`). Defensive CSS flattens `.lg-glass-capsule`, `.harmony-popover`, and `.htr-popover` inside `.lg-glass-overlay`.
3. **One Unmistakable Primary Action:** Each decision surface presents **one** crisp Primary CTA (`--lg-cta-primary-bg`: Duoasa frosted-white with `#0f0f0f` ink in `.dark`; deep sapphire `#2563eb → #1d4ed8` with `#ffffff` ink in `.light`), separated by `10px` (`--glass-group-spacing`) from quiet ghost secondary actions (`Put Aside`, `Live Chat`, subtle coral `Discard`).
4. **Theme Modes:** Strictly **`.dark`** and **`.light`** classes on `<html>` (managed by `desktop/src/stores/layoutStore.ts`). Never use `:root[data-theme="..."]` selectors. The legacy `Sanguo` theme has been fully removed.

---

## 2. Shell & Layout Architecture (3-Stage Spatial + 2 Lazy Overlays)

- **Integrated Top Chrome (`38px`, zero Win32 menu bar):** Orca icon/wordmark, centered floating glass switcher (**`Helm`** | **`Flow Deck`** | **`Workbench`**), contextual **`Inspect DAG`** capsule (hidden unless a campaign is active or the drawer is open; `Ctrl+3` always works), quiet `connected` status indicator (transparent when healthy; tinted only when reconnecting/disconnected), theme toggle, and Settings icon.
  - Native window reserves: `--win-caption-reserve: 138px` right padding when `html[data-titlebar-overlay='true']`; `--mac-traffic-reserve: 72px` left padding on `html[data-platform='darwin']`.
  - No project switcher or Add Project in the top chrome — project selection and adding new folders live inside **Helm Command**.
- **No `44px` Left Activity Rail:** Maximizes desktop width; replaced on mobile (`<= 639px`) by a docked bottom safe-area segmented nav (`Helm | Flow | Focus | Sessions`).
- **3-Stage Horizontal Spatial Track (`Ctrl+Tab` Stage Ribbon):**
  1. **Helm Command (default on empty queue):** Centered stream with adaptive AGY-style `HistoryTickRail` (1 anchor + 16-turn buckets + last 15 dots), compact resolved capsules, quiet `Review in Flow Deck →` pending links, and auto-focused composer keeping `[Attach]`, `[Project]`, **`@bot`**, **`Easy | Med | Hard`**, quiet **`Options`** popover, and **`Dispatch`** visible.
  2. **Flow Deck:** `260px` Priority Queue Rail (`Needs You` / `Put Aside` / `All` / `Done` / `Weekly`) | `62%` Primary Decision Stage (6 templates + `watchdog`, `Card | Full Report` toggle, orthogonal `Re-Verify`) | `38%` Forensic Rail (`gap: 10px`).
  3. **Focus Workbench:** Optional sidebar + `AgentChatPanel` + right split inspector (`Diff` / `Editor`) + docked bottom dual-mode Terminal. Right-side `Diff | Editor | Terminal` capsule compacts to icon-only at `<= 639px`.
- **2 Lazy Overlays:** **Campaign Live DAG Drawer** (right slide-over) and **Settings & All Copilot Sessions Split Modal** (`Project Config`, `Hooks & Guardrails`, `Model Routing`, `Skills & Bots` beside the searchable Copilot session catalog).

---

## 3. Canonical Design Tokens Reference ([`tokens.css`](desktop/src/styles/tokens.css))

### 3.1 Semantic Accents (Luminous Pastels on Dark Surfaces)
| Token | Value | Usage |
|---|---|---|
| `--lg-accent-blue` | `#5c94fa` | Active focus, decision fork cards, version dot |
| `--lg-accent-emerald` | `#4cdb90` | Success, merged, approved, proof passed, perf improvement |
| `--lg-accent-emerald-glass` | `rgba(46, 219, 122, 0.40)` (solid `#29b86b`) | Luminous micro-badges |
| `--lg-accent-amber` | `#fabe52` | Warning, `UNCHECKED` gaps, 2-Strike Watchdog, friction box |
| `--lg-accent-violet` | `#ad8fff` | `outbox_action` badges |
| `--lg-accent-cyan` | `#52d1eb` | `visual_ui` / `briefing` cards, live background worker pulse |
| `--lg-accent-coral` | `#ff7a75` | Errors, destructive actions, discard/reject |

### 3.2 Dark & Light Surface Tokens
| Token | `.dark` Value | `.light` Value | Role |
|---|---|---|---|
| `--background` | `#080c14` | `#eaf0f8` | Base window frame & native backdrop sync |
| `--lg-inset-matte` | `rgba(12, 16, 26, 0.66)` | `rgba(255, 255, 255, 0.72)` | Single-layer breathable reading pane (no blur) |
| `--lg-inset-card` | `rgba(0, 0, 0, 0.24)` | `rgba(255, 255, 255, 0.50)` | Single-layer inner card (no blur) |
| `--lg-status-pill` | `rgba(0, 0, 0, 0.24)` | `rgba(255, 255, 255, 0.62)` | Quiet pill backgrounds |
| `--lg-segment-track` | `rgba(0, 0, 0, 0.28)` | `rgba(15, 23, 42, 0.06)` | Segmented switcher track |
| `--lg-input-field` | `rgba(0, 0, 0, 0.34)` | `rgba(255, 255, 255, 0.80)` | Command/code input fields |
| `--lg-hairline` | `rgba(255, 255, 255, 0.07)` | `rgba(15, 23, 42, 0.075)` | Inset borders & dividers |
| `--lg-hairline-strong` | `rgba(255, 255, 255, 0.13)` | `rgba(15, 23, 42, 0.14)` | Focused/elevated borders |
| `--lg-glass-overlay-bg` | `rgba(13, 18, 28, 0.78)` | `rgba(248, 251, 255, 0.84)` | Floating Layer-2 overlays & popovers |
| `--lg-cta-primary-bg` | White frosted glass (`0.95 → 0.87`) | Sapphire (`#2563eb → #1d4ed8`) | Single Primary CTA |
| `--lg-cta-primary-fg` | `#0f0f0f` | `#ffffff` | Primary CTA ink |
| `--lg-text-shadow-glass` | `0 0.5px 2px rgba(0, 0, 0, 0.32)` | `none` | Readability protection on glass controls |

### 3.3 Concentric Radii, Control Heights, Spacing & Hairlines
- **Concentric Formula:** $R_{\text{inner}} = \max(0,\ R_{\text{outer}} - \text{inset})$
- **Radii:** `--radius-xs: 8px` · `--radius-sm: 10px` · `--radius-md: 12px` · `--radius-lg: 14px` · `--radius-xl: 16px` (`0px` when `html[data-window-maximized='true']`) · `--radius-2xl: 22px` · `--radius-3xl: 24px` · `--radius-pill: 9999px`.
- **Control Heights (4 strict tiers):** `--control-h-xs: 20px` · `--control-h-sm: 28px` · `--control-h-md: 36px` · `--control-h-lg: 44px`.
- **Spacing Scale:** `4 / 8 / 10 / 12 / 16 / 20 / 24 / 32px` (`--glass-group-spacing: 10px`).
- **Hairline Strokes:** `--lg-hairline-width: 1px` by default; `0.5px` strictly inside `@media (min-resolution: 1.5dppx)`.

### 3.4 Typography, Tabular Numerals & Motion
- **UI Sans:** `'Geist', 'Segoe UI Variable', 'Segoe UI', -apple-system, BlinkMacSystemFont, sans-serif` (with system CJK cascade).
- **Mono:** `'Cascadia Mono', 'Cascadia Code', 'SF Mono', Menlo, Consolas, ui-monospace, monospace`.
- **Scale:** `10px / 11px / 12px / 13px / 14px / 15px / 20px / 24px`.
- **Mandatory `tabular-nums`:** Apply `.lg-tabular` / `font-variant-numeric: tabular-nums` to all file deltas (`+13 -2`), timings (`2m 14s`), percentages (`62%`), credit counters (`18.4 / 40`), and diff line numbers.
- **Motion:** `--motion-hover: 140ms ease-out` · `--motion-press: 90ms ease-out` · `--motion-disclosure: 240ms cubic-bezier(0.22, 1, 0.36, 1)` · `--motion-stage: 380ms cubic-bezier(0.22, 1, 0.36, 1)`.

---

## 4. Accessibility & Fallback Matrix

| Priority | Condition | Rendering Strategy |
|---|---|---|
| **1. Full Optical Glass** | Default (`.dark` / `.light`, GPU available) | Win11 Mica / macOS vibrancy + specular top rim + `backdrop-filter` (`<= 2–3` layers) |
| **2. Lightweight Rim-Only** | Lower-tier software rendering | Translucent tinted surface + `1px` perimeter rim, no blur |
| **3. Reduced Transparency** | `prefers-reduced-transparency: reduce` | Solid matte fills (`--lg-inset-matte` opaque, `backdrop-filter: none`), stronger contrast borders (`0.22–0.30`) |
| **4. Reduced Motion** | `prefers-reduced-motion: reduce` | Transitions/animations reduced to `0.01ms` |

---

## 5. Responsive Breakpoints

| Tier | Range | Required Layout Behavior |
|---|---|---|
| **Mobile (Compact)** | `320px – 639px` | Single-column stacked Flow Deck; docked bottom safe-area segmented nav (`Helm \| Flow \| Focus \| Sessions`); icon-only topbar Build capsule; zero horizontal overflow (`scrollWidth <= clientWidth`). |
| **Compact Desktop / Tablet** | `640px – 1279px` | Flow Deck collapses `38%` Forensic rail into a toggleable slide-over drawer so the Decision Card stays comfortable to read. |
| **Desktop (Primary `1440x900`)** | `>= 1280px` | Full 3-column Flow Deck (`260px` / `62%` / `38%`), Helm Command centered stream + tick rail, and Focus Workbench split. |

---

## 6. Mandatory Verification Workflow

Every frontend edit must pass:
1. Read `DESIGN.md` and `desktop/src/styles/tokens.css`.
2. Use only semantic tokens from `tokens.css` (zero raw `px`/`rem` font-size, border-radius, or spacing magic numbers).
3. Run `npm --prefix desktop run build`.
4. Run `node scripts/guardrails.mjs --diff`.
5. Run `node scripts/visual-check.mjs` (hidden headless Chromium, never steals focus) — currently **26/26** scenarios across `1440x900`, `1024x768`, and `390x844` (`.dark` & `.light`), verifying `tokensOk: true`, `docOverflow: 0`, `nestedGlass: 0`, and `clippedRight: []`.
6. Visually inspect the rendered PNGs in `artifacts/visual-check/` and fix any defects before finishing.
