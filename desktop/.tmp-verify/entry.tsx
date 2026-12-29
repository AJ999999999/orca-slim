import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { DiffPanel } from '../src/components/diff/DiffPanel'
import { useWorkspaceStore } from '../src/stores/workspaceStore'
import type { WorktreeRecord } from '../src/rpc'

type RpcCall = { method: string; params: unknown }

const wt = (kind: WorktreeRecord['kind']): WorktreeRecord => ({
  id: `p1::D:/tmp/${kind}`,
  project_id: 'p1',
  kind,
  path: `D:/tmp/${kind}`,
  branch: kind === 'git_worktree' ? 'main' : null,
  archived_at: null,
  created_at: 1,
})

async function renderCase(kind: WorktreeRecord['kind']) {
  const record = wt(kind)
  const calls = (globalThis as unknown as { __rpcCalls: RpcCall[] }).__rpcCalls
  calls.length = 0
  useWorkspaceStore.setState({ worktrees: [record], activeWorktreeId: record.id })
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(<DiffPanel worktreeId={record.id} />)
  })
  await act(async () => {
    await Promise.resolve()
  })
  const html = container.innerHTML
  root.unmount()
  container.remove()
  return {
    kind,
    rpcCalls: calls.map((c) => c.method),
    hasNonGitState: html.includes('diff-panel-non-git'),
    mentionsPlainFolder: html.includes('plain folder'),
    showsErrorBanner: html.includes('error-banner'),
  }
}

export async function run() {
  return {
    folder: await renderCase('folder'),
    taskFolder: await renderCase('task_folder'),
    git: await renderCase('git_worktree'),
  }
}
