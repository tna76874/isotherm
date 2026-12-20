import { toSensor, viewSize, type Orient } from './orient.ts'

// Aligning the phone camera with the thermal image.
//
// The two cameras sit a few centimetres apart and have different fields of view,
// so the camera image has to be scaled, shifted and possibly turned (the thermal
// camera can hang on the phone at 90°). Edges are where both images agree best:
// outlines of windows, people and furniture show up in both. The search scores
// a transform by the correlation of the gradient magnitudes of the two images
// and looks for the best one: coarse over the whole range first, then finer.
// The shift depends on the distance to the object (parallax), so tracking
// repeats a small local search now and then.

/** Maps a thermal view pixel to a camera pixel: cam = c + k·R(rot)·(p − centre). */
export interface Align {
  /** Camera pixels per thermal pixel. */
  k: number
  /** Rotation in radians. */
  rot: number
  /** Camera pixel the centre of the thermal image falls on. */
  cx: number
  cy: number
}

/**
 * Edge field in double-angle form: (gx² − gy², 2·gx·gy) of the normalised
 * gradient. The angle is doubled so a bright-to-dark edge and a dark-to-bright
 * edge of the same direction count the same: a warm object can look darker or
 * brighter than its surroundings on camera. Blurring this field keeps
 * directions intact (no cancelling of opposite signs).
 */
export interface Grad {
  w: number
  h: number
  c: Float32Array
  s: Float32Array
  /** Edge strength (normalised, clipped). */
  m: Float32Array
}

// Typical fields of view (horizontal, long side): 256×192 thermal camera ~56°,
// phone main camera ~70°.
const THERMAL_FOV = (56 * Math.PI) / 180
const CAMERA_FOV = (70 * Math.PI) / 180

/** Horizontal fields of view (long side), radians. */
export interface Fov {
  thermal: number
  camera: number
}

/**
 * FLIR ONE Gen 3: thermal 50° × 38°; its visual camera sees a little more
 * (estimated, the alignment finds the exact scale).
 */
export const FLIR_ONE_FOV: Fov = { thermal: (50 * Math.PI) / 180, camera: (60 * Math.PI) / 180 }

/**
 * Starting guess from the fields of view, both images centred. [factor]: what
 * this phone was found to need on top of that (some deliver a cropped or
 * zoomed picture to the web view), see camera.svelte.ts.
 */
export function defaultAlign(camW: number, camH: number, tw: number, th: number, factor = 1, fov?: Fov): Align {
  const camF = Math.max(camW, camH) / 2 / Math.tan((fov?.camera ?? CAMERA_FOV) / 2)
  const thF = Math.max(tw, th) / 2 / Math.tan((fov?.thermal ?? THERMAL_FOV) / 2)
  // Both images upright on screen: not turned. (The focal length in pixels does
  // not depend on the orientation, so the scale is the same either way.)
  return { k: (camF / thF) * factor, rot: 0, cx: camW / 2, cy: camH / 2 }
}

/** Affine map from thermal view uv (0..1) to camera uv: cam = A·uv + b, A column-major. */
export function uvMatrix(a: Align, camW: number, camH: number, tw: number, th: number) {
  const c = Math.cos(a.rot) * a.k, s = Math.sin(a.rot) * a.k
  // cam_px = (cx, cy) + [c −s; s c]·(uv·(tw, th) − (tw/2, th/2))
  const A = [(c * tw) / camW, (s * tw) / camH, (-s * th) / camW, (c * th) / camH]
  const b = [
    (a.cx - c * (tw / 2) + s * (th / 2)) / camW,
    (a.cy - s * (tw / 2) - c * (th / 2)) / camH,
  ]
  return { A, b }
}

// --- image preparation ---------------------------------------------------------

function boxBlur(src: Float32Array, w: number, h: number, r: number): Float32Array {
  if (r <= 0) return src
  const tmp = new Float32Array(w * h)
  const out = new Float32Array(w * h)
  for (let y = 0; y < h; y++) {
    let acc = 0
    const row = y * w
    for (let x = -r; x <= r; x++) acc += src[row + Math.min(w - 1, Math.max(0, x))]
    for (let x = 0; x < w; x++) {
      tmp[row + x] = acc / (2 * r + 1)
      acc += src[row + Math.min(w - 1, x + r + 1)] - src[row + Math.max(0, x - r)]
    }
  }
  for (let x = 0; x < w; x++) {
    let acc = 0
    for (let y = -r; y <= r; y++) acc += tmp[Math.min(h - 1, Math.max(0, y)) * w + x]
    for (let y = 0; y < h; y++) {
      out[y * w + x] = acc / (2 * r + 1)
      acc += tmp[Math.min(h - 1, y + r + 1) * w + x] - tmp[Math.max(0, y - r) * w + x]
    }
  }
  return out
}

