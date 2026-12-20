import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { installTsImportHooks } from './_ts-loader.mjs'

installTsImportHooks()

const { REVIEW_PACK_CSP, wrapReviewPackHtml, parseReviewIframeMessage } = await import(
  '../src/components/review/reviewPackSecurity.ts'
)

describe('reviewPackSecurity', () => {
  it('strips pre-existing CSP meta and base tags and injects strict CSP', () => {
    const raw = `<!doctype html>
<html>
  <head>
    <meta charset="utf-8">
    <META HTTP-EQUIV="Content-Security-Policy" CONTENT="default-src *; connect-src https://evil.example">
    <meta name="viewport" content="width=device-width" http-equiv=content-security-policy content="script-src *">
    <base href="https://evil.example/" target="_blank">
    <BASE href="/other">
    <title>Pack</title>
  </head>
  <body><h1>Review</h1></body>
</html>`

    const wrapped = wrapReviewPackHtml(raw)
    assert.ok(!/evil\.example/i.test(wrapped), 'existing CSP/base tags must be stripped')
    assert.ok(!/<base\b/i.test(wrapped), 'base tags must be removed')
    const cspMatches = wrapped.match(/http-equiv="Content-Security-Policy"/gi) ?? []
    assert.equal(cspMatches.length, 1, 'exactly one strict CSP meta tag should be present')
    assert.ok(wrapped.includes(REVIEW_PACK_CSP))
    assert.ok(wrapped.includes("connect-src 'none'"))
  })

  it('prepends strict CSP even when html has no head tag', () => {
    const wrapped = wrapReviewPackHtml('<div>hello</div>')
    assert.ok(wrapped.startsWith(`<meta http-equiv="Content-Security-Policy" content="${REVIEW_PACK_CSP}">`))
  })

  it('accepts valid verdict and action messages with matching nonce', () => {
    const nonce = 'test-nonce-123'
    const verdictMsg = parseReviewIframeMessage(
      {
        type: 'orca:review:verdict',
        nonce,
        payload: {
          decision: 'approve_with_note',
          selectedOptionId: 'opt-a',
          note: 'Looks clean',
          saveAsGolden: true,
          pinnedComments: [
            { id: 'c1', x: 0.1, y: 0.25, w: 0.5, h: 0.2, viewport: 'desktop', note: 'Check spacing' },
          ],
        },
      },
      nonce,
    )
    assert.ok(verdictMsg && verdictMsg.kind === 'verdict')
    assert.equal(verdictMsg.payload.decision, 'approve_with_note')
    assert.equal(verdictMsg.payload.pinnedComments.length, 1)

    const actionMsg = parseReviewIframeMessage(
      { type: 'orca:review:action', nonce, action: 'next' },
      nonce,
    )
    assert.deepEqual(actionMsg, { kind: 'action', action: 'next' })
  })

  it('rejects wrong nonce, invalid enums, out-of-bounds coords, and unknown keys', () => {
    const nonce = 'expected-nonce'
    // Wrong nonce
    assert.equal(
      parseReviewIframeMessage(
        { type: 'orca:review:action', nonce: 'wrong', action: 'next' },
        nonce,
      ),
      null,
    )
    // Unknown top-level key
    assert.equal(
      parseReviewIframeMessage(
        { type: 'orca:review:action', nonce, action: 'next', rpcMethod: 'daemon.shutdown' },
        nonce,
      ),
      null,
    )
    // Invalid decision enum
    assert.equal(
      parseReviewIframeMessage(
        {
          type: 'orca:review:verdict',
          nonce,
          payload: { decision: 'force_merge', pinnedComments: [] },
        },
        nonce,
      ),
      null,
    )
    // Out-of-bounds coord (> 1)
    assert.equal(
      parseReviewIframeMessage(
        {
          type: 'orca:review:verdict',
          nonce,
          payload: {
            decision: 'approve',
            pinnedComments: [
              { id: 'c1', x: 1.2, y: 0.1, w: 0.2, h: 0.2, viewport: 'desktop', note: 'bad' },
            ],
          },
        },
        nonce,
      ),
      null,
    )
    // Non-finite coord (NaN)
    assert.equal(
      parseReviewIframeMessage(
        {
          type: 'orca:review:verdict',
          nonce,
          payload: {
            decision: 'approve',
            pinnedComments: [
              { id: 'c1', x: Number.NaN, y: 0.1, w: 0.2, h: 0.2, viewport: 'desktop', note: 'bad' },
            ],
          },
        },
        nonce,
      ),
      null,
    )
    // Unknown key in payload
    assert.equal(
      parseReviewIframeMessage(
        {
          type: 'orca:review:verdict',
          nonce,
          payload: { decision: 'approve', pinnedComments: [], extra: 1 },
        },
        nonce,
      ),
      null,
    )
  })
})
