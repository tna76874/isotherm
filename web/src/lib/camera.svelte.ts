// Phone camera under the thermal image: stream, alignment and overlay settings.
//
// The alignment maps the thermal view onto the camera image (see align.ts). It
// is kept per screen orientation, since the camera image turns with the screen.
// "Nachführen" repeats a small search every few seconds: the offset between the
// two cameras depends on the distance to the object (parallax).

import { defaultAlign, uvMatrix, type Align } from './align'
import type { AlignJob, AlignResult } from './align.worker'
import type { CameraOverlay } from './renderer'
import type { Frame } from './protocol'
import { viewSize, type Orient } from './orient'

/** Long side of the grey image the alignment works on (its camera coordinates). */
const GRAY_LONG = 320
/** Below this the match is not trusted (see Found.score). */
export const GOOD_SCORE = 0.3
const MIN_SCORE = 0.15

interface Stored {
  align: Align
  /** Size of the grey image the alignment refers to. */
  gw: number
  gh: number
  score: number
}

const saved = JSON.parse(localStorage.getItem('isotherm.camera') ?? '{}')

export const camera = $state<{
  on: boolean
  status: 'off' | 'starting' | 'on' | 'error'
  error: string
  mode: 'blend' | 'edges'
  strength: number
  /** Re-align now and then (parallax changes with the distance). */
  track: boolean
  busy: boolean
  /** Last search: score and duration. */
  last: { score: number; ms: number; kind: 'full' | 'track'; accepted: boolean } | null
  /** Alignment per screen angle ("0", "90", …). */
  aligns: Record<string, Stored>
}>({
  on: false,
  status: 'off',
  error: '',
  mode: saved.mode ?? 'blend',
  strength: saved.strength ?? 0.4,
  track: saved.track ?? true,
  busy: false,
  last: null,
  aligns: saved.aligns ?? {},
})

export function saveCameraSettings() {
  localStorage.setItem(
    'isotherm.camera',
    JSON.stringify({ mode: camera.mode, strength: camera.strength, track: camera.track, aligns: camera.aligns }),
  )
}

export const cameraSupported = () => !!navigator.mediaDevices?.getUserMedia

let video: HTMLVideoElement | null = null
let stream: MediaStream | null = null

export async function startCamera() {
  if (!cameraSupported()) {
    camera.status = 'error'
    camera.error = 'Kamera nur über https oder direkt auf dem Gerät (App, localhost) verfügbar'
    return
  }
  camera.on = true
  camera.status = 'starting'
  camera.error = ''
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: false,
      // 4:3 like the thermal sensor; the back camera.
      video: { facingMode: { ideal: 'environment' }, width: { ideal: 1280 }, height: { ideal: 960 } },
    })
    video = document.createElement('video')
    video.muted = true
    video.playsInline = true
    video.srcObject = stream
    await video.play()
    camera.status = 'on'
  } catch (e) {
    stopCamera()
    camera.status = 'error'
    camera.error =
      (e as Error).name === 'NotAllowedError' ? 'Kamera nicht freigegeben' : `Kamera: ${(e as Error).message}`
  }
}

export function stopCamera() {
  stream?.getTracks().forEach((t) => t.stop())
  stream = null
  video = null
  camera.on = false
  if (camera.status !== 'error') camera.status = 'off'
}

function graySize(): [number, number] | null {
  if (!video || !video.videoWidth) return null
  const s = GRAY_LONG / Math.max(video.videoWidth, video.videoHeight)
  return [Math.round(video.videoWidth * s), Math.round(video.videoHeight * s)]
}

/** Alignment for the current screen angle and camera image, or the starting guess. */
function current(key: string, vw: number, vh: number): Stored | null {
  const g = graySize()
  if (!g) return null
  const st = camera.aligns[key]
  // Saved for another camera size (e.g. other resolution): start over.
  if (st && Math.abs(st.gw / st.gh - g[0] / g[1]) < 0.01) {
    if (st.gw === g[0]) return st
    const f = g[0] / st.gw
    return { ...st, gw: g[0], gh: g[1], align: { ...st.align, k: st.align.k * f, cx: st.align.cx * f, cy: st.align.cy * f } }
  }
  return { align: defaultAlign(g[0], g[1], vw, vh), gw: g[0], gh: g[1], score: 0 }
}

/** What the renderer needs to draw the camera image, or null when off. */
export function overlay(frame: Frame | null, o: Orient, screenAngle: number): CameraOverlay | null {
  if (!video || camera.status !== 'on' || !frame) return null
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(String(screenAngle), vw, vh)
  if (!st) return null
  const { A, b } = uvMatrix(st.align, st.gw, st.gh, vw, vh)
  return { video, mode: camera.mode, strength: camera.strength, A, b }
}

