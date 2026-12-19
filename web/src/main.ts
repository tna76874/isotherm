import { mount, type Component } from 'svelte'
import './app.css'

// `vite build --mode game` builds the game, `--mode viewer` the web viewer
// (GitHub Pages) instead of the measuring app; the other branches are removed
// from that bundle.
const target = document.getElementById('app')!
const load: Promise<{ default: Component }> =
  import.meta.env.MODE === 'game'
    ? import('./game/Game.svelte')
    : import.meta.env.MODE === 'viewer'
      ? import('./viewer/main')
      : import('./lib/remote.svelte').then((r) => r.initRemote()).then(() => import('./App.svelte'))

export default load.then((m) => mount(m.default, { target }))
