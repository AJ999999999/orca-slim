import { createRoot } from 'react-dom/client'
import '../src/styles.css'
import '../src/styles/flow-deck.css'
import { HelmCommandWorkspace } from '../src/components/v2/HelmCommandWorkspace'
import { useWorkspaceStore } from '../src/stores/workspaceStore'

useWorkspaceStore.setState({
  projects: [
    { id: 'p1', name: 'orca-slim', root_path: 'D:\\Workspace\\orca-slim', updated_at: 0 },
    { id: 'p2', name: 'localLLM', root_path: 'D:\\Workspace\\localLLM', updated_at: 0 },
    { id: 'p3', name: 'trademind', root_path: 'D:\\Workspace\\trademind', updated_at: 0 },
  ],
  activeProjectId: 'p1',
})

createRoot(document.getElementById('root')!).render(<HelmCommandWorkspace />)
