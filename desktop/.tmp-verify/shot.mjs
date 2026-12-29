import http from 'node:http'
import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const DIST = path.resolve(here, '..', 'dist')
const OUT = path.resolve(here, '..', '..', 'artifacts', 'visual-check')

const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'application/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8', '.svg': 'image/svg+xml', '.png': 'image/png', '.woff2': 'font/woff2' }

const server = http.createServer((req, res) => {
  const urlPath = (req.url || '/').split('?')[0]
  let rel = urlPath === '/' ? 'index.html' : urlPath.replace(/^\/+/, '')
  let filePath = path.resolve(DIST, rel)
  if (!filePath.startsWith(DIST) || !fs.existsSync(filePath) || fs.statSync(filePath).isDirectory()) filePath = path.join(DIST, 'index.html')
  res.writeHead(200, { 'Content-Type': MIME[path.extname(filePath).toLowerCase()] || 'application/octet-stream' })
  fs.createReadStream(filePath).pipe(res)
})
await new Promise((r) => server.listen(0, '127.0.0.1', r))
const url = `http://127.0.0.1:${server.address().port}/`

const exe = [
  process.env.CHROME_PATH,
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
  'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe',
].filter(Boolean).find((p) => fs.existsSync(p))
if (!exe) throw new Error('no browser')

const port = 19222 + Math.floor(Math.random() * 1000)
const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'orca-nongit-'))
const browser = spawn(exe, ['--headless=new', '--disable-gpu', '--no-first-run', '--no-default-browser-check', '--disable-extensions', `--remote-debugging-port=${port}`, `--user-data-dir=${userDataDir}`, 'about:blank'], { stdio: 'ignore', windowsHide: true })

async function wsUrl() {
  for (let i = 0; i < 100; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/list`)
      const list = await res.json()
      const page = list.find((t) => t.type === 'page' && t.webSocketDebuggerUrl)
      if (page) return page.webSocketDebuggerUrl
    } catch {}
    await new Promise((r) => setTimeout(r, 150))
  }
  throw new Error('no cdp')
}

const ws = new WebSocket(await wsUrl())
let nextId = 1
const pending = new Map()
const events = []
await new Promise((res, rej) => { ws.addEventListener('open', res, { once: true }); ws.addEventListener('error', rej, { once: true }) })
ws.addEventListener('message', (ev) => {
  const msg = JSON.parse(String(ev.data))
  if (msg.id && pending.has(msg.id)) { const p = pending.get(msg.id); pending.delete(msg.id); msg.error ? p.reject(new Error(msg.error.message)) : p.resolve(msg.result) }
  else if (msg.method) events.push(msg)
})
const send = (method, params = {}) => new Promise((resolve, reject) => { const id = nextId++; pending.set(id, { resolve, reject }); ws.send(JSON.stringify({ id, method, params })) })

const stub = `
window.__rpcLog = [];
window.orca = {
  onEvent: () => () => {},
  onWindowState: () => () => {},
  rpc: async (method, params) => {
    window.__rpcLog.push(method);
    if (method === 'daemon.health') return { status: 'ok', version: '1.0.129', pid: 1, endpoint: '', active_ptys: 0, core_db_paused: false };
    if (method === 'project.list') return [{ id: 'p1', name: 'SideJob', root_path: 'D:/Workspace/SideJob', updated_at: 1 }];
    if (method === 'worktree.list') return [{ id: 'p1::D:/Workspace/SideJob', project_id: 'p1', kind: 'folder', path: 'D:/Workspace/SideJob', branch: null, archived_at: null, created_at: 1 }];
    if (method === 'session.list') return [];
    if (method === 'git.status' || method === 'git.diff' || method === 'git.branch_diff' || method === 'git.list_refs') throw new Error('git RPC must not run for folder worktrees: ' + method);
    return {};
  },
};
`

await send('Page.enable')
await send('Runtime.enable')
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false })
await send('Page.addScriptToEvaluateOnNewDocument', { source: stub })
const layout = { activeWorkspace: 'build', triageTab: 'gates', memoryTab: 'rules', fleetOverviewTab: 'bots', sidebarOpen: true, buildInspectorOpen: true, buildInspectorTab: 'diff', terminalDockOpen: false, terminalDockMaximized: false, theme: 'dark' }
await send('Page.navigate', { url })
await new Promise((r) => setTimeout(r, 800))
await send('Runtime.evaluate', { expression: `localStorage.setItem('orca.workbench.layout.v2', ${JSON.stringify(JSON.stringify(layout))}); true;` })
await send('Page.reload', { ignoreCache: true })
await new Promise((r) => setTimeout(r, 2500))

const probe = await send('Runtime.evaluate', {
  returnByValue: true,
  expression: `(() => {
    const el = document.querySelector('[data-testid="diff-panel-non-git"]');
    return {
      nonGitPresent: Boolean(el),
      text: el ? el.innerText : null,
      errorBanners: document.querySelectorAll('.error-banner').length,
      gitRpcAttempted: window.__rpcLog.filter((m) => m.startsWith('git.')),
    };
  })()`,
})
console.log(JSON.stringify(probe.result.value, null, 2))

const shot = await send('Page.captureScreenshot', { format: 'png' })
fs.mkdirSync(OUT, { recursive: true })
const outPath = path.join(OUT, 'verify-diff-non-git.png')
fs.writeFileSync(outPath, Buffer.from(shot.data, 'base64'))
console.log('SCREENSHOT', outPath)

ws.close()
server.close()
browser.kill()
process.exit(0)
