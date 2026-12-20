# Sample Billing API (`sample-billing-api`)

> **EXAMPLE / TEMPLATE APP CARD** — Models a `service` microservice on OpenShift + GitLab + Jira. Contains zero real credentials or production data.

## Identity
- **app_id**: `sample-billing-api`
- **kind**: `service`
- **owner_bot**: `app`
- **tier**: `tier-1`
- **review_pack_kind**: `api`

## Platform Coordinates
- **GitLab**: `org/sample-billing-api` (default branch: `main`)
- **OpenShift**: namespace `sample-billing-dev`, deployment `billing-api`, HPA min=2 max=8
- **Jira**: project `BILL`, label `replatform-2026`

## Deterministic Eval & Fixture Contract
- **Contract & migration test**: `pytest tests/contract` + `oasdiff` against `openapi/v2.yaml`
- **Seeded fixture**: Ephemeral Postgres container seeded with `fixtures/billing_seed.sql` (synthetic accounts only)
- **Review pack**: `api-review.html` via `skills/api-review-pack/SKILL.md`.

## Invariants & Blast Radius
- Monetary fields are integer minor units (`cents`) or `DECIMAL(18,2)`—never `float`.
- Every forward SQL migration must include a tested rollback SQL and `EXPLAIN` plan comparison.
- Any breaking OpenAPI change requires explicit `DecisionGate` approval.
