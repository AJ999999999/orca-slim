import { memo, useEffect, useMemo, useState } from 'react'
import DOMPurify from 'dompurify'
import { marked } from 'marked'
import { Check, Copy } from 'lucide-react'
import type { Highlighter } from 'shiki'
import { copyToClipboard } from '../../rpc'
import { useLayoutStore } from '../../stores/layoutStore'

type Segment =
  | { kind: 'markdown'; text: string }
  | { kind: 'code'; lang: string; code: string }

const FENCE_RE = /```([a-zA-Z0-9_+-]*)[ \t]*\r?\n([\s\S]*?)```/g

const LANG_ALIASES: Record<string, string> = {
  ts: 'typescript',
  tsx: 'tsx',
  js: 'javascript',
  jsx: 'jsx',
  rs: 'rust',
  py: 'python',
  sh: 'bash',
  shell: 'bash',
  zsh: 'bash',
  ps1: 'powershell',
  yml: 'yaml',
  md: 'markdown',
  text: 'text',
  plaintext: 'text',
}

const PRELOADED_LANGS = [
  'typescript',
  'tsx',
  'javascript',
  'jsx',
  'rust',
  'json',
  'bash',
  'python',
  'css',
  'html',
  'yaml',
  'markdown',
  'diff',
  'sql',
] as const

let highlighterPromise: Promise<Highlighter> | null = null

async function getShikiHighlighter(): Promise<Highlighter> {
  if (!highlighterPromise) {
    highlighterPromise = (async () => {
      const [{ createHighlighter }, { createJavaScriptRegexEngine }] = await Promise.all([
        import('shiki'),
        import('shiki/engine/javascript'),
      ])
      return createHighlighter({
        themes: ['github-dark-default', 'github-light-default'],
        langs: [...PRELOADED_LANGS],
        engine: createJavaScriptRegexEngine(),
      })
    })()
  }
  return highlighterPromise
}

function splitMarkdownSegments(content: string): Segment[] {
  const segments: Segment[] = []
  let lastIndex = 0
  FENCE_RE.lastIndex = 0
  let match: RegExpExecArray | null
  while ((match = FENCE_RE.exec(content)) !== null) {
    if (match.index > lastIndex) {
      segments.push({ kind: 'markdown', text: content.slice(lastIndex, match.index) })
    }
    const rawLang = (match[1] || 'text').trim().toLowerCase()
    const code = match[2].replace(/\r?\n$/, '')
    segments.push({ kind: 'code', lang: LANG_ALIASES[rawLang] ?? rawLang, code })
    lastIndex = match.index + match[0].length
  }
  if (lastIndex < content.length) {
    segments.push({ kind: 'markdown', text: content.slice(lastIndex) })
  }
  return segments
}

const CodeBlock = memo(function CodeBlock({ lang, code }: { lang: string; code: string }) {
  const theme = useLayoutStore((s) => s.theme)
  const [highlightedHtml, setHighlightedHtml] = useState<string | null>(null)
  const [copied, setCopied] = useState(false)

  useEffect(() => {
    let cancelled = false
    if (!code || lang === 'text') {
      setHighlightedHtml(null)
      return
    }
    void (async () => {
      try {
        const hl = await getShikiHighlighter()
        const loaded = hl.getLoadedLanguages()
        let effectiveLang = lang
        if (!loaded.includes(lang)) {
          try {
            await hl.loadLanguage(lang as Parameters<Highlighter['loadLanguage']>[0])
          } catch {
            effectiveLang = 'text'
          }
        }
        if (cancelled) return
        if (effectiveLang === 'text') {
          setHighlightedHtml(null)
          return
        }
        const html = hl.codeToHtml(code, {
          lang: effectiveLang,
          theme: theme === 'light' ? 'github-light-default' : 'github-dark-default',
        })
        if (!cancelled) {
          setHighlightedHtml(DOMPurify.sanitize(html))
        }
      } catch {
        if (!cancelled) setHighlightedHtml(null)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [lang, code, theme])

  const handleCopy = async () => {
    try {
      const ok = await copyToClipboard(code)
      if (ok) {
        setCopied(true)
        window.setTimeout(() => setCopied(false), 1500)
      }
    } catch {
      // Clipboard API may be unavailable in headless environments
    }
  }

  return (
    <div className="acp-code-block">
      <div className="acp-code-header">
        <span>{lang || 'text'}</span>
        <button
          type="button"
          className="acp-btn acp-btn-ghost acp-btn-xs"
          onClick={() => void handleCopy()}
          title="Copy code"
        >
          {copied ? <Check size={12} /> : <Copy size={12} />}
          <span>{copied ? 'Copied' : 'Copy'}</span>
        </button>
      </div>
      <div className="acp-code-body">
        {highlightedHtml ? (
          <div dangerouslySetInnerHTML={{ __html: highlightedHtml }} />
        ) : (
          <pre>
            <code>{code}</code>
          </pre>
        )}
      </div>
    </div>
  )
})

const MarkdownChunk = memo(function MarkdownChunk({ text }: { text: string }) {
  const cleanHtml = useMemo(() => {
    const rawHtml = marked.parse(text, { async: false, gfm: true, breaks: true }) as string
    return DOMPurify.sanitize(rawHtml)
  }, [text])
  return <div dangerouslySetInnerHTML={{ __html: cleanHtml }} />
})

interface Props {
  content: string
}

export const MarkdownView = memo(function MarkdownView({ content }: Props) {
  const segments = useMemo(() => splitMarkdownSegments(content), [content])

  return (
    <div className="acp-markdown">
      {segments.map((seg, idx) => {
        if (seg.kind === 'code') {
          return <CodeBlock key={`code-${idx}`} lang={seg.lang} code={seg.code} />
        }
        return <MarkdownChunk key={`md-${idx}`} text={seg.text} />
      })}
    </div>
  )
})
