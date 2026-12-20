# Sample Web Portal (`sample-web-portal`)

> **EXAMPLE / TEMPLATE APP CARD** — Models a `web` application on OpenShift + GitLab + Jira. Contains zero real credentials or production data.

## Identity
- **app_id**: `sample-web-portal`
- **kind**: `web`
- **owner_bot**: `app`
- **tier**: `tier-1`
- **review_pack_kind**: `ui`

## Platform Coordinates
- **GitLab**: `org/sample-web-portal` (default branch: `main`)
- **OpenShift**: namespace `sample-portal-dev`, deployment `web-portal`, route `https://<cluster-domain-placeholder>/portal`
- **Jira**: project `PORTAL`, label `replatform-2026`

## Deterministic Eval & Fixture Contract
- **Unit & typecheck**: `pnpm tc:web && pnpm test`
- **Visual fixture**: Playwright against seeded mock API (`fixtures/portal-invoices-seed.json`, 3 synthetic invoices) at `1440x900` and `390x844`.
- **Review pack**: `ui-review.html` via `skills/ui-review-pack/SKILL.md`.

## Invariants & Blast Radius
- Zero console errors or failed XHR/fetch requests on initial render.
- Accessible contrast and keyboard navigation preserved across `dark` and `light` themes.
- Any pixel diff > `5.0%` or removal of primary billing actions requires human `DecisionGate`.
