// Web viewer entry (vite build --mode viewer): the analysis with the
// browser store instead of the server.
import { useStore } from '../lib/api'
import { localStore } from './local.svelte'

useStore(localStore)
export { default } from './ViewerApp.svelte'
