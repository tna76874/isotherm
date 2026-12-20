// Camera pictures of a measurement: while the phone camera / webcam runs
// during a measurement, a picture is taken with every recorded thermal frame
// and stored under that frame's sequence number, together with how it lies
// under the thermal image.
//
// A full-size JPEG takes longer than a frame lasts. So there are two lanes,
// each with its own worker: full size whenever the previous full-size picture
// is done, a small picture (quick to encode) for all frames in between. If a
// frame still gets none (it never reached this page), the server lets it refer
// to the closest picture when the measurement ends (CameraPic.dt_ms).
//
// With a FLIR ONE the server stores the camera's own picture of every frame
// itself; the phone camera then goes on besides as a second stream ("phone":
// phone.mjpg/.jsonl), only in full resolution, as often as one is done.
//
// Files in the session: camera.mjpg (JPEGs one after another) and
// camera.jsonl (one line per frame: seq, byte range, size, transform; see
// session::CameraPic). Transform: cam_uv = A·sensor_uv + b, in coordinates
// 0..1 of the camera picture and of the unturned thermal sensor image.

import { store, type RecordingStatus } from './api'
import { compose, invert, uvAffine, type Orient } from './orient'
import { command } from './remote.svelte'
import type { CameraOverlay } from './renderer'

const saved = JSON.parse(localStorage.getItem('isotherm.camrec') ?? '{}')

export const camrec = $state({
  /** Store the camera picture with every frame. */
  auto: (saved.auto ?? true) as boolean,
  /** Pictures stored in this measurement, and how many of them in full size. */
  stored: 0,
  full: 0,
  /** Phone camera pictures besides a FLIR ONE's own (full size). */
  phone: 0,
  error: '',
})

export const saveCamrecSettings = () => {
  if (!command('camrec', camrec.auto)) localStorage.setItem('isotherm.camrec', JSON.stringify({ auto: camrec.auto }))
}

export function resetCamrec() {
  camrec.stored = 0
  camrec.full = 0
  camrec.phone = 0
  camrec.error = ''
}

/** Long side of a small picture, and of one when even those pile up. */
const SMALL = 640
const TINY = 320
/** Small pictures waiting: from here tiny ones; no full-size ones; none at all. */
const BUSY = 3
const PILED = 10
const MAX_WAITING = 50
/** Full-size pictures above 1280 pixels: at most one in this time (ms), to keep files small. */
const BIG_EVERY = 400

/** Phone pictures besides a FLIR ONE: at most one in this time (ms). */
const PHONE_EVERY = 300

type Lane = 'full' | 'small' | 'phone'
type Result = { lane: Lane; status: number; stored: boolean; error: string }

const waiting: Record<Lane, number> = { full: 0, small: 0, phone: 0 }
const workers: Partial<Record<Lane, Worker>> = {}
let idle: (() => void)[] = []
let lastSeq = -1
let lastBig = 0
let lastPhoneSeq = -1
let lastPhone = 0
const useWorkers = typeof OffscreenCanvas !== 'undefined' && typeof createImageBitmap !== 'undefined'

function done(r: Result) {
  waiting[r.lane]--
  if (!waiting.full && !waiting.small && !waiting.phone) {
    idle.forEach((f) => f())
    idle = []
  }
  if (r.status === 409) return // measurement just ended
  if (r.status !== 200) camrec.error = `Kamerabild nicht gespeichert: ${r.error || `HTTP ${r.status}`}`
  else if (r.stored && r.lane === 'phone') camrec.phone++
  else if (r.stored) {
    camrec.stored++
    if (r.lane === 'full') camrec.full++
  }
}

function worker(lane: Lane): Worker {
  let w = workers[lane]
  if (!w) {
    w = new Worker(new URL('./camrec.worker.ts', import.meta.url), { type: 'module' })
    w.onmessage = (e: MessageEvent<Omit<Result, 'lane'>>) => done({ lane, ...e.data })
    workers[lane] = w
  }
  return w
}

/** Waits until the pictures taken so far are stored (at most a few seconds). */
export function flushCamrec(): Promise<void> {
  if (!waiting.full && !waiting.small && !waiting.phone) return Promise.resolve()
  return new Promise((res) => {
    idle.push(res)
    setTimeout(res, 3000)
  })
}

/**
 * Takes the camera picture for thermal frame `seq` right now (call when the
 * frame arrives). ov: the live overlay in view coordinates of orientation o.
 * stream "phone": the phone camera besides a FLIR ONE's own pictures, in full
 * size only (phone.mjpg).
 */
