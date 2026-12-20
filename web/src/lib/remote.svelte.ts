// Remote control, like in phyphox: the phone (host) opens its view to other
// devices in the same network. The page on the phone keeps doing the
// measuring (its camera, microphone, sensors); a page on another device
// (client) shows the same and sends commands. See remote.rs for the server.

import type { Live } from './mirror.svelte'

export interface Address {
  ip: string
  /** WLAN, VPN, … */
  net: string
}

export const remote = $state<{
  /** host: this page runs on the measuring device; client: on another one. */
  role: 'none' | 'host' | 'client'
  /** Host: remote control can be switched on (not when the server is open to the network anyway). */
  available: boolean
  /** Host: port while it is on. */
  port: number | null
  addresses: Address[]
  /** Host: what other devices need to get in; null: nothing. */
  code: string | null
  /** Ask other devices for a code (default). */
  protect: boolean
  viewers: number
  busy: boolean
  error: string
  /** Client: the phone's page answers. */
  linked: boolean
}>({ role: 'none', available: false, port: null, addresses: [], code: null, protect: localStorage.getItem('isotherm.remote.open') !== '1', viewers: 0, busy: false, error: '', linked: false })

export const isClient = () => remote.role === 'client'
export const urlOf = (a: Address) => `http://${a.ip}:${remote.port}`
/** With the code: whoever opens it is in. */
export const linkOf = (a: Address) => (remote.code ? `${urlOf(a)}/?code=${remote.code}` : urlOf(a))

export async function setProtect(on: boolean) {
  remote.protect = on
  localStorage.setItem('isotherm.remote.open', on ? '0' : '1')
  if (remote.port) await switchRemote(true)
}

/** Before the page is built: which side it is on. */
export async function initRemote() {
  try {
    const r = await fetch('/api/remote')
    if (r.ok) take(await r.json())
  } catch {
    // server still starting: plain local page
  }
}

function take(j: { role: 'host' | 'client'; available?: boolean; port?: number | null; addresses?: Address[]; code?: string | null }) {
  remote.role = j.role
  if (j.role === 'client') {
    connectClient()
    return
  }
  remote.available = !!j.available
  remote.port = j.port ?? null
  remote.addresses = j.addresses ?? []
  remote.code = j.code ?? null
  if (remote.port) connectHost()
  else disconnectHost()
}

const wsUrl = (path: string) => `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${path}`

// --- host ---------------------------------------------------------------------------

export async function switchRemote(on: boolean) {
  remote.busy = true
  remote.error = ''
  try {
    const r = await fetch('/api/remote', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ on, protect: remote.protect }) })
    const j = await r.json()
    if (!r.ok) throw new Error(j.error ?? `HTTP ${r.status}`)
    take(j)
  } catch (e) {
    remote.error = (e as Error).message
  } finally {
    remote.busy = false
  }
}

/** What the live view offers while it is open. */
interface Host {
  state: () => Live
  run: (name: string, args: unknown[]) => void
  picture: () => { video: HTMLVideoElement | HTMLCanvasElement; A: number[]; b: number[] } | null
}
let host: Host | null = null
let queue: [string, unknown[]][] = []

/** The live view takes the commands; returns the function that ends it. */
export function serveRemote(h: Host): () => void {
  host = h
  const q = queue
  queue = []
  for (const [name, args] of q) h.run(name, args)
  return () => {
    if (host === h) host = null
  }
}

let hostSocket: WebSocket | null = null
let hostTimer: ReturnType<typeof setInterval> | undefined
let addressTimer: ReturnType<typeof setInterval> | undefined

/** Pictures per second at most, their long side, and how much may wait to be sent. */
const PICTURE_MS = 100
const PICTURE_LONG = 960
const MAX_BUFFERED = 300_000

