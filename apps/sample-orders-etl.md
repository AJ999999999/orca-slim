# Sample Orders ETL (`sample-orders-etl`)

> **EXAMPLE / TEMPLATE APP CARD** — Models a Python `etl` batch pipeline on OpenShift + GitLab + Jira. Contains zero real credentials or production data.

## Identity
- **app_id**: `sample-orders-etl`
- **kind**: `etl`
- **owner_bot**: `etl`
- **tier**: `tier-2`
- **review_pack_kind**: `etl`

## Platform Coordinates
- **GitLab**: `org/sample-orders-etl` (default branch: `main`)
- **OpenShift**: namespace `sample-etl-dev`, CronJob `orders-daily-rollup` (`0 2 * * *`)
- **Jira**: project `DATA`, label `replatform-2026`

## Deterministic Eval & Fixture Contract
- **Pipeline test**: `pytest tests/etl` + double-run idempotency check on `fixtures/orders_2026_04_01.parquet`
- **Review pack**: `etl-review.html` via `skills/etl-review-pack/SKILL.md`.

## Invariants & Blast Radius
- Double-run idempotency hash (`run1_hash == run2_hash`) is mandatory on the deterministic partition fixture.
- Downstream consumers: `finance.invoice_ledger_v2`, `bi.daily_revenue_mart`, `compliance.tax_audit_export`.
- Dropping or narrowing any output column requires `DecisionGate` sign-off.
