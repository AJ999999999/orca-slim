// Self-contained Decision Matrix Review Pack (decision-review.html).
// Strict anti-gaming validation: 2..4 options, <= 6 criteria, mandatory counterArgument (>= 24 chars)
// and rollbackCost on EVERY option so bots cannot bury risks on their recommended option.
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

const FILLER_RE = /^(?:none|n\/?a|nil|nothing|no\s+risks?|no\s+downsides?|tbd|\.+|-+)$/i;

const EXTRA_CSS = `
.dm-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:var(--space-3)}
.dm-opt{display:flex;flex-direction:column;gap:var(--space-2);text-align:left;padding:var(--space-3);border:1px solid var(--border);border-radius:var(--radius-lg);background:var(--card);color:var(--foreground);cursor:pointer;font:inherit;transition:border-color 120ms ease}
.dm-opt:hover{border-color:var(--border-strong)}
.dm-opt[aria-pressed=true]{border-color:var(--foreground);box-shadow:0 0 0 1px var(--foreground)}
.dm-opt-head{display:flex;align-items:center;justify-content:space-between;gap:var(--space-2);font-weight:600;font-size:var(--text-sm)}
.dm-opt-desc{font-size:var(--text-xs);color:var(--muted-foreground);line-height:1.45;margin:0}
.dm-opt-meta{display:flex;flex-wrap:wrap;gap:var(--space-1-5);margin-top:auto}
.dm-detail{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:var(--space-3);margin-top:var(--space-3)}
.dm-box{padding:var(--space-3);border-radius:var(--radius-md);border:1px solid var(--border);background:var(--secondary)}
.dm-box h3{margin:0 0 var(--space-1);font-size:var(--text-xs);text-transform:uppercase;letter-spacing:.03em;color:var(--muted-foreground)}
.dm-box.warn h3{color:var(--status-warning-text)}
.dm-box p{margin:0;font-size:var(--text-sm);line-height:1.45}
.dm-table-wrap{overflow-x:auto}
.dm-cell-good{color:var(--status-success);font-weight:500}
.dm-cell-warn{color:var(--status-warning-text)}
.dm-cell-bad{color:var(--destructive);font-weight:500}
`;

export function validateDecisionSpec(spec) {
  if (!spec || typeof spec !== 'object') {
    throw new Error('decision_matrix spec must be an object');
  }
  const rawOptions = Array.isArray(spec.options) ? spec.options : [];
  if (rawOptions.length < 2 || rawOptions.length > 4) {
    throw new Error(`decision_matrix requires 2..4 options, got ${rawOptions.length}`);
  }
  const seenIds = new Set();
  const options = rawOptions.map((o, idx) => {
    if (!o || typeof o !== 'object') throw new Error(`options[${idx}] must be an object`);
    const id = str(o.id, 64).trim();
    if (!/^[A-Za-z0-9_.-]{1,64}$/.test(id)) {
      throw new Error(`options[${idx}].id is invalid: ${id}`);
    }
    if (seenIds.has(id)) throw new Error(`duplicate option id: ${id}`);
    seenIds.add(id);

    const label = str(o.label, 200).trim();
    const summary = str(o.summary || o.detail, 600).trim();
    const rationale = str(o.rationale || o.why, 1200).trim();
    const counterArgument = str(o.counterArgument || o.counter_argument, 1200).trim();
    const rollbackCost = str(o.rollbackCost || o.rollback_cost, 300).trim();
    const effort = str(o.effort, 80).trim();
    const blastRadius = str(o.blastRadius || o.blast_radius, 300).trim();
    const reversibility = oneOf(
      o.reversibility,
      ['trivial', 'moderate', 'one_way'],
      'moderate',
    );
    if (!label) throw new Error(`options[${idx}].label is required`);
    if (counterArgument.length < 24 || FILLER_RE.test(counterArgument)) {
      throw new Error(
        `options[${idx}] (${id}) must include a concrete counter_argument (>= 24 chars, non-filler)`,
      );
    }
    if (!rollbackCost || FILLER_RE.test(rollbackCost)) {
      throw new Error(`options[${idx}] (${id}) must include a non-empty rollback_cost`);
    }
    return {
      id,
      label,
      summary: summary || rationale,
      rationale: rationale || summary,
      counterArgument,
      rollbackCost,
      effort: effort || 'unspecified',
      blastRadius: blastRadius || 'scoped',
      reversibility,
      recommended: o.recommended === true,
    };
  });

  const rawCriteria = Array.isArray(spec.criteria) ? spec.criteria : [];
  if (rawCriteria.length > 6) {
    throw new Error(`decision_matrix allows at most 6 criteria rows, got ${rawCriteria.length}`);
  }
  const criteria = rawCriteria.map((c) => {
    const label = str(c && c.label, 120).trim();
    const values = {};
    const rawVals = c && typeof c.values === 'object' && c.values ? c.values : {};
    for (const opt of options) {
      const cell = rawVals[opt.id];
      if (cell && typeof cell === 'object') {
        values[opt.id] = {
          text: str(cell.text, 200),
          tone: oneOf(cell.tone, ['good', 'warn', 'bad', 'neutral'], 'neutral'),
        };
      } else {
        values[opt.id] = { text: str(cell, 200), tone: 'neutral' };
      }
    }
    return { label: label || 'Criterion', values };
  });

  return {
    workItemId: str(spec.workItemId || spec.work_item_id, 64),
    appId: str(spec.appId || spec.app_id, 64),
    title: str(spec.title || 'Decision Matrix', 240),
    tldr: str(spec.tldr || spec.summary, 1000),
    ask: str(spec.ask || `Pick 1 of ${options.length}`, 80),
    evidenceStatus: oneOf(
      spec.evidenceStatus || spec.evidence_status,
      ['verified', 'partial_verified', 'not_verified'],
      'partial_verified',
    ),
    options,
    criteria,
    checks: arr(spec.checks, 50),
  };
}

