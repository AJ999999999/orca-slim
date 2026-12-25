// Shared helpers for self-contained Orca Review Packs (zero deps, zero network).

export const PACK_VERSION = 1;

export const CSP =
  "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; frame-src 'none'; object-src 'none'";

export function escapeHtml(value) {
  if (value === null || value === undefined) return '';
  return String(value)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
    .replace(/`/g, '&#96;');
}

export function safeJson(value) {
  return JSON.stringify(value)
    .replace(/</g, '\\u003c')
    .replace(/>/g, '\\u003e')
    .replace(/&/g, '\\u0026')
    .replace(/\u2028/g, '\\u2028')
    .replace(/\u2029/g, '\\u2029');
}

export function str(value, max = 20000) {
  if (value === null || value === undefined) return '';
  const s = typeof value === 'string' ? value : typeof value === 'object' ? JSON.stringify(value) : String(value);
  return s.length > max ? s.slice(0, max) + '…' : s;
}

export function num(value, fallback = 0, min = -Infinity, max = Infinity) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, n));
}

export function oneOf(value, allowed, fallback) {
  return allowed.includes(value) ? value : fallback;
}

export function arr(value, max = 500) {
  return Array.isArray(value) ? value.slice(0, max) : [];
}

const SAFE_IMAGE =
  /^data:image\/(png|jpeg|webp|gif|svg\+xml)(;charset=utf-8)?(;base64)?,[A-Za-z0-9+/=%._~!*'()-]*$/;

export function safeImageSrc(value) {
  const s = typeof value === 'string' ? value : '';
  return SAFE_IMAGE.test(s) && s.length < 16 * 1024 * 1024 ? s : '';
}

export function svgDataUri(svg) {
  return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);
}

export function diffSchema(baseline, candidate) {
  const norm = (list) =>
    new Map(
      arr(list, 2000)
        .filter((c) => c && typeof c === 'object' && typeof c.name === 'string')
        .map((c) => [c.name, { type: str(c.type, 120), nullable: c.nullable !== false }]),
    );
  const base = norm(baseline);
  const cand = norm(candidate);
  const rows = [];
  for (const [name, to] of cand) {
    const from = base.get(name);
    if (!from) rows.push({ name, change: 'added', from: null, to });
    else if (from.type !== to.type) rows.push({ name, change: 'type_changed', from, to });
    else if (from.nullable !== to.nullable) rows.push({ name, change: 'nullability_changed', from, to });
    else rows.push({ name, change: 'unchanged', from, to });
  }
  for (const [name, from] of base) {
    if (!cand.has(name)) rows.push({ name, change: 'removed', from, to: null });
  }
  return rows;
}

function flatten(value, path, out) {
  if (Array.isArray(value)) {
    if (value.length === 0) out.set(path || '$', '[]');
    value.forEach((v, i) => flatten(v, `${path}[${i}]`, out));
  } else if (value && typeof value === 'object') {
    const keys = Object.keys(value);
    if (keys.length === 0) out.set(path || '$', '{}');
    for (const k of keys) flatten(value[k], path ? `${path}.${k}` : k, out);
  } else {
    out.set(path || '$', JSON.stringify(value));
  }
}

export function diffJson(before, after) {
  const a = new Map();
  const b = new Map();
  flatten(before, '', a);
  flatten(after, '', b);
  const rows = [];
  for (const [path, to] of b) {
    if (!a.has(path)) rows.push({ path, type: 'added', before: '', after: to });
    else if (a.get(path) !== to) rows.push({ path, type: 'changed', before: a.get(path), after: to });
  }
  for (const [path, from] of a) {
    if (!b.has(path)) rows.push({ path, type: 'removed', before: from, after: '' });
  }
  return rows;
}

export function diffLines(before, after) {
  const a = str(before, 100000).split('\n');
  const b = str(after, 100000).split('\n');
  if (a.length > 400 || b.length > 400) {
    return [...a.map((text) => ({ t: '-', text })), ...b.map((text) => ({ t: '+', text }))];
  }
  const n = a.length;
  const m = b.length;
  const dp = Array.from({ length: n + 1 }, () => new Array(m + 1).fill(0));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const out = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      out.push({ t: ' ', text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) out.push({ t: '-', text: a[i++] });
    else out.push({ t: '+', text: b[j++] });
  }
  while (i < n) out.push({ t: '-', text: a[i++] });
  while (j < m) out.push({ t: '+', text: b[j++] });
  return out;
}

export function renderDiffLines(lines) {
  const cls = { ' ': 'dl-ctx', '+': 'dl-add', '-': 'dl-del' };
  return `<pre class="code diff">${lines
    .map((l) => `<span class="${cls[l.t]}">${escapeHtml(l.t)} ${escapeHtml(l.text)}</span>`)
    .join('\n')}</pre>`;
}

export function chip(text, tone = 'neutral') {
  const t = oneOf(tone, ['neutral', 'success', 'warning', 'danger', 'info'], 'neutral');
  return `<span class="chip chip-${t}">${escapeHtml(text)}</span>`;
}

export function toneForStatus(status) {
  return { pass: 'success', fail: 'danger', warn: 'warning', skipped: 'neutral' }[status] || 'neutral';
}

export function renderChecks(checks) {
  const rows = arr(checks, 100);
  if (!rows.length) return '<p class="muted">No automated checks attached.</p>';
  return `<ul class="checks">${rows
    .map((c) => {
      const status = oneOf(c && c.status, ['pass', 'fail', 'warn', 'skipped'], 'skipped');
      return `<li>${chip(status, toneForStatus(status))} <strong>${escapeHtml(c && c.label)}</strong>${
        c && c.detail ? `<div class="muted small">${escapeHtml(c.detail)}</div>` : ''
      }</li>`;
    })
    .join('')}</ul>`;
}

export function normalizeOptions(options) {
  return arr(options, 12)
    .filter((o) => o && typeof o === 'object' && /^[A-Za-z0-9_.-]{1,64}$/.test(String(o.id)))
    .map((o) => ({
      id: String(o.id),
      label: str(o.label || o.id, 200),
      detail: str(o.detail, 600),
      recommended: o.recommended === true,
    }));
}

export function renderVerdictBar(options) {
  const opts = normalizeOptions(options);
  const radios = opts.length
    ? `<div id="ov-options" class="opts" role="radiogroup" aria-label="Decision options">${opts
        .map(
          (o) =>
            `<label class="opt" title="${escapeHtml(o.detail)}"><input type="radio" name="ov-option" value="${escapeHtml(o.id)}"${
              o.recommended ? ' checked data-recommended="1"' : ''
            }> ${escapeHtml(o.label)}${o.recommended ? ' <span class="muted small">(recommended)</span>' : ''}</label>`,
        )
        .join('')}</div>`
    : '<div id="ov-options" hidden></div>';
  return `<footer class="vbar" id="ov-bar" role="region" aria-label="Verdict">
  <div class="vbar-row">
    ${radios}
    <textarea id="ov-note" rows="1" maxlength="4000" placeholder="Note — required for Approve + Note, Request Changes, Reject. Ctrl+Enter sends."></textarea>
    <label class="golden"><input type="checkbox" id="ov-golden"> Save as Golden Case</label>
  </div>
  <div class="vbar-row">
    <button type="button" class="btn btn-primary" data-decision="approve"><kbd>A</kbd> Approve</button>
    <button type="button" class="btn" data-decision="approve_with_note"><kbd>N</kbd> Approve + Note</button>
    <button type="button" class="btn" data-decision="request_changes"><kbd>R</kbd> Request Changes</button>
    <button type="button" class="btn" data-decision="skip"><kbd>S</kbd> Skip</button>
    <button type="button" class="btn btn-danger" data-decision="reject"><kbd>X</kbd> Reject</button>
    <span class="grow"></span>
    <span id="ov-status" class="muted small" role="status" aria-live="polite"></span>
    <span class="muted small hint"><kbd>J</kbd>/<kbd>K</kbd> next/prev · <kbd>Space</kbd> cycle view · <kbd>B</kbd> sidebar · <kbd>Ctrl</kbd>+<kbd>K</kbd> palette</span>
  </div>
  <pre id="ov-standalone" class="code" hidden></pre>
</footer>`;
}

export const TOKENS_CSS = `
:root{--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--space-4:16px;--space-5:20px;--space-6:24px;
--radius-xs:2px;--radius-sm:4px;--radius-md:6px;--radius-lg:8px;--radius-xl:12px;--radius:var(--radius-lg);--radius-pill:999px;
--font-sans:'Geist','Segoe UI Variable','Segoe UI',-apple-system,BlinkMacSystemFont,sans-serif;
--font-mono:'Cascadia Mono','Cascadia Code','SF Mono',SFMono-Regular,Menlo,Consolas,'Liberation Mono',ui-monospace,monospace;
--text-2xs:11px;--text-xs:12px;--text-sm:13px;--text-base:14px;--text-md:15px;--text-lg:18px}
:root,html.light{color-scheme:light;--background:#fff;--foreground:#0a0a0a;--card:#fff;--secondary:#f5f5f5;--muted-foreground:#696969;
--accent:#f5f5f5;--border:#e5e5e5;--input:#e5e5e5;--ring:#a1a1a1;--primary:#171717;--primary-foreground:#fafafa;
--destructive:#e40014;--destructive-foreground:#fff;--status-success:#147638;--status-warning:#ca8a04;--status-warning-text:color-mix(in srgb,#ca8a04 70%,#0a0a0a);
--callout-note:#0969da;--callout-important:#8250df;--diff-added:#587c0c;--diff-removed:#ad0707;
--diff-add-bg:color-mix(in srgb,var(--diff-added) 13%,transparent);--diff-del-bg:color-mix(in srgb,var(--diff-removed) 11%,transparent);
--diff-hunk-bg:color-mix(in srgb,var(--foreground) 4%,transparent);--surface-3:color-mix(in srgb,var(--foreground) 9%,var(--background));
--shadow-md:0 8px 24px rgb(0 0 0/.12);--border-strong:color-mix(in srgb,var(--foreground) 18%,transparent)}
html.dark{color-scheme:dark;--background:#0a0a0a;--foreground:#f0f0f0;--card:#171717;--secondary:#262626;--muted-foreground:#acacac;
--accent:#404040;--border:rgb(255 255 255/.08);--input:rgb(255 255 255/.15);--ring:#737373;--primary:#e5e5e5;--primary-foreground:#171717;
--destructive:#ff6568;--destructive-foreground:#450a0a;--status-success:#86efac;--status-warning:#eab308;--status-warning-text:#eab308;
--callout-note:#4493f8;--callout-important:#ab7df8;--diff-added:#81b88b;--diff-removed:#c74e39;
--diff-add-bg:color-mix(in srgb,var(--diff-added) 16%,transparent);--diff-del-bg:color-mix(in srgb,var(--diff-removed) 18%,transparent);
--diff-hunk-bg:color-mix(in srgb,var(--foreground) 5%,transparent);--surface-3:#303030;--shadow-md:0 8px 24px rgb(0 0 0/.46);
--border-strong:rgb(255 255 255/.16)}
html.sanguo{color-scheme:dark;--background:#0b121c;--foreground:#f2ede2;--card:#101926;--secondary:#192638;--muted-foreground:#9ea8b8;
--accent:#223249;--border:rgb(214 177 114/.14);--input:rgb(214 177 114/.24);--ring:#d6b172;--primary:#d6b172;--primary-foreground:#0b121c;
--destructive:#d9483b;--destructive-foreground:#fff5f3;--status-success:#6bc49c;--status-warning:#e5b553;--status-warning-text:#e5b553;
--callout-note:#6ea8e5;--callout-important:#c996e8;--diff-added:#6bc49c;--diff-removed:#d9483b;
--diff-add-bg:color-mix(in srgb,var(--diff-added) 15%,transparent);--diff-del-bg:color-mix(in srgb,var(--diff-removed) 18%,transparent);
--diff-hunk-bg:color-mix(in srgb,var(--primary) 7%,transparent);--surface-3:#223249;--shadow-md:0 8px 24px rgb(4 8 15/.54);
--border-strong:rgb(214 177 114/.28)}
`;

export const BASE_CSS = `
*{box-sizing:border-box}
html,body{margin:0}
body{min-height:100vh;display:flex;flex-direction:column;background:var(--background);color:var(--foreground);font:var(--text-sm)/1.5 var(--font-sans)}
h1{font-size:var(--text-lg);margin:0;font-weight:600}
h2{font-size:var(--text-md);margin:0 0 8px;font-weight:600}
h3{font-size:var(--text-sm);margin:0 0 6px;font-weight:600}
.muted{color:var(--muted-foreground)}.small{font-size:var(--text-xs)}.mono{font-family:var(--font-mono)}.grow{flex:1}
.hdr{display:flex;flex-wrap:wrap;gap:8px 12px;align-items:center;padding:10px 16px;border-bottom:1px solid var(--border)}
.hdr .sub{width:100%;color:var(--muted-foreground)}
.toolbar{display:flex;flex-wrap:wrap;gap:8px;align-items:center;padding:8px 16px;border-bottom:1px solid var(--border);background:var(--card)}
.seg{display:inline-flex;border:1px solid var(--input);border-radius:var(--radius-md);overflow:hidden}
.seg button{border:0;border-right:1px solid var(--input);background:transparent;color:var(--foreground);padding:4px 10px;font:inherit;cursor:pointer}
.seg button:last-child{border-right:0}
.seg button[aria-pressed=true]{background:var(--foreground);color:var(--background)}
.btn{display:inline-flex;gap:6px;align-items:center;border:1px solid var(--input);background:var(--card);color:var(--foreground);border-radius:var(--radius-md);padding:5px 10px;font:inherit;cursor:pointer}
.btn:hover:not(:disabled){background:var(--accent)}
.btn:disabled{opacity:.45;cursor:not-allowed}
.btn[aria-pressed=true]{outline:2px solid var(--ring)}
.btn-primary{background:var(--primary);color:var(--primary-foreground);border-color:var(--primary)}
.btn-primary:hover:not(:disabled){background:var(--primary);opacity:.9}
.btn-danger{color:var(--destructive);border-color:color-mix(in srgb,var(--destructive) 40%,transparent)}
:focus-visible{outline:2px solid var(--ring);outline-offset:1px}
kbd{font:var(--text-2xs) var(--font-mono);border:1px solid var(--border-strong);border-radius:4px;padding:0 4px;background:var(--secondary)}
.chip{display:inline-block;font-size:var(--text-2xs);padding:1px 8px;border-radius:var(--radius-pill);border:1px solid var(--border-strong);color:var(--muted-foreground);white-space:nowrap}
.chip-success{color:var(--status-success);border-color:color-mix(in srgb,var(--status-success) 30%,transparent);background:color-mix(in srgb,var(--status-success) 10%,transparent)}
.chip-warning{color:var(--status-warning-text);border-color:color-mix(in srgb,var(--status-warning) 30%,transparent);background:color-mix(in srgb,var(--status-warning) 10%,transparent)}
.chip-danger{color:var(--destructive);border-color:color-mix(in srgb,var(--destructive) 35%,transparent);background:color-mix(in srgb,var(--destructive) 10%,transparent)}
.chip-info{color:var(--callout-note);border-color:color-mix(in srgb,var(--callout-note) 30%,transparent);background:color-mix(in srgb,var(--callout-note) 10%,transparent)}
.layout{flex:1;display:grid;grid-template-columns:minmax(0,1fr) 320px;gap:16px;padding:16px}
.layout.no-side{grid-template-columns:minmax(0,1fr)}
.layout.no-side .side{display:none}
@media(max-width:900px){.layout{grid-template-columns:minmax(0,1fr)}}
.stack{display:flex;flex-direction:column;gap:16px;min-width:0}
.card{background:var(--card);border:1px solid var(--border);border-radius:var(--radius);padding:12px 14px;min-width:0}
.side{display:flex;flex-direction:column;gap:12px;min-width:0}
table{width:100%;border-collapse:collapse;font-size:var(--text-xs)}
th,td{text-align:left;padding:6px 8px;border-bottom:1px solid var(--border);vertical-align:top}
th{color:var(--muted-foreground);font-weight:500}
td.num,th.num{text-align:right;font-family:var(--font-mono)}
tr.row-added td{background:var(--diff-add-bg)}tr.row-removed td,tr.row-breaking td{background:var(--diff-del-bg)}
tr.row-type_changed td,tr.row-changed td,tr.row-nullability_changed td{background:color-mix(in srgb,var(--status-warning) 10%,transparent)}
tr.row-unchanged td{color:var(--muted-foreground)}
.code{font:var(--text-xs)/1.5 var(--font-mono);background:var(--diff-hunk-bg);border:1px solid var(--border);border-radius:var(--radius-sm);padding:8px 10px;margin:0;overflow:auto;white-space:pre;max-height:340px}
.diff span{display:block}.dl-add{background:var(--diff-add-bg)}.dl-del{background:var(--diff-del-bg)}.dl-ctx{color:var(--muted-foreground)}
.grid2{display:grid;grid-template-columns:1fr 1fr;gap:12px}
@media(max-width:700px){.grid2{grid-template-columns:1fr}}
.checks{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:8px}
.cmp{display:grid;grid-template-columns:150px 1fr 90px;gap:6px 10px;align-items:center;margin:6px 0}
.cmp .bars{display:flex;flex-direction:column;gap:3px}
.bar{height:8px;border-radius:4px;min-width:2px}
.bar.base{background:var(--muted-foreground);opacity:.6}.bar.cand{background:var(--callout-note)}
.bar.warn{background:var(--status-warning)}.bar.bad{background:var(--destructive)}
.legend{display:flex;gap:12px;font-size:var(--text-xs);color:var(--muted-foreground)}
.legend i{display:inline-block;width:10px;height:10px;border-radius:2px;margin-right:4px}
.vbar{position:sticky;bottom:0;z-index:20;background:var(--card);border-top:1px solid var(--border-strong);padding:10px 16px;display:flex;flex-direction:column;gap:8px;box-shadow:var(--shadow-md)}
.vbar-row{display:flex;flex-wrap:wrap;gap:8px;align-items:center}
.vbar textarea{flex:1;min-width:220px;resize:vertical;min-height:30px;max-height:120px;background:var(--background);color:var(--foreground);border:1px solid var(--input);border-radius:var(--radius-md);padding:5px 8px;font:inherit}
.golden,.opt{display:inline-flex;gap:6px;align-items:center;cursor:pointer}
.opts{display:flex;gap:12px;flex-wrap:wrap}
.vbar .btn[aria-pressed=true]{background:var(--foreground);color:var(--background)}
.vbar .btn[data-armed=true]{outline:2px dashed var(--status-warning)}
.hint{white-space:nowrap}
details>summary{cursor:pointer;color:var(--muted-foreground)}
.sev-high{color:var(--destructive)}.sev-warn{color:var(--status-warning-text)}.sev-info{color:var(--callout-note)}
`;

export function reviewCore(win) {
  'use strict';
  var DECISIONS = ['approve', 'approve_with_note', 'request_changes', 'skip', 'reject'];
  var ACTIONS = ['next', 'prev', 'palette', 'toggle_sidebar'];
  var THEMES = ['dark', 'light', 'sanguo'];

  function isObj(v) {
    return v !== null && typeof v === 'object' && !Array.isArray(v);
  }
  function clamp01(n) {
    n = Number(n);
    if (!isFinite(n)) return 0;
    return n < 0 ? 0 : n > 1 ? 1 : n;
  }
  function cleanStr(v, max) {
    return typeof v === 'string' ? v.slice(0, max) : '';
  }
  function validNonce(n) {
    return typeof n === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(n) ? n : null;
  }
  function normalizeComment(c) {
    if (!isObj(c)) return null;
    var id = cleanStr(c.id, 64);
    if (!id) return null;
    var x = clamp01(c.x);
    var y = clamp01(c.y);
    return {
      id: id,
      x: x,
      y: y,
      w: Math.min(clamp01(c.w), 1 - x),
      h: Math.min(clamp01(c.h), 1 - y),
      viewport: cleanStr(c.viewport, 32),
      note: cleanStr(c.note, 2000),
    };
  }
  function normalizeLineComment(c) {
    if (!isObj(c)) return null;
    var file = cleanStr(c.file, 300).trim();
    var note = cleanStr(c.note, 2000).trim();
    var startLine = Math.max(1, Math.floor(Number(c.startLine || 1)));
    var endLine = Math.max(startLine, Math.floor(Number(c.endLine || startLine)));
    if (!file || !note || !isFinite(startLine) || !isFinite(endLine)) return null;
    var out = { file: file, startLine: startLine, endLine: endLine, note: note };
    if (c.chapter !== undefined && c.chapter !== null) {
      var ch = Math.max(1, Math.floor(Number(c.chapter)));
      if (isFinite(ch)) out.chapter = ch;
    }
    return out;
  }
  function normalizeVerdict(v) {
    if (!isObj(v) || DECISIONS.indexOf(v.decision) < 0) return null;
    var out = { decision: v.decision, pinnedComments: [] };
    var pins = Array.isArray(v.pinnedComments) ? v.pinnedComments.slice(0, 100) : [];
    for (var i = 0; i < pins.length; i++) {
      var p = normalizeComment(pins[i]);
      if (p) out.pinnedComments.push(p);
    }
    if (Array.isArray(v.lineComments)) {
      var lcs = [];
      var rawLcs = v.lineComments.slice(0, 50);
      for (var j = 0; j < rawLcs.length; j++) {
        var lc = normalizeLineComment(rawLcs[j]);
        if (lc) lcs.push(lc);
      }
      if (lcs.length > 0) out.lineComments = lcs;
    }
    var sel = cleanStr(v.selectedOptionId, 64);
    if (sel) out.selectedOptionId = sel;
    var note = cleanStr(v.note, 4000);
    if (note) out.note = note;
    if (typeof v.saveAsGolden === 'boolean') out.saveAsGolden = v.saveAsGolden;
    return out;
  }
  function isTypingTarget(el) {
    if (!el) return false;
    var tag = String(el.tagName || '').toUpperCase();
    return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || el.isContentEditable === true;
  }
  function keyToIntent(ev) {
    if (!ev || typeof ev.key !== 'string') return null;
    var key = ev.key.toLowerCase();
    if (ev.ctrlKey || ev.metaKey) return key === 'k' && !ev.altKey ? { kind: 'action', value: 'palette' } : null;
    if (ev.altKey || ev.repeat) return null;
    if (isTypingTarget(ev.target)) return null;
    var tag = String((ev.target && ev.target.tagName) || '').toUpperCase();
    if ((key === ' ' || key === 'spacebar') && tag === 'BUTTON') return null;
    switch (key) {
      case 'a':
        return { kind: 'decision', value: 'approve' };
      case 'n':
        return { kind: 'decision', value: 'approve_with_note' };
      case 'r':
        return { kind: 'decision', value: 'request_changes' };
      case 's':
        return { kind: 'decision', value: 'skip' };
      case 'x':
        return { kind: 'decision', value: 'reject' };
      case 'j':
        return { kind: 'action', value: 'next' };
      case 'k':
        return { kind: 'action', value: 'prev' };
      case 'b':
        return { kind: 'action', value: 'toggle_sidebar' };
      case ' ':
      case 'spacebar':
        return { kind: 'cycle', value: 'cycle' };
      default:
        return null;
    }
  }
  function createController(opts) {
    var nonce = null;
    var initialized = false;
    function handleMessage(ev) {
      if (!ev) return false;
      if (opts.expectSource && ev.source !== opts.expectSource) return false;
      var d = ev.data;
      if (!isObj(d) || typeof d.type !== 'string') return false;
      if (d.type === 'orca:review:init') {
        var n = validNonce(d.nonce);
        if (!n || THEMES.indexOf(d.theme) < 0) return false;
        if (nonce !== null && n !== nonce) return false;
        var existing = null;
        if (d.existingVerdict !== undefined && d.existingVerdict !== null) {
          existing = normalizeVerdict(d.existingVerdict);
          if (!existing) return false;
        }
        nonce = n;
        initialized = true;
        opts.onInit({ theme: d.theme, existingVerdict: existing });
        return true;
      }
      if (d.type === 'orca:review:theme') {
        if (!initialized || d.nonce !== nonce || THEMES.indexOf(d.theme) < 0) return false;
        opts.onTheme(d.theme);
        return true;
      }
      return false;
    }
    return {
      handleMessage: handleMessage,
      initStandalone: function () {
        nonce = 'standalone';
        initialized = true;
      },
      isReady: function () {
        return initialized;
      },
      sendVerdict: function (payload) {
        var norm = normalizeVerdict(payload);
        if (!initialized || !norm) return false;
        opts.post({ type: 'orca:review:verdict', nonce: nonce, payload: norm });
        return true;
      },
      sendAction: function (action) {
        if (!initialized || ACTIONS.indexOf(action) < 0) return false;
        opts.post({ type: 'orca:review:action', nonce: nonce, action: action });
        return true;
      },
    };
  }
  return {
    DECISIONS: DECISIONS,
    ACTIONS: ACTIONS,
    normalizeComment: normalizeComment,
    normalizeVerdict: normalizeVerdict,
    isTypingTarget: isTypingTarget,
    keyToIntent: keyToIntent,
    createController: createController,
  };
}

export function reviewShell(win, doc, core) {
  'use strict';
  var html = doc.documentElement;
  var hosted = win.parent !== win;
  var statusEl = doc.getElementById('ov-status');
  var noteEl = doc.getElementById('ov-note');
  var goldenEl = doc.getElementById('ov-golden');
  var standaloneEl = doc.getElementById('ov-standalone');
  var themeBtn = doc.getElementById('ov-theme');
  var buttons = Array.prototype.slice.call(doc.querySelectorAll('[data-decision]'));
  var shell = {
    provider: {
      getPins: function () {
        return [];
      },
      setPins: function () {},
      getLineComments: function () {
        return [];
      },
      setLineComments: function () {},
    },
    onCycle: null,
    onAction: null,
    selectOption: function (id) {
      var clean = String(id || '').replace(/[^A-Za-z0-9_.-]/g, '');
      var r = doc.querySelector('input[name="ov-option"][value="' + clean + '"]');
      if (r) r.checked = true;
    },
  };
  var armed = null;
  var lastDecision = null;

  function setStatus(text) {
    if (statusEl) statusEl.textContent = text;
  }
  function applyTheme(theme) {
    html.classList.remove('dark', 'light', 'sanguo');
    html.classList.add(theme);
    if (themeBtn) {
      themeBtn.textContent = theme === 'dark' ? 'Sanguo theme' : theme === 'sanguo' ? 'Light theme' : 'Dark theme';
    }
  }
  function setReady(ready) {
    buttons.forEach(function (b) {
      b.disabled = !ready;
    });
    if (!ready) setStatus('Waiting for host…');
  }
  function mark(decision, isArmed) {
    buttons.forEach(function (b) {
      var on = b.getAttribute('data-decision') === decision;
      b.setAttribute('aria-pressed', on && !isArmed ? 'true' : 'false');
      if (on && isArmed) b.setAttribute('data-armed', 'true');
      else b.removeAttribute('data-armed');
    });
  }
  function selectedOption() {
    var el = doc.querySelector('input[name="ov-option"]:checked');
    return el ? el.value : '';
  }
  function applyVerdict(v) {
    if (!v) return;
    if (noteEl) noteEl.value = v.note || '';
    if (goldenEl) goldenEl.checked = v.saveAsGolden === true;
    if (v.selectedOptionId) {
      var r = doc.querySelector('input[name="ov-option"][value="' + String(v.selectedOptionId).replace(/[^A-Za-z0-9_.-]/g, '') + '"]');
      if (r) r.checked = true;
    }
    shell.provider.setPins(v.pinnedComments || []);
    if (shell.provider.setLineComments) shell.provider.setLineComments(v.lineComments || []);
    lastDecision = v.decision;
    mark(v.decision, false);
    setStatus('Existing verdict: ' + v.decision);
  }
  function decide(decision) {
    if (!ctrl.isReady()) {
      setStatus('Waiting for host…');
      return;
    }
    var note = noteEl ? noteEl.value.trim() : '';
    var pins = shell.provider.getPins();
    var lineComments = shell.provider.getLineComments ? shell.provider.getLineComments() : [];
    var needsNote = decision === 'approve_with_note' || decision === 'request_changes' || decision === 'reject';
    var hasWhy = note || (decision !== 'approve_with_note' && (pins.length > 0 || lineComments.length > 0));
    if (needsNote && !hasWhy) {
      armed = decision;
      mark(decision, true);
      if (noteEl) noteEl.focus();
      setStatus('Add a note, then Ctrl+Enter or click again to send ' + decision);
      return;
    }
    var payload = { decision: decision, pinnedComments: pins, saveAsGolden: !!(goldenEl && goldenEl.checked) };
    if (lineComments.length > 0) payload.lineComments = lineComments;
    if (note) payload.note = note;
    var sel = selectedOption();
    if (sel) payload.selectedOptionId = sel;
    if (ctrl.sendVerdict(payload)) {
      armed = null;
      lastDecision = decision;
      mark(decision, false);
      setStatus('Sent: ' + decision);
    } else {
      setStatus('Verdict rejected by validation');
    }
  }
  function emitAction(action) {
    if (shell.onAction && shell.onAction(action) === false) return;
    ctrl.sendAction(action);
  }
  function showStandalone(msg) {
    if (!standaloneEl) return;
    standaloneEl.hidden = false;
    standaloneEl.textContent = 'standalone preview (no host) → ' + JSON.stringify(msg, null, 2);
  }

  var ctrl = core.createController({
    expectSource: hosted ? win.parent : null,
    post: function (msg) {
      // Sandboxed srcDoc iframes have an opaque origin; host authenticates via ev.source + nonce.
      if (hosted) win.parent.postMessage(msg, '*');
      else showStandalone(msg);
    },
    onInit: function (init) {
      applyTheme(init.theme);
      setReady(true);
      setStatus('');
      applyVerdict(init.existingVerdict);
    },
    onTheme: applyTheme,
  });

  if (hosted) {
    setReady(false);
  } else {
    ctrl.initStandalone();
    var dark = !win.matchMedia || win.matchMedia('(prefers-color-scheme: dark)').matches;
    applyTheme(dark ? 'dark' : 'light');
    setStatus('Standalone preview — verdicts print below');
  }
  if (hosted) applyTheme(html.classList.contains('light') ? 'light' : 'dark');

  win.addEventListener('message', function (ev) {
    ctrl.handleMessage(ev);
  });
  buttons.forEach(function (b) {
    b.addEventListener('click', function () {
      var d = b.getAttribute('data-decision');
      if (d === 'approve_with_note' && !(noteEl && noteEl.value.trim())) {
        decide(d);
        return;
      }
      decide(d);
    });
  });
  if (themeBtn) {
    themeBtn.addEventListener('click', function () {
      var next = html.classList.contains('dark')
        ? 'sanguo'
        : html.classList.contains('sanguo')
          ? 'light'
          : 'dark';
      applyTheme(next);
    });
  }
  if (noteEl) {
    noteEl.addEventListener('keydown', function (ev) {
      if (ev.key === 'Escape') noteEl.blur();
      if (ev.key === 'Enter' && (ev.ctrlKey || ev.metaKey)) {
        ev.preventDefault();
        decide(armed || (noteEl.value.trim() ? 'approve_with_note' : 'approve'));
      }
    });
  }
  doc.addEventListener('keydown', function (ev) {
    var intent = core.keyToIntent(ev);
    if (!intent) return;
    ev.preventDefault();
    if (intent.kind === 'decision') decide(intent.value);
    else if (intent.kind === 'action') emitAction(intent.value);
    else if (intent.kind === 'cycle' && shell.onCycle) shell.onCycle();
  });

  shell.setStatus = setStatus;
  shell.lastDecision = function () {
    return lastDecision;
  };
  shell.core = core;
  return shell;
}

export function renderDocument({ kind, title, bodyHtml, data, extraCss = '', pageFn }) {
  const bootstrap =
    `var OrcaReview=(${reviewCore.toString()})(window);` +
    `var OrcaShell=(${reviewShell.toString()})(window,document,OrcaReview);` +
    `var OrcaData=JSON.parse(document.getElementById('ov-data').textContent);` +
    `(${pageFn.toString()})(OrcaShell,OrcaData);`;
  return `<!doctype html>
<html lang="en" class="dark">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${escapeHtml(CSP)}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="orca-review-pack" content="${escapeHtml(kind)}; v${PACK_VERSION}">
<title>${escapeHtml(title)}</title>
<style>${TOKENS_CSS}${BASE_CSS}${extraCss}</style>
</head>
<body data-pack-kind="${escapeHtml(kind)}">
${bodyHtml}
<script type="application/json" id="ov-data">${safeJson(data)}</script>
<script>${bootstrap}</script>
</body>
</html>
`;
}

export function renderHeader({ title, workItemId, appId, summary, extraChips = '' }) {
  return `<header class="hdr">
  <h1>${escapeHtml(title)}</h1>
  ${workItemId ? chip(`work item ${workItemId}`) : ''}${appId ? chip(`app ${appId}`) : ''}${extraChips}
  <span class="grow"></span>
  <button type="button" class="btn" id="ov-theme">Light theme</button>
  ${summary ? `<div class="sub">${escapeHtml(summary)}</div>` : ''}
</header>`;
}
