import {
  arr,
  chip,
  diffJson,
  diffLines,
  escapeHtml,
  num,
  oneOf,
  renderChecks,
  renderDiffLines,
  renderDocument,
  renderHeader,
  renderVerdictBar,
  str,
} from './common.mjs';

const API_CSS = `
.perf-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:10px}
.perf-card{border:1px solid var(--border);border-radius:var(--radius-sm);padding:8px 10px}
.perf-val{font-size:var(--text-md);font-weight:600;font-family:var(--font-mono)}
.http-case{border:1px solid var(--border);border-radius:var(--radius-sm);padding:10px;display:flex;flex-direction:column;gap:8px}
.http-case+.http-case{margin-top:10px}
.http-head{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
`;

export function buildApiDemoSpec() {
  return {
    title: 'Sample Billing API — Invoice Pagination & Index Migration',
    workItemId: 'wi-demo-api-01',
    appId: 'sample-billing-api',
    summary: 'OpenAPI v2.4 cursor pagination, Postgres composite index migration, and p95 latency benchmark.',
    openapi: [
      {
        method: 'GET',
        path: '/v2/accounts/{id}/invoices',
        classification: 'non_breaking',
        summary: 'Added optional query param `cursor` and response field `next_cursor`',
      },
      {
        method: 'POST',
        path: '/v2/invoices/{id}/void',
        classification: 'non_breaking',
        summary: 'Added optional `idempotency_key` header support',
      },
      {
        method: 'GET',
        path: '/v1/invoices/legacy-export',
        classification: 'breaking',
        summary: 'Removed deprecated v1 CSV endpoint (0 callers in 30d OpenShift ingress logs)',
      },
    ],
    httpSamples: [
      {
        name: 'GET /v2/accounts/acct_demo_01/invoices?limit=2',
        statusBefore: 200,
        statusAfter: 200,
        request: { method: 'GET', path: '/v2/accounts/acct_demo_01/invoices', query: { limit: 2 } },
        responseBefore: { items: [{ id: 'inv_1', cents: 142000 }], total: 1 },
        responseAfter: { items: [{ id: 'inv_1', cents: 142000 }], total: 1, next_cursor: 'cur_inv_1' },
      },
    ],
    sql: {
      migration: `CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_invoices_acct_created\n  ON billing.invoices (account_id, created_at DESC);`,
      rollback: `DROP INDEX CONCURRENTLY IF EXISTS billing.idx_invoices_acct_created;`,
      explainBefore: `Seq Scan on invoices  (cost=0.00..4821.40 rows=120 width=96)\n  Filter: (account_id = 'acct_demo_01')`,
      explainAfter: `Index Scan Backward using idx_invoices_acct_created  (cost=0.42..18.70 rows=120 width=96)\n  Index Cond: (account_id = 'acct_demo_01')`,
    },
    perf: {
      p95Ms: { baseline: 184, candidate: 24 },
      memoryMb: { baseline: 312, candidate: 298 },
      rps: { baseline: 410, candidate: 890 },
    },
    checks: [
      { label: 'OpenAPI contract diff (oasdiff)', status: 'warn', detail: '1 breaking removal on deprecated v1 endpoint' },
      { label: 'Migration forward + rollback dry-run', status: 'pass', detail: 'Cleanly applies and rolls back on seeded Postgres' },
      { label: 'k6 load smoke (50 VUs, 30s)', status: 'pass', detail: 'p95 improved 184ms -> 24ms, 0 5xx' },
    ],
    options: [
      { id: 'approve_with_v1_removal', label: 'Approve v1 removal + index migration', recommended: true },
      { id: 'keep_v1_shim', label: 'Keep v1 endpoint for 1 more release' },
    ],
  };
}

