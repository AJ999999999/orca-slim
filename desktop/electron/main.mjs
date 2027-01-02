import { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, nativeTheme, session, shell } from 'electron'
import { spawn } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { DaemonConnection } from './daemon-connection.mjs'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const isWin = process.platform === 'win32'
const isMac = process.platform === 'darwin'
const isWindows11 = () => isWin && Number((os.release().split('.')[2]) || 0) >= 22000
const backgroundLaunch = process.env.ORCA_BACKGROUND_LAUNCH === '1'
const endpoint =
  process.env.ORCA_SLIM_RPC_ENDPOINT ||
  (isWin
    ? '\\\\.\\pipe\\orca-slim-daemon'
    : path.join(process.env.XDG_RUNTIME_DIR || os.tmpdir(), 'orca-slim-daemon.sock'))

let daemonProc = null
// In-memory 256-bit local UI capability token; never written to disk or leaked to workers/scripts.
const uiCapabilityToken =
  process.env.ORCA_UI_CAPABILITY_TOKEN?.trim() || crypto.randomBytes(32).toString('hex')

const devServerUrl = process.env.VITE_DEV_SERVER_URL || ''
const prodIndexUrl = pathToFileURL(path.join(__dirname, '../dist/index.html')).href

// srcdoc review-pack iframes inherit this policy, so script-src must allow inline; the iframe sandbox + per-pack CSP contain them.
function buildAppCsp() {
  const dev = Boolean(devServerUrl)
  const connect = dev ? "'self' ws://localhost:* ws://127.0.0.1:* http://localhost:* http://127.0.0.1:*" : "'self'"
  return [
    "default-src 'self'",
    "script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'",
    "style-src 'self' 'unsafe-inline'",
    "img-src 'self' data: blob:",
    "font-src 'self' data:",
    `connect-src ${connect}`,
    "worker-src 'self' blob:",
    "frame-src 'self' about:",
    "object-src 'none'",
    "base-uri 'self'",
    "form-action 'none'",
  ].join('; ')
}

function isAppUrl(url) {
  if (devServerUrl) {
    try { return new URL(url).origin === new URL(devServerUrl).origin } catch { return false }
  }
  return url.split('#')[0].split('?')[0] === prodIndexUrl
}

function isTrustedSender(event) {
  const win = BrowserWindow.fromWebContents(event.sender)
  return Boolean(win) && event.senderFrame === win.webContents.mainFrame
}

function assertTrustedSender(event) {
  if (!isTrustedSender(event)) throw new Error('Untrusted IPC sender frame')
}

function findDaemonBinary() {
  const exe = isWin ? 'orca-daemon.exe' : 'orca-daemon'
  const candidates = []
  if (app.isPackaged && process.resourcesPath) {
    candidates.push(path.join(process.resourcesPath, 'bin', exe))
  }
  candidates.push(
    path.resolve(__dirname, '../../target/release', exe),
    path.resolve(__dirname, '../../target/debug', exe),
  )
  return candidates.find((p) => fs.existsSync(p)) || exe
}

function broadcastEvent(method, params) {
  for (const win of BrowserWindow.getAllWindows()) {
    if (!win.isDestroyed()) win.webContents.send('orca:event', { method, params })
  }
}

