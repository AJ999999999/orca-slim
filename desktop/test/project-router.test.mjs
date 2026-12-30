import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { buildProjectAliases, detectProjectTarget, getBotMentionCandidates, getSlashCandidates } = await import(
  '../src/utils/projectRouter.ts'
)

const PROJECTS = [
  { id: 'p-orca', name: 'orca-slim', root_path: 'D:/Workspace/orca-slim', updated_at: 1 },
  { id: 'p-tm', name: 'Trademind2.0', root_path: 'D:/Workspace/Trademind2.0', updated_at: 1 },
  { id: 'p-side', name: 'SideJob', root_path: 'D:/Workspace/SideJob', updated_at: 1 },
  { id: 'p-llm', name: 'localLLM', root_path: 'D:/Workspace/localLLM', updated_at: 1 },
  { id: 'p-mem', name: 'MemoryCastle', root_path: 'D:/Workspace/MemoryCastle', updated_at: 1 },
]

describe('projectRouter multi-project slash & natural-language routing', () => {
  it('builds concise non-colliding short slugs for registered projects', () => {
    const aliases = buildProjectAliases(PROJECTS)
    const byId = Object.fromEntries(aliases.map((a) => [a.project.id, a.shortSlug]))
    assert.equal(byId['p-orca'], 'orca')
    assert.equal(byId['p-tm'], 'trademind')
    assert.equal(byId['p-side'], 'sidejob')
    assert.equal(byId['p-llm'], 'localllm')
    assert.equal(byId['p-mem'], 'memory')
  })

  it('routes leading /slash and @mention commands and strips the prefix token', () => {
    const r1 = detectProjectTarget('/orca fix diff pane error', PROJECTS, PROJECTS[3])
    assert.equal(r1.project?.id, 'p-orca')
    assert.equal(r1.cleanedPrompt, 'fix diff pane error')
    assert.equal(r1.source, 'slash')

    const r2 = detectProjectTarget('/trademind check stale bars', PROJECTS, PROJECTS[0])
    assert.equal(r2.project?.id, 'p-tm')
    assert.equal(r2.cleanedPrompt, 'check stale bars')
    assert.equal(r2.source, 'slash')

    const r3 = detectProjectTarget('@sidejob update docs', PROJECTS, PROJECTS[0])
    assert.equal(r3.project?.id, 'p-side')
    assert.equal(r3.cleanedPrompt, 'update docs')
    assert.equal(r3.source, 'at')
  })

  it('routes natural language mentions while keeping full prompt intact', () => {
    const r1 = detectProjectTarget('do something in trademind for paper bars', PROJECTS, PROJECTS[3])
    assert.equal(r1.project?.id, 'p-tm')
    assert.equal(r1.cleanedPrompt, 'do something in trademind for paper bars')
    assert.equal(r1.source, 'natural')

    const r2 = detectProjectTarget('fix bug in orca-slim sidebar', PROJECTS, PROJECTS[3])
    assert.equal(r2.project?.id, 'p-orca')
    assert.equal(r2.source, 'natural')
  })

  it('filters slash autocomplete candidates and falls back when unmatched', () => {
    assert.equal(getSlashCandidates('/', PROJECTS).length, 5)
    assert.deepEqual(
      getSlashCandidates('/tra', PROJECTS).map((c) => c.project.id),
      ['p-tm'],
    )
    assert.deepEqual(
      getSlashCandidates('/orc', PROJECTS).map((c) => c.project.id),
      ['p-orca'],
    )
    assert.equal(getSlashCandidates('/orca already typing', PROJECTS).length, 0)

    const fallback = detectProjectTarget('explain this error', PROJECTS, PROJECTS[0])
    assert.equal(fallback.project?.id, 'p-orca')
    assert.equal(fallback.source, 'default')
  })

  it('avoids colliding shortSlugs when two projects share a prefix', () => {
    const dupes = [
      { id: 'a', name: 'orca-slim', root_path: '/a', updated_at: 1 },
      { id: 'b', name: 'orca-web', root_path: '/b', updated_at: 1 },
    ]
    const aliases = buildProjectAliases(dupes)
    assert.notEqual(aliases[0].shortSlug, aliases[1].shortSlug)
  })

  it('supports /all cross-project scope and /ask read-only hint', () => {
    const all = detectProjectTarget('/all prune unused worktrees', PROJECTS, PROJECTS[0])
    assert.equal(all.scope, 'all')
    assert.equal(all.project, null)
    assert.equal(all.source, 'all')
    assert.equal(all.cleanedPrompt, 'prune unused worktrees')
    assert.equal(all.readOnlyHint, false)

    const askProj = detectProjectTarget('/ask /orca why did pipe fail?', PROJECTS, PROJECTS[3])
    assert.equal(askProj.readOnlyHint, true)
    assert.equal(askProj.project?.id, 'p-orca')
    assert.equal(askProj.cleanedPrompt, 'why did pipe fail?')

    const askFallback = detectProjectTarget('/ask analyze codebase status', PROJECTS, PROJECTS[3])
    assert.equal(askFallback.readOnlyHint, true)
    assert.equal(askFallback.project?.id, 'p-llm')
    assert.equal(askFallback.cleanedPrompt, 'analyze codebase status')
  })

  it('supports /jira support intake preset and extracts ticket keys', () => {
    const j1 = detectProjectTarget('/jira BILL-1420 why did invoice fail?', PROJECTS, PROJECTS[0])
    assert.equal(j1.isJiraIntake, true)
    assert.equal(j1.readOnlyHint, true)
    assert.equal(j1.jiraKey, 'BILL-1420')
    assert.equal(j1.cleanedPrompt, 'BILL-1420 why did invoice fail?')

    const j2 = detectProjectTarget('/jira /trademind TM-99 stale bars', PROJECTS, PROJECTS[0])
    assert.equal(j2.isJiraIntake, true)
    assert.equal(j2.readOnlyHint, true)
    assert.equal(j2.project?.id, 'p-tm')
    assert.equal(j2.jiraKey, 'TM-99')
    assert.equal(j2.cleanedPrompt, 'TM-99 stale bars')

    const autoKey = detectProjectTarget('Investigate ORCA-42 crash', PROJECTS, PROJECTS[0])
    assert.equal(autoKey.isJiraIntake, false)
    assert.equal(autoKey.jiraKey, 'ORCA-42')
  })

  it('routes @ea, @lead, and @worker personas natively in Helm', () => {
    const eaAll = detectProjectTarget('@ea /all clean unused worktrees', PROJECTS, PROJECTS[0])
    assert.equal(eaAll.botId, 'ea')
    assert.equal(eaAll.botToken, '@ea')
    assert.equal(eaAll.scope, 'all')
    assert.equal(eaAll.readOnlyHint, true)
    assert.equal(eaAll.cleanedPrompt, 'clean unused worktrees')

    const eaProj = detectProjectTarget('@ea /orca summarize status', PROJECTS, PROJECTS[3])
    assert.equal(eaProj.botId, 'ea')
    assert.equal(eaProj.readOnlyHint, true)
    assert.equal(eaProj.project?.id, 'p-orca')
    assert.equal(eaProj.cleanedPrompt, 'summarize status')

    const lead = detectProjectTarget('@lead /orca review architecture', PROJECTS, PROJECTS[3])
    assert.equal(lead.botId, 'lead')
    assert.equal(lead.readOnlyHint, false)
    assert.equal(lead.project?.id, 'p-orca')
    assert.equal(lead.cleanedPrompt, 'review architecture')

    const workerAfterProj = detectProjectTarget('/orca @worker fix login', PROJECTS, PROJECTS[3])
    assert.equal(workerAfterProj.botId, 'worker')
    assert.equal(workerAfterProj.readOnlyHint, false)
    assert.equal(workerAfterProj.project?.id, 'p-orca')
    assert.equal(workerAfterProj.cleanedPrompt, 'fix login')

    assert.equal(getBotMentionCandidates('@').length, 3)
    assert.deepEqual(
      getBotMentionCandidates('@ea').map((b) => b.id),
      ['ea'],
    )
    assert.deepEqual(
      getBotMentionCandidates('@wo').map((b) => b.id),
      ['worker'],
    )
    assert.equal(getBotMentionCandidates('@ea done').length, 0)
    assert.equal(getBotMentionCandidates('/orca').length, 0)
  })
})
