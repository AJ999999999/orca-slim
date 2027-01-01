#!/usr/bin/env node
/**
 * Orca Slim Automated Design-Token & Rendered Visual Audit (v2.2 Duoasa Liquid Glass)
 *
 * 1. Verifies CSS stylesheets obey DESIGN.md tokens (no raw px font-size/border-radius/spacing).
 * 2. Serves built `desktop/dist` on a local ephemeral port.
 * 3. Drives headless Chrome/Edge via CDP (strictly hidden, never steals desktop focus).
 * 4. Captures screenshots across Desktop (1440x900 dark/light), all 6 Flow Card kinds,
 *    Focus Workbench, Campaign Live DAG drawer, Settings & Sessions split modal,
 *    Compact Desktop (1024x768), and Mobile (390x844 dark/light).
 * 5. Enforces DOM geometry, Duoasa tokens, Zero Glass-on-Glass nesting, and mobile nav invariants.
 */
import http from 'node:http'
import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const REPO_ROOT = path.resolve(__dirname, '..')
const DIST_DIR = path.join(REPO_ROOT, 'desktop', 'dist')
const STYLES_DIR = path.join(REPO_ROOT, 'desktop', 'src')

const args = process.argv.slice(2)
const outIdx = args.indexOf('--out')
const OUT_DIR =
  outIdx >= 0 && args[outIdx + 1]
    ? path.resolve(args[outIdx + 1])
    : path.join(REPO_ROOT, 'artifacts', 'visual-check')

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.mjs': 'application/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.json': 'application/json; charset=utf-8',
}

function checkCssTokenCompliance() {
  const cssFiles = [
    path.join(STYLES_DIR, 'styles.css'),
    path.join(STYLES_DIR, 'styles', 'harmony.css'),
    path.join(STYLES_DIR, 'styles', 'acp.css'),
    path.join(STYLES_DIR, 'styles', 'v2-mailbox.css'),
    path.join(STYLES_DIR, 'styles', 'flow-deck.css'),
  ]
  const violations = []
  for (const file of cssFiles) {
    if (!fs.existsSync(file)) continue
    const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/)
    lines.forEach((line, idx) => {
      const trimmed = line.trim()
      if (trimmed.startsWith('/*') || trimmed.startsWith('*') || trimmed.startsWith('--')) return
      if (/font-size:\s*[0-9.]+(px|rem)\b/.test(trimmed)) {
        violations.push(`${path.basename(file)}:${idx + 1} raw font-size -> ${trimmed}`)
      }
      if (/border-radius:\s*[0-9.]+(px|rem|%)\b/.test(trimmed)) {
        violations.push(`${path.basename(file)}:${idx + 1} raw border-radius -> ${trimmed}`)
      }
      if (/(?:^|\s)(?:(?:padding|margin)(?:-(?:top|right|bottom|left|inline|block))?|gap|row-gap|column-gap):\s*[^;{}]*[1-9][0-9.]*px\b/.test(trimmed) && !trimmed.includes('calc(') && !trimmed.includes('env(')) {
        violations.push(`${path.basename(file)}:${idx + 1} raw spacing -> ${trimmed}`)
      }
    })
  }
  return violations
}

function findBrowserExecutable() {
  const candidates = [
    process.env.CHROME_PATH,
    'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
    'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe',
    'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
    'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe',
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ].filter(Boolean)
  for (const c of candidates) {
    if (fs.existsSync(c)) return c
  }
  return null
}

function startStaticServer(rootDir) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const urlPath = (req.url || '/').split('?')[0]
      let rel = urlPath === '/' ? 'index.html' : urlPath.replace(/^\/+/, '')
      let filePath = path.resolve(rootDir, rel)
      if (!filePath.startsWith(rootDir)) {
        res.writeHead(403)
        res.end('Forbidden')
        return
      }
      if (!fs.existsSync(filePath) || fs.statSync(filePath).isDirectory()) {
        filePath = path.join(rootDir, 'index.html')
      }
      const ext = path.extname(filePath).toLowerCase()
      res.writeHead(200, { 'Content-Type': MIME[ext] || 'application/octet-stream' })
      fs.createReadStream(filePath).pipe(res)
    })
    server.on('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address()
      resolve({ server, url: `http://127.0.0.1:${addr.port}/` })
    })
  })
}

