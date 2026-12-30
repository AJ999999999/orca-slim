import { contextBridge, ipcRenderer } from 'electron'

// Duplex RPC, server-push events, and native OS dialog/shell bridge.
contextBridge.exposeInMainWorld('orca', {
  rpc: (method, params = {}) => ipcRenderer.invoke('orca:rpc', method, params),
  onEvent: (cb) => {
    const handler = (_event, payload) => cb(payload)
    ipcRenderer.on('orca:event', handler)
    return () => ipcRenderer.removeListener('orca:event', handler)
  },
  onWindowState: (cb) => {
    const handler = (_event, payload) => cb(payload)
    ipcRenderer.on('orca:window-state', handler)
    return () => ipcRenderer.removeListener('orca:window-state', handler)
  },
  pickDirectory: (opts = {}) => ipcRenderer.invoke('orca:pickDirectory', opts),
  pickFile: (opts = {}) => ipcRenderer.invoke('orca:pickFile', opts),
  revealInExplorer: (targetPath) => ipcRenderer.invoke('orca:revealInExplorer', targetPath),
  openExternal: (url) => ipcRenderer.invoke('orca:openExternal', url),
  copyText: (text) => ipcRenderer.invoke('orca:copyText', text),
  readText: () => ipcRenderer.invoke('orca:readText'),
  setThemeChrome: (theme) => ipcRenderer.invoke('orca:setThemeChrome', theme),
})
