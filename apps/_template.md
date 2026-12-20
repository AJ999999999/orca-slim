# App Card Template (`<app_id>.md`)

> **TEMPLATE**: Copy to `apps/<app_id>.md` and register in `apps/index.yaml`. Loaded into `TrustedKernel` only from the daemon-owned config directory. Never store secrets, tokens, or real production data here.

## Identity
- **app_id**: `<app_id>` (must match `[A-Za-z0-9_-]{1,64}`)
- **kind**: `web | service | etl`
- **owner_bot**: `app | etl`
- **tier**: `tier-1 | tier-2 | tier-3`
- **review_pack_kind**: `ui | api | etl`

## Platform Coordinates
- **GitLab**: `<group>/<repo>` (default branch: `main`, protected: `true`)
- **OpenShift**: cluster `<cluster-alias>`, namespace `<namespace>`, deployment/cronjob `<workload-name>`
- **Jira**: project key `<KEY>`, component `<component>`

## Deterministic Eval & Fixture Contract
- **Test command**: `<command>`
- **Seeded fixture**: `<path-to-synthetic-fixture>`
- **Review pack command**: `node scripts/review-packs/generate_pack.mjs --kind <ui|api|etl> --in <spec.json> --out review.html`

## Invariants & Blast Radius
- List non-negotiable business invariants, downstream consumers, and `DecisionGate` triggers.
