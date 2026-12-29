import { JSDOM } from 'jsdom'

const dom = new JSDOM('<!doctype html><html><body></body></html>', { url: 'http://localhost/' })
const { window } = dom

globalThis.window = window
globalThis.document = window.document
Object.defineProperty(globalThis, 'navigator', { value: window.navigator, configurable: true })
globalThis.HTMLElement = window.HTMLElement
globalThis.Element = window.Element
globalThis.Node = window.Node
globalThis.Event = window.Event
globalThis.MutationObserver = window.MutationObserver
globalThis.getComputedStyle = window.getComputedStyle
globalThis.requestAnimationFrame = (cb) => setTimeout(() => cb(Date.now()), 0)
globalThis.cancelAnimationFrame = (id) => clearTimeout(id)
globalThis.IS_REACT_ACT_ENVIRONMENT = true

const rpcCalls = []
globalThis.__rpcCalls = rpcCalls
window.orca = {
  rpc: async (method, params) => {
    rpcCalls.push({ method, params })
    if (method === 'git.status') return { worktree_id: 'x', branch: 'main', upstream: null, ahead: 0, behind: 0, staged: [], unstaged: [], untracked: [], conflicted: [] }
    if (method === 'git.diff' || method === 'git.branch_diff') return { raw_unified: '', truncated: false }
    if (method === 'git.list_refs') return []
    if (method === 'diff_comment.list') return []
    return {}
  },
}

const mod = await import('./bundle.mjs')
const result = await mod.run()
console.log(JSON.stringify(result, null, 2))

const ok =
  result.folder.rpcCalls.length === 0 &&
  result.folder.hasNonGitState &&
  result.folder.mentionsPlainFolder &&
  !result.folder.showsErrorBanner &&
  result.taskFolder.rpcCalls.length === 0 &&
  result.taskFolder.hasNonGitState &&
  result.git.rpcCalls.includes('git.status') &&
  !result.git.hasNonGitState

console.log(ok ? 'VERIFY_PASS' : 'VERIFY_FAIL')
process.exit(ok ? 0 : 1)
