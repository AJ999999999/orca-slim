// Self-contained Guided Diff Story Review Pack (story-review.html).
// Chapters render daemon-sliced git diff lines (never raw bot HTML) plus auto-appended
// "Uncovered Changes" warning chapters and typed per-chapter lineComments in orca:review:verdict.
import {
  arr,
  chip,
  escapeHtml,
  oneOf,
  renderChecks,
  renderDocument,
  renderHeader,
  renderVerdictBar,
  str,
} from './common.mjs';

const EXTRA_CSS = `
.st-stepper{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:var(--space-2)}
.st-step{display:flex;flex-direction:column;gap:2px;text-align:left;padding:var(--space-2) var(--space-3);border:1px solid var(--border);border-radius:var(--radius-md);background:var(--card);color:var(--foreground);cursor:pointer;font:inherit}
.st-step:hover{border-color:var(--border-strong)}
.st-step[aria-current=step]{border-color:var(--foreground);background:var(--secondary)}
.st-step.uncovered{border-color:color-mix(in srgb,var(--status-warning) 50%,var(--border))}
.st-step-top{display:flex;align-items:center;justify-content:space-between;gap:var(--space-1);font-size:var(--text-xs);font-weight:600}
.st-step-file{font-size:var(--text-2xs);color:var(--muted-foreground);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.st-nav{display:flex;align-items:center;justify-content:space-between;gap:var(--space-2);flex-wrap:wrap;margin-bottom:var(--space-2)}
.st-slice{border:1px solid var(--border);border-radius:var(--radius-md);overflow:hidden;margin-top:var(--space-2)}
.st-slice-hdr{display:flex;justify-content:space-between;gap:var(--space-2);padding:var(--space-1-5) var(--space-3);background:var(--secondary);border-bottom:1px solid var(--border);font-size:var(--text-xs);color:var(--muted-foreground)}
.st-pin-row{display:flex;gap:var(--space-2);margin-top:var(--space-3);flex-wrap:wrap}
.st-pin-row input{flex:1;min-width:180px;padding:6px 10px;border:1px solid var(--input);border-radius:var(--radius-sm);background:var(--background);color:var(--foreground);font:inherit}
.st-note-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:var(--space-2)}
.st-note-item{padding:var(--space-2);border:1px solid var(--border);border-radius:var(--radius-sm);background:var(--secondary);font-size:var(--text-xs);display:flex;justify-content:space-between;gap:var(--space-2);align-items:flex-start}
`;

export function validateStorySpec(spec) {
  if (!spec || typeof spec !== 'object') {
    throw new Error('diff_story spec must be an object');
  }
  const rawChapters = Array.isArray(spec.chapters) ? spec.chapters : [];
  if (rawChapters.length === 0 || rawChapters.length > 8) {
    throw new Error(`diff_story requires 1..8 chapters, got ${rawChapters.length}`);
  }
  const chapters = rawChapters.map((c, idx) => {
    if (!c || typeof c !== 'object') throw new Error(`chapters[${idx}] must be an object`);
    const title = str(c.title, 160).trim();
    if (!title) throw new Error(`chapters[${idx}].title is required`);
    const summary = str(c.summary, 1000).trim();
    const criticStatus = oneOf(
      c.criticStatus || c.critic_status,
      ['pass', 'doubtful', 'wrong', 'unverified'],
      'unverified',
    );
    const uncovered = c.uncovered === true;
    const rawSlices = arr(c.slices, 16);
    const slices = rawSlices.map((s) => {
      const file = str(s && s.file, 300).trim() || 'unknown';
      const startLine = Math.max(1, Math.floor(Number((s && (s.startLine ?? s.start_line)) || 1)));
      const endLine = Math.max(startLine, Math.floor(Number((s && (s.endLine ?? s.end_line)) || startLine)));
      const lines = arr(s && s.lines, 400).map((l) => {
        if (typeof l === 'string') {
          const t = l.startsWith('+') ? '+' : l.startsWith('-') ? '-' : ' ';
          return { t, text: l.slice(t === ' ' && !l.startsWith(' ') ? 0 : 1) };
        }
        return {
          t: oneOf(l && l.t, ['+', '-', ' '], ' '),
          text: str(l && l.text, 2000),
        };
      });
      return { file, startLine, endLine, lines };
    });
    return { index: idx + 1, title, summary, criticStatus, uncovered, slices };
  });

  return {
    workItemId: str(spec.workItemId || spec.work_item_id, 64),
    appId: str(spec.appId || spec.app_id, 64),
    title: str(spec.title || 'Guided Diff Story', 240),
    tldr: str(spec.tldr || spec.summary, 1000),
    coveragePct: Number.isFinite(Number(spec.coveragePct ?? spec.coverage_pct))
      ? Math.max(0, Math.min(100, Math.round(Number(spec.coveragePct ?? spec.coverage_pct))))
      : 100,
    chapters,
    checks: arr(spec.checks, 50),
    options: arr(spec.options, 12),
  };
}

