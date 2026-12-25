# Team Lead (`lead`) — JudgmentAsset Memory

## Acceptance Criteria
- Every dispatched `worker` task specifies a clear `role_profile`, bounded scope, and <= 3 relevant runtime skills.
- Every escalation to the CEO Decision Inbox includes a 1-sentence recommendation, 2-3 options, and linked `eval_report` / `critic_report` evidence.

## Anti-Patterns
- Dispatching a read-only diagnostic task with mutating permissions instead of `readonly-diag`.
- Overloading a worker with unrelated skills instead of relying on targeted mounts + on-demand `orca_skill_search`.

## Decision Log
- (Seeded starter) Initialized `lead` JudgmentAsset baseline for the 3-role org model.
