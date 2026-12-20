# Golden Eval Suite (`evals/golden`)

Golden cases capture real or starter human-calibrated judgment scenarios across `web`, `service`, and `etl` workloads.

## Structure
- `evals/schemas/`: Canonical JSON Schemas for `work-item`, `handoff`, `eval-report`, `critic-report`, `decision-gate`, and `verdict`.
- `evals/golden/cases/`: Starter and promoted golden cases (`web-*.json`, `service-*.json`, `etl-*.json`). When a human toggles **Save as Golden Case** in a Review Pack, the distilled case lands here.

## Scoring & Regression Rules
1. Every golden case defines a `work_item`, `eval_report`, `critic_report`, `decision_gate`, and `expected_verdict`.
2. A bot or critic regression suite passes only if:
   - `critic_session_id !== writer_session_id`
   - `critic_report.wrong_count > 0` blocks `review_ready`
   - `verdict.decision` and `pinnedComments` match the calibrated human expectation.
