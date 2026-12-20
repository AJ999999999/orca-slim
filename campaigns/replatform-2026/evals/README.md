# Replatform 2026 Campaign Evals

Campaign-specific parity evals live here during the 3–6 month replatform window and are promoted to `evals/golden/cases/` if they represent permanent regression invariants.

## Required Parity Checks by App Kind
- **web**: `1440x900` + `390x844` seeded Playwright screenshots, 0 console/network errors, `ui-review.html` generated.
- **service**: `oasdiff` contract parity, HTTP request/response JSON diff, SQL rollback + `EXPLAIN` delta, p95 benchmark, `api-review.html` generated.
- **etl**: Double-run idempotency (`run1 == run2`), schema diff, row/null/distinct comparison, downstream lineage blast radius, `etl-review.html` generated.

## Archival Rule
When `replatform-2026` completes Month 6, keep only permanent golden cases in `evals/golden/cases/` and mark campaign-only parity fixtures as archived.
