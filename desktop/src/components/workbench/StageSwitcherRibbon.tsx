import { useEffect, useMemo, useRef, useState } from 'react'
import { Compass, Layers, TerminalSquare, X } from 'lucide-react'
import { useLayoutStore } from '../../stores/layoutStore'
import { useV2Store } from '../../stores/v2Store'
import { useWorkspaceStore } from '../../stores/workspaceStore'
import type { WorkspaceMode } from '../../types/workbench'

interface RibbonItem {
  id: string
  stage: WorkspaceMode
  cardId?: string
  eyebrow: string
  title: string
  subtitle: string
  tone?: string
  badge?: string
}

export function StageSwitcherRibbon() {
  const open = useLayoutStore((s) => s.stageRibbonOpen)
  const setOpen = useLayoutStore((s) => s.setStageRibbonOpen)
  const activeWorkspace = useLayoutStore((s) => s.activeWorkspace)
  const setActiveWorkspace = useLayoutStore((s) => s.setActiveWorkspace)

  const cards = useV2Store((s) => s.cards)
  const runs = useV2Store((s) => s.runs)
  const openFlowCard = useV2Store((s) => s.openFlowCard)

  const activeProjectId = useWorkspaceStore((s) => s.activeProjectId)
  const activeWorktreeId = useWorkspaceStore((s) => s.activeWorktreeId)
  const projects = useWorkspaceStore((s) => s.projects)
  const worktrees = useWorkspaceStore((s) => s.worktrees)

  const activeProject = projects.find((p) => p.id === activeProjectId) ?? null
  const activeWorktree = worktrees.find((w) => w.id === activeWorktreeId) ?? null
  const activeRunsCount = runs.filter((r) => r.lifecycle === 'staged').length

  const items = useMemo<RibbonItem[]>(() => {
    const out: RibbonItem[] = [
      {
        id: 'stage:helm',
        stage: 'helm',
        eyebrow: 'STAGE 1 · Ctrl+1',
        title: 'Helm Command',
        subtitle:
          activeRunsCount > 0
            ? `${activeRunsCount} active run${activeRunsCount === 1 ? '' : 's'} in progress`
            : 'Multi-project command chat (/orca, /trademind)',
        tone: activeRunsCount > 0 ? 'running' : 'helm',
        badge: activeRunsCount > 0 ? `${activeRunsCount} live` : undefined,
      },
    ]

    const pendingCards = cards.filter((c) => {
      if (
        c.status === 'approved' ||
        c.status === 'rejected' ||
        c.status === 'archived' ||
        c.mailbox_folder === 'archive'
      ) {
        return false
      }
      const fcStatus = c.flow_card?.status
      if (fcStatus) return fcStatus === 'needs_you' || fcStatus === 'revising'
      return c.status === 'inbox'
    })

    if (pendingCards.length > 0) {
      for (const c of pendingCards) {
        const rawKind =
          c.flow_card?.kind ?? (c.archetype === 'decision' ? 'decision_fork' : 'merge_lite')
        const taskKey = c.flow_card?.taskKey ?? c.id.slice(0, 8).toUpperCase()
        const isRevising =
          c.resolution?.status === 'revising' || c.flow_card?.status === 'revising'
        out.push({
          id: `card:${c.id}`,
          stage: 'flow',
          cardId: c.id,
          eyebrow: `${taskKey} · ${c.project_name ?? c.project_id}`,
          title: c.title,
          subtitle: isRevising
            ? rawKind === 'decision_fork'
              ? 'Resuming with your choice…'
              : 'Revising card in place…'
            : rawKind.replace('_', ' '),
          tone: rawKind,
          badge: isRevising ? 'live' : 'needs you',
        })
      }
    } else {
      out.push({
        id: 'stage:flow',
        stage: 'flow',
        eyebrow: 'STAGE 2 · Ctrl+2',
        title: 'Flow Deck',
        subtitle: 'Queue clear · 0 cards waiting',
        tone: 'flow',
      })
    }

    out.push({
      id: 'stage:build',
      stage: 'build',
      eyebrow: 'STAGE 3 · Ctrl+3',
      title: 'Focus Workbench',
      subtitle: activeProject
        ? `${activeProject.name}${activeWorktree?.branch ? ` / ${activeWorktree.branch}` : ''}`
        : 'Live Chat, Diff, Editor & Terminal',
      tone: 'build',
    })

    return out
  }, [cards, activeRunsCount, activeProject, activeWorktree])

  const [highlightIdx, setHighlightIdx] = useState(0)
  const scrollerRef = useRef<HTMLDivElement>(null)
  const cardRefs = useRef<Array<HTMLButtonElement | null>>([])

  useEffect(() => {
    if (!open) return
    const curIdx = items.findIndex((it) => it.stage === activeWorkspace)
    const nextIdx = (Math.max(0, curIdx) + 1) % items.length
    setHighlightIdx(nextIdx)
  }, [open])

  useEffect(() => {
    if (!open) return
    const el = cardRefs.current[highlightIdx]
    el?.scrollIntoView({ behavior: 'smooth', inline: 'center', block: 'nearest' })
  }, [highlightIdx, open])

  const commitItem = (item: RibbonItem | undefined) => {
    if (!item) {
      setOpen(false)
      return
    }
    setOpen(false)
    if (item.cardId) {
      openFlowCard(item.cardId)
    } else {
      setActiveWorkspace(item.stage)
    }
  }

  useEffect(() => {
    if (!open) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        setOpen(false)
        return
      }
      if (e.key === 'ArrowRight' || (e.key === 'Tab' && !e.shiftKey)) {
        e.preventDefault()
        setHighlightIdx((i) => (i + 1) % items.length)
        return
      }
      if (e.key === 'ArrowLeft' || (e.key === 'Tab' && e.shiftKey)) {
        e.preventDefault()
        setHighlightIdx((i) => (i - 1 + items.length) % items.length)
        return
      }
      if (e.key === 'Enter') {
        e.preventDefault()
        commitItem(items[highlightIdx])
      }
    }
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === 'Control' || e.key === 'Meta') {
        commitItem(items[highlightIdx])
      }
    }
    window.addEventListener('keydown', onKeyDown)
    window.addEventListener('keyup', onKeyUp)
    return () => {
      window.removeEventListener('keydown', onKeyDown)
      window.removeEventListener('keyup', onKeyUp)
    }
  }, [open, items, highlightIdx])

  if (!open) return null

  return (
    <div
      className="stage-ribbon-backdrop"
      data-testid="stage-switcher-ribbon"
      onClick={() => setOpen(false)}
    >
      <div
        className="stage-ribbon-panel lg-glass-overlay"
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-label="Stage Switcher"
      >
        <div className="stage-ribbon-head">
          <span className="fd-eyebrow">Switch Stage · Ctrl+Tab / Scroll</span>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setOpen(false)}
            aria-label="Close stage switcher"
          >
            <X size={14} />
          </button>
        </div>

        <div
          className="stage-ribbon-scroll"
          ref={scrollerRef}
          onWheel={(e) => {
            const el = scrollerRef.current
            if (el && Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
              el.scrollLeft += e.deltaY
              e.preventDefault()
            }
          }}
        >
          {items.map((item, idx) => (
            <button
              key={item.id}
              ref={(el) => {
                cardRefs.current[idx] = el
              }}
              type="button"
              className={`stage-ribbon-card ${idx === highlightIdx ? 'active' : ''}`}
              onMouseEnter={() => setHighlightIdx(idx)}
              onClick={() => commitItem(item)}
            >
              <div className="stage-ribbon-card-top">
                <span className="stage-ribbon-icon">
                  {item.stage === 'helm' ? (
                    <Compass size={14} />
                  ) : item.stage === 'flow' ? (
                    <Layers size={14} />
                  ) : (
                    <TerminalSquare size={14} />
                  )}
                </span>
                <span className="fd-eyebrow truncate">{item.eyebrow}</span>
                {item.badge && <span className="fd-proof-pill">{item.badge}</span>}
              </div>
              <div className="stage-ribbon-card-title">{item.title}</div>
              <div className="stage-ribbon-card-sub truncate">{item.subtitle}</div>
            </button>
          ))}
        </div>
      </div>
    </div>
  )
}