export function capture(video: HTMLVideoElement, seq: number, ov: CameraOverlay, o: Orient, rec: RecordingStatus, stream: 'camera' | 'phone' = 'camera') {
  const phone = stream === 'phone'
  if (seq === (phone ? lastPhoneSeq : lastSeq) || !video.videoWidth) return
  // Only every n-th frame may be recorded; the others need no picture.
  if (rec.first_seq != null && (seq - rec.first_seq) % rec.record_every !== 0) return
  // In the background the video stands still: no picture is better than an old one.
  if (document.hidden) return
  const vw = video.videoWidth, vh = video.videoHeight
  const long = Math.max(vw, vh)
  const now = Date.now()
  if (phone && (waiting.phone || now - lastPhone < PHONE_EVERY)) return
  if (phone) {
    lastPhoneSeq = seq
    lastPhone = now
  } else lastSeq = seq
  const big = long <= 1280 || now - lastBig >= BIG_EVERY
  const lane: Lane = phone ? 'phone' : !waiting.full && big && (long <= SMALL || waiting.small < BUSY) ? 'full' : 'small'
  if (waiting[lane] >= MAX_WAITING) return
  if (lane === 'full') lastBig = now
  const scale = lane === 'small' ? Math.min(1, (waiting.small >= PILED ? TINY : SMALL) / long) : 1
  const w = Math.round(vw * scale), h = Math.round(vh * scale)
  // cam = A·view + b and view = V·sensor + v  →  cam = (A∘V)·sensor.
  const s = compose({ M: ov.A, m: ov.b }, uvAffine(o))
  const t = [...s.M, ...s.m].map((x) => x.toFixed(6)).join(',')
  const q = new URLSearchParams({ seq: String(seq), width: String(w), height: String(h), t, mode: ov.mode, strength: ov.strength.toFixed(3) })
  if (phone) q.set('stream', 'phone')
  const url = new URL(`/api/session/camera?${q}`, location.href).href
  const quality = lane === 'small' ? 0.75 : lane === 'phone' ? 0.9 : 0.85
  waiting[lane]++
  const failed = (e: unknown) => done({ lane, status: 0, stored: false, error: (e as Error).message })
  if (useWorkers) {
    // The picture of this moment; encoding happens in the background.
    const size = scale < 1 ? { resizeWidth: w, resizeHeight: h, resizeQuality: 'low' as const } : undefined
    createImageBitmap(video, size).then((bitmap) => worker(lane).postMessage({ bitmap, url, quality }, [bitmap]), failed)
    return
  }
  const canvas = document.createElement('canvas')
  canvas.width = w
  canvas.height = h
  canvas.getContext('2d')!.drawImage(video, 0, 0, w, h)
  canvas.toBlob(
    async (blob) => {
      try {
        if (!blob) throw new Error('Bild nicht erzeugt')
        const r = await fetch(url, { method: 'POST', body: blob })
        const j = await r.json().catch(() => ({}))
        done({ lane, status: r.status, stored: !!j.stored, error: j.error ?? '' })
      } catch (e) {
        failed(e)
      }
    },
    'image/jpeg',
    quality,
  )
}

// --- analysis ----------------------------------------------------------------------

export interface CameraPic {
  seq: number
  time_ms: number
  off: number
  len: number
  width: number
  height: number
  a: number[]
  b: number[]
  mode: 'blend' | 'edges'
  strength: number
  /** Not 0: the picture of a neighbouring frame, taken this much later (ms). */
  dt_ms?: number
}

/** Index of the camera pictures of a session by frame sequence number; null when there are none. */
/** The picture streams of a session: under the thermal image, and the phone's besides a FLIR ONE. */
export type PicStream = 'camera' | 'phone'

export async function loadCameraIndex(id: string, stream: PicStream = 'camera'): Promise<Map<number, CameraPic> | null> {
  const text = await store.mediaText(id, `${stream}.jsonl`)
  if (text === null) return null
  const map = new Map<number, CameraPic>()
  for (const line of text.split('\n')) {
    try {
      const p = JSON.parse(line) as CameraPic
      if (typeof p.seq === 'number' && p.a?.length === 4) map.set(p.seq, p)
    } catch {
      // empty or cut off by an abrupt end
    }
  }
  return map.size ? map : null
}

/** The picture itself (one Range request out of camera.mjpg). */
export async function loadCameraPic(id: string, p: CameraPic, stream: PicStream = 'camera'): Promise<ImageBitmap> {
  return createImageBitmap(await loadCameraBlob(id, p, stream))
}

/** The picture as a JPEG file (e.g. to open it in full size). */
export async function loadCameraBlob(id: string, p: CameraPic, stream: PicStream = 'camera'): Promise<Blob> {
  return new Blob([await store.mediaSlice(id, `${stream}.mjpg`, p.off, p.len)], { type: 'image/jpeg' })
}

/** Overlay for the renderer in view coordinates of orientation o. */
export function overlayFor(image: ImageBitmap, p: CameraPic, o: Orient, strength: number): CameraOverlay {
  // cam = S·sensor and sensor = V⁻¹·view.
  const c = compose({ M: p.a, m: p.b }, invert(uvAffine(o)))
  return { video: image, mode: p.mode, strength, A: c.M, b: c.m }
}
