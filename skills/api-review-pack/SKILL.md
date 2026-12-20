# Skill: `api-review-pack`

Generate a 100% self-contained `api-review.html` artifact for `service` WorkItems using deterministic seeded database/HTTP fixtures.

## Inputs
- `work_item_id`, `app_id`, `title`, `summary`
- `openapi[]`: endpoint diffs (`method`, `path`, `classification: breaking | non_breaking | deprecated`, `summary`)
- `httpSamples[]`: deterministic request, `statusBefore`/`statusAfter`, `responseBefore`/`responseAfter` JSON
- `sql`: `migration`, `rollback`, `explainBefore`, `explainAfter`
- `perf`: `p95Ms`, `memoryMb`, `rps` (`baseline` vs `candidate`)
- Automated checks and optional `DecisionGate` options.

## Deterministic Seeded Fixture Steps
1. Boot an ephemeral database seeded with synthetic data (`fixtures/*_seed.sql`) and run forward migration + rollback dry-run.
2. Capture `EXPLAIN` plans before and after migration on representative queries.
3. Diff baseline vs candidate OpenAPI specs (`oasdiff`), replay deterministic HTTP sample requests, and run bounded local load smoke (`p95Ms`, `memoryMb`, `rps`).
4. Write the spec JSON and run:
   `node scripts/review-packs/generate_pack.mjs --kind api --in <spec.json> --out <run_dir>/review.html`

## Outputs
- `<run_dir>/review.html` (`api-review.html`) with OpenAPI diff table, HTTP JSON diff, SQL migration + `EXPLAIN` delta + rollback SQL, perf cards, and `orca:review:*` `postMessage` contract.

## Acceptance Criteria
- Every SQL migration includes non-empty `rollback` SQL and `EXPLAIN` before/after comparison.
- Any `breaking` OpenAPI change is surfaced with a `danger` chip and explicit `DecisionGate` option.
- Zero `http://`/`https://` URLs and zero real tokens/credentials in the generated HTML.

## Self-Checks
- Run `node --test scripts/review-packs/test_packs.mjs` after template changes.
- Verify `<run_dir>/review.html` size < 24 MiB.