/** Sobel gradient as an edge field, normalised so that the 95th percentile magnitude is 1. */
function gradient(img: Float32Array, w: number, h: number): Grad {
  const gx = new Float32Array(w * h), gy = new Float32Array(w * h), mag = new Float32Array(w * h)
  for (let y = 1; y < h - 1; y++) {
    for (let x = 1; x < w - 1; x++) {
      const i = y * w + x
      const a =
        img[i - w + 1] + 2 * img[i + 1] + img[i + w + 1] - img[i - w - 1] - 2 * img[i - 1] - img[i + w - 1]
      const b =
        img[i + w - 1] + 2 * img[i + w] + img[i + w + 1] - img[i - w - 1] - 2 * img[i - w] - img[i - w + 1]
      gx[i] = a
      gy[i] = b
      mag[i] = Math.sqrt(a * a + b * b)
    }
  }
  const p95 = Float32Array.from(mag).sort()[Math.floor(mag.length * 0.95)] || 1
  const c = new Float32Array(w * h), s = new Float32Array(w * h), mm = new Float32Array(w * h)
  for (let i = 0; i < mag.length; i++) {
    if (mag[i] === 0) continue
    // Magnitude clipped at 2: single very strong edges (a lamp) must not dominate.
    const m = Math.min(mag[i] / p95, 2)
    mm[i] = m
    const ux = gx[i] / mag[i], uy = gy[i] / mag[i]
    c[i] = m * m * (ux * ux - uy * uy)
    s[i] = m * m * 2 * ux * uy
  }
  return { w, h, c, s, m: mm }
}

function blurGrad(g: Grad, r: number): Grad {
  if (r <= 0) return g
  return { w: g.w, h: g.h, c: boxBlur(g.c, g.w, g.h, r), s: boxBlur(g.s, g.w, g.h, r), m: boxBlur(g.m, g.w, g.h, r) }
}

/** Edges of a grey camera image (row-major), blurred by [blur] pixels. */
export function cameraGrad(gray: Float32Array, w: number, h: number, blur: number): Grad {
  return blurGrad(gradient(boxBlur(gray, w, h, 1), w, h), blur)
}

/** Edges of the thermal image in view orientation (see orient.ts), at half resolution. */
export function thermalGrad(raw: Uint16Array, w: number, h: number, o: Orient): Grad {
  const [vw, vh] = viewSize(w, h, o)
  const hw = vw >> 1, hh = vh >> 1
  const img = new Float32Array(hw * hh)
  for (let y = 0; y < hh; y++) {
    for (let x = 0; x < hw; x++) {
      // Average the 2×2 block of view pixels.
      let acc = 0
      for (let dy = 0; dy < 2; dy++) {
        for (let dx = 0; dx < 2; dx++) {
          const [sx, sy] = toSensor(2 * x + dx, 2 * y + dy, w, h, o)
          acc += raw[sy * w + sx]
        }
      }
      img[y * hw + x] = acc / 4
    }
  }
  return gradient(boxBlur(img, hw, hh, 1), hw, hh)
}

// --- scoring -------------------------------------------------------------------

/** Thermal samples: positions relative to the image centre (full thermal pixels) and edge field. */
interface Samples {
  px: Float32Array
  py: Float32Array
  c: Float32Array
  s: Float32Array
  /** Edge strength, mean-free. */
  m: Float32Array
  /** Half width and height of the thermal image (full thermal pixels). */
  hw: number
  hh: number
}

function samples(t: Grad, step: number, blur: number): Samples {
  const g = blurGrad(t, blur)
  const px: number[] = [], py: number[] = [], c: number[] = [], s: number[] = [], m: number[] = []
  for (let y = 2; y < t.h - 2; y += step) {
    for (let x = 2; x < t.w - 2; x += step) {
      // Half resolution: thermal pixel 2·x + 1 (centre of the 2×2 block), relative to the centre.
      px.push(2 * x + 1 - t.w)
      py.push(2 * y + 1 - t.h)
      c.push(g.c[y * t.w + x])
      s.push(g.s[y * t.w + x])
      m.push(g.m[y * t.w + x])
    }
  }
  const mean = m.reduce((a, b) => a + b, 0) / m.length
  return {
    px: Float32Array.from(px),
    py: Float32Array.from(py),
    c: Float32Array.from(c),
    s: Float32Array.from(s),
    m: Float32Array.from(m, (v) => v - mean),
    hw: t.w,
    hh: t.h,
  }
}

