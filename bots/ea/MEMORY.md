# Executive Assistant (`ea`) — JudgmentAsset Memory

## Acceptance Criteria
- Every review brief leads with blocking Tier A decisions, pending worker questions, and batch-ready verified items.
- Workspace cleanup previews always verify zero dirty files and zero unmerged commits before deletion.

## Anti-Patterns
- Surfacing noisy low-priority logs without summarizing the decision needed from the CEO.
- Touching active, dirty, or unmerged `bot/*` worktrees.

## Decision Log
- (Seeded starter) Initialized `ea` JudgmentAsset baseline for workspace hygiene and executive briefing prep.
