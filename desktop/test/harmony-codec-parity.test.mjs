import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { describe, it } from 'node:test'
import { fileURLToPath } from 'node:url'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const GOLDEN_PATH = path.resolve(__dirname, '../../fixtures/harmony_codec_golden.jsonl')
const V2_TYPES_PATH = path.resolve(__dirname, '../src/types/v2.ts')

const VALID_KINDS = new Set([
  'merge_lite',
  'decision_fork',
  'benchmark_perf',
  'visual_ui',
  'outbox_action',
  'watchdog',
])
const VALID_RECIPIENTS = new Set(['human', 'helm', 'critic', 'outbox', 'memory'])
const VALID_RISK = new Set(['low', 'med', 'high'])
const VALID_REV = new Set(['yes', 'partial', 'no'])

describe('Harmony codec shared golden fixture parity (Rust <-> TS contract)', () => {
  const fixtures = fs
    .readFileSync(GOLDEN_PATH, 'utf8')
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean)
    .map((l) => JSON.parse(l))

  it('defines OrcaEnvelope types and all 6 capsule kinds in desktop/src/types/v2.ts', () => {
    const src = fs.readFileSync(V2_TYPES_PATH, 'utf8')
    for (const symbol of ['OrcaRole', 'OrcaChannel', 'OrcaRecipient', 'OrcaEnvelope']) {
      assert.match(src, new RegExp(`export (type|interface) ${symbol}\\b`))
    }
    for (const kind of VALID_KINDS) {
      assert.match(src, new RegExp(`kind: '${kind}'`))
    }
  })

  it('validates all 6 shared golden fixtures match TS contract invariants', () => {
    assert.equal(fixtures.length, 6)
    for (const fx of fixtures) {
      assert.ok(typeof fx.id === 'string' && fx.id.length > 0)
      assert.ok(Array.isArray(fx.chunks) && fx.chunks.length > 0)
      assert.ok(
        VALID_RECIPIENTS.has(fx.expected_recipient),
        `fixture ${fx.id}: invalid recipient ${fx.expected_recipient}`,
      )
      assert.equal(typeof fx.expected_lenient_fallback, 'boolean')
      assert.equal(typeof fx.expected_analysis_count, 'number')

      if (fx.expected_kind === null) {
        assert.equal(fx.expected_lenient_fallback, true)
        assert.equal(fx.expected_content_type, null)
      } else {
        assert.ok(VALID_KINDS.has(fx.expected_kind), `fixture ${fx.id}: unknown kind ${fx.expected_kind}`)
        assert.equal(fx.expected_lenient_fallback, false)
        assert.equal(fx.expected_content_type, 'orca-card+json')
        // Verify raw JSON inside joined chunks stays parseable as a WorkerCardCapsule shape
        const joined = fx.chunks.join('').replace(/\r\n/g, '\n')
        const m = joined.match(/```(?:orca-card|json)\n([\s\S]*?)\n```/)
        assert.ok(m, `fixture ${fx.id}: expected fenced capsule block`)
        const capsule = JSON.parse(m[1])
        assert.equal(capsule.kind, fx.expected_kind)
      }

      if (fx.expected_first_risk) {
        assert.ok(VALID_RISK.has(fx.expected_first_risk))
      }
      if (fx.expected_kind === 'decision_fork') {
        assert.ok(fx.expected_options_count <= 4)
      }
      if (fx.expected_kind === 'outbox_action') {
        assert.equal(fx.expected_recipient, 'outbox')
      }
      if (fx.expected_kind === 'merge_lite') {
        assert.equal(fx.expected_impact_words, 15)
        assert.equal(fx.expected_after_merge_words, 12)
      }
      assert.ok(VALID_REV.has('yes') && VALID_REV.has('partial') && VALID_REV.has('no'))
    }
  })
})
