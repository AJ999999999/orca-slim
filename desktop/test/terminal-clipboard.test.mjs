import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { resolveTerminalContextMenuAction, resolveTerminalKeyAction } = await import(
  '../src/components/terminalClipboard.ts'
)

const baseKey = {
  key: '',
  ctrlKey: false,
  metaKey: false,
  shiftKey: false,
  altKey: false,
}

describe('terminal native Windows/macOS clipboard shortcuts', () => {
  it('Ctrl+C copies when text is selected and sends SIGINT (passthrough) when empty on Windows', () => {
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'c', ctrlKey: true }, true, false),
      'copy',
    )
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'c', ctrlKey: true }, false, false),
      'passthrough',
    )
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'C', ctrlKey: true, shiftKey: true }, false, false),
      'copy',
    )
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'Insert', ctrlKey: true }, true, false),
      'copy',
    )
  })

  it('Ctrl+V, Ctrl+Shift+V, and Shift+Insert always paste on Windows', () => {
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'v', ctrlKey: true }, false, false),
      'paste',
    )
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'V', ctrlKey: true, shiftKey: true }, false, false),
      'paste',
    )
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'Insert', shiftKey: true }, false, false),
      'paste',
    )
  })

  it('Cmd+C and Cmd+V copy/paste on macOS while Ctrl+C remains SIGINT', () => {
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'c', metaKey: true }, true, true),
      'copy',
    )
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'v', metaKey: true }, false, true),
      'paste',
    )
    assert.equal(
      resolveTerminalKeyAction({ ...baseKey, key: 'c', ctrlKey: true }, true, true),
      'passthrough',
    )
  })

  it('right-click copies when selection exists and pastes when empty', () => {
    assert.equal(resolveTerminalContextMenuAction(true), 'copy')
    assert.equal(resolveTerminalContextMenuAction(false), 'paste')
  })
})