function spawnDaemonProcess() {
  if (daemonProc && daemonProc.exitCode === null && !daemonProc.killed) return
  const args = ['--endpoint', endpoint]
  if (process.env.ORCA_SLIM_DATA_DIR) args.push('--data-dir', process.env.ORCA_SLIM_DATA_DIR)
  const env = { ...process.env, ORCA_UI_CAPABILITY_TOKEN: uiCapabilityToken }
  if (app.isPackaged && process.resourcesPath) {
    const configRoot = path.join(process.resourcesPath, 'config')
    if (!env.ORCA_CONFIG_ROOT && fs.existsSync(configRoot)) env.ORCA_CONFIG_ROOT = configRoot
    const evalsRoot = path.join(configRoot, 'evals')
    if (!env.ORCA_EVALS_ROOT && fs.existsSync(evalsRoot)) env.ORCA_EVALS_ROOT = evalsRoot
  } else {
    const repoRoot = path.resolve(__dirname, '../..')
    if (!env.ORCA_CONFIG_ROOT && fs.existsSync(path.join(repoRoot, 'bots'))) {
      env.ORCA_CONFIG_ROOT = repoRoot
    }
    if (!env.ORCA_EVALS_ROOT && fs.existsSync(path.join(repoRoot, 'evals'))) {
      env.ORCA_EVALS_ROOT = path.join(repoRoot, 'evals')
    }
  }
  daemonProc = spawn(findDaemonBinary(), args, { stdio: 'ignore', windowsHide: true, env })
  daemonProc.once('exit', () => { daemonProc = null })
}

function probeDaemonCapStatus() {
  return new Promise((resolve) => {
    const sock = net.createConnection(endpoint)
    let done = false
    let buf = ''
    let valid = null
    let pid = null
    const finish = (res) => {
      if (!done) {
        done = true
        sock.destroy()
        resolve(res)
      }
    }
    sock.setTimeout(600, () => finish({ alive: false, valid: false, pid: null }))
    sock.once('error', () => finish({ alive: false, valid: false, pid: null }))
    sock.once('connect', () => {
      sock.write(
        JSON.stringify({
          jsonrpc: '2.0',
          id: 1,
          method: 'system.verify_cap',
          params: {},
          cap_token: uiCapabilityToken,
        }) + '\n',
      )
    })
    sock.on('data', (chunk) => {
      buf += chunk.toString('utf8')
      for (let idx = buf.indexOf('\n'); idx !== -1; idx = buf.indexOf('\n')) {
        const line = buf.slice(0, idx).trim()
        buf = buf.slice(idx + 1)
        if (!line) continue
        let msg
        try {
          msg = JSON.parse(line)
        } catch {
          continue
        }
        if (msg.id === 1) {
          if (msg.error) {
            valid = false
          } else {
            valid = Boolean(msg.result?.valid)
          }
          if (valid) {
            finish({ alive: true, valid: true, pid: null })
            return
          }
          sock.write(
            JSON.stringify({
              jsonrpc: '2.0',
              id: 2,
              method: 'system.health',
              params: {},
            }) + '\n',
          )
        } else if (msg.id === 2) {
          pid = typeof msg.result?.pid === 'number' ? msg.result.pid : null
          finish({ alive: true, valid: false, pid })
          return
        }
      }
    })
  })
}

async function ensureDaemonRunning() {
  const probe = await probeDaemonCapStatus()
  if (probe.alive && probe.valid) return true
  if (probe.alive && !probe.valid) {
    if (Number.isInteger(probe.pid) && probe.pid > 0 && probe.pid !== process.pid) {
      try {
        process.kill(probe.pid)
      } catch {}
    }
    await new Promise((r) => setTimeout(r, 300))
  }
  spawnDaemonProcess()
  for (let i = 0; i < 30; i++) {
    await new Promise((r) => setTimeout(r, 100))
    const recheck = await probeDaemonCapStatus()
    if (recheck.alive && recheck.valid) return true
  }
  return false
}

const daemon = new DaemonConnection({
  endpoint,
  ensureDaemonRunning,
  onEvent: broadcastEvent,
  capToken: uiCapabilityToken,
})

