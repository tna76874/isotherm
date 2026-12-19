// Camera pictures of a measurement: while the phone camera / webcam runs
// during a measurement, one full-size picture is taken with every thermal
// frame shown and stored under that frame's sequence number, together with
// how it lies under the thermal image. The server keeps it only if that
// frame is in the recording, so every picture belongs to exactly one frame.
//
// Files in the session: camera.mjpg (JPEGs one after another) and
// camera.jsonl (one line per picture: seq, byte range, size, transform; see
// session::CameraPic). Transform: cam_uv = A·sensor_uv + b, in coordinates
// 0..1 of the camera picture and of the unturned thermal sensor image.

import { mediaUrl } from './api'
import { compose, invert, uvAffine, type Orient } from './orient'
import type { CameraOverlay } from './renderer'

const saved = JSON.parse(localStorage.getItem('isotherm.camrec') ?? '{}')

export const camrec = $state({
  /** Store the camera picture with every frame. */
  auto: (saved.auto ?? true) as boolean,
  /** Pictures stored / frames a picture was taken for, in this measurement. */
  stored: 0,
  /** Frames skipped because the previous picture was still being saved. */
  skipped: 0,
  error: '',
})

export const saveCamrecSettings = () => localStorage.setItem('isotherm.camrec', JSON.stringify({ auto: camrec.auto }))

export function resetCamrec() {
  camrec.stored = 0
  camrec.skipped = 0
  camrec.error = ''
}

/** Encoders: two, so a picture can be encoded while the previous one is sent. */
const POOL = 2
let workers: Worker[] = []
let nextJob = 0
/** Pictures being encoded or sent; beyond 2 per worker a frame is skipped. */
let inflight = 0
let lastSeq = -1
const useWorkers = () => typeof OffscreenCanvas !== 'undefined' && typeof createImageBitmap !== 'undefined'

function pool(): Worker[] {
  if (!workers.length)
    for (let i = 0; i < POOL; i++) {
      const w = new Worker(new URL('./camrec.worker.ts', import.meta.url), { type: 'module' })
      w.onmessage = (e: MessageEvent<{ status: number; stored: boolean; error: string }>) => done(e.data)
      workers.push(w)
    }
  return workers
}

function done(r: { status: number; stored: boolean; error: string }) {
  inflight--
  if (r.status === 409) return // measurement just ended
  if (r.status !== 200) camrec.error = `Kamerabild nicht gespeichert: ${r.error || `HTTP ${r.status}`}`
  else if (r.stored) camrec.stored++
}

let canvas: HTMLCanvasElement | null = null

/**
 * Takes the camera picture for thermal frame `seq` right now (call when the
 * frame arrives). ov: the live overlay in view coordinates of orientation o.
 */
export function capture(video: HTMLVideoElement, seq: number, ov: CameraOverlay, o: Orient) {
  if (seq === lastSeq || !video.videoWidth) return
  lastSeq = seq
  if (inflight >= POOL * 2) {
    camrec.skipped++
    return
  }
  const w = video.videoWidth, h = video.videoHeight
  // cam = A·view + b and view = V·sensor + v  →  cam = (A∘V)·sensor.
  const s = compose({ M: ov.A, m: ov.b }, uvAffine(o))
  const t = [...s.M, ...s.m].map((x) => x.toFixed(6)).join(',')
  const q = new URLSearchParams({ seq: String(seq), width: String(w), height: String(h), t, mode: ov.mode, strength: ov.strength.toFixed(3) })
  const url = new URL(`/api/session/camera?${q}`, location.href).href
  inflight++
  if (useWorkers()) {
    // The picture of this moment; encoding happens in the background.
    createImageBitmap(video).then(
      (bitmap) => {
        const wk = pool()[nextJob++ % POOL]
        wk.postMessage({ id: seq, bitmap, url }, [bitmap])
      },
      (e) => done({ status: 0, stored: false, error: (e as Error).message }),
    )
    return
  }
  canvas ??= document.createElement('canvas')
  if (canvas.width !== w || canvas.height !== h) (canvas.width = w), (canvas.height = h)
  canvas.getContext('2d')!.drawImage(video, 0, 0, w, h)
  canvas.toBlob(
    async (blob) => {
      try {
        if (!blob) throw new Error('Bild nicht erzeugt')
        const r = await fetch(url, { method: 'POST', body: blob })
        const j = await r.json().catch(() => ({}))
        done({ status: r.status, stored: !!j.stored, error: j.error ?? '' })
      } catch (e) {
        done({ status: 0, stored: false, error: (e as Error).message })
      }
    },
    'image/jpeg',
    0.85,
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
}

/** Index of the camera pictures of a session by frame sequence number; null when there are none. */
export async function loadCameraIndex(id: string): Promise<Map<number, CameraPic> | null> {
  const r = await fetch(mediaUrl(id, 'camera.jsonl'))
  if (!r.ok) return null
  const map = new Map<number, CameraPic>()
  for (const line of (await r.text()).split('\n')) {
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
export async function loadCameraPic(id: string, p: CameraPic, signal?: AbortSignal): Promise<ImageBitmap> {
  const r = await fetch(mediaUrl(id, 'camera.mjpg'), { headers: { Range: `bytes=${p.off}-${p.off + p.len - 1}` }, signal })
  if (!r.ok) throw new Error(`Kamerabild: HTTP ${r.status}`)
  const blob = new Blob([await r.arrayBuffer()], { type: 'image/jpeg' })
  return createImageBitmap(blob)
}

/** Overlay for the renderer in view coordinates of orientation o. */
export function overlayFor(image: ImageBitmap, p: CameraPic, o: Orient, strength: number): CameraOverlay {
  // cam = S·sensor and sensor = V⁻¹·view.
  const c = compose({ M: p.a, m: p.b }, invert(uvAffine(o)))
  return { video: image, mode: p.mode, strength, A: c.M, b: c.m }
}
