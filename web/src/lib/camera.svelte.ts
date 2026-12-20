// Phone camera under the thermal image: stream, alignment and overlay settings.
//
// The alignment maps the thermal view onto the camera image (see align.ts). It
// is kept per screen orientation, since the camera image turns with the screen.
// "Nachführen" repeats a small search every few seconds: the offset between the
// two cameras depends on the distance to the object (parallax).
//
// A FLIR ONE brings its own visual camera: its picture comes with every
// thermal frame (live.svelte.ts) and then lies under the thermal image instead
// of the phone camera's, with alignments and mounting of its own ("own"
// below). The phone camera may run on besides: its pictures are stored in
// full resolution as a second stream (camrec.svelte.ts).

import { defaultAlign, FLIR_ONE_FOV, moveAlign, uvMatrix, zoomAlign, zoomToFit, type Align } from './align'
import type { AlignJob, AlignResult } from './align.worker'
import type { CameraOverlay } from './renderer'
import type { Frame } from './protocol'
import { orient, quarter, viewSize, type Orient } from './orient'
import type { Gesture } from './realign'
import { command, isClient, remotePicture } from './remote.svelte'
import { inAndroidApp } from './save'
import { onPicture } from './live.svelte'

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
  /** Set by hand: stays until it is searched for again. */
  manual?: boolean
}

const saved = JSON.parse(localStorage.getItem('isotherm.camera') ?? '{}')
// Before the mounting turn existed, "180° drehen" was a view setting.
const oldView = JSON.parse(localStorage.getItem('isotherm.view') ?? '{}')

/**
 * On a phone the thermal camera hangs below it (plugged in, lens to the
 * back), so its image is sideways: the app starts with a quarter turn and the
 * alignment only fine-tunes. Settings from before (0°, possibly recognised
 * wrongly) are replaced once; ↻ next to the image turns further.
 */
const MOUNT_VERSION = 2
const appDefault = inAndroidApp() && saved.mountVersion !== MOUNT_VERSION

/**
 * Before the scale was learned: take it from a saved good (or hand-made)
 * alignment. The guess only depends on the long sides, so any orientation does.
 */
function scaleFromSaved(): number | null {
  if (appDefault) return null
  for (const st of Object.values((saved.aligns ?? {}) as Record<string, Stored>)) {
    if (st.score < GOOD_SCORE || !st.gw) continue
    const f = st.align.k / defaultAlign(st.gw, st.gh, 256, 192, saved.zoomOf ?? 1).k
    if (Number.isFinite(f) && f > 0.3 && f < 5) return f
  }
  return null
}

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
  last: { score: number; ms: number; kind: 'full' | 'track' | 'quarters'; accepted: boolean } | null
  /** Alignment per screen angle ("0", "90", …). */
  aligns: Record<string, Stored>
  /** Camera wanted on (started by itself when the app opens); null: not decided yet. */
  wanted: boolean | null
  /**
   * How the thermal camera hangs on the phone: clockwise quarter turns that
   * make its image upright. Found by the first alignment, or set by hand.
   */
  mount: number
  /** Mounting confirmed (found clearly or set by hand). */
  mountSure: boolean
  /** Short result of the last search, for the user. */
  note: string
  /**
   * Scale on top of the guess from typical fields of view, learned from a good
   * or hand-made alignment: it depends on the phone (some give the web view a
   * cropped picture), not on the scene. null: not known yet.
   */
  kFactor: number | null
  /** Zoom of the camera, where the device lets the page set it; null: it does not. `value` 1: none. */
  zoom: { min: number; max: number; step: number; value: number } | null
  /** The zoom the saved alignments belong to. */
  zoomOf: number
  /** Remote control: the phone has a camera. */
  has: boolean
  /** The thermal camera's own picture (FLIR ONE) lies under the image. */
  own: boolean
}>({
  own: false,
  has: false,
  on: false,
  status: 'off',
  error: '',
  mode: saved.mode ?? 'blend',
  strength: saved.strength ?? 0.4,
  track: saved.track ?? true,
  busy: false,
  last: null,
  aligns: appDefault ? {} : (saved.aligns ?? {}),
  wanted: saved.wanted ?? null,
  mount: appDefault ? 1 : (saved.mount ?? (oldView.rotate ? 2 : 0)),
  mountSure: appDefault ? true : (saved.mountSure ?? false),
  note: '',
  kFactor: saved.kFactor ?? scaleFromSaved(),
  zoom: null,
  zoomOf: saved.zoomOf ?? 1,
})

