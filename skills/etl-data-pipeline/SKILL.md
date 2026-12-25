---
name: etl-data-pipeline
description: Python/SQL ETL transformations, 2-run idempotency verification, lineage blast-radius scanning, and synthetic review packs
traits: [etl, data, python, sql, pipeline]
bot_roles: [worker, data-builder]
path_globs: ["etl/**", "pipelines/**", "dbt/**", "sql/**"]
applies_when: Implementing or modifying batch data pipelines, schema evolutions, or backfill scripts
failure_boundary: Never drop/narrow columns silently, never use production PII in review packs, and always pass double-run idempotency
status: active
---

# Skill: `etl-data-pipeline`

## Rules
1. **Idempotency Required**: Every batch job change must pass a 2-run idempotency hash check on the seeded fixture (`run1_hash == run2_hash`).
2. **Zero Silent Schema Drops**: Removing, renaming, or narrowing a column type must flag every downstream lineage consumer and route to CEO `DecisionGate`.
3. **Synthetic Fixtures Only**: Measure row-count, null-%, and distinct-count deltas on synthetic seeded data — never production PII — and generate `etl-review.html`.
4. **Trust Boundary**: Never execute dynamic SQL/Python strings sourced from raw data rows.