function buildAppMenu() {
  const runCmd = (id) => () => broadcastEvent('menu.command', { id })
  const template = [
    ...(isMac ? [{ role: 'appMenu' }] : []),
    {
      label: 'File',
      submenu: [
        { label: 'Open Project Folder...', accelerator: 'CmdOrCtrl+O', click: runCmd('workbench.openProjectFolder') },
        { label: 'Workspace Settings...', accelerator: 'CmdOrCtrl+,', click: runCmd('workbench.openSettings') },
        { type: 'separator' },
        isMac ? { role: 'close' } : { role: 'quit' },
      ],
    },
    { role: 'editMenu' },
    {
      label: 'View',
      submenu: [
        { label: 'Command Palette...', accelerator: 'CmdOrCtrl+K', click: runCmd('workbench.toggleCommandPalette') },
        { type: 'separator' },
        { label: 'Flow Deck', accelerator: 'CmdOrCtrl+1', click: runCmd('workspace.flow') },
        { label: 'Focus Workbench', accelerator: 'CmdOrCtrl+2', click: runCmd('workspace.build') },
        { label: 'Campaign Live DAG', accelerator: 'CmdOrCtrl+3', click: runCmd('workbench.toggleDagDrawer') },
        { label: 'All Copilot Sessions...', click: runCmd('sessions.openAllCopilot') },
        { type: 'separator' },
        { label: 'Toggle Sidebar', accelerator: 'CmdOrCtrl+B', click: runCmd('workbench.toggleSidebar') },
        { label: 'Toggle Terminal Dock', accelerator: 'CmdOrCtrl+`', click: runCmd('workbench.toggleTerminal') },
        { label: 'Toggle Diff Inspector', accelerator: 'CmdOrCtrl+Shift+D', click: runCmd('workbench.toggleDiff') },
        { label: 'Toggle File Editor', accelerator: 'CmdOrCtrl+Shift+E', click: runCmd('workbench.toggleEditor') },
        { type: 'separator' },
        { role: 'reload' },
        { role: 'toggleDevTools' },
      ],
    },
    { role: 'windowMenu' },
  ]
  Menu.setApplicationMenu(Menu.buildFromTemplate(template))
}

function resolveAppIcon() {
  const candidates = isWin
    ? [
        path.join(__dirname, '../build/icon.ico'),
        path.join(__dirname, '../build/icon.png'),
        path.join(__dirname, '../dist/icon.png'),
      ]
    : [
        path.join(__dirname, '../build/icon.png'),
        path.join(__dirname, '../dist/icon.png'),
      ]
  return candidates.find((p) => fs.existsSync(p))
}

function createWindow() {
  const initialMode = nativeTheme.shouldUseDarkColors ? 'dark' : 'light'
  const win = new BrowserWindow({
    width: 1320,
    height: 860,
    show: !backgroundLaunch,
    backgroundColor: initialMode === 'light' ? '#eaf0f8' : '#080c14',
    autoHideMenuBar: isWin,
    ...(isWin
      ? {
          titleBarStyle: 'hidden',
          titleBarOverlay: {
            color: '#00000000',
            symbolColor: initialMode === 'light' ? '#0f172a' : '#e2e8f0',
            height: 38,
          },
          ...(isWindows11() ? { backgroundMaterial: 'mica' } : {}),
        }
      : {}),
    ...(isMac
      ? {
          titleBarStyle: 'hiddenInset',
          trafficLightPosition: { x: 12, y: 12 },
          vibrancy: 'under-window',
        }
      : {}),
    title: 'Orca Slim',
    icon: resolveAppIcon(),
    webPreferences: {
      preload: path.join(__dirname, 'preload.mjs'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: false,
    },
  })
  if (isWin) win.setMenuBarVisibility(false)
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:\/\//i.test(url)) void shell.openExternal(url)
    return { action: 'deny' }
  })
  win.webContents.on('will-navigate', (event, url) => {
    if (isAppUrl(url)) return
    event.preventDefault()
    if (/^https?:\/\//i.test(url)) void shell.openExternal(url)
  })
  win.webContents.on('will-attach-webview', (event) => event.preventDefault())
  const sendWindowState = () => {
    if (!win.isDestroyed()) {
      win.webContents.send('orca:window-state', {
        maximized: win.isMaximized(),
        platform: process.platform,
        titleBarOverlay: isWin,
      })
    }
  }
  win.on('maximize', sendWindowState)
  win.on('unmaximize', sendWindowState)
  win.webContents.on('did-finish-load', () => {
    win.webContents.send('orca:event', { method: 'bridge.status', params: { state: daemon.state } })
    sendWindowState()
  })
  if (process.env.VITE_DEV_SERVER_URL) win.loadURL(process.env.VITE_DEV_SERVER_URL)
  else win.loadFile(path.join(__dirname, '../dist/index.html'))
}

