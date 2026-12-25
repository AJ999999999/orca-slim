---
name: app-engineering
description: Web frontend and microservice engineering, API contract checks, SQL migrations, and seeded review packs
traits: [web, service, frontend, backend, api, sql-migrations]
bot_roles: [worker, code-builder]
path_globs: ["src/**", "desktop/**", "api/**", "migrations/**"]
applies_when: Implementing or debugging web UI, backend microservice APIs, or SQL schema changes
failure_boundary: Do not ship breaking OpenAPI changes or non-additive SQL migrations without rollback SQL, EXPLAIN delta, and DecisionGate approval
status: active
---

# Skill: `app-engineering`

## Rules
0. **Composition**: Pairs with personal craft skill `build` (reuse-first grep, anti-slop gate, honest-seam `fails_on_base.py` proofs); this skill adds Orca's isolated worktree and seeded review-pack (`ui-review.html`/`api-review.html`) contracts.
1. **Isolated Execution**: Implement scoped changes in your assigned `bot/worker-*` worktree and verify every claim with deterministic seeded checks after the final edit.
2. **Web UI**: Capture deterministic seeded screenshots (`1440x900` and `390x844`) with 0 console/network errors and generate `ui-review.html` via `scripts/review-packs/generate_pack.mjs`.
3. **Services & SQL**: Include `oasdiff` contract diff, HTTP request/response JSON diff, rollback SQL + `EXPLAIN` plan delta, and `api-review.html`.
4. **Escalation**: Any breaking OpenAPI change, auth/permission change, or destructive SQL migration requires explicit CEO `DecisionGate` sign-off.