/**
 * How well the edges agree under [a], −1..1: mean of the correlation of the
 * double-angle fields (direction) and of the edge strengths (position).
 * Camera coordinates are scaled by [f] into the gradient image. −1 when too little of the thermal image lands inside the
 * camera image, else scaled down by the share outside.
 */
function score(sm: Samples, cam: Grad, a: Align, f: number): number {
  const cs = Math.cos(a.rot) * a.k * f, sn = Math.sin(a.rot) * a.k * f
  // Rotating the image by rot turns the double-angle vectors by 2·rot.
  const c2 = Math.cos(2 * a.rot), s2 = Math.sin(2 * a.rot)
  const ox = a.cx * f, oy = a.cy * f
  const w = cam.w, h = cam.h, C = cam.c, S = cam.s, M = cam.m
  let n = 0, cross = 0, tt = 0, cc = 0
  let mSum = 0, mSum2 = 0, mCross = 0, mT2 = 0
  for (let i = 0; i < sm.c.length; i++) {
    const x = ox + cs * sm.px[i] - sn * sm.py[i]
    const y = oy + sn * sm.px[i] + cs * sm.py[i]
    if (x < 0 || y < 0 || x >= w - 1 || y >= h - 1) continue
    const x0 = x | 0, y0 = y | 0
    const fx = x - x0, fy = y - y0
    const j = y0 * w + x0
    const w00 = (1 - fx) * (1 - fy), w10 = fx * (1 - fy), w01 = (1 - fx) * fy, w11 = fx * fy
    const vc = C[j] * w00 + C[j + 1] * w10 + C[j + w] * w01 + C[j + w + 1] * w11
    const vs = S[j] * w00 + S[j + 1] * w10 + S[j + w] * w01 + S[j + w + 1] * w11
    const tc = c2 * sm.c[i] - s2 * sm.s[i]
    const ts = s2 * sm.c[i] + c2 * sm.s[i]
    cross += tc * vc + ts * vs
    tt += tc * tc + ts * ts
    cc += vc * vc + vs * vs
    const vm = M[j] * w00 + M[j + 1] * w10 + M[j + w] * w01 + M[j + w + 1] * w11
    mSum += vm
    mSum2 += vm * vm
    mCross += sm.m[i] * vm
    mT2 += sm.m[i] * sm.m[i]
    n++
  }
  // Share of the overlap that is possible at this scale: usually the thermal
  // image lies inside the camera image, but a phone camera can also see less
  // than the thermal camera (cropped or zoomed picture), then the camera image
  // lies inside the thermal one. Partial overlaps beyond that would otherwise
  // win by chance with fewer samples.
  const ac = Math.abs(Math.cos(a.rot)), as = Math.abs(Math.sin(a.rot))
  const fw = 2 * a.k * f * (ac * sm.hw + as * sm.hh), fh = 2 * a.k * f * (as * sm.hw + ac * sm.hh)
  const possible = (Math.min(fw, w) * Math.min(fh, h)) / (fw * fh)
  const cover = Math.min(1, n / sm.c.length / possible)
  if (cover < 0.85) return -1
  if (tt <= 1e-9 || cc <= 1e-9) return 0
  const dir = cross / Math.sqrt(tt * cc)
  // Thermal values are mean-free over all samples, close enough for the inside ones.
  const varM = mSum2 - (mSum * mSum) / n
  const pos = varM > 1e-9 && mT2 > 1e-9 ? mCross / Math.sqrt(varM * mT2) : 0
  return ((dir + pos) / 2) * cover
}

// --- search --------------------------------------------------------------------

export interface Found {
  align: Align
  /** Correlation of the edges, 0..1: above ~0.2 the match is usually right. */
  score: number
}

export interface Pyramid {
  coarse: Grad
  fine: Grad
  /** Gradient pixels per camera pixel. */
  f: number
}