function decisionPage(shell, data) {
  var opts = data.options || [];
  var buttons = Array.prototype.slice.call(document.querySelectorAll('.dm-opt'));
  var titleEl = document.getElementById('dm-d-title');
  var whyEl = document.getElementById('dm-d-why');
  var counterEl = document.getElementById('dm-d-counter');
  var impactEl = document.getElementById('dm-d-impact');
  var idx = 0;
  for (var i = 0; i < opts.length; i++) {
    if (opts[i].recommended) {
      idx = i;
      break;
    }
  }
  function show(nextIdx) {
    if (!opts.length) return;
    idx = (nextIdx + opts.length) % opts.length;
    var cur = opts[idx];
    buttons.forEach(function (b, j) {
      b.setAttribute('aria-pressed', j === idx ? 'true' : 'false');
    });
    if (titleEl) titleEl.textContent = cur.label + (cur.recommended ? ' (Recommended)' : '');
    if (whyEl) whyEl.textContent = cur.rationale || cur.summary;
    if (counterEl) counterEl.textContent = cur.counterArgument;
    if (impactEl) {
      impactEl.textContent = 'Blast radius: ' + cur.blastRadius + ' · Rollback: ' + cur.rollbackCost;
    }
    if (shell.selectOption) shell.selectOption(cur.id);
  }
  buttons.forEach(function (b, j) {
    b.addEventListener('click', function () {
      show(j);
    });
  });
  shell.onCycle = function () {
    show(idx + 1);
  };
  show(idx);
}

export function renderDecisionPack(spec) {
  const norm = validateDecisionSpec(spec);
  const revTone = { trivial: 'success', moderate: 'warning', one_way: 'danger' };
  const revLabel = { trivial: 'Trivial revert', moderate: 'Moderate revert', one_way: 'One-way' };
  const evTone = { verified: 'success', partial_verified: 'warning', not_verified: 'danger' };

  const cardsHtml = norm.options
    .map(
      (o) => `<button type="button" class="dm-opt" data-opt-id="${escapeHtml(o.id)}" aria-pressed="${o.recommended ? 'true' : 'false'}">
  <div class="dm-opt-head"><span>${escapeHtml(o.label)}</span>${o.recommended ? chip('Recommended', 'success') : ''}</div>
  <p class="dm-opt-desc">${escapeHtml(o.summary)}</p>
  <div class="dm-opt-meta">${chip(`Effort: ${o.effort}`)}${chip(revLabel[o.reversibility], revTone[o.reversibility])}</div>
</button>`,
    )
    .join('');

  const tableHtml = norm.criteria.length
    ? `<section class="card"><h2>Trade-Off Matrix</h2><div class="dm-table-wrap"><table>
  <thead><tr><th>Criterion</th>${norm.options
    .map((o) => `<th>${escapeHtml(o.label)}${o.recommended ? ' ★' : ''}</th>`)
    .join('')}</tr></thead>
  <tbody>${norm.criteria
    .map(
      (c) => `<tr><td>${escapeHtml(c.label)}</td>${norm.options
        .map((o) => {
          const cell = c.values[o.id] || { text: '', tone: 'neutral' };
          const cls = cell.tone !== 'neutral' ? ` class="dm-cell-${cell.tone}"` : '';
          return `<td${cls}>${escapeHtml(cell.text)}</td>`;
        })
        .join('')}</tr>`,
    )
    .join('')}</tbody>
</table></div></section>`
    : '';

  const verdictOptions = norm.options.map((o) => ({
    id: o.id,
    label: o.label,
    detail: o.summary,
    recommended: o.recommended,
  }));

  const bodyHtml = `${renderHeader({
    title: norm.title,
    workItemId: norm.workItemId,
    appId: norm.appId,
    summary: norm.tldr,
    extraChips: `${chip(norm.ask, 'warning')}${chip(`evidence: ${norm.evidenceStatus}`, evTone[norm.evidenceStatus])}`,
  })}
<main class="layout" id="ov-layout">
  <div class="stack">
    <section class="card">
      <h2>Options — Select to Inspect Counter-Arguments &amp; Rollback</h2>
      <div class="dm-grid">${cardsHtml}</div>
      <div class="dm-detail" aria-live="polite">
        <div class="dm-box"><h3>Why It Works · <span id="dm-d-title"></span></h3><p id="dm-d-why"></p></div>
        <div class="dm-box warn"><h3>Strongest Counter-Argument</h3><p id="dm-d-counter"></p></div>
        <div class="dm-box"><h3>Blast Radius &amp; Rollback</h3><p id="dm-d-impact"></p></div>
      </div>
    </section>
    ${tableHtml}
  </div>
  <aside class="side">
    <section class="card"><h2>Automated Checks</h2>${renderChecks(norm.checks)}</section>
  </aside>
</main>
${renderVerdictBar(verdictOptions)}`;

  return renderDocument({
    kind: 'decision_matrix',
    title: `${norm.title} — Decision Matrix`,
    bodyHtml,
    data: { options: norm.options },
    extraCss: EXTRA_CSS,
    pageFn: decisionPage,
  });
}

