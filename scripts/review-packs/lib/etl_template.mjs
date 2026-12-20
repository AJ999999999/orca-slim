import {
  arr,
  chip,
  diffSchema,
  escapeHtml,
  num,
  oneOf,
  renderChecks,
  renderDocument,
  renderHeader,
  renderVerdictBar,
  str,
} from './common.mjs';

const ETL_CSS = `
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:10px}
.kpi{border:1px solid var(--border);border-radius:var(--radius-sm);padding:8px 10px}
.kpi .val{font-size:var(--text-lg);font-weight:600;font-family:var(--font-mono)}
.lineage{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:8px}
.lineage li{border:1px solid var(--border);border-radius:var(--radius-sm);padding:8px 10px;display:flex;flex-direction:column;gap:4px}
.lineage-head{display:flex;align-items:center;gap:6px}
.cell-diff{background:color-mix(in srgb,var(--status-warning) 14%,transparent);font-weight:600}
`;

export function buildEtlDemoSpec() {
  return {
    title: 'Sample Orders ETL — Daily Partition Currency Normalization',
    workItemId: 'wi-demo-etl-01',
    appId: 'sample-orders-etl',
    summary: 'Python + DuckDB/Polars job normalizing settlement_amount_cents on seeded 2026-04-01 fixture.',
    pipeline: { name: 'orders_daily_rollup', partition: '2026-04-01' },
    schema: {
      baseline: [
        { name: 'order_id', type: 'VARCHAR', nullable: false },
        { name: 'customer_id', type: 'VARCHAR', nullable: false },
        { name: 'gross_amount', type: 'DOUBLE', nullable: false },
        { name: 'currency', type: 'VARCHAR', nullable: true },
        { name: 'legacy_tax_flag', type: 'BOOLEAN', nullable: true },
      ],
      candidate: [
        { name: 'order_id', type: 'VARCHAR', nullable: false },
        { name: 'customer_id', type: 'VARCHAR', nullable: false },
        { name: 'gross_amount', type: 'DECIMAL(18,2)', nullable: false },
        { name: 'currency', type: 'VARCHAR', nullable: false },
        { name: 'settlement_cents', type: 'BIGINT', nullable: false },
      ],
    },
    metrics: {
      rowCount: { baseline: 12480, candidate: 12480 },
      nullPct: [
        { column: 'currency', baseline: 1.8, candidate: 0.0 },
        { column: 'settlement_cents', baseline: 100.0, candidate: 0.0 },
      ],
      distinctCount: [
        { column: 'order_id', baseline: 12480, candidate: 12480 },
        { column: 'customer_id', baseline: 3910, candidate: 3910 },
        { column: 'currency', baseline: 4, candidate: 3 },
      ],
    },
    idempotency: {
      run1Hash: 'sha256:9f2c8d41a0e3b7c1',
      run2Hash: 'sha256:9f2c8d41a0e3b7c1',
      equal: true,
    },
    sampleRows: [
      {
        key: 'ORD-90012',
        column: 'gross_amount',
        baseline: '149.99000001',
        candidate: '149.99',
        note: 'Fixed IEEE-754 float drift via DECIMAL(18,2)',
      },
      {
        key: 'ORD-90045',
        column: 'currency',
        baseline: 'NULL',
        candidate: 'USD',
        note: 'Backfilled missing currency from account default',
      },
      {
        key: 'ORD-90108',
        column: 'settlement_cents',
        baseline: '(new)',
        candidate: '14999',
        note: 'Derived integer cents column',
      },
    ],
    lineage: [
      { target: 'finance.invoice_ledger_v2', owner: 'etl', impact: 'warn', note: 'Consumes gross_amount; verify DECIMAL(18,2) cast' },
      { target: 'bi.daily_revenue_mart', owner: 'app', impact: 'info', note: 'Reads order_id, currency — backward compatible' },
      { target: 'compliance.tax_audit_export', owner: 'etl', impact: 'high', note: 'References legacy_tax_flag (removed in candidate)' },
    ],
    checks: [
      { label: 'Idempotency double-run hash match', status: 'pass', detail: 'run1 == run2 (sha256:9f2c8d41a0e3b7c1)' },
      { label: 'Primary key uniqueness (order_id)', status: 'pass', detail: '12,480 / 12,480 unique' },
      { label: 'Removed column downstream scan', status: 'warn', detail: 'legacy_tax_flag referenced by compliance.tax_audit_export' },
    ],
    options: [
      { id: 'ship_with_alias', label: 'Approve & keep legacy_tax_flag view alias', recommended: true },
      { id: 'block_for_migration', label: 'Hold until compliance.tax_audit_export migrates' },
    ],
  };
}

