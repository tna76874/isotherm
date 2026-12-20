// The live WebSocket stream, opened while a view that shows it is mounted.

import type { Spread } from './colorrange'
import { parseFrame, parsePicture, stats as frameStats, fromC, type Frame, type Stats } from './protocol'

const MIN_SPAN = 64 // 1 K

export const live = $state<{
  frame: Frame | null
  stats: Stats | null
  ws: 'connecting' | 'open' | 'closed'
  fps: number
  /** Smoothed 1st/99th percentile, for the automatic colour range. */
  autoLo: number
  autoHi: number
  /** Smoothed spread of the values, for the colour scale that squeezes outliers. */
  spread: Spread
}>({ frame: null, stats: null, ws: 'closed', fps: 0, autoLo: fromC(15), autoHi: fromC(35), spread: { min: fromC(15), max: fromC(35), p1: fromC(16), p25: fromC(20), p75: fromC(25), p99: fromC(34) } })

type Listener = (f: Frame, s: Stats) => void
const listeners = new Set<Listener>()
/** Called for every frame (e.g. to log measuring regions). */
export function onFrame(l: Listener): () => void {
  listeners.add(l)
  return () => listeners.delete(l)
}

type PictureListener = (picture: ImageBitmap, seq: number) => void
let pictureListener: PictureListener | null = null
let decoding = false
/**
 * Receives the pictures of a camera with its own visual camera (FLIR ONE),
 * decoded. Only one; while one is decoded, newer ones are dropped.
 */
export function onPicture(l: PictureListener | null) {
  pictureListener = l
}

function picture(buf: ArrayBuffer) {
  const p = parsePicture(buf)
  if (!p || !pictureListener || decoding) return
  decoding = true
  createImageBitmap(new Blob([p.jpeg as BlobPart], { type: 'image/jpeg' }))
    .then((b) => (pictureListener ? pictureListener(b, p.seq) : b.close()))
    .catch(() => {})
    .finally(() => (decoding = false))
}

let socket: WebSocket | null = null
let users = 0
let retry: ReturnType<typeof setTimeout> | undefined

function connect() {
  const proto = location.protocol === 'https:' ? 'wss' : 'ws'
  const ws = new WebSocket(`${proto}://${location.host}/ws`)
  socket = ws
  ws.binaryType = 'arraybuffer'
  live.ws = 'connecting'
  let count = 0
  let t0 = performance.now()
  let first = true
  ws.onopen = () => (live.ws = 'open')
  ws.onmessage = (ev) => {
    const f = parseFrame(ev.data as ArrayBuffer)
    if (!f) return picture(ev.data as ArrayBuffer)
    const s = frameStats(f)
    let a = s.p1, b = s.p99
    if (b - a < MIN_SPAN) {
      const m = (a + b) / 2
      a = m - MIN_SPAN / 2
      b = m + MIN_SPAN / 2
    }
    const k = first ? 1 : 0.15
    first = false
    live.autoLo += (a - live.autoLo) * k
    live.autoHi += (b - live.autoHi) * k
    const fresh: Spread = { min: s.min.raw, max: s.max.raw, p1: s.p1, p25: s.p25, p75: s.p75, p99: s.p99 }
    const was = live.spread
    live.spread = Object.fromEntries(Object.entries(fresh).map(([n, v]) => [n, was[n as keyof Spread] + (v - was[n as keyof Spread]) * k])) as unknown as Spread
    live.frame = f
    live.stats = s
    for (const l of listeners) l(f, s)
    count++
    const now = performance.now()
    if (now - t0 >= 1000) {
      live.fps = (count * 1000) / (now - t0)
      count = 0
      t0 = now
    }
  }
  ws.onclose = () => {
    live.ws = 'closed'
    if (socket === ws && users > 0) retry = setTimeout(connect, 1500)
  }
}

/** Opens the stream while at least one user holds it; returns the release function. */
export function useLive(): () => void {
  if (users++ === 0) connect()
  return () => {
    if (--users > 0) return
    clearTimeout(retry)
    const s = socket
    socket = null
    s?.close()
    live.ws = 'closed'
  }
}
