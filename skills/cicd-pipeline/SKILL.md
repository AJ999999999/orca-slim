---
name: cicd-pipeline
description: GitLab CI/CD and build pipeline triage, flake vs regression separation, container/lockfile fixes, and release gate checks
traits: [gitlab-ci, ci, docker, build, release]
bot_roles: [worker, ci-builder]
path_globs: [".gitlab-ci.yml", ".github/workflows/**", "**/Dockerfile*", "**/*.dockerfile", "docker-compose*"]
applies_when: Diagnosing failed CI pipelines, flaky tests, container build regressions, or dependency/lockfile failures
failure_boundary: Never eval CI variables, expose masked tokens, bypass protected branches, or trigger production deploy jobs without DecisionGate
status: active
---

# Skill: `cicd-pipeline`

## Rules
0. **Composition**: Pairs with personal craft skill `deploy` (live parity, reference inventory, single-digest promotion); this skill adds Orca's worktree triage, secret redaction, and `DecisionGate` boundaries.
1. **Separate Flake from Regression**: Check the last 5 default-branch pipeline runs for the same job signature before attributing failure to a code diff.
2. **Reproduce Locally**: Reproduce deterministic build/lint/test failures inside the isolated worktree before proposing `.gitlab-ci.yml` or lockfile pins.
3. **No Secret Exposure**: Never print or copy masked CI variables, `.npmrc`/`.pypirc` tokens, or deploy keys into `handoff.json` or `review.html`.
4. **Escalation**: Modifying deployment stages, protected environment rules, container base images, or triggering prod deploys requires CEO `DecisionGate`.
