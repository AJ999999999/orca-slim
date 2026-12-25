# Orca Slim Agent Rules

## Frontend Design System (Mandatory)
- **Read First:** Before creating or modifying any frontend file in `desktop/src/**`, read [`DESIGN.md`](./DESIGN.md) and [`skills/frontend-design-system/SKILL.md`](./skills/frontend-design-system/SKILL.md).
- **Single Source of Truth:** All spacing, font sizes, line heights, border radii, stroke widths, control heights, and colors MUST use CSS custom properties from [`desktop/src/styles/tokens.css`](./desktop/src/styles/tokens.css). Never add arbitrary `px`/`rem` values for spacing, radii, or font sizes.
- **Visual Verification Loop:** After every frontend change:
  1. Run `npm --prefix desktop run build`.
  2. Run `node scripts/visual-check.mjs` (runs hidden headless browser — never steals focus).
  3. Visually inspect the rendered screenshots (Desktop `1440x900`, Compact `1024x768`, Mobile `390x844`) for alignment, whitespace, visual hierarchy, and mobile adaptation; auto-fix any defects before finishing.

## Multi-Bot Org Model
- Canonical permanent bots are `lead` (Team Lead), `worker` (Universal Worker with runtime skills & execution profiles), and `ea` (Executive Assistant). Domain expertise lives in `skills/*/SKILL.md`.
