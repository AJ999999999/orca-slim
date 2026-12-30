# Orca Slim Agent Rules

## Frontend Design System (Mandatory)
- **Read First:** Before creating or modifying any frontend file in `desktop/src/**`, read [`DESIGN.md`](./DESIGN.md) and [`skills/frontend-design-system/SKILL.md`](./skills/frontend-design-system/SKILL.md).
- **Single Source of Truth:** All spacing, font sizes, line heights, border radii, stroke widths, control heights, and colors MUST use CSS custom properties from [`desktop/src/styles/tokens.css`](./desktop/src/styles/tokens.css). Never add arbitrary `px`/`rem` values for spacing, radii, or font sizes.
- **Minimalist Optical Glass:** Maintain the frameless Win11 Mica / Duoasa Liquid Glass shell, `.dark` / `.light` theme classes only, and strict Zero Glass-on-Glass (`nestedGlass === 0`).
- **Verification Loop:** After every frontend change:
  1. Run `npm --prefix desktop run build`.
  2. Run `node scripts/guardrails.mjs --diff`.
  3. Run `node scripts/visual-check.mjs` (hidden headless browser — never steals focus; 26 scenarios across Desktop `1440x900`, Compact `1024x768`, and Mobile `390x844`, dark & light).
  4. Visually inspect the rendered screenshots for alignment, whitespace, visual hierarchy, contrast, and mobile adaptation; auto-fix any defects before finishing.

## Multi-Bot Org & 3-Stage Shell
- Desktop shell uses 3 spatial stages: **`Helm`** | **`Flow Deck`** | **`Workbench`** (plus lazy **Campaign Live DAG** drawer and **Settings & All Copilot Sessions** modal).
- Canonical permanent bots are `lead` (Team Lead), `worker` (Universal Worker with runtime skills & execution profiles), and `ea` (Executive Assistant — read-only enforced in Helm), natively addressable via `@bot` in Helm Command. Domain expertise lives in `skills/*/SKILL.md`.