ipcMain.handle('orca:rpc', (event, method, params) => {
  assertTrustedSender(event)
  return daemon.call(method, params)
})

ipcMain.handle('orca:pickDirectory', async (event, opts = {}) => {
  assertTrustedSender(event)
  const win = BrowserWindow.fromWebContents(event.sender) ?? undefined
  const res = await dialog.showOpenDialog(win, {
    title: opts.title || 'Select Folder',
    defaultPath: opts.defaultPath || undefined,
    properties: ['openDirectory', 'createDirectory'],
  })
  return res.canceled ? null : (res.filePaths[0] ?? null)
})

ipcMain.handle('orca:pickFile', async (event, opts = {}) => {
  assertTrustedSender(event)
  const win = BrowserWindow.fromWebContents(event.sender) ?? undefined
  const res = await dialog.showOpenDialog(win, {
    title: opts.title || 'Select File',
    defaultPath: opts.defaultPath || undefined,
    filters: opts.filters || undefined,
    properties: ['openFile'],
  })
  return res.canceled ? null : (res.filePaths[0] ?? null)
})

ipcMain.handle('orca:revealInExplorer', async (event, targetPath) => {
  assertTrustedSender(event)
  if (!targetPath || typeof targetPath !== 'string' || !path.isAbsolute(targetPath)) return false
  if (fs.existsSync(targetPath) && fs.statSync(targetPath).isFile()) {
    shell.showItemInFolder(targetPath)
    return true
  }
  return (await shell.openPath(targetPath)) === ''
})

ipcMain.handle('orca:openExternal', async (event, url) => {
  assertTrustedSender(event)
  if (typeof url === 'string' && /^https?:\/\//i.test(url)) {
    await shell.openExternal(url)
    return true
  }
  return false
})

ipcMain.handle('orca:copyText', (event, text) => {
  assertTrustedSender(event)
  if (typeof text === 'string') clipboard.writeText(text)
  return true
})

ipcMain.handle('orca:readText', (event) => {
  assertTrustedSender(event)
  return clipboard.readText()
})

ipcMain.handle('orca:setThemeChrome', (event, theme) => {
  assertTrustedSender(event)
  const mode = theme === 'light' ? 'light' : 'dark'
  nativeTheme.themeSource = mode
  const win = BrowserWindow.fromWebContents(event.sender)
  if (win && !win.isDestroyed()) {
    try {
      win.setBackgroundColor(mode === 'light' ? '#eaf0f8' : '#080c14')
    } catch {}
    if (isWin) {
      try {
        win.setTitleBarOverlay({
          color: '#00000000',
          symbolColor: mode === 'light' ? '#0f172a' : '#e2e8f0',
          height: 38,
        })
      } catch {}
    }
  }
  return true
})

app.whenReady().then(async () => {
  const appCsp = buildAppCsp()
  session.defaultSession.webRequest.onHeadersReceived((details, callback) => {
    if (!isAppUrl(details.url)) return callback({})
    const responseHeaders = { ...details.responseHeaders }
    for (const k of Object.keys(responseHeaders)) {
      if (k.toLowerCase() === 'content-security-policy') delete responseHeaders[k]
    }
    responseHeaders['Content-Security-Policy'] = [appCsp]
    callback({ responseHeaders })
  })
  buildAppMenu()
  await ensureDaemonRunning()
  try { await daemon.connect() } catch { daemon.scheduleReconnect() }
  createWindow()
})

app.on('activate', () => {
  if (BrowserWindow.getAllWindows().length === 0) createWindow()
})

app.on('window-all-closed', async () => {
  daemon.shuttingDown = true
  if (daemonProc) {
    try { await daemon.call('daemon.shutdown', {}, 1500) } catch { daemonProc?.kill() }
  }
  daemon.dispose()
  if (!isMac) app.quit()
})
