# CI/CD Engineer (`cicd`) — JudgmentAsset Memory

## Acceptance Criteria
- Every pipeline failure classification separates deterministic regression from infrastructure/runner flake using the last 5 default-branch runs.
- Proposed `.gitlab-ci.yml` or dependency fixes pass local/worktree reproduction before `critic_review`.

## Evidence Standards
- Include GitLab job ID/stage, exact exit code, and minimal failing command output.
- Never include masked CI variables or registry tokens in `handoff.json`.

## Anti-Patterns
- Retrying a deterministic test failure 3 times and calling it a flake.
- Disabling lint, typecheck, or security scan jobs to make a pipeline green.

## Decision Log
- (Seeded starter) Initialized `cicd` JudgmentAsset baseline; awaiting first human verdict distillation.
