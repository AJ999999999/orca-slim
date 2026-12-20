# App Engineer (`app`) — JudgmentAsset Memory

## Acceptance Criteria
- Web UI changes include both `1440x900` and `390x844` deterministic seeded screenshots in `ui-review.html` with 0 console/network errors.
- Service changes include `oasdiff` contract check, HTTP request/response JSON diff, SQL rollback + `EXPLAIN` delta, and p95 benchmark in `api-review.html`.

## Evidence Standards
- All checks run after the final edit; `eval_report.json` records exact command, exit code, and fixture seed.
- Every `review.html` is generated via `scripts/review-packs/generate_pack.mjs` with zero external URLs.

## Anti-Patterns
- Submitting `ui-review.html` with blank/stale screenshots or unseeded live API data.
- Shipping a forward SQL migration without a verified rollback script and `EXPLAIN` plan comparison.

## Decision Log
- (Seeded starter) Initialized `app` JudgmentAsset baseline; awaiting first human verdict distillation.
