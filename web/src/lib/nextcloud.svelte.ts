// The Nextclouds the measurements are kept in step with (see nextcloud.rs):
// accounts ("hosts"), folders in them ("endpoints"), and projects, each with
// one endpoint. A measurement goes to the endpoints of its projects, or to
// the default endpoint. Only on the device itself: not in the web viewer,
// not over remote control.

import { offline, type ProjectRef } from './api'
import { isClient } from './remote.svelte'

export interface CloudSession {
  id: string
  name: string
  started_ms: number
  ended_ms: number | null
  frames: number
  markers: number
  bytes: number
  projects: ProjectRef[]
  /** Endpoints it is in. */
  endpoints: string[]
  /** On its way to this device. */
  wanted: boolean
}

export interface Host {
  id: string
  server: string
  user: string
  /** The password was refused: log in again. */
  locked: boolean
}

export interface Endpoint {
  id: string
  name: string
  host: string
  folder: string
  default: boolean
  error: string | null
  pending: number
}

export interface Project {
  id: string
  name: string
  /** Empty: none. */
  endpoint: string
}

export interface CloudState {
  hosts: Host[]
  endpoints: Endpoint[]
  projects: Project[]
  default: string | null
  auto: boolean
  wifi_only: boolean
  download: boolean
  /** null: this device does not tell (PC). */
  metered: boolean | null
  waiting_wifi: boolean
  login: { url: string } | null
  login_error: string | null
  current: { id: string; endpoint: string; session: string; file: string; down: boolean; done: number; total: number } | null
  error: string | null
  locked_out: boolean
  pending: number
  no_space: number
  /** Ids of measurements that are here and in every endpoint they belong in. */
  synced: string[]
  /** Measurement → endpoints it is in, up to date. */
  places: Record<string, string[]>
  /** Only in the cloud. */
  cloud: CloudSession[]
}

export const cloud = $state<{ state: CloudState | null; busy: boolean; error: string }>({ state: null, busy: false, error: '' })

export const cloudAvailable = () => !offline() && !isClient()
/** At least one endpoint to keep measurements in. */
export const cloudReady = () => !!cloud.state?.endpoints.length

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
  return (await made(path, body)) !== null
}

/** Like act, for what answers `{ id, state }`: the new id, or null. */
async function made(path: string, body: unknown): Promise<string | null> {
  cloud.busy = true
  cloud.error = ''
  try {
    const s = await call<CloudState | { id: string; state: CloudState }>(path, body)
    if ('state' in s) {
      cloud.state = s.state
      return s.id
    }
    if ('hosts' in s) cloud.state = s
    else await loadCloud()
    return ''
  } catch (e) {
    cloud.error = (e as Error).message
    return null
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
export const setCloud = (s: { auto?: boolean; wifi_only?: boolean; download?: boolean }) => act('/settings', s)
export const syncNow = (full = false) => act('/sync', { full })
export const removeHost = (id: string) => act('/hosts/remove', { id })
export const saveEndpoint = (e: { id?: string; name: string; host: string; folder: string }) => made('/endpoints', e)
export const removeEndpoint = (id: string) => act('/endpoints/remove', { id })
export const setDefault = (id: string) => act('/endpoints/default', { id })
export const saveProject = (p: { id?: string; name: string; endpoint: string }) => made('/projects', p)
export const removeProject = (id: string) => act('/projects/remove', { id })
export const fetchSession = (id: string) => act('/fetch', { id })
export const evict = (id: string) => act('/evict', { id })

export interface Folders {
  path: string
  folders: string[]
}
export const folders = (host: string, path: string) => call<Folders>(`/folders?host=${encodeURIComponent(host)}&path=${encodeURIComponent(path)}`)
export const newFolder = (host: string, path: string) => call<Folders>('/folders', { host, path })

export const serverName = (url: string) => url.replace(/^https?:\/\//, '')
export const hostName = (s: CloudState, id: string) => {
  const h = s.hosts.find((h) => h.id === id)
  return h ? `${h.user} auf ${serverName(h.server)}` : '(Konto entfernt)'
}
export const endpointName = (s: CloudState, id: string) => s.endpoints.find((e) => e.id === id)?.name ?? '–'
/** A project's name as known here, else as noted in the measurement. */
export const projectName = (p: ProjectRef) => cloud.state?.projects.find((q) => q.id === p.id)?.name || p.name || p.id

/** One line about how things are. */
export function cloudText(s: CloudState): { text: string; kind: 'ok' | 'busy' | 'wait' | 'bad' } {
  if (!s.hosts.length) return { text: 'Mit Nextcloud verbinden', kind: 'wait' }
  if (!s.endpoints.length) return { text: 'Nextcloud: Speicherort wählen', kind: 'wait' }
  if (s.error) return { text: s.error, kind: 'bad' }
  if (s.current) {
    const p = s.current.total ? Math.floor((s.current.done / s.current.total) * 100) : 0
    const where = s.endpoints.length > 1 ? ` (${s.current.endpoint})` : ''
    return { text: `${s.current.down ? 'Lädt aufs Gerät' : 'Lädt hoch'}${where}: ${s.current.session} · ${p} %`, kind: 'busy' }
  }
  if (s.waiting_wifi) return { text: 'Wartet auf WLAN', kind: 'wait' }
  if (!s.auto) return { text: 'Automatischer Abgleich ist aus', kind: 'wait' }
  if (s.no_space) return { text: 'Zu wenig Platz auf dem Gerät, um alles zu laden', kind: 'wait' }
  if (s.pending) return { text: 'Wird gleich abgeglichen', kind: 'busy' }
  return { text: 'Alles abgeglichen', kind: 'ok' }
}