function renderComparisonBars(label, baseVal, candVal, unit = '', warnDelta = false) {
  const max = Math.max(Math.abs(baseVal), Math.abs(candVal), 1);
  const basePct = Math.max(2, Math.round((Math.abs(baseVal) / max) * 100));
  const candPct = Math.max(2, Math.round((Math.abs(candVal) / max) * 100));
  const delta = candVal - baseVal;
  const deltaStr = `${delta >= 0 ? '+' : ''}${Number.isInteger(delta) ? delta : delta.toFixed(2)}${unit}`;
  return `<div class="cmp">
  <div class="mono small">${escapeHtml(label)}</div>
  <div class="bars">
    <div class="bar base" style="width:${basePct}%" title="Baseline: ${escapeHtml(baseVal)}${escapeHtml(unit)}"></div>
    <div class="bar ${warnDelta && delta !== 0 ? 'warn' : 'cand'}" style="width:${candPct}%" title="Candidate: ${escapeHtml(candVal)}${escapeHtml(unit)}"></div>
  </div>
  <div class="mono small" style="text-align:right">${escapeHtml(baseVal)}${escapeHtml(unit)} → ${escapeHtml(candVal)}${escapeHtml(unit)} <span class="muted">(${escapeHtml(deltaStr)})</span></div>
</div>`;
}

function etlPageScript(shell) {
  'use strict';
  var doc = document;
  var filterMode = 'changed';
  var toggleBtn = doc.getElementById('etl-schema-toggle');
  var layoutEl = doc.getElementById('etl-layout');
  function applySchemaFilter() {
    Array.prototype.forEach.call(doc.querySelectorAll('#etl-schema-body tr'), function (tr) {
      var ch = tr.getAttribute('data-change');
      tr.hidden = filterMode === 'changed' && ch === 'unchanged';
    });
    if (toggleBtn) toggleBtn.textContent = filterMode === 'changed' ? 'Show unchanged columns' : 'Hide unchanged columns';
  }
  if (toggleBtn) {
    toggleBtn.addEventListener('click', function () {
      filterMode = filterMode === 'changed' ? 'all' : 'changed';
      applySchemaFilter();
    });
  }
  shell.onCycle = function () {
    filterMode = filterMode === 'changed' ? 'all' : 'changed';
    applySchemaFilter();
  };
  shell.onAction = function (action) {
    if (action === 'toggle_sidebar' && layoutEl) layoutEl.classList.toggle('no-side');
  };
  applySchemaFilter();
}