/** Alignment in use, for the measurement data. */
export function alignInfo(screenAngle: number) {
  const st = camera.aligns[String(screenAngle)]
  if (!st || camera.status !== 'on') return null
  const a = st.align
  return {
    // Thermal pixel size in camera image widths, rotation in degrees, centre in camera image fractions.
    scale: Math.round((a.k / st.gw) * 1e5) / 1e5,
    rotation: Math.round((a.rot * 180) / Math.PI * 10) / 10,
    cx: Math.round((a.cx / st.gw) * 1e4) / 1e4,
    cy: Math.round((a.cy / st.gh) * 1e4) / 1e4,
    score: Math.round(st.score * 100) / 100,
  }
}

/** Grey camera image at GRAY_LONG pixels. */
let grabCanvas: HTMLCanvasElement | null = null
function grabGray(): { gray: Float32Array; gw: number; gh: number } | null {
  const g = graySize()
  if (!g || !video) return null
  const [gw, gh] = g
  grabCanvas ??= document.createElement('canvas')
  grabCanvas.width = gw
  grabCanvas.height = gh
  const ctx = grabCanvas.getContext('2d', { willReadFrequently: true })!
  ctx.drawImage(video, 0, 0, gw, gh)
  const px = ctx.getImageData(0, 0, gw, gh).data
  const gray = new Float32Array(gw * gh)
  for (let i = 0; i < gray.length; i++) gray[i] = 0.299 * px[4 * i] + 0.587 * px[4 * i + 1] + 0.114 * px[4 * i + 2]
  return { gray, gw, gh }
}

let worker: Worker | null = null
let jobId = 0
const pending = new Map<number, (r: AlignResult) => void>()

function run(job: Omit<AlignJob, 'id'>): Promise<AlignResult> {
  worker ??= (() => {
    const w = new Worker(new URL('./align.worker.ts', import.meta.url), { type: 'module' })
    w.onmessage = (e: MessageEvent<AlignResult>) => {
      pending.get(e.data.id)?.(e.data)
      pending.delete(e.data.id)
    }
    return w
  })()
  const id = ++jobId
  return new Promise((resolve) => {
    pending.set(id, resolve)
    // Plain copies: reactive state (the stored alignment) cannot be posted.
    const msg: AlignJob = { ...job, start: job.start && { ...$state.snapshot(job.start) }, o: { ...job.o }, id }
    worker!.postMessage(msg)
  })
}

/**
 * Aligns the camera with the thermal image.
 * full: from scratch (button); track: small correction around the current one.
 * [upright]: both images are shown upright (thermal view follows the phone),
 * so only the unturned case is searched.
 */
export async function align(frame: Frame, o: Orient, screenAngle: number, kind: 'full' | 'track', upright: boolean) {
  if (camera.busy) return
  const img = grabGray()
  if (!img) return
  const key = String(screenAngle)
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(key, vw, vh)
  // Never tracked from a guess: the first time it is a full search.
  const k = kind === 'track' && (!camera.aligns[key] || (st?.score ?? 0) < MIN_SCORE) ? 'full' : kind
  camera.busy = true
  try {
    const res = await run({
      kind: k,
      ...img,
      raw: frame.raw.slice(),
      w: frame.width,
      h: frame.height,
      o,
      start: st?.align,
      turns: upright ? [0] : undefined,
    })
    const prev = camera.aligns[key]
    let accepted = false
    if (k === 'full') {
      accepted = res.found.score >= MIN_SCORE
    } else if (prev) {
      // Small moves only, and not when the scene got worse to match (e.g. a blank wall).
      accepted = res.found.score >= Math.max(MIN_SCORE, prev.score * 0.7)
    }
    if (accepted) {
      const a = res.found.align
      const p = k === 'track' && prev ? prev.align : null
      // Tracking: halfway, so single bad frames do not make it jump.
      const next = p ? { k: (p.k + a.k) / 2, rot: (p.rot + a.rot) / 2, cx: (p.cx + a.cx) / 2, cy: (p.cy + a.cy) / 2 } : a
      camera.aligns = { ...camera.aligns, [key]: { align: next, gw: img.gw, gh: img.gh, score: res.found.score } }
      saveCameraSettings()
    }
    camera.last = { score: res.found.score, ms: res.ms, kind: k, accepted }
  } finally {
    camera.busy = false
  }
}

/** Manual correction: shift in camera image fractions, scale factor, rotation in degrees. */
export function nudge(frame: Frame, o: Orient, screenAngle: number, d: { x?: number; y?: number; k?: number; rot?: number }) {
  const key = String(screenAngle)
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(key, vw, vh)
  if (!st) return
  const a = st.align
  const next: Align = {
    k: a.k * (d.k ?? 1),
    rot: a.rot + ((d.rot ?? 0) * Math.PI) / 180,
    cx: a.cx + (d.x ?? 0) * st.gw,
    cy: a.cy + (d.y ?? 0) * st.gh,
  }
  // A hand-made alignment counts as good, so tracking may refine it.
  camera.aligns = { ...camera.aligns, [key]: { ...st, align: next, score: Math.max(st.score, GOOD_SCORE) } }
  saveCameraSettings()
}

export function resetAlign(screenAngle: number) {
  const { [String(screenAngle)]: _, ...rest } = camera.aligns
  camera.aligns = rest
  saveCameraSettings()
}