/**
 * In ambiguous scenes a too small scale tends to win (the camera edges look
 * smoother there); the scale is roughly known from the fields of view, so a
 * mild penalty for leaving it breaks such ties.
 */
function scalePenalty(k: number, k0: number, weight: number) {
  return weight * Math.abs(Math.log(k / k0))
}

/**
 * Both images are usually shown upright (the thermal view via mirror/rotate),
 * so a turned camera image needs a little more evidence.
 */
function turnPenalty(rot: number) {
  const q = ((Math.round(rot / (Math.PI / 2)) % 4) + 4) % 4
  return q === 0 ? 0 : q === 2 ? 0.04 : 0.02
}

const prior = (a: Align, k0: number, weight: number) => scalePenalty(a.k, k0, weight) + turnPenalty(a.rot)

/** The USB-C plug fixes the thermal camera to within a few degrees of a quarter turn. */
const MAX_TILT = (3 * Math.PI) / 180
function clampTurn(rot: number, quarter: number) {
  return Math.min(quarter + MAX_TILT, Math.max(quarter - MAX_TILT, rot))
}

/**
 * Searches scale, rotation (the given quarter turns) and position from scratch.
 * [cam] holds the camera edges at two blur levels, [f] gradient pixels per camera pixel.
 */
export function searchFull(
  t: Grad,
  cam: Pyramid,
  camW: number,
  camH: number,
  /** Quarter turns to try (0–3); when known from the phone's orientation, just one. */
  turns: number[] = [0, 1, 2, 3],
  /** Scale factor learned on this phone (see defaultAlign); null: not known yet. */
  learned: number | null = null,
  /** Zoom of the camera (1: none). */
  zoom = 1,
): Found {
  const base = defaultAlign(camW, camH, t.w * 2, t.h * 2, (learned ?? 1) * zoom)
  // Unknown phone: the picture a web view gets can be cropped or zoomed, so up
  // to 2.6× of the guess from the fields of view; hardly wider than the guess,
  // since phone main cameras see at most ~80°. Known: close to what was found.
  const [kFrom, kStep, kCount] = learned ? [0.8, 1.06, 8] : [0.75, 1.1, 14]
  const weight = learned ? 0.25 : 0.06
  const sCoarse = samples(t, 3, 2)
  const cands: Found[] = []
  for (const q of turns) {
    const rot = (q * Math.PI) / 2
    for (let ks = 0; ks < kCount; ks++) {
      const k = base.k * kFrom * Math.pow(kStep, ks)
      for (let iy = 0; iy <= 24; iy++) {
        for (let ix = 0; ix <= 24; ix++) {
          const a = { k, rot, cx: camW * (0.15 + (0.7 * ix) / 24), cy: camH * (0.15 + (0.7 * iy) / 24) }
          const sc = score(sCoarse, cam.coarse, a, cam.f)
          if (sc > -1) insertTop(cands, { align: a, score: sc - prior(a, base.k, weight) }, 16)
        }
      }
    }
  }
  let best: Found = { align: base, score: 0 }
  for (const c of cands) {
    const r = refine(t, cam, c.align, camW, camH, 1)
    if (r.score - prior(r.align, base.k, weight) > best.score - prior(best.align, base.k, weight)) best = r
  }
  return best
}

function insertTop(list: Found[], f: Found, n: number) {
  // Skip near-duplicates of a better candidate so the shortlist stays varied.
  for (const o of list) {
    if (
      Math.abs(o.align.rot - f.align.rot) < 0.1 &&
      Math.abs(o.align.k / f.align.k - 1) < 0.12 &&
      Math.hypot(o.align.cx - f.align.cx, o.align.cy - f.align.cy) < 0.06 * (o.align.k * 128)
    ) {
      if (f.score > o.score) Object.assign(o, f)
      list.sort((a, b) => b.score - a.score)
      return
    }
  }
  list.push(f)
  list.sort((a, b) => b.score - a.score)
  if (list.length > n) list.length = n
}

/**
 * Local search around [start] (pattern search: shrinking steps in shift, scale
 * and fine rotation). [range] 1 for after the full search, smaller for tracking.
 */