function connectHost() {
  if (hostSocket) return
  const ws = new WebSocket(wsUrl('/api/remote/host'))
  hostSocket = ws
  let sent = ''
  let sentAt = 0
  let encoding = false
  ws.onopen = () => {
    hostTimer = setInterval(() => {
      if (ws.readyState !== ws.OPEN) return
      const state = JSON.stringify(host ? host.state() : { away: true })
      const now = Date.now()
      if (state !== sent || now - sentAt > 1000) {
        ws.send(state)
        sent = state
        sentAt = now
      }
      if (!remote.viewers || encoding || ws.bufferedAmount > MAX_BUFFERED) return
      const p = host?.picture()
      if (!p) return
      encoding = true
      encode(p)
        .then((b) => b && ws.readyState === ws.OPEN && ws.send(b))
        .finally(() => (encoding = false))
    }, PICTURE_MS)
    // The phone may join another network meanwhile.
    addressTimer = setInterval(async () => {
      const j = await fetch('/api/remote').then((r) => r.json()).catch(() => null)
      if (j && remote.port) remote.addresses = j.addresses ?? []
    }, 5000)
  }
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data as string) as { viewers?: number; run?: string; args?: unknown[] }
    if (m.viewers !== undefined) remote.viewers = m.viewers
    else if (m.run) {
      if (host) return host.run(m.run, m.args ?? [])
      // Looking at stored measurements: back to the live view first.
      queue.push([m.run, m.args ?? []])
      location.hash = '#/'
    }
  }
  ws.onclose = (e) => {
    clearInterval(hostTimer)
    clearInterval(addressTimer)
    if (hostSocket !== ws) return
    hostSocket = null
    remote.viewers = 0
    // 4000: another window of this device has taken over.
    if (remote.port && e.code !== 4000) setTimeout(() => remote.port && connectHost(), 1000)
  }
}

function disconnectHost() {
  const ws = hostSocket
  hostSocket = null
  remote.viewers = 0
  ws?.close()
}

let canvas: HTMLCanvasElement | null = null
/** [length of the header, u32][header: A, b as JSON][JPEG] */
async function encode(p: { video: HTMLVideoElement | HTMLCanvasElement; A: number[]; b: number[] }): Promise<Blob | null> {
  const [w, h] = p.video instanceof HTMLVideoElement ? [p.video.videoWidth, p.video.videoHeight] : [p.video.width, p.video.height]
  if (!w) return null
  const s = Math.min(1, PICTURE_LONG / Math.max(w, h))
  canvas ??= document.createElement('canvas')
  canvas.width = Math.round(w * s)
  canvas.height = Math.round(h * s)
  canvas.getContext('2d')!.drawImage(p.video, 0, 0, canvas.width, canvas.height)
  const jpeg = await new Promise<Blob | null>((res) => canvas!.toBlob(res, 'image/jpeg', 0.7))
  if (!jpeg) return null
  const head = new TextEncoder().encode(JSON.stringify({ A: p.A, b: p.b }))
  return new Blob([new Uint32Array([head.length]), head, jpeg])
}

// --- client -------------------------------------------------------------------------

/** The phone's camera picture, and how it lies under the thermal image. */
let picture = $state.raw<{ image: ImageBitmap; A: number[]; b: number[] } | null>(null)
export const remotePicture = () => picture

let onState: ((s: Live) => void) | null = null
/** Gets every state the phone sends. */
export const onRemoteState = (f: (s: Live) => void) => (onState = f)

let clientSocket: WebSocket | null = null
let lastSeen = 0

function connectClient() {
  if (clientSocket) return
  const ws = new WebSocket(wsUrl('/api/remote/ws'))
  clientSocket = ws
  ws.binaryType = 'arraybuffer'
  let decoding = false
  ws.onmessage = async (e) => {
    if (typeof e.data === 'string') {
      const s = JSON.parse(e.data) as (Live & { away?: boolean }) | null
      if (s) lastSeen = Date.now()
      remote.linked = !!s
      if (s && !s.away) onState?.(s)
      return
    }
    if (decoding) return
    decoding = true
    try {
      const buf = e.data as ArrayBuffer
      const n = new DataView(buf).getUint32(0, true)
      const head = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, n)))
      const image = await createImageBitmap(new Blob([new Uint8Array(buf, 4 + n)], { type: 'image/jpeg' }))
      const old = picture
      picture = { ...head, image }
      // It may still be drawn in this very moment.
      if (old) setTimeout(() => old.image.close(), 500)
    } catch {
      // a broken picture: the next one comes soon
    } finally {
      decoding = false
    }
  }
  ws.onclose = () => {
    clientSocket = null
    remote.linked = false
    setTimeout(async () => {
      // A new code is needed: the server's page asks for it.
      const r = await fetch('/api/remote').catch(() => null)
      if (r?.status === 401) location.reload()
      else connectClient()
    }, 1500)
  }
}
setInterval(() => {
  // The state comes at least once a second while the page on the phone runs.
  if (isClient() && remote.linked && Date.now() - lastSeen > 6000) remote.linked = false
}, 1000)

/** On a client: has the phone do it, and returns true. Elsewhere false: do it here. */
export function command(run: string, ...args: unknown[]): boolean {
  if (!isClient()) return false
  if (clientSocket?.readyState === WebSocket.OPEN) clientSocket.send(JSON.stringify({ run, args }))
  return true
}