function storyPage(shell, data) {
  var chapters = data.chapters || [];
  var panels = Array.prototype.slice.call(document.querySelectorAll('.st-chapter'));
  var steps = Array.prototype.slice.call(document.querySelectorAll('.st-step'));
  var prevBtn = document.getElementById('st-prev');
  var nextBtn = document.getElementById('st-next');
  var pinInput = document.getElementById('st-pin-input');
  var pinBtn = document.getElementById('st-pin-btn');
  var notesList = document.getElementById('st-notes');
  var idx = 0;
  var lineComments = [];

  function renderNotes() {
    if (!notesList) return;
    notesList.textContent = '';
    if (!lineComments.length) {
      var empty = document.createElement('li');
      empty.className = 'muted small';
      empty.textContent = 'No chapter notes pinned yet.';
      notesList.appendChild(empty);
      return;
    }
    lineComments.forEach(function (lc, i) {
      var li = document.createElement('li');
      li.className = 'st-note-item';
      var body = document.createElement('div');
      var hdr = document.createElement('div');
      hdr.className = 'mono';
      hdr.textContent = 'Ch ' + (lc.chapter || '?') + ' · ' + lc.file + ':' + lc.startLine + '-' + lc.endLine;
      var txt = document.createElement('div');
      txt.textContent = lc.note;
      body.appendChild(hdr);
      body.appendChild(txt);
      var rm = document.createElement('button');
      rm.type = 'button';
      rm.className = 'btn';
      rm.textContent = '×';
      rm.setAttribute('aria-label', 'Remove note');
      rm.addEventListener('click', function () {
        lineComments.splice(i, 1);
        renderNotes();
      });
      li.appendChild(body);
      li.appendChild(rm);
      notesList.appendChild(li);
    });
  }

  function show(nextIdx) {
    if (!chapters.length) return;
    idx = Math.max(0, Math.min(chapters.length - 1, nextIdx));
    panels.forEach(function (p, j) {
      p.hidden = j !== idx;
    });
    steps.forEach(function (s, j) {
      if (j === idx) s.setAttribute('aria-current', 'step');
      else s.removeAttribute('aria-current');
    });
    if (prevBtn) prevBtn.disabled = idx === 0;
    if (nextBtn) nextBtn.disabled = idx === chapters.length - 1;
    if (pinInput) {
      pinInput.placeholder = 'Pin revision note on Chapter ' + chapters[idx].index + '…';
    }
  }

  steps.forEach(function (s, j) {
    s.addEventListener('click', function () {
      show(j);
    });
  });
  if (prevBtn) prevBtn.addEventListener('click', function () { show(idx - 1); });
  if (nextBtn) nextBtn.addEventListener('click', function () { show(idx + 1); });
  if (pinBtn) {
    pinBtn.addEventListener('click', function () {
      var note = pinInput ? pinInput.value.trim() : '';
      if (!note || !chapters[idx]) return;
      var ch = chapters[idx];
      var sl = ch.slices && ch.slices[0] ? ch.slices[0] : { file: 'worktree', startLine: 1, endLine: 1 };
      lineComments.push({
        file: sl.file,
        startLine: sl.startLine,
        endLine: sl.endLine,
        chapter: ch.index,
        note: note,
      });
      if (pinInput) pinInput.value = '';
      renderNotes();
      if (shell.setStatus) shell.setStatus('Pinned note on Chapter ' + ch.index);
    });
  }

  shell.provider.getLineComments = function () {
    return lineComments.slice();
  };
  shell.provider.setLineComments = function (list) {
    lineComments = Array.isArray(list) ? list.slice(0, 50) : [];
    renderNotes();
  };
  shell.onCycle = function () {
    show((idx + 1) % chapters.length);
  };
  renderNotes();
  show(0);
}