export function buildDecisionDemoSpec() {
  return {
    workItemId: 'wi-demo-dec',
    appId: 'billing-api',
    title: 'Prevent duplicate charges during webhook retry storms',
    tldr: 'Recommend Option A (Postgres idempotency table) for single-transaction ACID safety with zero new infrastructure.',
    ask: 'Pick 1 of 3',
    evidenceStatus: 'verified',
    options: [
      {
        id: 'opt-postgres',
        label: 'A · Postgres Idempotency Key',
        summary: 'Additive payment_idempotency table committed in the same DB transaction as the ledger row.',
        rationale: 'Guarantees atomicity with ledger writes; duplicate webhooks return the stored receipt deterministically.',
        counterArgument: 'Adds ~1.2ms write latency and requires a 30-day TTL pruning job so the key table stays bounded.',
        rollbackCost: 'Disable via feature flag in <1 minute; additive table stays harmless.',
        effort: '2h',
        blastRadius: '1 new table, 2 billing service files',
        reversibility: 'trivial',
        recommended: true,
      },
      {
        id: 'opt-redis',
        label: 'B · Redis Distributed Lock',
        summary: 'Short-TTL Redis lock around Stripe call before writing ledger.',
        rationale: 'Offloads contention from Postgres during peak retry bursts.',
        counterArgument: 'Redis failover or GC pauses can drop locks mid-flight, still allowing duplicate charges without a DB constraint.',
        rollbackCost: 'Helm config + Redis secret rollback (~10 minutes).',
        effort: '4h',
        blastRadius: 'New Redis cluster dependency + webhook worker',
        reversibility: 'moderate',
        recommended: false,
      },
      {
        id: 'opt-client',
        label: 'C · Frontend Submit Debounce Only',
        summary: 'Disable checkout button after first click.',
        rationale: 'Minimal UI diff that stops accidental double clicks.',
        counterArgument: 'Completely fails to stop Stripe webhook retries or mobile reconnects, leaving duplicate charges unfixed.',
        rollbackCost: 'Single UI commit revert (<1 minute).',
        effort: '30m',
        blastRadius: 'Web checkout button only',
        reversibility: 'trivial',
        recommended: false,
      },
    ],
    criteria: [
      {
        label: 'Atomic with Ledger',
        values: {
          'opt-postgres': { text: 'Yes (ACID tx)', tone: 'good' },
          'opt-redis': { text: 'No (failover split)', tone: 'warn' },
          'opt-client': { text: 'No (bypasses UI)', tone: 'bad' },
        },
      },
      {
        label: 'New Infra Required',
        values: {
          'opt-postgres': { text: 'None', tone: 'good' },
          'opt-redis': { text: 'Redis cluster', tone: 'warn' },
          'opt-client': { text: 'None', tone: 'good' },
        },
      },
    ],
    checks: [
      { status: 'pass', label: 'Critic reviewed all 3 options', detail: '0 wrong, 0 blocking doubtful' },
    ],
  };
}
