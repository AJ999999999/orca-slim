# Replatform 2026 Campaign — SKILL

> **Temporary Campaign (3–6 months)**. Coordinates the 50-app strangler-fig replatform across `cos`, `app`, `etl`, `cicd`, and `sre`, then archives cleanly after Month 6.

## Objectives
1. Migrate target `web`, `service`, and `etl` workloads in 4 waves using the strangler-fig pattern with zero unverified cutovers.
2. Enforce parity proof (`ui-review.html`, `api-review.html`, `etl-review.html`) + stateless `critic` review before every wave promotion.
3. Distill recurring replatform judgments into permanent bot `MEMORY.md` JudgmentAssets so permanent bots retain the lessons after the campaign is archived.

## Strangler-Fig Parity Checklist
- [ ] **Traffic / Shadow Parity**: Candidate endpoint or ETL output runs in shadow/seeded mode against baseline with diff <= threshold.
- [ ] **Contract & Schema Parity**: `oasdiff` / schema diff shows zero unapproved breaking changes; rollback SQL / view alias verified.
- [ ] **Idempotency & Rollback**: ETL double-run hash matches (`run1 == run2`); OpenShift route/ingress cutover can revert in < 5 minutes.
- [ ] **Observability**: `sre` confirms zero elevated 5xx, OOMKilled, or probe failures in dev/stage soak.
- [ ] **Human DecisionGate**: Cutover approved with `verdict.json` recorded.

## Clean Archive Criteria (Month 6)
The campaign is eligible for `archived` status when:
1. All 4 waves in `plan.yaml` have `status: completed` or explicitly `deferred` with a Jira follow-up.
2. Zero open `WorkItem`s remain tagged `campaign: replatform-2026`.
3. Every reusable lesson is distilled into `bots/*/MEMORY.md` and `evals/golden/cases/`.
4. `campaigns/replatform-2026/plan.yaml` is updated to `status: archived` and moved or marked read-only without affecting permanent bots.