export function renderEtlPack(rawSpec = {}) {
  const title = str(rawSpec.title || 'ETL Data Review', 200);
  const workItemId = str(rawSpec.workItemId, 64);
  const appId = str(rawSpec.appId, 64);
  const summary = str(rawSpec.summary, 600);
  const schemaRows = rawSpec.schemaDiff
    ? arr(rawSpec.schemaDiff, 500)
    : diffSchema(rawSpec.schema && rawSpec.schema.baseline, rawSpec.schema && rawSpec.schema.candidate);

  const metrics = rawSpec.metrics || {};
  const rowCount = metrics.rowCount || { baseline: 0, candidate: 0 };
  const baseRows = num(rowCount.baseline, 0, 0);
  const candRows = num(rowCount.candidate, 0, 0);
  const idem = rawSpec.idempotency || {};
  const run1 = str(idem.run1Hash || 'n/a', 128);
  const run2 = str(idem.run2Hash || 'n/a', 128);
  const idemEqual = typeof idem.equal === 'boolean' ? idem.equal : run1 === run2 && run1 !== 'n/a';

  const schemaHtml = schemaRows.length
    ? `<table><thead><tr><th>Column</th><th>Change</th><th>Baseline</th><th>Candidate</th></tr></thead><tbody id="etl-schema-body">${schemaRows
        .map((r) => {
          const ch = oneOf(r.change, ['added', 'removed', 'type_changed', 'nullability_changed', 'unchanged'], 'unchanged');
          const tone = ch === 'removed' ? 'danger' : ch === 'added' ? 'success' : ch === 'unchanged' ? 'neutral' : 'warning';
          const fmt = (col) => (col ? `${col.type}${col.nullable === false ? ' NOT NULL' : ''}` : '—');
          return `<tr class="row-${escapeHtml(ch)}" data-change="${escapeHtml(ch)}">
  <td class="mono">${escapeHtml(r.name)}</td>
  <td>${chip(ch, tone)}</td>
  <td class="mono">${escapeHtml(fmt(r.from))}</td>
  <td class="mono">${escapeHtml(fmt(r.to))}</td>
</tr>`;
        })
        .join('')}</tbody></table>`
    : '<p class="muted">No schema metadata provided.</p>';

  const nullBars = arr(metrics.nullPct, 100)
    .map((m) => renderComparisonBars(`${str(m.column, 64)} null %`, num(m.baseline, 0, 0, 100), num(m.candidate, 0, 0, 100), '%', true))
    .join('');
  const distinctBars = arr(metrics.distinctCount, 100)
    .map((m) => renderComparisonBars(`${str(m.column, 64)} distinct`, num(m.baseline, 0, 0), num(m.candidate, 0, 0), '', true))
    .join('');

  const sampleRows = arr(rawSpec.sampleRows, 200);
  const samplesHtml = sampleRows.length
    ? `<table><thead><tr><th>Key</th><th>Column</th><th>Baseline</th><th>Candidate</th><th>Note</th></tr></thead><tbody>${sampleRows
        .map(
          (r) => `<tr>
  <td class="mono">${escapeHtml(r && r.key)}</td>
  <td class="mono">${escapeHtml(r && r.column)}</td>
  <td class="mono">${escapeHtml(r && r.baseline)}</td>
  <td class="mono cell-diff">${escapeHtml(r && r.candidate)}</td>
  <td>${escapeHtml(r && r.note)}</td>
</tr>`,
        )
        .join('')}</tbody></table>`
    : '<p class="muted">Zero changed sample rows.</p>';

  const lineage = arr(rawSpec.lineage, 100);
  const lineageHtml = lineage.length
    ? `<ul class="lineage">${lineage
        .map((l) => {
          const imp = oneOf(l && l.impact, ['high', 'warn', 'info'], 'info');
          const tone = imp === 'high' ? 'danger' : imp === 'warn' ? 'warning' : 'info';
          return `<li>
  <div class="lineage-head">${chip(imp, tone)} <strong class="mono small">${escapeHtml(l && l.target)}</strong></div>
  ${l && l.owner ? `<div class="muted small">Owner: ${escapeHtml(l.owner)}</div>` : ''}
  ${l && l.note ? `<div class="small">${escapeHtml(l.note)}</div>` : ''}
</li>`;
        })
        .join('')}</ul>`
    : '<p class="muted small">No downstream consumers impacted.</p>';

  const idemChip = idemEqual ? chip('Idempotent: run1 == run2', 'success') : chip('Non-idempotent: run1 != run2', 'danger');
  const bodyHtml = `${renderHeader({
    title,
    workItemId,
    appId,
    summary,
    extraChips: `${idemChip}`,
  })}
<main class="layout" id="etl-layout">
  <div class="stack">
    <section class="card">
      <div class="kpis">
        <div class="kpi"><div class="muted small">Baseline rows</div><div class="val">${escapeHtml(baseRows)}</div></div>
        <div class="kpi"><div class="muted small">Candidate rows</div><div class="val">${escapeHtml(candRows)}</div></div>
        <div class="kpi"><div class="muted small">Idempotency run1</div><div class="val small">${escapeHtml(run1)}</div></div>
        <div class="kpi"><div class="muted small">Idempotency run2</div><div class="val small">${escapeHtml(run2)}</div></div>
      </div>
    </section>
    <section class="card">
      <div class="vbar-row">
        <h2 class="grow">Schema Diff</h2>
        <button type="button" class="btn small" id="etl-schema-toggle">Show unchanged columns</button>
      </div>
      ${schemaHtml}
    </section>
    <section class="card">
      <h2>Row Count, Null % &amp; Distinct Count</h2>
      <div class="legend"><span><i style="background:var(--muted-foreground)"></i>Baseline</span><span><i style="background:var(--callout-note)"></i>Candidate</span></div>
      ${renderComparisonBars('Total rows', baseRows, candRows, '', true)}
      ${nullBars}
      ${distinctBars}
    </section>
    <section class="card">
      <h2>Top-${sampleRows.length} Changed Sample Rows</h2>
      ${samplesHtml}
    </section>
    <section class="card">
      <h2>Automated Checks</h2>
      ${renderChecks(rawSpec.checks)}
    </section>
  </div>
  <aside class="side">
    <section class="card">
      <h2>Downstream Lineage Blast Radius (${lineage.length})</h2>
      ${lineageHtml}
    </section>
  </aside>
</main>
${renderVerdictBar(rawSpec.options)}`;

  return renderDocument({
    kind: 'etl',
    title,
    bodyHtml,
    data: { idempotency: { run1, run2, equal: idemEqual } },
    extraCss: ETL_CSS,
    pageFn: etlPageScript,
  });
}