export function renderStoryPack(spec) {
  const norm = validateStorySpec(spec);
  const criticTone = { pass: 'success', doubtful: 'warning', wrong: 'danger', unverified: 'neutral' };
  const hasUncovered = norm.chapters.some((c) => c.uncovered);

  const stepperHtml = norm.chapters
    .map((c, i) => {
      const firstFile = c.slices[0] ? c.slices[0].file : 'summary';
      return `<button type="button" class="st-step${c.uncovered ? ' uncovered' : ''}"${
        i === 0 ? ' aria-current="step"' : ''
      }>
  <span class="st-step-top"><span>${c.index}. ${escapeHtml(c.title)}</span>${
        c.uncovered ? chip('uncovered', 'warning') : ''
      }</span>
  <span class="st-step-file mono">${escapeHtml(firstFile)}</span>
</button>`;
    })
    .join('');

  const chaptersHtml = norm.chapters
    .map((c, i) => {
      const slicesHtml = c.slices
        .map((sl) => {
          const cls = { ' ': 'dl-ctx', '+': 'dl-add', '-': 'dl-del' };
          const code = sl.lines
            .map((l) => `<span class="${cls[l.t] || 'dl-ctx'}">${escapeHtml(l.t)} ${escapeHtml(l.text)}</span>`)
            .join('\n');
          return `<div class="st-slice">
  <div class="st-slice-hdr"><span class="mono">${escapeHtml(sl.file)}</span><span class="mono">L${sl.startLine}–L${sl.endLine}</span></div>
  <pre class="code diff">${code || '<span class="dl-ctx">(no diff lines in range)</span>'}</pre>
</div>`;
        })
        .join('');
      return `<article class="st-chapter"${i === 0 ? '' : ' hidden'}>
  <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
    <h2 style="margin:0">Chapter ${c.index}: ${escapeHtml(c.title)}</h2>
    ${chip(`critic: ${c.criticStatus}`, criticTone[c.criticStatus])}
    ${c.uncovered ? chip('Auto-attached by daemon', 'warning') : ''}
  </div>
  ${c.summary ? `<p class="muted" style="margin:6px 0 0">${escapeHtml(c.summary)}</p>` : ''}
  ${slicesHtml}
</article>`;
    })
    .join('');

  const bodyHtml = `${renderHeader({
    title: norm.title,
    workItemId: norm.workItemId,
    appId: norm.appId,
    summary: norm.tldr,
    extraChips: `${chip(`${norm.chapters.length} chapters`)}${chip(
      `diff coverage ${norm.coveragePct}%`,
      hasUncovered || norm.coveragePct < 100 ? 'warning' : 'success',
    )}`,
  })}
<main class="layout" id="ov-layout">
  <div class="stack">
    <nav class="st-stepper" aria-label="Diff chapters">${stepperHtml}</nav>
    <section class="card">
      <div class="st-nav">
        <span class="muted small">Press <kbd>Space</kbd> to step chapters · Pin notes to attach to Request Changes</span>
        <div style="display:flex;gap:6px">
          <button type="button" class="btn" id="st-prev">← Prev</button>
          <button type="button" class="btn btn-primary" id="st-next">Next →</button>
        </div>
      </div>
      ${chaptersHtml}
      <div class="st-pin-row">
        <input type="text" id="st-pin-input" maxlength="2000" placeholder="Pin revision note on current chapter…" />
        <button type="button" class="btn" id="st-pin-btn">Pin Note</button>
      </div>
    </section>
  </div>
  <aside class="side">
    <section class="card"><h2>Pinned Chapter Notes</h2><ul class="st-note-list" id="st-notes"></ul></section>
    <section class="card"><h2>Automated Checks</h2>${renderChecks(norm.checks)}</section>
  </aside>
</main>
${renderVerdictBar(norm.options)}`;

  return renderDocument({
    kind: 'diff_story',
    title: `${norm.title} — Guided Diff Story`,
    bodyHtml,
    data: {
      chapters: norm.chapters.map((c) => ({
        index: c.index,
        title: c.title,
        slices: c.slices.map((s) => ({ file: s.file, startLine: s.startLine, endLine: s.endLine })),
      })),
    },
    extraCss: EXTRA_CSS,
    pageFn: storyPage,
  });
}

export function buildStoryDemoSpec() {
  return {
    workItemId: 'wi-demo-story',
    appId: 'billing-api',
    title: 'Fix HALF_EVEN invoice tax rounding drift',
    tldr: 'Replaced floating-point Math.round with BigInt HALF_EVEN helper and added tie-boundary regression tests.',
    coveragePct: 100,
    chapters: [
      {
        title: 'Root Cause in Tax Calculation',
        summary: 'Floating-point Math.round drifted by $0.01 on .5 boundaries compared with ERP reconciliation.',
        criticStatus: 'pass',
        slices: [
          {
            file: 'src/billing/tax.ts',
            startLine: 42,
            endLine: 48,
            lines: [
              { t: ' ', text: 'export function computeTaxCents(subtotalCents: number, bps: number) {' },
              { t: '-', text: '  return Math.round((subtotalCents * bps) / 10000)' },
              { t: '+', text: '  return roundHalfEven(BigInt(subtotalCents) * BigInt(bps), 10000n)' },
              { t: ' ', text: '}' },
            ],
          },
        ],
      },
      {
        title: 'Regression Proof',
        summary: 'Added 6 tie-boundary cases that fail if HALF_EVEN is reverted.',
        criticStatus: 'pass',
        slices: [
          {
            file: 'tests/tax.test.ts',
            startLine: 88,
            endLine: 94,
            lines: [
              { t: '+', text: 'expect(computeTaxCents(110, 500)).toBe(6)' },
              { t: '+', text: 'expect(computeTaxCents(130, 500)).toBe(6)' },
            ],
          },
        ],
      },
    ],
    checks: [{ status: 'pass', label: 'vitest billing/tax.test.ts', detail: '6 passed, 0 failed' }],
  };
}