/** Orientation of the thermal view: mirroring, mounting turn and the phone's screen turn. */
export function thermalOrient(flip: boolean, screenTurn: number): Orient {
  return orient(flip, false, camera.mount + screenTurn)
}

/** Turns the thermal image by a quarter (by hand); the alignment starts over. */
export function turnMount(by = 1) {
  if (command('turnMount', by)) return
  camera.mount = quarter(camera.mount + by)
  camera.mountSure = true
  // Only the alignments of the picture in use referred to the old view.
  camera.aligns = Object.fromEntries(Object.entries(camera.aligns).filter(([k]) => isOwnKey(k) !== camera.own))
  camera.note = ''
  saveCameraSettings()
}

export function saveCameraSettings() {
  localStorage.setItem(
    'isotherm.camera',
    JSON.stringify({
      mode: camera.mode,
      strength: camera.strength,
      track: camera.track,
      aligns: camera.aligns,
      wanted: camera.wanted,
      mount: camera.mount,
      mountSure: camera.mountSure,
      mountVersion: MOUNT_VERSION,
      kFactor: camera.kFactor,
      zoomOf: camera.zoomOf,
      mounts,
    }),
  )
}

// --- the thermal camera's own picture (FLIR ONE) ------------------------------------

/** Mounting per kind of picture: the FLIR ONE hangs on the phone differently. */
const mounts: Record<'phone' | 'own', { mount: number; sure: boolean } | undefined> = saved.mounts ?? { phone: undefined, own: undefined }
let ownCanvas: HTMLCanvasElement | null = null
let ownTimer: ReturnType<typeof setTimeout> | undefined
/** Prefix of the alignments of the own picture in camera.aligns. */
const OWN = 'own:'
const isOwnKey = (k: string) => k.startsWith(OWN)

/** Key of the alignment for this screen angle and the picture in use. */
export const alignKey = (screenAngle: number) => (camera.own ? OWN : '') + String(screenAngle)

function setOwn(on: boolean) {
  if (on === camera.own) return
  mounts[camera.own ? 'own' : 'phone'] = { mount: camera.mount, sure: camera.mountSure }
  camera.own = on
  // The FLIR ONE's picture is never turned against its thermal image: the
  // search can not tell how it hangs, only the user (↻).
  const m = mounts[on ? 'own' : 'phone'] ?? (on ? { mount: inAndroidApp() ? 1 : 0, sure: true } : { mount: camera.mount, sure: camera.mountSure })
  camera.mount = m.mount
  camera.mountSure = on ? true : m.sure
  camera.note = ''
  saveCameraSettings()
}

/** A picture of the thermal camera's own visual camera arrived (live stream). */
export function showOwnPicture(bitmap: ImageBitmap) {
  // Another device shows the phone's picture (remote.svelte.ts), with its state.
  if (isClient()) return bitmap.close()
  ownCanvas ??= document.createElement('canvas')
  if (ownCanvas.width !== bitmap.width || ownCanvas.height !== bitmap.height) {
    ownCanvas.width = bitmap.width
    ownCanvas.height = bitmap.height
  }
  ownCanvas.getContext('2d')!.drawImage(bitmap, 0, 0)
  bitmap.close()
  setOwn(true)
  clearTimeout(ownTimer)
  // Unplugged or another camera: back to the phone camera.
  ownTimer = setTimeout(() => setOwn(false), 3000)
}

/** The picture under the thermal image: the camera's own, or the phone camera. */
function source(): Source | null {
  if (camera.own && ownCanvas) return { el: ownCanvas, w: ownCanvas.width, h: ownCanvas.height }
  return phoneSource()
}

onPicture(showOwnPicture)

/** A camera picture lies under the thermal image (own or phone camera). */
export const pictureOn = () => camera.own || camera.status === 'on' 

export const cameraSupported = () => (isClient() ? camera.has : !!navigator.mediaDevices?.getUserMedia)

/** The running camera picture (stored with a measurement), or null. */
export const cameraVideo = () => (camera.status === 'on' ? video : null)

