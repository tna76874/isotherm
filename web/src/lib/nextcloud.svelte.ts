// The Nextcloud the measurements are kept in step with (see nextcloud.rs).
// Only on the device itself: not in the web viewer, not over remote control.

import { offline } from './api'
import { isClient } from './remote.svelte'

export interface CloudSession {
  id: string
  name: string
  started_ms: number
  ended_ms: number | null
  frames: number
  markers: number
  bytes: number
  /** On its way to this device. */
  wanted: boolean
}

export interface CloudState {
  account: { server: string; user: string } | null
  folder: string | null
  auto: boolean
  wifi_only: boolean
  download: boolean
  /** null: this device does not tell (PC). */
  metered: boolean | null
  waiting_wifi: boolean
  login: { url: string } | null
  login_error: string | null
  current: { id: string; session: string; file: string; down: boolean; done: number; total: number } | null
  error: string | null
  locked_out: boolean
  pending: number
  no_space: number
  /** Ids of measurements that are here and there. */
  synced: string[]
  /** Only in the cloud. */
  cloud: CloudSession[]
}

export const cloud = $state<{ state: CloudState | null; busy: boolean; error: string }>({ state: null, busy: false, error: '' })

export const cloudAvailable = () => !offline() && !isClient()
/** Connected and a folder is chosen. */
export const cloudReady = () => !!cloud.state?.account && cloud.state.folder !== null

async function call<T>(path: string, body?: unknown): Promise<T> {
  const r = await fetch(`/api/nextcloud${path}`, body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
  const j = await r.json().catch(() => ({}))
  if (!r.ok) throw new Error(j.error ?? `HTTP ${r.status}`)
  return j as T
}

export async function loadCloud() {
  if (!cloudAvailable()) return
  try {
    cloud.state = await call<CloudState>('')
  } catch {
    // the server is away for a moment
  }
}

/** Does something and takes over the new state; false: failed, see cloud.error. */
async function act(path: string, body: unknown): Promise<boolean> {
  cloud.busy = true
  cloud.error = ''
  try {
    const s = await call<CloudState>(path, body)
    if ('account' in s) cloud.state = s
    else await loadCloud()
    return true
  } catch (e) {
    cloud.error = (e as Error).message
    return false
  } finally {
    cloud.busy = false
  }
}

/** Starts the login in the browser; resolves with the page to open. */
export async function login(server: string): Promise<string | null> {
  cloud.busy = true
  cloud.error = ''
  try {
    const { url } = await call<{ url: string }>('/login', { server })
    await loadCloud()
    return url
  } catch (e) {
    cloud.error = (e as Error).message
    return null
  } finally {
    cloud.busy = false
  }
}
export const cancelLogin = () => act('/cancel', {})
export const link = (code: string) => act('/link', { code })
export const setCloud = (s: { folder?: string; auto?: boolean; wifi_only?: boolean; download?: boolean }) => act('/settings', s)
export const syncNow = (full = false) => act('/sync', { full })
export const disconnect = () => act('/disconnect', {})
export const fetchSession = (id: string) => act('/fetch', { id })
export const evict = (id: string) => act('/evict', { id })

export interface Folders {
  path: string
  folders: string[]
}
export const folders = (path: string) => call<Folders>(`/folders?path=${encodeURIComponent(path)}`)
export const newFolder = (path: string) => call<Folders>('/folders', { path })

/** One line about how things are. */
export function cloudText(s: CloudState): { text: string; kind: 'ok' | 'busy' | 'wait' | 'bad' } {
  if (!s.account) return { text: 'Mit Nextcloud verbinden', kind: 'wait' }
  if (s.folder === null) return { text: 'Nextcloud: Ordner wählen', kind: 'wait' }
  if (s.error) return { text: s.error, kind: 'bad' }
  if (s.current) {
    const p = s.current.total ? Math.floor((s.current.done / s.current.total) * 100) : 0
    return { text: `${s.current.down ? 'Lädt aufs Gerät' : 'Lädt hoch'}: ${s.current.session} · ${p} %`, kind: 'busy' }
  }
  if (s.waiting_wifi) return { text: 'Wartet auf WLAN', kind: 'wait' }
  if (!s.auto) return { text: 'Automatischer Abgleich ist aus', kind: 'wait' }
  if (s.no_space) return { text: 'Zu wenig Platz auf dem Gerät, um alles zu laden', kind: 'wait' }
  if (s.pending) return { text: 'Wird gleich abgeglichen', kind: 'busy' }
  return { text: 'Alles abgeglichen', kind: 'ok' }
}