function renderPerfCard(label, base, cand, unit, lowerIsBetter = true) {
  const b = num(base, 0);
  const c = num(cand, 0);
  const delta = c - b;
  const pct = b !== 0 ? ((delta / b) * 100).toFixed(1) : '0.0';
  const improved = lowerIsBetter ? delta <= 0 : delta >= 0;
  const tone = delta === 0 ? 'neutral' : improved ? 'success' : 'danger';
  const sign = delta > 0 ? '+' : '';
  return `<div class="perf-card">
  <div class="muted small">${escapeHtml(label)}</div>
  <div class="perf-val">${escapeHtml(b)}${escapeHtml(unit)} → ${escapeHtml(c)}${escapeHtml(unit)}</div>
  <div>${chip(`${sign}${delta}${unit} (${sign}${pct}%)`, tone)}</div>
</div>`;
}

function apiPageScript(shell) {
  'use strict';
  var doc = document;
  var layoutEl = doc.getElementById('api-layout');
  var sqlMode = 'side';
  var toggleBtn = doc.getElementById('api-sql-toggle');
  var explainDiff = doc.getElementById('api-explain-diff');
  var explainSide = doc.getElementById('api-explain-side');
  function syncSql() {
    if (explainDiff) explainDiff.hidden = sqlMode !== 'diff';
    if (explainSide) explainSide.hidden = sqlMode === 'diff';
    if (toggleBtn) toggleBtn.textContent = sqlMode === 'diff' ? 'Side-by-side EXPLAIN' : 'Unified EXPLAIN diff';
  }
  if (toggleBtn) {
    toggleBtn.addEventListener('click', function () {
      sqlMode = sqlMode === 'diff' ? 'side' : 'diff';
      syncSql();
    });
  }
  shell.onCycle = function () {
    sqlMode = sqlMode === 'diff' ? 'side' : 'diff';
    syncSql();
  };
  shell.onAction = function (action) {
    if (action === 'toggle_sidebar' && layoutEl) layoutEl.classList.toggle('no-side');
  };
  syncSql();
}