let video: HTMLVideoElement | null = null
let stream: MediaStream | null = null

/** Counts starts and stops: a start overtaken by a stop must not leave the camera running. */
let cameraRun = 0

export async function startCamera() {
  if (command('camera', true)) return
  if (camera.status === 'starting' || camera.status === 'on') return
  if (!cameraSupported()) {
    camera.status = 'error'
    camera.error = 'Kamera nur über https oder direkt auf dem Gerät (App, localhost) verfügbar'
    return
  }
  camera.on = true
  camera.status = 'starting'
  camera.error = ''
  const run = ++cameraRun
  try {
    const s = await openCamera({
      // 4:3 like the thermal sensor (16:9 would cut off top and bottom); the
      // back camera. Enough pixels to read signs and type plates afterwards.
      facingMode: { ideal: 'environment' },
      width: { ideal: 1920 },
      height: { ideal: 1440 },
      aspectRatio: { ideal: 4 / 3 },
    })
    if (run !== cameraRun) {
      s.getTracks().forEach((t) => t.stop())
      return
    }
    stream = s
    const v = document.createElement('video')
    video = v
    v.muted = true
    v.playsInline = true
    v.srcObject = s
    await v.play()
    if (run !== cameraRun) return
    await readZoom(s.getVideoTracks()[0])
    if (run !== cameraRun) return
    camera.status = 'on'
    camera.wanted = true
    saveCameraSettings()
  } catch (e) {
    if (run !== cameraRun) return
    stopCamera()
    camera.status = 'error'
    camera.error =
      (e as Error).name === 'NotAllowedError' ? 'Kamera nicht freigegeben' : `Kamera: ${(e as Error).message}`
  }
}

/** Opens the camera, with control over its zoom where the browser knows that. */
async function openCamera(video: MediaTrackConstraints): Promise<MediaStream> {
  try {
    return await navigator.mediaDevices.getUserMedia({ audio: false, video: { ...video, zoom: true } as MediaTrackConstraints })
  } catch (e) {
    // Not allowed stays not allowed; anything else may be due to the zoom.
    if ((e as Error).name === 'NotAllowedError') throw e
    return navigator.mediaDevices.getUserMedia({ audio: false, video })
  }
}

/** What the device calls no zoom: 1 on phones, e.g. 100 on webcams. */
let zoomUnit = 1
const zoomTrack = () => stream?.getVideoTracks()[0]
const zoomNow = (t?: MediaStreamTrack) => (t?.getSettings() as { zoom?: number } | undefined)?.zoom

async function readZoom(t: MediaStreamTrack) {
  const cap = (t.getCapabilities?.() as { zoom?: { min: number; max: number; step?: number } } | undefined)?.zoom
  const now = zoomNow(t)
  if (!cap || now === undefined || !(cap.max > cap.min) || !(cap.min > 0)) {
    camera.zoom = null
    followZoom(1)
    return
  }
  zoomUnit = cap.min >= 10 ? cap.min : 1
  camera.zoom = { min: cap.min / zoomUnit, max: Math.min(cap.max / zoomUnit, 10), step: Math.max(0.01, (cap.step ?? 0) / zoomUnit), value: now / zoomUnit }
  // As last time, so the saved alignment fits.
  if (Math.abs(camera.zoomOf - camera.zoom.value) > 0.01) await applyZoom(t, camera.zoomOf)
  followZoom(camera.zoom.value)
}

async function applyZoom(t: MediaStreamTrack, value: number) {
  const z = camera.zoom
  if (!z) return
  const v = Math.min(z.max, Math.max(z.min, value))
  await t.applyConstraints({ advanced: [{ zoom: v * zoomUnit } as MediaTrackConstraintSet] }).catch(() => {})
  // What the camera really does, e.g. in coarser steps.
  camera.zoom = { ...z, value: (zoomNow(t) ?? v * zoomUnit) / zoomUnit }
}

/** The alignments move along with the zoom: it enlarges around the middle of the picture. */
function followZoom(value: number) {
  const r = value / camera.zoomOf
  camera.zoomOf = value
  if (Math.abs(r - 1) < 1e-4) return
  camera.aligns = Object.fromEntries(
    Object.entries(camera.aligns).map(([key, st]) => [key, isOwnKey(key) ? st : { ...st, align: zoomAlign(st.align, r, st.gw, st.gh) }]),
  )
  saveCameraSettings()
}

