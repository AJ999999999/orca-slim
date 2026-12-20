import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')), '..')
const MAX_BOT_MD_LINES = 60
const ALLOW_MD = process.argv.includes('--allow-md')
const CHECK_DIFF = process.argv.includes('--diff')
const URL_RE = /https?:\/\/\S+/
const SUPPRESSION_RE = /(#\[allow\(|@ts-ignore|@ts-expect-error|eslint-disable|#\s*noqa|#\s*type:\s*ignore)/
const READONLY_FORBIDDEN = [
  /fs::write\b/,
  /fs::remove_file\b/,
  /fs::remove_dir/,
  /File::create\b/,
  /OpenOptions[\s\S]{0,60}\.write\(\s*true\s*\)/,
  /\bsql_write\b/,
  /\bDELETE\s+FROM\b/i,
  /\bDROP\s+TABLE\b/i,
  /\boc\s+apply\b/,
]
const UNTRUSTED_FORBIDDEN = [
  /add_trusted_kernel_block\b/,
  /TrustLevel::TrustedKernel\b/,
  /TrustLevel::System\b/,
]

const errors = []

function walk(dir, out = []) {
  if (!fs.existsSync(dir)) return out
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    if (ent.name === 'node_modules' || ent.name === 'target' || ent.name === 'dist' || ent.name === '.git' || ent.name === 'release') {
      continue
    }
    const full = path.join(dir, ent.name)
    if (ent.isDirectory()) walk(full, out)
    else out.push(full)
  }
  return out
}

function rel(p) {
  return path.relative(ROOT, p).replace(/\\/g, '/')
}

for (const file of walk(ROOT)) {
  const r = rel(file)

  if (/\.(readonly)(\.|$)/.test(path.basename(file)) && /\.(rs|ts|tsx|js|mjs|py)$/.test(file)) {
    const text = fs.readFileSync(file, 'utf8')
    for (const pat of READONLY_FORBIDDEN) {
      if (pat.test(text)) {
        errors.push(`[readonly-boundary] ${r}: matches forbidden write pattern ${pat}`)
      }
    }
  }

  if (/\.(untrusted)(\.|$)/.test(path.basename(file)) && /\.(rs|ts|tsx|js|mjs|py)$/.test(file)) {
    const text = fs.readFileSync(file, 'utf8')
    for (const pat of UNTRUSTED_FORBIDDEN) {
      if (pat.test(text)) {
        errors.push(`[untrusted-boundary] ${r}: must not reference ${pat}`)
      }
    }
  }

  if (/\.hot\.(ts|tsx|js|mjs)$/.test(file)) {
    const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/)
    lines.forEach((line, idx) => {
      if (/\bnew\s+[A-Z]/.test(line) && !URL_RE.test(line)) {
        errors.push(`[hot-path-alloc] ${r}:${idx + 1}: avoid allocation inside *.hot.*`)
      }
    })
  }

  if (/^(bots\/[^/]+\/(SOUL|MEMORY)\.md|roles\/critic\/SOUL\.md)$/.test(r)) {
    const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/)
    if (lines.length > MAX_BOT_MD_LINES) {
      errors.push(`[md-budget] ${r}: ${lines.length} lines exceeds ${MAX_BOT_MD_LINES}-line cap`)
    }
  }
}

if (CHECK_DIFF) {
  try {
    const added = execFileSync('git', ['-C', ROOT, 'diff', '--name-only', '--diff-filter=A', 'HEAD'], { encoding: 'utf8' })
      .split(/\r?\n/)
      .filter(Boolean)
    const untracked = execFileSync('git', ['-C', ROOT, 'ls-files', '--others', '--exclude-standard'], { encoding: 'utf8' })
      .split(/\r?\n/)
      .filter(Boolean)
    for (const f of new Set([...added, ...untracked])) {
      if (
        !ALLOW_MD &&
        f.endsWith('.md') &&
        !f.startsWith('desktop/release/') &&
        !/^(apps|bots|campaigns|evals|roles|skills|docs)\//.test(f)
      ) {
        errors.push(`[unsolicited-md] ${f}: new markdown outside allowed config/docs dirs`)
      }
    }

    const diff = execFileSync('git', ['-C', ROOT, 'diff', '-U0', 'HEAD'], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 })
    let curFile = ''
    for (const line of diff.split(/\r?\n/)) {
      if (line.startsWith('+++ b/')) {
        curFile = line.slice(6)
      } else if (line.startsWith('+') && !line.startsWith('+++') && /\.(rs|ts|tsx|js|mjs|py|cs)$/.test(curFile)) {
        const body = line.slice(1)
        if (SUPPRESSION_RE.test(body) && !URL_RE.test(body)) {
          errors.push(`[suppression-ban] ${curFile}: "${body.trim().slice(0, 100)}" missing upstream https:// URL`)
        }
      }
    }
  } catch (err) {
    errors.push(`[diff-check] ${err.message}`)
  }
}

if (errors.length > 0) {
  console.error(`Guardrails FAILED (${errors.length}):`)
  for (const e of errors) console.error(` - ${e}`)
  process.exit(1)
}

console.log(`Guardrails OK (checked boundary suffixes, bot MD <= ${MAX_BOT_MD_LINES}L${CHECK_DIFF ? ', diff suppressions & unsolicited MD' : ''})`)