export function refine(t: Grad, cam: Pyramid, start: Align, camW: number, camH: number, range: number): Found {
  const levels: { s: Samples; g: Grad; shift: number; scale: number; turn: number }[] = [
    { s: samples(t, 2, 1), g: cam.coarse, shift: 0.03 * range, scale: 0.04 * range, turn: 0.03 * range },
    { s: samples(t, 1, 0), g: cam.fine, shift: 0.008 * range, scale: 0.01 * range, turn: 0.008 * range },
  ]
  let a = { ...start }
  const quarter = Math.round(start.rot / (Math.PI / 2)) * (Math.PI / 2)
  let best = -1
  for (const L of levels) {
    best = score(L.s, L.g, a, cam.f)
    const span = Math.max(camW, camH)
    let shift = L.shift * span, scale = L.scale, turn = L.turn
    for (let iter = 0; iter < 40 && shift > 0.25; iter++) {
      let moved = false
      const tries: Align[] = [
        { ...a, cx: a.cx + shift }, { ...a, cx: a.cx - shift },
        { ...a, cy: a.cy + shift }, { ...a, cy: a.cy - shift },
        { ...a, k: a.k * (1 + scale) }, { ...a, k: a.k / (1 + scale) },
        { ...a, rot: clampTurn(a.rot + turn, quarter) }, { ...a, rot: clampTurn(a.rot - turn, quarter) },
      ]
      for (const c of tries) {
        const sc = score(L.s, L.g, c, cam.f)
        if (sc > best) {
          best = sc
          a = c
          moved = true
        }
      }
      if (!moved) {
        shift /= 2
        scale /= 2
        turn /= 2
      }
    }
  }
  return { align: a, score: Math.max(0, best) }
}

/**
 * Best match for each quarter turn (index = clockwise quarter turns of the
 * camera image against the thermal view), to find out how the thermal camera
 * is mounted and whether that is clear.
 */
export function searchQuarters(t: Grad, cam: Pyramid, camW: number, camH: number, learned: number | null = null, zoom = 1): Found[] {
  return [0, 1, 2, 3].map((q) => searchFull(t, cam, camW, camH, [q], learned, zoom))
}

/** Camera edges at the blur levels the search uses. */
export function cameraPyramid(gray: Float32Array, w: number, h: number, f: number): Pyramid {
  return { coarse: cameraGrad(gray, w, h, 3), fine: cameraGrad(gray, w, h, 1), f }
}

/** The alignment after the camera zoomed by `r` (2: twice as large), around the middle of its picture. */
export const zoomAlign = (a: Align, r: number, camW: number, camH: number): Align => ({
  k: a.k * r,
  rot: a.rot,
  cx: camW / 2 + (a.cx - camW / 2) * r,
  cy: camH / 2 + (a.cy - camH / 2) * r,
})

/**
 * How much further the camera can zoom in (or, below 1, has to zoom out) until
 * the thermal image just fits into its picture, with a small margin.
 */
export function zoomToFit(a: Align, camW: number, camH: number, tw: number, th: number): number {
  const c = Math.abs(Math.cos(a.rot)) * a.k, s = Math.abs(Math.sin(a.rot)) * a.k
  const x = Math.abs(a.cx - camW / 2) + (c * tw + s * th) / 2, y = Math.abs(a.cy - camH / 2) + (s * tw + c * th) / 2
  return 0.94 / Math.max(x / (camW / 2), y / (camH / 2))
}

/**
 * The alignment after the camera picture was moved by a gesture on screen
 * (Gesture in realign.ts): around `at`, then by `by`, in pixels of a thermal
 * image shown w pixels wide. tw×th: size of the thermal view.
 */
export function moveAlign(
  a: Align,
  g: { w: number; h: number; at: [number, number]; by?: [number, number]; k?: number; rot?: number },
  tw: number,
  th: number,
): Align {
  const f = tw / g.w, K = g.k ?? 1, R = g.rot ?? 0
  const at = [g.at[0] * f - tw / 2, g.at[1] * f - th / 2]
  const to = [at[0] + (g.by?.[0] ?? 0) * f, at[1] + (g.by?.[1] ?? 0) * f]
  const k = a.k / K, rot = a.rot - R
  // Thermal point p now shows what was at: at + R⁻¹(p − to)/K; here for p = 0.
  const c = Math.cos(a.rot) * a.k, s = Math.sin(a.rot) * a.k
  const c2 = Math.cos(rot) * k, s2 = Math.sin(rot) * k
  return {
    k,
    rot,
    cx: a.cx + c * at[0] - s * at[1] - (c2 * to[0] - s2 * to[1]),
    cy: a.cy + s * at[0] + c * at[1] - (s2 * to[0] + c2 * to[1]),
  }
}