let zoomWanted: number | null = null
/** Zooms the camera; while one step is under way only the latest wish counts. */
export async function setZoom(value: number) {
  if (command('setZoom', value)) return
  const idle = zoomWanted === null
  zoomWanted = value
  if (!idle) return
  try {
    for (let v = value; ; v = zoomWanted) {
      const t = zoomTrack()
      if (!t || !camera.zoom) return
      await applyZoom(t, v)
      if (t !== zoomTrack()) return
      followZoom(camera.zoom.value)
      if (zoomWanted === v) return
    }
  } finally {
    zoomWanted = null
  }
}

/** Zooms so that the thermal image fills the camera picture: more detail, and nothing missing at the edges. */
export function fitZoom(frame: Frame, o: Orient, screenAngle: number) {
  if (command('fitZoom')) return
  if (camera.own) return // the phone camera's zoom does not change that picture
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(alignKey(screenAngle), vw, vh)
  if (st && camera.zoom) return setZoom(camera.zoom.value * zoomToFit(st.align, st.gw, st.gh, vw, vh))
}

/** Switched off by the user: stays off next time. */
export function switchOffCamera() {
  if (command('camera', false)) return
  camera.wanted = false
  saveCameraSettings()
  stopCamera()
}

export function stopCamera() {
  if (isClient()) return // the phone's camera goes on
  cameraRun++
  stream?.getTracks().forEach((t) => t.stop())
  stream = null
  video = null
  camera.on = false
  if (camera.status !== 'error') camera.status = 'off'
}

type Source = { el: HTMLCanvasElement | HTMLVideoElement; w: number; h: number }
const phoneSource = (): Source | null => (video && video.videoWidth ? { el: video, w: video.videoWidth, h: video.videoHeight } : null)

function graySize(src = source()): [number, number] | null {
  if (!src) return null
  const s = GRAY_LONG / Math.max(src.w, src.h)
  return [Math.round(src.w * s), Math.round(src.h * s)]
}

/** Alignment for the current screen angle and camera image, or the starting guess. */
function current(key: string, vw: number, vh: number, src = source()): Stored | null {
  const g = graySize(src)
  if (!g) return null
  const st = camera.aligns[key]
  // Saved for another camera size (e.g. other resolution): start over.
  if (st && Math.abs(st.gw / st.gh - g[0] / g[1]) < 0.01) {
    if (st.gw === g[0]) return st
    const f = g[0] / st.gw
    return { ...st, gw: g[0], gh: g[1], align: { ...st.align, k: st.align.k * f, cx: st.align.cx * f, cy: st.align.cy * f } }
  }
  if (isOwnKey(key)) return { align: defaultAlign(g[0], g[1], vw, vh, 1, FLIR_ONE_FOV), gw: g[0], gh: g[1], score: 0 }
  return { align: defaultAlign(g[0], g[1], vw, vh, (camera.kFactor ?? 1) * camera.zoomOf), gw: g[0], gh: g[1], score: 0 }
}

/** What the renderer needs to draw the camera image, or null when off. */
export function overlay(frame: Frame | null, o: Orient, screenAngle: number): CameraOverlay | null {
  if (isClient()) {
    const p = remotePicture()
    return p && frame && pictureOn() ? { video: p.image, mode: camera.mode, strength: camera.strength, A: p.A, b: p.b } : null
  }
  const src = source()
  if (!src || !pictureOn() || !frame) return null
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(alignKey(screenAngle), vw, vh)
  if (!st) return null
  const { A, b } = uvMatrix(st.align, st.gw, st.gh, vw, vh)
  return { video: src.el, mode: camera.mode, strength: camera.strength, A, b }
}

/**
 * The phone camera while the thermal camera's own picture lies under the
 * image: how its pictures lie under the thermal image, from its last
 * alignment or the guess from the fields of view (rough).
 */
export function phoneOverlay(frame: Frame | null, o: Orient, screenAngle: number): CameraOverlay | null {
  const src = phoneSource()
  if (!src || camera.status !== 'on' || !frame) return null
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(String(screenAngle), vw, vh, src)
  if (!st) return null
  const { A, b } = uvMatrix(st.align, st.gw, st.gh, vw, vh)
  return { video: src.el, mode: camera.mode, strength: camera.strength, A, b }
}

