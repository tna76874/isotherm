import { mount, type Component } from 'svelte'
import './app.css'

// `vite build --mode game` builds the game instead of the measuring app; the
// other branch is removed from that bundle.
const target = document.getElementById('app')!
const load: Promise<{ default: Component }> =
  import.meta.env.MODE === 'game' ? import('./game/Game.svelte') : import('./App.svelte')

export default load.then((m) => mount(m.default, { target }))
