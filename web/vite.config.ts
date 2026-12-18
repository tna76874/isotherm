import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vite'

// During `npm run dev` the Rust server (port 8080) provides /ws and /api.
const backend = process.env.ISOTHERM_BACKEND ?? 'http://127.0.0.1:8080'

// `--mode game` builds the full-screen game into dist-game/.
export default defineConfig(({ mode }) => ({
  plugins: [
    svelte(),
    {
      name: 'isotherm-title',
      transformIndexHtml: (html) => (mode === 'game' ? html.replace('<title>Isotherm</title>', '<title>Wärmespiel</title>') : html),
    },
  ],
  build: { outDir: mode === 'game' ? 'dist-game' : 'dist' },
  server: {
    host: true,
    proxy: {
      '/api': backend,
      '/ws': { target: backend.replace(/^http/, 'ws'), ws: true },
    },
  },
}))