/** Alignment in use, for the measurement data. */
export function alignInfo(screenAngle: number) {
  const st = camera.aligns[alignKey(screenAngle)]
  if (!st || !pictureOn()) return null
  const a = st.align
  return {
    // Thermal pixel size in camera image widths, rotation in degrees, centre in camera image fractions.
    scale: Math.round((a.k / st.gw) * 1e5) / 1e5,
    rotation: Math.round((a.rot * 180) / Math.PI * 10) / 10,
    cx: Math.round((a.cx / st.gw) * 1e4) / 1e4,
    cy: Math.round((a.cy / st.gh) * 1e4) / 1e4,
    score: Math.round(st.score * 100) / 100,
    zoom: camera.zoom && !camera.own ? Math.round(camera.zoom.value * 100) / 100 : undefined,
    picture: camera.own ? 'flirone' : undefined,
  }
}

/** Remembers the scale of a trusted alignment for the next searches. */
function learnScale(a: Align, gw: number, gh: number, vw: number, vh: number) {
  if (camera.own) return // the phone's factor; the FLIR ONE has fixed optics
  const f = a.k / defaultAlign(gw, gh, vw, vh, camera.zoomOf).k
  if (Number.isFinite(f) && f > 0.3 && f < 5) camera.kFactor = f
}

/** Grey camera image at GRAY_LONG pixels. */
let grabCanvas: HTMLCanvasElement | null = null
function grabGray(): { gray: Float32Array; gw: number; gh: number } | null {
  const g = graySize()
  const src = source()
  if (!g || !src) return null
  const [gw, gh] = g
  grabCanvas ??= document.createElement('canvas')
  grabCanvas.width = gw
  grabCanvas.height = gh
  const ctx = grabCanvas.getContext('2d', { willReadFrequently: true })!
  ctx.drawImage(src.el, 0, 0, gw, gh)
  const px = ctx.getImageData(0, 0, gw, gh).data
  const gray = new Float32Array(gw * gh)
  for (let i = 0; i < gray.length; i++) gray[i] = 0.299 * px[4 * i] + 0.587 * px[4 * i + 1] + 0.114 * px[4 * i + 2]
  return { gray, gw, gh }
}

let worker: Worker | null = null
let jobId = 0
const pending = new Map<number, (r: AlignResult) => void>()

