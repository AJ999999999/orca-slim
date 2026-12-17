import { create } from 'zustand'

export interface CommandItem {
  id: string
  title: string
  subtitle?: string
  category: string
  shortcut?: string
  keywords?: string[]
  when?: () => boolean
  run: () => void | Promise<void>
}

interface CommandRegistryState {
  commands: Record<string, CommandItem>
  register: (item: CommandItem) => () => void
  registerMany: (items: CommandItem[]) => () => void
  unregister: (id: string) => void
  listAvailable: () => CommandItem[]
  execute: (id: string) => Promise<void>
}

export const useCommandRegistry = create<CommandRegistryState>((set, get) => ({
  commands: {},

  register: (item) => {
    set((state) => ({
      commands: { ...state.commands, [item.id]: item },
    }))
    return () => get().unregister(item.id)
  },

  registerMany: (items) => {
    set((state) => {
      const next = { ...state.commands }
      for (const item of items) next[item.id] = item
      return { commands: next }
    })
    return () => {
      set((state) => {
        const next = { ...state.commands }
        for (const item of items) delete next[item.id]
        return { commands: next }
      })
    }
  },

  unregister: (id) => {
    set((state) => {
      if (!(id in state.commands)) return state
      const next = { ...state.commands }
      delete next[id]
      return { commands: next }
    })
  },

  listAvailable: () => {
    return Object.values(get().commands)
      .filter((cmd) => (cmd.when ? cmd.when() : true))
      .sort((a, b) => a.category.localeCompare(b.category) || a.title.localeCompare(b.title))
  },

  execute: async (id) => {
    const cmd = get().commands[id]
    if (!cmd) return
    if (cmd.when && !cmd.when()) return
    await cmd.run()
  },
}))

export const registerCommand = (item: CommandItem): (() => void) =>
  useCommandRegistry.getState().register(item)

export const registerCommands = (items: CommandItem[]): (() => void) =>
  useCommandRegistry.getState().registerMany(items)
