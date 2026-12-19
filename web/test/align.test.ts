// Synthetic scene seen by both cameras: the search has to find the transform back.
// Run: npm test (node's built-in runner, TypeScript stripped by node).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { cameraPyramid, refine, searchFull, thermalGrad, uvMatrix, zoomAlign, zoomToFit, type Align } from '../src/lib/align.ts'

// Random seeded scene: rectangles and discs with a "visible" and a "thermal" value each.
function rng(seed: number) {
  return () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32)
}
type Shape = { x: number; y: number; w: number; h: number; disc: boolean; vis: number; heat: number }
function scene(seed: number): Shape[] {
  const r = rng(seed)
  return Array.from({ length: 40 }, () => ({
    x: r() * 1.2 - 0.1, y: r() * 1.2 - 0.1, w: 0.04 + r() * 0.2, h: 0.04 + r() * 0.2,
    disc: r() < 0.4, vis: r() * 255, heat: r() < 0.5 ? r() * 20 : 0,
  }))
}
function sample(s: Shape[], x: number, y: number, key: 'vis' | 'heat', bg: number) {
  let v = bg
  for (const o of s) {
    const inside = o.disc
      ? ((x - o.x) / o.w) ** 2 + ((y - o.y) / o.h) ** 2 < 1
      : x > o.x && x < o.x + o.w && y > o.y && y < o.y + o.h
    if (inside) v = o[key]
  }
  return v
}

/** Camera image covering the world square [0,1]² (aspect via camW/camH), grey 0..255. */
function cameraImage(s: Shape[], camW: number, camH: number, noise: () => number) {
  const g = new Float32Array(camW * camH)
  for (let y = 0; y < camH; y++)
    for (let x = 0; x < camW; x++) g[y * camW + x] = sample(s, x / camW, y / camH, 'vis', 120) + (noise() - 0.5) * 20
  return g
}

/** Thermal raw image (256×192) seen through [a] (thermal view pixel → camera pixel). */
function thermalImage(s: Shape[], a: Align, camW: number, camH: number, noise: () => number) {
  const w = 256, h = 192
  const raw = new Uint16Array(w * h)
  const c = Math.cos(a.rot) * a.k, sn = Math.sin(a.rot) * a.k
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const px = x + 0.5 - w / 2, py = y + 0.5 - h / 2
      const cx = a.cx + c * px - sn * py, cy = a.cy + sn * px + c * py
      // Heat differs from brightness, but outlines are shared.
      const t = 20 + sample(s, cx / camW, cy / camH, 'heat', 0) + (noise() - 0.5) * 0.3
      raw[y * w + x] = Math.round((t + 273.15) * 64)
    }
  return raw
}

function check(seed: number, truth: Align, camW: number, camH: number, turns?: number[]) {
  const s = scene(seed)
  const noise = rng(seed + 7)
  const gray = cameraImage(s, camW, camH, noise)
  const raw = thermalImage(s, truth, camW, camH, noise)
  const t = thermalGrad(raw, 256, 192, { flip: false, turn: 0 })
  const cam = cameraPyramid(gray, camW, camH, 1)
  const t0 = performance.now()
  const found = searchFull(t, cam, camW, camH, turns)
  const ms = performance.now() - t0
  const a = found.align
  const rotErr = Math.abs(((a.rot - truth.rot + Math.PI) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI) - Math.PI)
  const posErr = Math.hypot(a.cx - truth.cx, a.cy - truth.cy)
  console.log(`seed ${seed}: score ${found.score.toFixed(2)}, ${ms.toFixed(0)} ms, k ${a.k.toFixed(3)}/${truth.k}, ` +
    `rot ${(a.rot * 180 / Math.PI).toFixed(1)}°/${(truth.rot * 180 / Math.PI).toFixed(1)}°, pos err ${posErr.toFixed(1)} px`)
  assert.ok(Math.abs(a.k / truth.k - 1) < 0.04, 'scale')
  assert.ok(rotErr < 0.06, 'rotation')
  assert.ok(posErr < 3, 'position')

  // Tracking: the object moved (parallax), a local search follows it.
  const moved = { ...truth, cx: truth.cx + 6, cy: truth.cy - 4 }
  const raw2 = thermalImage(s, moved, camW, camH, noise)
  const t2 = thermalGrad(raw2, 256, 192, { flip: false, turn: 0 })
  const r = refine(t2, cam, a, camW, camH, 0.4)
  assert.ok(Math.hypot(r.align.cx - moved.cx, r.align.cy - moved.cy) < 2.5, 'tracking')
}

test('finds a landscape alignment', () => check(1, { k: 0.85, rot: 0.02, cx: 175, cy: 125 }, 320, 240))
test('finds a quarter turn (portrait phone)', () => check(2, { k: 0.8, rot: Math.PI / 2 - 0.01, cx: 115, cy: 170 }, 240, 320))
test('finds an upside-down alignment', () => check(4, { k: 0.9, rot: Math.PI, cx: 150, cy: 125 }, 320, 240))
test('finds a small offset and tilt', () => check(5, { k: 0.8, rot: 0.03, cx: 170, cy: 115 }, 320, 240))
// Symmetric scenes can match turned by 90°: the phone's orientation settles it.
test('uses a known quarter turn', () => check(8, { k: 0.75, rot: -Math.PI / 2, cx: 125, cy: 150 }, 240, 320, [3]))
// The phone camera can deliver a cropped/zoomed picture (narrower than the
// thermal camera): the thermal image then reaches beyond the camera image.
// The mounting is known by then (the app sets it), so only the upright case is searched.
test('finds a much narrower phone camera', () => check(3, { k: 1.75, rot: 0.01, cx: 160, cy: 118 }, 320, 240, [0]))
test('finds a narrower phone camera, portrait', () => check(6, { k: 1.45, rot: -0.02, cx: 125, cy: 165 }, 240, 320, [0]))

test('zoom to fit: the whole thermal image lies just inside the camera picture', () => {
  for (const a of [{ k: 0.7, rot: 0.05, cx: 150, cy: 130 }, { k: 2.4, rot: 0, cx: 170, cy: 110 }]) {
    const z = zoomToFit(a, 320, 240, 256, 192)
    const { A, b } = uvMatrix(zoomAlign(a, z, 320, 240), 320, 240, 256, 192)
    const edge = Math.max(...[[0, 0], [1, 0], [0, 1], [1, 1]].flatMap(([x, y]) => [A[0] * x + A[2] * y + b[0], A[1] * x + A[3] * y + b[1]].map((v) => Math.abs(v - 0.5) * 2)))
    assert.ok(Math.abs(edge - 0.94) < 1e-6, `${edge}`)
  }
})