async function waitForCdpEndpoint(port, timeoutMs = 15000) {
  const start = Date.now()
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/list`)
      if (res.ok) {
        const list = await res.json()
        const page = list.find((t) => t.type === 'page' && t.webSocketDebuggerUrl)
        if (page) return page.webSocketDebuggerUrl
      }
    } catch {
      // retry until ready
    }
    await new Promise((r) => setTimeout(r, 150))
  }
  throw new Error('Timed out waiting for headless browser CDP endpoint')
}

class CdpClient {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl)
    this.nextId = 1
    this.pending = new Map()
    this.events = []
    this.ready = new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true })
      this.ws.addEventListener('error', reject, { once: true })
    })
    this.ws.addEventListener('message', (ev) => {
      const msg = JSON.parse(String(ev.data))
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id)
        this.pending.delete(msg.id)
        if (msg.error) reject(new Error(msg.error.message || JSON.stringify(msg.error)))
        else resolve(msg.result)
      } else if (msg.method) {
        this.events.push(msg)
      }
    })
  }
  async send(method, params = {}) {
    await this.ready
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject })
      this.ws.send(JSON.stringify({ id, method, params }))
    })
  }
  close() {
    try {
      this.ws.close()
    } catch {
      // ignore
    }
  }
}

async function captureScenario(cdp, url, scenario) {
  await cdp.send('Emulation.setDeviceMetricsOverride', {
    width: scenario.width,
    height: scenario.height,
    deviceScaleFactor: scenario.scale ?? 1,
    mobile: Boolean(scenario.mobile),
  })
  const layoutState = {
    activeWorkspace: scenario.workspace || 'flow',
    triageTab: 'gates',
    memoryTab: 'rules',
    fleetOverviewTab: 'bots',
    sidebarOpen: scenario.sidebarOpen ?? !scenario.mobile,
    buildInspectorOpen: Boolean(scenario.inspectorOpen),
    buildInspectorTab: 'diff',
    terminalDockOpen: false,
    terminalDockMaximized: false,
    theme: scenario.theme || 'dark',
  }
  const targetUrl = scenario.query ? `${url}${scenario.query}` : url
  await cdp.send('Page.navigate', { url: targetUrl })
  await new Promise((r) => setTimeout(r, 700))

  // Seed persisted layout & theme (strictly .dark / .light), then reload cleanly.
  await cdp.send('Runtime.evaluate', {
    expression: `
      localStorage.setItem('orca.workbench.layout.v2', ${JSON.stringify(JSON.stringify(layoutState))});
      document.documentElement.classList.toggle('dark', ${scenario.theme === 'dark'});
      document.documentElement.classList.toggle('light', ${scenario.theme === 'light'});
    `,
  })
  cdp.events = []
  await cdp.send('Page.reload', { ignoreCache: true })
  await new Promise((r) => setTimeout(r, 900))
  await cdp.send('Runtime.evaluate', {
    awaitPromise: true,
    expression: `document.fonts ? document.fonts.ready.then(() => true) : Promise.resolve(true)`,
  })

  const evalRes = await cdp.send('Runtime.evaluate', {
    returnByValue: true,
    expression: `(() => {
      const rootStyle = getComputedStyle(document.documentElement);
      const tokensOk = [
        '--radius-xl',
        '--lg-inset-matte',
        '--lg-glass-ctrl-bg',
        '--space-1',
        '--space-4',
        '--text-sm',
        '--control-h-md',
      ].every((k) => rootStyle.getPropertyValue(k).trim().length > 0);
      const docOverflow = document.documentElement.scrollWidth - window.innerWidth;
      const bodyOverflow = document.body.scrollWidth - window.innerWidth;
      const topbar = document.querySelector('[data-testid="workbench-topbar"]')?.getBoundingClientRect();
      const shell = document.querySelector('[data-testid="workbench-shell"]')?.getBoundingClientRect();
      const mobileBottomNav = document.querySelector('[data-testid="mobile-bottom-nav"]')?.getBoundingClientRect();
      const errorBoundaries = document.querySelectorAll('[data-testid="panel-error-boundary"]').length;

      // Zero Glass-on-Glass check: count elements with backdrop-filter nested inside another blurred ancestor.
      let nestedGlass = 0;
      const blurred = [];
      for (const el of document.querySelectorAll('*')) {
        const s = getComputedStyle(el);
        const bf = s.backdropFilter || s.webkitBackdropFilter || 'none';
        if (bf !== 'none' && el.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0) {
          blurred.push(el);
        }
      }
      for (const el of blurred) {
        let p = el.parentElement;
        while (p) {
          if (blurred.includes(p)) {
            nestedGlass += 1;
            break;
          }
          p = p.parentElement;
        }
      }

      const isInsideScrollContainer = (el) => {
        let p = el.parentElement;
        while (p && p !== document.body) {
          const ox = getComputedStyle(p).overflowX;
          if (ox === 'auto' || ox === 'scroll' || ox === 'hidden') {
            if (p.getBoundingClientRect().right <= window.innerWidth + 2) return true;
          }
          p = p.parentElement;
        }
        return false;
      };

      const clipped = [];
      for (const el of document.querySelectorAll('button, .pane-tab, .topbar-context-pill, .lg-switch-btn')) {
        const r = el.getBoundingClientRect();
        if (r.width > 0 && r.height > 0 && r.right > window.innerWidth + 2 && !isInsideScrollContainer(el)) {
          clipped.push((el.textContent || el.getAttribute('aria-label') || el.className).trim().slice(0, 40));
        }
      }
      return {
        innerWidth: window.innerWidth,
        innerHeight: window.innerHeight,
        tokensOk,
        docOverflow,
        bodyOverflow,
        errorBoundaries,
        nestedGlass,
        shell: shell ? { w: Math.round(shell.width), h: Math.round(shell.height) } : null,
        topbar: topbar ? { w: Math.round(topbar.width), h: Math.round(topbar.height) } : null,
        mobileBottomNav: mobileBottomNav
          ? { y: Math.round(mobileBottomNav.y), w: Math.round(mobileBottomNav.width), h: Math.round(mobileBottomNav.height) }
          : null,
        clippedRight: clipped.slice(0, 8),
      };
    })()`,
  })
  const metrics = evalRes.result.value
  const pageErrors = cdp.events
    .filter((e) => e.method === 'Runtime.exceptionThrown')
    .map((e) => e.params?.exceptionDetails?.text || 'exception')
  const consoleErrors = cdp.events
    .filter((e) => e.method === 'Runtime.consoleAPICalled' && e.params?.type === 'error')
    .map((e) =>
      (e.params?.args || [])
        .map((a) => a.value ?? a.description ?? '')
        .join(' ')
        .trim(),
    )
    .filter((msg) => msg && !msg.includes('Electron bridge'))

  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  const outPath = path.join(OUT_DIR, `${scenario.name}.png`)
  fs.writeFileSync(outPath, Buffer.from(shot.data, 'base64'))

  const issues = []
  if (!metrics.tokensOk) issues.push('missing required Duoasa CSS design tokens on :root')
  if (metrics.docOverflow > 1 || metrics.bodyOverflow > 1) {
    issues.push(`horizontal overflow detected (doc=${metrics.docOverflow}px, body=${metrics.bodyOverflow}px)`)
  }
  if (metrics.errorBoundaries > 0) {
    issues.push(`rendered ${metrics.errorBoundaries} PanelErrorBoundary fallback(s)`)
  }
  if (metrics.nestedGlass > 0) {
    issues.push(`Zero Glass-on-Glass violation: ${metrics.nestedGlass} nested backdrop-filter element(s)`)
  }
  if (!metrics.topbar || metrics.topbar.h < 32) {
    issues.push(`topbar missing or collapsed (h=${metrics.topbar?.h ?? 0})`)
  }
  if (scenario.mobile) {
    if (!metrics.mobileBottomNav || metrics.mobileBottomNav.h === 0) {
      issues.push('mobile bottom nav missing on 390x844 viewport')
    } else if (metrics.mobileBottomNav.y < scenario.height - 80) {
      issues.push(`mobile bottom nav should dock at bottom, got y=${metrics.mobileBottomNav.y}`)
    }
  }
  if (metrics.clippedRight.length > 0) {
    issues.push(`elements clipped past right viewport edge: ${metrics.clippedRight.join(', ')}`)
  }
  if (pageErrors.length > 0) {
    issues.push(`uncaught page errors: ${pageErrors.join('; ')}`)
  }
  if (consoleErrors.length > 0) {
    issues.push(`console.error calls: ${consoleErrors.join('; ')}`)
  }

  return { name: scenario.name, outPath, metrics, issues }
}

async function main() {
  const tokenViolations = checkCssTokenCompliance()
  if (tokenViolations.length > 0) {
    console.error('CSS Token Compliance Violations:')
    for (const v of tokenViolations) console.error('  -', v)
    process.exitCode = 1
    return
  }
  console.log('✓ CSS token compliance passed (0 raw font-size/border-radius/spacing violations)')

  if (args.includes('--tokens-only')) return

  if (!fs.existsSync(path.join(DIST_DIR, 'index.html'))) {
    console.error(`Built app not found at ${DIST_DIR}. Run: npm --prefix desktop run build`)
    process.exitCode = 1
    return
  }

  const browserPath = findBrowserExecutable()
  if (!browserPath) {
    console.error('No Chromium/Chrome/Edge executable found. Set CHROME_PATH.')
    process.exitCode = 1
    return
  }

  fs.mkdirSync(OUT_DIR, { recursive: true })
  const { server, url } = await startStaticServer(DIST_DIR)
  const debugPort = 19222 + Math.floor(Math.random() * 1000)
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'orca-visual-check-'))

  const browser = spawn(
    browserPath,
    [
      '--headless=new',
      '--disable-gpu',
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-extensions',
      `--remote-debugging-port=${debugPort}`,
      `--user-data-dir=${userDataDir}`,
      'about:blank',
    ],
    { stdio: 'ignore', windowsHide: true },
  )

  let cdp = null
  let failed = false
  try {
    const wsUrl = await waitForCdpEndpoint(debugPort)
    cdp = new CdpClient(wsUrl)
    await cdp.send('Page.enable')
    await cdp.send('Runtime.enable')

    const scenarios = [
      { name: 'desktop-1440-dark-helm', width: 1440, height: 900, theme: 'dark', workspace: 'helm' },
      { name: 'desktop-1440-light-helm', width: 1440, height: 900, theme: 'light', workspace: 'helm' },
      { name: 'desktop-1440-dark-ribbon', width: 1440, height: 900, theme: 'dark', workspace: 'helm', query: '?ribbon=1' },
      { name: 'desktop-1440-dark-flow', width: 1440, height: 900, theme: 'dark', workspace: 'flow' },
      { name: 'desktop-1440-light-flow', width: 1440, height: 900, theme: 'light', workspace: 'flow' },
      { name: 'desktop-1440-dark-flow-merge', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?card=merge_lite' },
      { name: 'desktop-1440-light-flow-merge', width: 1440, height: 900, theme: 'light', workspace: 'flow', query: '?card=merge_lite' },
      { name: 'desktop-1440-dark-flow-fork', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?card=decision_fork' },
      { name: 'desktop-1440-dark-flow-briefing', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?card=briefing' },
      { name: 'desktop-1440-light-flow-briefing', width: 1440, height: 900, theme: 'light', workspace: 'flow', query: '?card=briefing' },
      { name: 'desktop-1440-dark-flow-weekly', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?view=weekly' },
      { name: 'desktop-1440-light-flow-weekly', width: 1440, height: 900, theme: 'light', workspace: 'flow', query: '?view=weekly' },
      { name: 'desktop-1440-dark-flow-bench', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?card=benchmark_perf' },
      { name: 'desktop-1440-dark-flow-visual', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?card=visual_ui' },
      { name: 'desktop-1440-dark-flow-outbox', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?card=outbox_action' },
      { name: 'desktop-1440-dark-build', width: 1440, height: 900, theme: 'dark', workspace: 'build' },
      { name: 'desktop-1440-light-build', width: 1440, height: 900, theme: 'light', workspace: 'build' },
      { name: 'desktop-1440-dark-dag', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?drawer=dag' },
      { name: 'desktop-1440-light-dag', width: 1440, height: 900, theme: 'light', workspace: 'flow', query: '?drawer=dag' },
      { name: 'desktop-1440-dark-mindtree', width: 1440, height: 900, theme: 'dark', workspace: 'helm', query: '?overlay=mindtree' },
      { name: 'desktop-1440-light-mindtree', width: 1440, height: 900, theme: 'light', workspace: 'helm', query: '?overlay=mindtree' },
      { name: 'desktop-1440-dark-mindtree-outline', width: 1440, height: 900, theme: 'dark', workspace: 'helm', query: '?overlay=mindtree&mtview=outline' },
      { name: 'mobile-390-dark-mindtree', width: 390, height: 844, theme: 'dark', workspace: 'helm', mobile: true, query: '?overlay=mindtree' },
      { name: 'desktop-1440-dark-settings', width: 1440, height: 900, theme: 'dark', workspace: 'flow', query: '?modal=settings' },
      { name: 'desktop-1440-light-settings', width: 1440, height: 900, theme: 'light', workspace: 'flow', query: '?modal=settings' },
      { name: 'compact-1024-dark-flow', width: 1024, height: 768, theme: 'dark', workspace: 'flow' },
      { name: 'mobile-390-dark-helm', width: 390, height: 844, theme: 'dark', workspace: 'helm', mobile: true },
      { name: 'mobile-390-dark-flow', width: 390, height: 844, theme: 'dark', workspace: 'flow', mobile: true },
      { name: 'mobile-390-light-flow', width: 390, height: 844, theme: 'light', workspace: 'flow', mobile: true },
      { name: 'mobile-390-dark-build', width: 390, height: 844, theme: 'dark', workspace: 'build', mobile: true },
    ]

    for (const sc of scenarios) {
      const res = await captureScenario(cdp, url, sc)
      const status = res.issues.length === 0 ? 'PASS' : 'FAIL'
      console.log(`[${status}] ${res.name} -> ${res.outPath}`)
      console.log(`       metrics: ${JSON.stringify(res.metrics)}`)
      if (res.issues.length > 0) {
        failed = true
        for (const iss of res.issues) console.error(`       ISSUE: ${iss}`)
      }
    }
  } finally {
    if (cdp) cdp.close()
    try {
      const exitPromise = new Promise((resolve) => browser.once('exit', resolve))
      browser.kill('SIGKILL')
      await Promise.race([exitPromise, new Promise((r) => setTimeout(r, 2000))])
    } catch {
      // ignore
    }
    server.close()
    try {
      fs.rmSync(userDataDir, { recursive: true, force: true })
    } catch {
      // ignore
    }
  }

  if (failed) process.exitCode = 1
}

main().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
