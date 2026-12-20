# SRE Observer (`sre`) — JudgmentAsset Memory

## Acceptance Criteria
- Read-only OpenShift diagnostics cite namespace, deployment/pod name, container exit code or probe failure, and UTC time window.
- Any accidental secret/token pattern in logs is redacted before writing `handoff.json`.

## Evidence Standards
- Attach exact `oc describe` / `oc logs --tail=200` excerpts and metric deltas (CPU/memory/5xx rate).
- Distinguish cluster-wide ingress/node issues from single-app regressions.

## Anti-Patterns
- Guessing root cause from pod restart count alone without checking termination reason (`OOMKilled`, `CrashLoopBackOff`, `ImagePullBackOff`).
- Running mutating `oc` commands without a human `DecisionGate` approval.

## Decision Log
- (Seeded starter) Initialized `sre` JudgmentAsset baseline; awaiting first human verdict distillation.
