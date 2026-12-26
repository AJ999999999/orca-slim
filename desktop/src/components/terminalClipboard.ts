export type TerminalClipboardAction = 'copy' | 'paste' | 'passthrough'

export interface TerminalKeyInput {
  key: string
  ctrlKey: boolean
  metaKey: boolean
  shiftKey: boolean
  altKey: boolean
}

/**
 * Classifies native OS terminal clipboard shortcuts so Windows/Linux users get
 * QuickEdit-style Ctrl+C (copy when text is selected, SIGINT when empty) and
 * Ctrl+V / Ctrl+Shift+V / Shift+Insert paste without killing active CLI tools.
 */
export function resolveTerminalKeyAction(
  ev: TerminalKeyInput,
  hasSelection: boolean,
  isMac: boolean,
): TerminalClipboardAction {
  const key = ev.key.toLowerCase()
  const primaryMod = isMac ? ev.metaKey && !ev.ctrlKey : ev.ctrlKey && !ev.metaKey

  if (primaryMod && !ev.altKey && key === 'c') {
    if (ev.shiftKey) return 'copy'
    if (hasSelection) return 'copy'
    return isMac ? 'copy' : 'passthrough'
  }

  if (!isMac && ev.ctrlKey && !ev.metaKey && !ev.altKey && !ev.shiftKey && key === 'insert') {
    return 'copy'
  }

  if (primaryMod && !ev.altKey && key === 'v') {
    return 'paste'
  }

  if (!ev.ctrlKey && !ev.metaKey && !ev.altKey && ev.shiftKey && key === 'insert') {
    return 'paste'
  }

  return 'passthrough'
}

/**
 * Native Windows Console / Windows Terminal right-click behavior:
 * copies when text is selected, otherwise pastes from clipboard.
 */
export function resolveTerminalContextMenuAction(hasSelection: boolean): 'copy' | 'paste' {
  return hasSelection ? 'copy' : 'paste'
}
