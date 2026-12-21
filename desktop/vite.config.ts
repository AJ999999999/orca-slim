import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

export default defineConfig({
  plugins: [react()],
  base: './',
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes('node_modules')) {
            if (id.includes('@xterm')) return 'vendor-xterm'
            if (id.includes('@codemirror/merge')) return 'vendor-cm-merge'
            if (id.includes('@codemirror/lang-')) return undefined
            if (id.includes('@codemirror') || id.includes('@lezer')) return 'vendor-codemirror'
            if (id.includes('marked') || id.includes('dompurify')) return 'vendor-markdown'
            if (id.includes('react-dom') || id.includes('/react/') || id.includes('zustand')) {
              return 'vendor-react'
            }
          }
          return undefined
        },
      },
    },
  },
})
