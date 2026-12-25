import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { DEFAULT_LAYOUT_V2, migrateLayoutV1ToV2, parsePersistedLayoutV2, useLayoutStore } = await import(
  '../src/stores/layoutStore.ts'
)

describe('layoutStore v1 -> v2 persistence migration', () => {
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

  it('migrates legacy control-plane right-pane tabs into their dedicated workspaces', () => {
    assert.equal(
      migrateLayoutV1ToV2({ rightPaneOpen: true, rightPaneTab: 'inbox' }).activeWorkspace,
      'triage',
    )
    const outbox = migrateLayoutV1ToV2({ rightPaneOpen: true, rightPaneTab: 'outbox' })
    assert.equal(outbox.activeWorkspace, 'triage')
    assert.equal(outbox.triageTab, 'outbox')

    const review = migrateLayoutV1ToV2({ rightPaneOpen: true, rightPaneTab: 'review' })
    assert.equal(review.activeWorkspace, 'triage')
    assert.equal(review.triageTab, 'queue')

    const bots = migrateLayoutV1ToV2({ rightPaneOpen: true, rightPaneTab: 'scorecard' })
    assert.equal(bots.activeWorkspace, 'fleet')

    const vault = migrateLayoutV1ToV2({ rightPaneOpen: true, rightPaneTab: 'vault' })
    assert.equal(vault.activeWorkspace, 'memory')
    assert.equal(vault.memoryTab, 'vault')

    const expandedInbox = migrateLayoutV1ToV2({ inboxExpanded: true, rightPaneOpen: false })
    assert.equal(expandedInbox.activeWorkspace, 'triage')
    assert.equal(expandedInbox.triageTab, 'gates')
  })

  it('rejects corrupt v2 persisted values safely with defaults', () => {
    const parsed = parsePersistedLayoutV2({
      activeWorkspace: 'invalid',
      triageTab: 123,
      theme: 'neon',
      sidebarOpen: 'yes',
    })
    assert.deepEqual(parsed, DEFAULT_LAYOUT_V2)
  })

  it('keeps normal toggle strictly dark <-> light while app icon toggles hidden sanguo theme', () => {
    useLayoutStore.getState().setTheme('dark')
    assert.equal(useLayoutStore.getState().theme, 'dark')

    useLayoutStore.getState().toggleTheme()
    assert.equal(useLayoutStore.getState().theme, 'light')

    useLayoutStore.getState().toggleTheme()
    assert.equal(useLayoutStore.getState().theme, 'dark')

    // Click app icon -> enters hidden Sanguo campaign mode, remembers 'dark'
    useLayoutStore.getState().toggleSanguoTheme()
    assert.equal(useLayoutStore.getState().theme, 'sanguo')

    // Click app icon again -> restores 'dark'
    useLayoutStore.getState().toggleSanguoTheme()
    assert.equal(useLayoutStore.getState().theme, 'dark')

    // Switch to light, enter Sanguo, exit Sanguo -> restores 'light'
    useLayoutStore.getState().setTheme('light')
    useLayoutStore.getState().toggleSanguoTheme()
    assert.equal(useLayoutStore.getState().theme, 'sanguo')
    useLayoutStore.getState().toggleSanguoTheme()
    assert.equal(useLayoutStore.getState().theme, 'light')
  })
})
