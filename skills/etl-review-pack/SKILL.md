---
name: etl-review-pack
description: Generate self-contained etl-review.html packs with schema diff, row/null/distinct deltas, 2-run idempotency hashes, and downstream lineage blast radius
traits: [etl, data, python, sql, lineage, review-pack]
bot_roles: [worker, data-builder]
path_globs: ["etl/**", "pipelines/**", "dbt/**", "sql/**"]
applies_when: Presenting batch ETL pipeline or warehouse schema changes for CEO DecisionGate review
failure_boundary: Require run1Hash === run2Hash idempotency proof, synthetic fixtures only (zero PII), and downstream lineage for column drops
status: active
---

# Skill: `etl-review-pack`

Generate a 100% self-contained `etl-review.html` artifact for `etl` WorkItems using deterministic seeded partition fixtures.

## Inputs
- `work_item_id`, `app_id`, `title`, `summary`
- `schema.baseline` and `schema.candidate` column lists (`{ name, type, nullable }`)
- `metrics`: `rowCount`, `nullPct[]`, `distinctCount[]` (`baseline` vs `candidate`)
- `idempotency`: `{ run1Hash, run2Hash, equal }`
- `sampleRows[]` (top-N changed rows from synthetic/seeded fixture only — zero prod PII)
- `lineage[]` (downstream consumers with `impact: high | warn | info`)
- Automated checks and optional `DecisionGate` options.

## Deterministic Seeded Fixture Steps
1. Run the baseline and candidate Python ETL job against the synthetic partition fixture (e.g. `fixtures/orders_2026_04_01.parquet`).
2. Execute the candidate pipeline **twice** on the same clean output path/state and hash the sorted output (`run1Hash`, `run2Hash`) to prove idempotency.
3. Extract schema diff, row/null/distinct metrics, top-N changed synthetic rows, and downstream lineage references.
4. Write the spec JSON and run:
   `node scripts/review-packs/generate_pack.mjs --kind etl --in <spec.json> --out <run_dir>/review.html`

## Outputs
- `<run_dir>/review.html` (`etl-review.html`) with schema diff table, comparison bars, idempotency badge, sample rows, lineage blast radius, and `orca:review:*` `postMessage` contract.

## Acceptance Criteria
- `idempotency.equal === true` (`run1Hash === run2Hash`).
- Every removed or type-narrowed column has its downstream consumers listed in `lineage`.
- Zero production PII and zero `http://`/`https://` URLs in the generated HTML.

## Self-Checks
- Run `node --test scripts/review-packs/test_packs.mjs` after template changes.
- Verify `<run_dir>/review.html` size < 24 MiB.