/** Runs one alignment job in the worker (also used for stored pictures, realign.ts). */
export function runAlign(job: Omit<AlignJob, 'id'>): Promise<AlignResult> {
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

let lastFailed = 0

/** Whether a search from scratch is due (none yet for this orientation, and not just failed). */
export function needsAlign(screenAngle: number) {
  return !camera.aligns[alignKey(screenAngle)] && Date.now() - lastFailed > 8000
}

/**
 * Aligns the camera with the thermal image.
 * full: from scratch; track: small correction around the current one.
 * Until the mounting is known, the full search tries all four quarter turns
 * and, if one is clearly best, turns the thermal image upright accordingly.
 * [upright]: both images are shown upright (the thermal view follows the
 * phone), so with a known mounting only the unturned case is searched.
 */
export async function align(frame: Frame, flip: boolean, screenTurn: number, screenAngle: number, kind: 'full' | 'track', upright: boolean) {
  if (command('align')) return
  if (camera.busy) return
  if (kind === 'track' && camera.aligns[alignKey(screenAngle)]?.manual) return
  const img = grabGray()
  if (!img) return
  const o = thermalOrient(flip, screenTurn)
  const key = alignKey(screenAngle)
  const own = camera.own
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(key, vw, vh)
  // Never tracked from a guess: the first time it is a full search.
  let k: 'full' | 'track' | 'quarters' =
    kind === 'track' && (!camera.aligns[key] || (st?.score ?? 0) < MIN_SCORE) ? 'full' : kind
  if (k === 'full' && !camera.mountSure) k = 'quarters'
  const before = camera.aligns[key]
  const { zoomOf: zoom, mount } = camera
  camera.busy = true
  try {
    const res = await runAlign({
      kind: k,
      ...img,
      raw: frame.raw.slice(),
      w: frame.width,
      h: frame.height,
      o,
      start: st?.align,
      turns: upright && camera.mountSure ? [0] : undefined,
      // Set by hand before: that scale may be just what is wrong, search widely.
      // (The FLIR ONE's scale is only estimated: widely too.)
      learned: before?.manual || own ? null : camera.kFactor,
      zoom,
    })
    const prev = camera.aligns[key]
    // Moved by hand, reset, turned or zoomed meanwhile: that counts, not this result.
    if (prev !== before || camera.zoomOf !== zoom || camera.mount !== mount || camera.own !== own) return
    let found = res.found
    let accepted = false
    if (k === 'quarters' && res.quarters) {
      accepted = found.score >= MIN_SCORE
      const ranked = res.quarters.map((f, q) => ({ q, score: f.score })).sort((a, b) => b.score - a.score)
      const [best, second] = ranked
      const clear = best.score >= MIN_SCORE + 0.05 && best.score - second.score >= 0.04
      if (accepted && clear) {
        // Turn the thermal view by the found quarter; the camera image is then unturned.
        const q = best.q
        camera.mount = quarter(camera.mount + q)
        camera.mountSure = true
        found = { ...found, align: { ...found.align, rot: found.align.rot - (q * Math.PI) / 2 } }
        // Alignments for other screen orientations referred to the old view.
        camera.aligns = {}
        camera.note = q ? `Wärmebild um ${q * 90}° gedreht (automatisch erkannt).` : 'Ausrichtung gefunden.'
      } else if (accepted) {
        camera.note = 'Drehung nicht eindeutig – ggf. mit „Wärmebild drehen“ korrigieren.'
      }
    } else if (k === 'full') {
      accepted = found.score >= MIN_SCORE
      if (accepted) camera.note = 'Ausrichtung gefunden.'
    } else if (prev) {
      // Small moves only, and not when the scene got worse to match (e.g. a blank wall).
      accepted = found.score >= Math.max(MIN_SCORE, prev.score * 0.7)
    }
    if (accepted) {
      const a = found.align
      const p = k === 'track' && prev ? prev.align : null
      // Tracking: halfway, so single bad frames do not make it jump.
      const next = p ? { k: (p.k + a.k) / 2, rot: (p.rot + a.rot) / 2, cx: (p.cx + a.cx) / 2, cy: (p.cy + a.cy) / 2 } : a
      camera.aligns = { ...camera.aligns, [key]: { align: next, gw: img.gw, gh: img.gh, score: found.score } }
      if (found.score >= GOOD_SCORE) learnScale(next, img.gw, img.gh, vw, vh)
    } else if (k !== 'track') {
      lastFailed = Date.now()
      camera.note = 'Keine sichere Übereinstimmung: Motiv mit klaren Umrissen anvisieren (Fenster, Türrahmen, Personen).'
    }
    saveCameraSettings()
    camera.last = { score: found.score, ms: res.ms, kind: k, accepted }
  } finally {
    camera.busy = false
  }
}

/** Manual correction: shift in camera image fractions, scale factor, rotation in degrees. */
export function nudge(frame: Frame, o: Orient, screenAngle: number, d: { x?: number; y?: number; k?: number; rot?: number }) {
  if (command('nudge', d)) return
  const key = alignKey(screenAngle)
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
  setByHand(key, st, next, !!d.k, vw, vh)
}

function setByHand(key: string, st: Stored, next: Align, scaled: boolean, vw: number, vh: number) {
  camera.aligns = { ...camera.aligns, [key]: { ...st, align: next, score: Math.max(st.score, GOOD_SCORE), manual: true } }
  if (scaled) learnScale(next, st.gw, st.gh, vw, vh)
  saveCameraSettings()
}

/** The camera picture was dragged, zoomed or turned right in the image. */
export function moveCamera(frame: Frame, o: Orient, screenAngle: number, g: Gesture) {
  if (command('move', g)) return
  const key = alignKey(screenAngle)
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const st = current(key, vw, vh)
  if (st) setByHand(key, st, moveAlign(st.align, g, vw, vh), (g.k ?? 1) !== 1, vw, vh)
}

export function resetAlign(screenAngle: number) {
  if (command('resetAlign')) return
  const { [alignKey(screenAngle)]: _, ...rest } = camera.aligns
  camera.aligns = rest
  saveCameraSettings()
}