export function renderApiPack(rawSpec = {}) {
  const title = str(rawSpec.title || 'API & Migration Review', 200);
  const workItemId = str(rawSpec.workItemId, 64);
  const appId = str(rawSpec.appId, 64);
  const summary = str(rawSpec.summary, 600);

  const openapi = arr(rawSpec.openapi, 300);
  const breakingCount = openapi.filter((e) => e && e.classification === 'breaking').length;
  const openapiHtml = openapi.length
    ? `<table><thead><tr><th>Method</th><th>Path</th><th>Classification</th><th>Summary</th></tr></thead><tbody>${openapi
        .map((e) => {
          const cls = oneOf(e && e.classification, ['breaking', 'non_breaking', 'deprecated'], 'non_breaking');
          const tone = cls === 'breaking' ? 'danger' : cls === 'deprecated' ? 'warning' : 'success';
          return `<tr class="row-${escapeHtml(cls)}">
  <td class="mono">${escapeHtml(e && e.method)}</td>
  <td class="mono">${escapeHtml(e && e.path)}</td>
  <td>${chip(cls, tone)}</td>
  <td>${escapeHtml(e && e.summary)}</td>
</tr>`;
        })
        .join('')}</tbody></table>`
    : '<p class="muted">No OpenAPI changes detected.</p>';

  const httpSamples = arr(rawSpec.httpSamples, 50);
  const httpHtml = httpSamples.length
    ? httpSamples
        .map((s) => {
          const rows = diffJson(s && s.responseBefore, s && s.responseAfter);
          const diffTable = rows.length
            ? `<table><thead><tr><th>JSON Path</th><th>Change</th><th>Before</th><th>After</th></tr></thead><tbody>${rows
                .map((r) => {
                  const tone = r.type === 'removed' ? 'danger' : r.type === 'added' ? 'success' : 'warning';
                  return `<tr class="row-${escapeHtml(r.type)}">
  <td class="mono">${escapeHtml(r.path)}</td>
  <td>${chip(r.type, tone)}</td>
  <td class="mono">${escapeHtml(r.before)}</td>
  <td class="mono">${escapeHtml(r.after)}</td>
</tr>`;
                })
                .join('')}</tbody></table>`
            : '<p class="muted small">Response JSON identical.</p>';
          return `<div class="http-case">
  <div class="http-head">
    <strong class="mono small">${escapeHtml(s && s.name)}</strong>
    ${chip(`HTTP ${num(s && s.statusBefore, 200)} → ${num(s && s.statusAfter, 200)}`, s && s.statusBefore === s.statusAfter ? 'info' : 'warning')}
  </div>
  ${diffTable}
  <details><summary class="small">Raw request &amp; responses</summary>
    <div class="grid2" style="margin-top:6px">
      <div><div class="muted small">Request</div><pre class="code">${escapeHtml(JSON.stringify(s && s.request, null, 2))}</pre></div>
      <div><div class="muted small">Candidate Response</div><pre class="code">${escapeHtml(JSON.stringify(s && s.responseAfter, null, 2))}</pre></div>
    </div>
  </details>
</div>`;
        })
        .join('')
    : '<p class="muted">No HTTP samples provided.</p>';

  const sql = rawSpec.sql || {};
  const explainDiff = renderDiffLines(diffLines(sql.explainBefore || '', sql.explainAfter || ''));
  const perf = rawSpec.perf || {};

  const bodyHtml = `${renderHeader({
    title,
    workItemId,
    appId,
    summary,
    extraChips: breakingCount > 0 ? chip(`${breakingCount} breaking OpenAPI`, 'danger') : chip('0 breaking OpenAPI', 'success'),
  })}
<main class="layout" id="api-layout">
  <div class="stack">
    <section class="card">
      <h2>OpenAPI Diff</h2>
      ${openapiHtml}
    </section>
    <section class="card">
      <h2>HTTP Request / Response JSON Diff</h2>
      ${httpHtml}
    </section>
    <section class="card">
      <div class="vbar-row">
        <h2 class="grow">SQL Migration, EXPLAIN Delta &amp; Rollback</h2>
        <button type="button" class="btn small" id="api-sql-toggle">Unified EXPLAIN diff</button>
      </div>
      <div class="grid2" style="margin-bottom:10px">
        <div><h3 class="small muted">Forward Migration SQL</h3><pre class="code">${escapeHtml(str(sql.migration || '-- none', 50000))}</pre></div>
        <div><h3 class="small muted">Rollback SQL</h3><pre class="code">${escapeHtml(str(sql.rollback || '-- none', 50000))}</pre></div>
      </div>
      <div id="api-explain-side" class="grid2">
        <div><h3 class="small muted">EXPLAIN (Baseline)</h3><pre class="code">${escapeHtml(str(sql.explainBefore || '-- none', 50000))}</pre></div>
        <div><h3 class="small muted">EXPLAIN (Candidate)</h3><pre class="code">${escapeHtml(str(sql.explainAfter || '-- none', 50000))}</pre></div>
      </div>
      <div id="api-explain-diff" hidden>
        <h3 class="small muted">EXPLAIN Plan Diff</h3>
        ${explainDiff}
      </div>
    </section>
    <section class="card">
      <h2>Performance &amp; Resource Delta</h2>
      <div class="perf-grid">
        ${renderPerfCard('p95 Latency', perf.p95Ms && perf.p95Ms.baseline, perf.p95Ms && perf.p95Ms.candidate, 'ms', true)}
        ${renderPerfCard('Peak Memory', perf.memoryMb && perf.memoryMb.baseline, perf.memoryMb && perf.memoryMb.candidate, 'MB', true)}
        ${renderPerfCard('Throughput', perf.rps && perf.rps.baseline, perf.rps && perf.rps.candidate, ' rps', false)}
      </div>
    </section>
  </div>
  <aside class="side">
    <section class="card">
      <h2>Automated Checks</h2>
      ${renderChecks(rawSpec.checks)}
    </section>
  </aside>
</main>
${renderVerdictBar(rawSpec.options)}`;

  return renderDocument({
    kind: 'api',
    title,
    bodyHtml,
    data: { breakingCount },
    extraCss: API_CSS,
    pageFn: apiPageScript,
  });
}
