import { useEffect, useMemo, useRef, useState } from 'react'
import { Command, Search } from 'lucide-react'
import { useBotScorecardStore } from '../../stores/botScorecardStore'
import { useCommandRegistry, type CommandItem } from '../../stores/commandRegistry'
import { useLayoutStore } from '../../stores/layoutStore'
import { useWorkspaceStore } from '../../stores/workspaceStore'

function fuzzyScore(query: string, target: string): number {
  const q = query.trim().toLowerCase()
  if (!q) return 1
  const t = target.toLowerCase()
  const idx = t.indexOf(q)
  if (idx !== -1) return 100 - idx
  let qi = 0
  let score = 0
  for (let ti = 0; ti < t.length && qi < q.length; ti++) {
    if (t[ti] === q[qi]) {
      score += 2
      qi++
    }
  }
  return qi === q.length ? score : 0
}

export function CommandPalette() {
  const open = useLayoutStore((s) => s.commandPaletteOpen)
  const setOpen = useLayoutStore((s) => s.setCommandPaletteOpen)
  const commandsMap = useCommandRegistry((s) => s.commands)
  const execute = useCommandRegistry((s) => s.execute)
  const projects = useWorkspaceStore((s) => s.projects)
  const worktrees = useWorkspaceStore((s) => s.worktrees)
  const bots = useBotScorecardStore((s) => s.bots)

  const [query, setQuery] = useState('')
  const [selectedIndex, setSelectedIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement | null>(null)

  const items = useMemo<CommandItem[]>(() => {
    const base = Object.values(commandsMap).filter((c) => (c.when ? c.when() : true))
    const dynamic: CommandItem[] = [
      ...projects.map((p) => ({
        id: `jump.project.${p.id}`,
        title: `Project: ${p.name}`,
        subtitle: p.root_path,
        category: 'Jump',
        keywords: ['project', 'repo', p.name],
        run: async () => {
          useLayoutStore.getState().setActiveWorkspace('build')
          await useWorkspaceStore.getState().selectProject(p.id)
        },
      })),
      ...worktrees.map((w) => ({
        id: `jump.worktree.${w.id}`,
        title: `Worktree: ${w.branch || w.path.split(/[\\/]/).pop() || w.id}`,
        subtitle: w.path,
        category: 'Jump',
        keywords: ['worktree', 'branch', w.branch ?? ''],
        run: () => {
          useLayoutStore.getState().setActiveWorkspace('build')
          useWorkspaceStore.getState().selectWorktree(w.id)
        },
      })),
      ...bots.map((b) => ({
        id: `jump.bot.${b.bot_id}`,
        title: `Chat with ${b.display_name} (@${b.bot_id})`,
        subtitle: `${b.active_items} active · ${b.review_ready_count} ready`,
        category: 'Fleet',
        keywords: ['bot', b.bot_id, b.display_name],
        run: () => useLayoutStore.getState().openBotChat(`bot:${b.bot_id}`),
      })),
    ]
    const available = [...base, ...dynamic]
    if (!query.trim()) {
      return available.sort(
        (a, b) => a.category.localeCompare(b.category) || a.title.localeCompare(b.title),
      )
    }
    return available
      .map((cmd) => {
        const haystack = [cmd.category, cmd.title, cmd.subtitle ?? '', ...(cmd.keywords ?? [])].join(' ')
        return { cmd, score: fuzzyScore(query, haystack) }
      })
      .filter((entry) => entry.score > 0)
      .sort((a, b) => b.score - a.score || a.cmd.title.localeCompare(b.cmd.title))
      .map((entry) => entry.cmd)
  }, [commandsMap, projects, worktrees, bots, query, open])

  useEffect(() => {
    if (open) {
      setQuery('')
      setSelectedIndex(0)
      window.requestAnimationFrame(() => inputRef.current?.focus())
    }
  }, [open])

  useEffect(() => {
    if (selectedIndex >= items.length) {
      setSelectedIndex(Math.max(0, items.length - 1))
    }
  }, [items.length, selectedIndex])

  if (!open) return null

  const runSelected = async (cmd: CommandItem | undefined) => {
    if (!cmd) return
    setOpen(false)
    if (commandsMap[cmd.id]) {
      await execute(cmd.id)
    } else {
      await cmd.run()
    }
  }

  return (
    <div
      className="modal-backdrop palette-backdrop"
      data-testid="command-palette"
      onClick={() => setOpen(false)}
    >
      <div
        className="palette-dialog"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            e.preventDefault()
            setOpen(false)
          } else if (e.key === 'ArrowDown') {
            e.preventDefault()
            setSelectedIndex((i) => (items.length > 0 ? (i + 1) % items.length : 0))
          } else if (e.key === 'ArrowUp') {
            e.preventDefault()
            setSelectedIndex((i) => (items.length > 0 ? (i - 1 + items.length) % items.length : 0))
          } else if (e.key === 'Enter') {
            e.preventDefault()
            void runSelected(items[selectedIndex])
          }
        }}
      >
        <div className="palette-input-row">
          <Search size={15} className="muted-icon" />
          <input
            ref={inputRef}
            className="palette-input"
            placeholder="Type a command or search..."
            value={query}
            onChange={(e) => {
              setQuery(e.target.value)
              setSelectedIndex(0)
            }}
          />
          <kbd className="kbd">ESC</kbd>
        </div>

        <div className="palette-list">
          {items.length === 0 ? (
            <div className="empty-hint">
              <Command size={14} /> No matching commands.
            </div>
          ) : (
            items.map((cmd, idx) => (
              <button
                key={cmd.id}
                className={`palette-item ${idx === selectedIndex ? 'selected' : ''}`}
                data-selected={idx === selectedIndex ? 'true' : undefined}
                onMouseEnter={() => setSelectedIndex(idx)}
                onClick={() => void runSelected(cmd)}
              >
                <div className="palette-item-left">
                  <span className="palette-category">{cmd.category}</span>
                  <span className="palette-title">{cmd.title}</span>
                  {cmd.subtitle && <span className="palette-subtitle">{cmd.subtitle}</span>}
                </div>
                {cmd.shortcut && <kbd className="kbd">{cmd.shortcut}</kbd>}
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  )
}
