import assert from 'node:assert/strict';
import { mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';
import { generateDemoPacks, generatePack } from './generate_pack.mjs';
import { escapeHtml, reviewCore } from './lib/common.mjs';

const ROOT = resolve(import.meta.dirname, '..', '..');
const XSS_PAYLOAD = '</script><img src=x onerror=alert(1)><svg onload="alert(2)">`&"\'';

test('escapeHtml neutralizes script breakouts and HTML attributes', () => {
  const escaped = escapeHtml(XSS_PAYLOAD);
  assert.equal(escaped.includes('<'), false);
  assert.equal(escaped.includes('>'), false);
  assert.equal(escaped.includes('"'), false);
  assert.equal(escaped.includes("'"), false);
  assert.equal(escaped.includes('`'), false);
});

test('generated UI, ETL, and API packs escape XSS payloads in all dynamic fields', () => {
  const uiHtml = generatePack('ui', {
    title: XSS_PAYLOAD,
    workItemId: XSS_PAYLOAD,
    appId: XSS_PAYLOAD,
    summary: XSS_PAYLOAD,
    viewports: [{ id: '1440x900', label: XSS_PAYLOAD, beforeSrc: 'https://evil.test/a.png', afterSrc: '' }],
    hotspots: [{ id: XSS_PAYLOAD, viewport: '1440x900', x: 0.1, y: 0.1, w: 0.2, h: 0.2, label: XSS_PAYLOAD }],
    checks: [{ label: XSS_PAYLOAD, status: 'pass', detail: XSS_PAYLOAD }],
    options: [{ id: 'opt_1', label: XSS_PAYLOAD, detail: XSS_PAYLOAD }],
  });

  const etlHtml = generatePack('etl', {
    title: XSS_PAYLOAD,
    workItemId: XSS_PAYLOAD,
    appId: XSS_PAYLOAD,
    summary: XSS_PAYLOAD,
    schema: {
      baseline: [{ name: XSS_PAYLOAD, type: XSS_PAYLOAD, nullable: true }],
      candidate: [{ name: XSS_PAYLOAD, type: 'TEXT', nullable: false }],
    },
    metrics: {
      rowCount: { baseline: 10, candidate: 12 },
      nullPct: [{ column: XSS_PAYLOAD, baseline: 1, candidate: 0 }],
      distinctCount: [{ column: XSS_PAYLOAD, baseline: 5, candidate: 6 }],
    },
    idempotency: { run1Hash: XSS_PAYLOAD, run2Hash: XSS_PAYLOAD, equal: true },
    sampleRows: [{ key: XSS_PAYLOAD, column: XSS_PAYLOAD, baseline: XSS_PAYLOAD, candidate: XSS_PAYLOAD, note: XSS_PAYLOAD }],
    lineage: [{ target: XSS_PAYLOAD, owner: XSS_PAYLOAD, impact: 'high', note: XSS_PAYLOAD }],
    checks: [{ label: XSS_PAYLOAD, status: 'warn', detail: XSS_PAYLOAD }],
  });

  const apiHtml = generatePack('api', {
    title: XSS_PAYLOAD,
    workItemId: XSS_PAYLOAD,
    appId: XSS_PAYLOAD,
    summary: XSS_PAYLOAD,
    openapi: [{ method: XSS_PAYLOAD, path: XSS_PAYLOAD, classification: 'breaking', summary: XSS_PAYLOAD }],
    httpSamples: [
      {
        name: XSS_PAYLOAD,
        statusBefore: 200,
        statusAfter: 200,
        request: { q: XSS_PAYLOAD },
        responseBefore: { msg: XSS_PAYLOAD },
        responseAfter: { msg: XSS_PAYLOAD + '2' },
      },
    ],
    sql: { migration: XSS_PAYLOAD, rollback: XSS_PAYLOAD, explainBefore: XSS_PAYLOAD, explainAfter: XSS_PAYLOAD },
    perf: { p95Ms: { baseline: 100, candidate: 50 }, memoryMb: { baseline: 200, candidate: 180 }, rps: { baseline: 10, candidate: 20 } },
    checks: [{ label: XSS_PAYLOAD, status: 'fail', detail: XSS_PAYLOAD }],
  });

  for (const [kind, html] of [
    ['ui', uiHtml],
    ['etl', etlHtml],
    ['api', apiHtml],
  ]) {
    assert.equal(html.includes('<img src=x onerror='), false, `${kind} leaked raw img tag`);
    assert.equal(html.includes('<svg onload='), false, `${kind} leaked raw svg tag`);
    assert.equal(html.includes('</script><img'), false, `${kind} leaked raw </script> breakout`);
    assert.equal(/https?:\/\//i.test(html), false, `${kind} contains external URL`);
  }
});

test('demo packs have zero external URLs and include exact postMessage contract markers', () => {
  const dir = mkdtempSync(join(tmpdir(), 'orca-packs-'));
  try {
    const generated = generateDemoPacks(dir);
    assert.equal(generated.length, 5);
    for (const item of generated) {
      const html = readFileSync(item.path, 'utf8');
      assert.equal(/https?:\/\//i.test(html), false, `${item.kind} demo contains http(s) URL`);
      assert.equal(html.includes('.625rem'), false, `${item.kind} must use Fluent 2 radius tokens, not .625rem`);
      for (const marker of [
        'orca:review:init',
        'orca:review:theme',
        'orca:review:verdict',
        'orca:review:action',
        'html.dark',
        'html.light',
        'Save as Golden Case',
      ]) {
        assert.equal(html.includes(marker), true, `${item.kind} missing marker ${marker}`);
      }
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('decision_matrix rejects missing/filler counter_argument and escapes XSS in decision_matrix & diff_story', () => {
  assert.throws(
    () =>
      generatePack('decision_matrix', {
        title: 'Bad decision',
        options: [
          { id: 'a', label: 'A', summary: 'A', counterArgument: 'none', rollbackCost: 'fast', recommended: true },
          { id: 'b', label: 'B', summary: 'B', counterArgument: 'Valid concrete downside over twenty-four characters', rollbackCost: 'fast' },
        ],
      }),
    /counter_argument/,
  );

  const xss = '<svg onload=alert(1)></script><img src=x onerror=alert(2)>';
  const dmHtml = generatePack('decision_matrix', {
    title: xss,
    tldr: xss,
    options: [
      {
        id: 'opt-a',
        label: xss,
        summary: xss,
        counterArgument: 'Concrete downside with injection attempt ' + xss,
        rollbackCost: 'Feature flag rollback ' + xss,
        recommended: true,
      },
      {
        id: 'opt-b',
        label: 'Option B',
        summary: 'Alternative',
        counterArgument: 'Concrete alternative downside over twenty-four chars',
        rollbackCost: 'Revert commit',
      },
    ],
  });
  assert.equal(dmHtml.includes('<svg onload='), false);
  assert.equal(dmHtml.includes('</script><img'), false);

  const stHtml = generatePack('diff_story', {
    title: xss,
    tldr: xss,
    coveragePct: 80,
    chapters: [
      {
        title: xss,
        summary: xss,
        criticStatus: 'pass',
        slices: [{ file: 'src/a.ts', startLine: 1, endLine: 2, lines: [{ t: '+', text: xss }] }],
      },
      {
        title: 'Uncovered Changes — Auto-Attached by Daemon',
        summary: 'Edited lines omitted from bot chapters.',
        uncovered: true,
        slices: [{ file: 'src/b.ts', startLine: 10, endLine: 12, lines: [{ t: '+', text: 'const x = 1;' }] }],
      },
    ],
  });
  assert.equal(stHtml.includes('<svg onload='), false);
  assert.equal(stHtml.includes('</script><img'), false);
  assert.equal(stHtml.includes('Auto-attached by daemon'), true);

  const core = reviewCore({});
  const norm = core.normalizeVerdict({
    decision: 'request_changes',
    pinnedComments: [],
    lineComments: [{ file: 'src/a.ts', startLine: 10, endLine: 14, chapter: 2, note: 'Extract helper' }],
  });
  assert.equal(norm.lineComments.length, 1);
  assert.equal(norm.lineComments[0].file, 'src/a.ts');
  assert.equal(norm.lineComments[0].chapter, 2);
});

test('reviewCore enforces nonce, payload validation, and keyboard shortcut gating', () => {
  const core = reviewCore({});
  const posted = [];
  const inits = [];
  const themes = [];
  const hostWin = { id: 'host' };
  const ctrl = core.createController({
    expectSource: hostWin,
    post: (msg) => posted.push(msg),
    onInit: (i) => inits.push(i),
    onTheme: (t) => themes.push(t),
  });

  // Cannot send before init
  assert.equal(ctrl.sendVerdict({ decision: 'approve', pinnedComments: [] }), false);
  // Wrong source ignored
  assert.equal(ctrl.handleMessage({ source: {}, data: { type: 'orca:review:init', nonce: 'abc123', theme: 'dark' } }), false);
  // Valid init accepted
  assert.equal(
    ctrl.handleMessage({
      source: hostWin,
      data: { type: 'orca:review:init', nonce: 'nonce-1', theme: 'dark', existingVerdict: null },
    }),
    true,
  );
  assert.equal(inits.length, 1);

  // Re-init with a different nonce is rejected
  assert.equal(
    ctrl.handleMessage({ source: hostWin, data: { type: 'orca:review:init', nonce: 'nonce-2', theme: 'light' } }),
    false,
  );
  // Theme with wrong nonce rejected, right nonce accepted
  assert.equal(ctrl.handleMessage({ source: hostWin, data: { type: 'orca:review:theme', nonce: 'bad', theme: 'light' } }), false);
  assert.equal(ctrl.handleMessage({ source: hostWin, data: { type: 'orca:review:theme', nonce: 'nonce-1', theme: 'light' } }), true);
  assert.deepEqual(themes, ['light']);

  // Verdict clamps pinnedComments coordinates to [0..1] and caps at 100
  const manyPins = Array.from({ length: 105 }, (_, i) => ({
    id: `p-${i}`,
    x: -0.5,
    y: 0.2,
    w: 0.9,
    h: 0.9,
    viewport: '390x844',
    note: 'Clipped',
  }));
  assert.equal(
    ctrl.sendVerdict({
      decision: 'request_changes',
      note: 'Fix mobile header',
      saveAsGolden: true,
      pinnedComments: manyPins,
    }),
    true,
  );
  assert.equal(posted.length, 1);
  assert.equal(posted[0].type, 'orca:review:verdict');
  assert.equal(posted[0].nonce, 'nonce-1');
  assert.equal(posted[0].payload.pinnedComments.length, 100);
  assert.equal(posted[0].payload.pinnedComments[0].x, 0);
  assert.equal(posted[0].payload.pinnedComments[0].h, 0.8);

  // Keyboard shortcuts gated when typing in input/textarea
  assert.equal(core.keyToIntent({ key: 'a', target: { tagName: 'TEXTAREA' } }), null);
  assert.equal(core.keyToIntent({ key: ' ', target: { tagName: 'INPUT' } }), null);
  assert.deepEqual(core.keyToIntent({ key: 'a', target: { tagName: 'DIV' } }), { kind: 'decision', value: 'approve' });
  assert.deepEqual(core.keyToIntent({ key: ' ', target: { tagName: 'DIV' } }), { kind: 'cycle', value: 'cycle' });
  assert.deepEqual(core.keyToIntent({ key: 'j', target: { tagName: 'BODY' } }), { kind: 'action', value: 'next' });
  assert.deepEqual(core.keyToIntent({ key: 'k', target: { tagName: 'BODY' } }), { kind: 'action', value: 'prev' });
});

test('eval schemas and 6 starter golden cases align with locked contract', () => {
  const schemaDir = join(ROOT, 'evals', 'schemas');
  const expectedSchemas = [
    'work-item.schema.json',
    'handoff.schema.json',
    'eval-report.schema.json',
    'critic-report.schema.json',
    'decision-gate.schema.json',
    'verdict.schema.json',
  ];
  const schemas = {};
  for (const name of expectedSchemas) {
    const parsed = JSON.parse(readFileSync(join(schemaDir, name), 'utf8'));
    schemas[name] = parsed;
  }

  const casesDir = join(ROOT, 'evals', 'golden', 'cases');
  const caseFiles = readdirSync(casesDir).filter((f) => f.endsWith('.json'));
  assert.equal(caseFiles.length >= 6, true);

  const validStates = new Set(schemas['work-item.schema.json'].properties.state.enum);
  const validKinds = new Set(schemas['work-item.schema.json'].properties.app_kind.enum);
  const validDecisions = new Set(schemas['verdict.schema.json'].properties.decision.enum);
  const validBots = new Set(schemas['work-item.schema.json'].properties.owner_bot.enum);
  const validClaimVerdicts = new Set(schemas['critic-report.schema.json'].properties.claims.items.properties.verdict.enum);

  assert.equal(validKinds.has('openshift'), true, 'work-item schema must include openshift');
  assert.equal(schemas['verdict.schema.json'].properties.pinned_comments.maxItems, 100);

  for (const file of caseFiles) {
    const c = JSON.parse(readFileSync(join(casesDir, file), 'utf8'));
    assert.equal(typeof c.work_item.id, 'string', `${file} work_item.id required`);
    assert.equal(validKinds.has(c.work_item.app_kind), true, `${file} invalid app_kind`);
    assert.equal(validStates.has(c.work_item.state), true, `${file} invalid state`);
    assert.equal(validBots.has(c.work_item.owner_bot), true, `${file} invalid owner_bot`);
    assert.equal(typeof c.work_item.dedupe_key, 'string', `${file} dedupe_key required`);
    assert.equal(Number.isInteger(c.work_item.created_at), true, `${file} work_item.created_at required`);
    for (const chk of c.eval_report.checks) {
      assert.equal(typeof chk.passed, 'boolean', `${file} eval check.passed must be boolean`);
      assert.equal(Number.isInteger(chk.duration_ms), true, `${file} eval check.duration_ms required`);
    }
    assert.equal(typeof c.eval_report.summary, 'string', `${file} eval_report.summary required`);
    assert.equal(validDecisions.has(c.expected_verdict.decision), true, `${file} invalid decision`);
    assert.equal(Number.isInteger(c.expected_verdict.decided_at), true, `${file} decided_at required`);
    assert.notEqual(
      c.critic_report.critic_session_id,
      c.critic_report.writer_session_id,
      `${file} critic_session_id must differ from writer_session_id`,
    );
    assert.equal(c.critic_report.claims.length >= 1, true, `${file} critic claims required`);
    for (const cl of c.critic_report.claims) {
      assert.equal(validClaimVerdicts.has(cl.verdict), true, `${file} invalid claim verdict`);
    }
    assert.equal(typeof c.decision_gate.id, 'string', `${file} decision_gate.id required`);
    assert.equal(typeof c.decision_gate.summary.headline, 'string', `${file} decision_gate.summary.headline required`);
    for (const pin of c.expected_verdict.pinned_comments) {
      assert.equal(pin.x >= 0 && pin.x <= 1, true);
      assert.equal(pin.y >= 0 && pin.y <= 1, true);
      assert.equal(pin.w >= 0 && pin.w <= 1, true);
      assert.equal(pin.h >= 0 && pin.h <= 1, true);
    }
  }
});
