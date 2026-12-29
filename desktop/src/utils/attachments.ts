import { useCallback, useMemo, useState } from 'react'

export const MAX_IMAGE_BYTES = 8 * 1024 * 1024
export const MAX_TEXT_FILE_BYTES = 64 * 1024
export const MAX_ATTACHMENTS = 6

const TEXT_MIME_PREFIXES = ['text/']
const TEXT_MIME_TYPES = new Set([
  'application/json',
  'application/xml',
  'application/javascript',
  'application/typescript',
  'application/x-yaml',
  'application/yaml',
  'application/toml',
  'application/sql',
])
const TEXT_EXTENSIONS = new Set([
  'txt', 'md', 'markdown', 'json', 'jsonc', 'yml', 'yaml', 'toml', 'ini', 'cfg', 'conf',
  'csv', 'tsv', 'log', 'ts', 'tsx', 'js', 'jsx', 'mjs', 'cjs', 'css', 'scss', 'html', 'htm',
  'xml', 'svg', 'rs', 'py', 'cs', 'java', 'go', 'rb', 'php', 'sh', 'ps1', 'psm1', 'sql',
  'vue', 'svelte', 'gradle', 'properties', 'env', 'gitignore', 'dockerfile',
])

export interface PendingImage {
  id: string
  name: string
  mime_type: string
  data: string
  previewUrl: string
}

export interface PendingTextFile {
  id: string
  name: string
  content: string
}

export type PendingAttachment =
  | ({ kind: 'image' } & PendingImage)
  | ({ kind: 'text' } & PendingTextFile)

function newId(): string {
  return `att-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

export function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result ?? ''))
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(file)
  })
}

export function isTextLikeFile(file: File): boolean {
  const mime = (file.type || '').toLowerCase()
  if (TEXT_MIME_PREFIXES.some((p) => mime.startsWith(p))) return true
  if (TEXT_MIME_TYPES.has(mime)) return true
  const dot = file.name.lastIndexOf('.')
  const ext = dot >= 0 ? file.name.slice(dot + 1).toLowerCase() : file.name.toLowerCase()
  return TEXT_EXTENSIONS.has(ext)
}

/**
 * Clipboard image pastes (Snipping Tool, PrintScreen, browser "copy image") are not always
 * exposed through `DataTransfer.files`; fall back to `items` so Ctrl+V still attaches them.
 */
export function filesFromDataTransfer(dt: DataTransfer | null | undefined): File[] {
  if (!dt) return []
  const direct = Array.from(dt.files ?? [])
  if (direct.length > 0) return direct
  const viaItems: File[] = []
  for (const item of Array.from(dt.items ?? [])) {
    if (item.kind !== 'file') continue
    const file = item.getAsFile()
    if (file) viaItems.push(file)
  }
  return viaItems
}

export function usePendingAttachments() {
  const [attachments, setAttachments] = useState<PendingAttachment[]>([])
  const [warning, setWarning] = useState<string | null>(null)

  const addFiles = useCallback(async (incoming: File[]) => {
    const notes: string[] = []
    const accepted: PendingAttachment[] = []

    for (const file of incoming) {
      if (file.type.startsWith('image/')) {
        if (file.size > MAX_IMAGE_BYTES) {
          notes.push(
            `Image "${file.name || 'screenshot.png'}" (${formatBytes(file.size)}) exceeds the 8 MB limit and was not attached.`,
          )
          continue
        }
        try {
          const dataUrl = await readFileAsDataUrl(file)
          const comma = dataUrl.indexOf(',')
          const base64 = comma >= 0 ? dataUrl.slice(comma + 1) : ''
          if (!base64) {
            notes.push(
              `Image "${file.name || 'screenshot.png'}" could not be read and was not attached.`,
            )
            continue
          }
          accepted.push({
            kind: 'image',
            id: newId(),
            name: file.name || 'pasted-image.png',
            mime_type: file.type || 'image/png',
            data: base64,
            previewUrl: dataUrl,
          })
        } catch {
          notes.push(
            `Image "${file.name || 'screenshot.png'}" could not be read and was not attached.`,
          )
        }
        continue
      }

      if (!isTextLikeFile(file)) {
        notes.push(
          `"${file.name}" is not an image or a text file; attach a screenshot or a text/code file.`,
        )
        continue
      }
      if (file.size > MAX_TEXT_FILE_BYTES) {
        notes.push(
          `"${file.name}" (${formatBytes(file.size)}) exceeds the 64 KB text-attachment limit and was not attached.`,
        )
        continue
      }
      try {
        accepted.push({
          kind: 'text',
          id: newId(),
          name: file.name || 'attachment.txt',
          content: await file.text(),
        })
      } catch {
        notes.push(`"${file.name}" could not be read and was not attached.`)
      }
    }

    setAttachments((prev) => {
      const combined = [...prev, ...accepted]
      if (combined.length > MAX_ATTACHMENTS) {
        notes.push(
          `At most ${MAX_ATTACHMENTS} attachments per dispatch; ${combined.length - MAX_ATTACHMENTS} extra file(s) were dropped.`,
        )
        return combined.slice(0, MAX_ATTACHMENTS)
      }
      return combined
    })
    setWarning(notes.length > 0 ? notes.join(' ') : null)
  }, [])

  const remove = useCallback((id: string) => {
    setAttachments((prev) => prev.filter((a) => a.id !== id))
  }, [])

  const clear = useCallback(() => {
    setAttachments([])
    setWarning(null)
  }, [])

  const images = useMemo(
    () => attachments.filter((a): a is PendingImage & { kind: 'image' } => a.kind === 'image'),
    [attachments],
  )
  const textFiles = useMemo(
    () => attachments.filter((a): a is PendingTextFile & { kind: 'text' } => a.kind === 'text'),
    [attachments],
  )

  const dispatchImages = useCallback(
    () => images.map((i) => ({ data: i.data, mime_type: i.mime_type })),
    [images],
  )

  const withTextFiles = useCallback(
    (prompt: string) => {
      const trimmed = prompt.trim()
      if (textFiles.length === 0) return trimmed
      const blocks = textFiles
        .map((f) => `\n\n--- Attached file: ${f.name} ---\n${f.content}`)
        .join('')
      return `${trimmed}${blocks}`.trim()
    },
    [textFiles],
  )

  return {
    attachments,
    images,
    textFiles,
    warning,
    dismissWarning: () => setWarning(null),
    addFiles,
    remove,
    clear,
    dispatchImages,
    withTextFiles,
  }
}
