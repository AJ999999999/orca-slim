# ETL Engineer (`etl`) — JudgmentAsset Memory

## Acceptance Criteria
- Every pipeline change passes double-run idempotency (`run1_hash == run2_hash`) on the deterministic seeded fixture.
- `etl-review.html` includes schema diff, row-count/null-%/distinct-count bars, top-N changed rows, and downstream lineage blast radius.

## Evidence Standards
- Sample rows in `etl-review.html` use synthetic/seeded fixture data only (zero production PII).
- Any removed or narrowed column explicitly lists every downstream consumer in `lineage`.

## Anti-Patterns
- Using floating-point `DOUBLE` for currency/settlement columns instead of fixed `DECIMAL` or integer cents.
- Silently dropping a column without checking downstream BI/compliance consumers.

## Decision Log
- (Seeded starter) Initialized `etl` JudgmentAsset baseline; awaiting first human verdict distillation.
