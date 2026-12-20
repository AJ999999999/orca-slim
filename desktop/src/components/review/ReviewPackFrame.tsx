import { useEffect, useMemo, useRef } from 'react'
import type { ReviewHostAction, ReviewTheme, ReviewVerdict } from '../../types/workbench'
import { parseReviewIframeMessage, wrapReviewPackHtml } from './reviewPackSecurity'

interface Props {
  gateId: string
  packHtml: string
  theme: ReviewTheme
  existingVerdict: ReviewVerdict | null
  onVerdict: (verdict: ReviewVerdict) => void
  onAction: (action: ReviewHostAction) => void
}

export function ReviewPackFrame({
  gateId,
  packHtml,
  theme,
  existingVerdict,
  onVerdict,
  onAction,
}: Props) {
  const iframeRef = useRef<HTMLIFrameElement | null>(null)
  const loadedRef = useRef(false)

  const nonce = useMemo(() => crypto.randomUUID(), [gateId, packHtml])
  const wrappedHtml = useMemo(() => wrapReviewPackHtml(packHtml), [packHtml])

  // Keep latest callbacks/props in refs so message & theme effects stay stable without reloading.
  const latestRef = useRef({ theme, existingVerdict, onVerdict, onAction })
  latestRef.current = { theme, existingVerdict, onVerdict, onAction }

  useEffect(() => {
    loadedRef.current = false
  }, [nonce])

  useEffect(() => {
    const onMessage = (ev: MessageEvent) => {
      const win = iframeRef.current?.contentWindow
      if (!win || ev.source !== win) return
      if (ev.origin !== 'null') return

      const parsed = parseReviewIframeMessage(ev.data, nonce)
      if (!parsed) return

      if (parsed.kind === 'verdict') {
        latestRef.current.onVerdict(parsed.payload)
      } else if (parsed.kind === 'action') {
        latestRef.current.onAction(parsed.action)
      }
    }

    window.addEventListener('message', onMessage)
    return () => window.removeEventListener('message', onMessage)
  }, [nonce])

  useEffect(() => {
    if (!loadedRef.current) return
    iframeRef.current?.contentWindow?.postMessage(
      { type: 'orca:review:theme', nonce, theme },
      '*',
    )
  }, [nonce, theme])

  const handleLoad = () => {
    loadedRef.current = true
    iframeRef.current?.contentWindow?.postMessage(
      {
        type: 'orca:review:init',
        nonce,
        theme: latestRef.current.theme,
        existingVerdict: latestRef.current.existingVerdict,
      },
      '*',
    )
  }

  return (
    <iframe
      key={`${gateId}:${nonce}`}
      ref={iframeRef}
      sandbox="allow-scripts"
      srcDoc={wrappedHtml}
      referrerPolicy="no-referrer"
      title={`Review Pack: ${gateId}`}
      className="review-pack-iframe"
      onLoad={handleLoad}
    />
  )
}
