import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { DEFAULT_LAYOUT_V2, migrateLayoutV1ToV2, parsePersistedLayoutV2, useLayoutStore } = await import(
  '../src/stores/layoutStore.ts'
)

describe('layoutStore v1 -> v2.2 persistence migration', () => {
  it('migrates Build inspector tabs, theme, sidebar, and terminal dock cleanly', () => {
    const res = migrateLayoutV1ToV2({
      sidebarOpen: false,
      rightPaneOpen: true,
      rightPaneTab: 'editor',
      bottomPaneOpen: true,
      inboxExpanded: false,
      theme: 'light',
    })
    assert.equal(res.activeWorkspace, 'build')
    assert.equal(res.sidebarOpen, false)
    assert.equal(res.buildInspectorOpen, true)
    assert.equal(res.buildInspectorTab, 'editor')
    assert.equal(res.terminalDockOpen, true)
    assert.equal(res.theme, 'light')
  })

  it('migrates legacy control-plane tabs and workspaces into flow deck', () => {
    for (const legacy of ['home', 'mailbox', 'bots', 'triage', 'fleet', 'memory']) {
      const parsed = parsePersistedLayoutV2({ activeWorkspace: legacy })
      assert.equal(parsed.activeWorkspace, 'flow', `legacy ${legacy} should migrate to flow`)
    }
    assert.equal(
      migrateLayoutV1ToV2({ rightPaneOpen: true, rightPaneTab: 'inbox' }).activeWorkspace,
      'flow',
    )
    assert.equal(
      migrateLayoutV1ToV2({ rightPaneOpen: true, rightPaneTab: 'scorecard' }).activeWorkspace,
      'flow',
    )
    assert.equal(
      migrateLayoutV1ToV2({ inboxExpanded: true, rightPaneOpen: false }).activeWorkspace,
      'flow',
    )
  })

  it('rejects corrupt v2 values and retired sanguo theme safely with dark flow defaults', () => {
    const parsed = parsePersistedLayoutV2({
      activeWorkspace: 'invalid',
      triageTab: 123,
      buildInspectorTab: 'war-room',
      theme: 'sanguo',
      sidebarOpen: 'yes',
    })
    assert.deepEqual(parsed, DEFAULT_LAYOUT_V2)
    assert.equal(DEFAULT_LAYOUT_V2.activeWorkspace, 'flow')
    assert.equal(DEFAULT_LAYOUT_V2.buildInspectorTab, 'diff')
    assert.equal(DEFAULT_LAYOUT_V2.theme, 'dark')
  })

  it('toggles strictly between dark and light themes', () => {
    useLayoutStore.getState().setTheme('dark')
    assert.equal(useLayoutStore.getState().theme, 'dark')
    useLayoutStore.getState().toggleTheme()
    assert.equal(useLayoutStore.getState().theme, 'light')
    useLayoutStore.getState().toggleTheme()
    assert.equal(useLayoutStore.getState().theme, 'dark')
  })
})
