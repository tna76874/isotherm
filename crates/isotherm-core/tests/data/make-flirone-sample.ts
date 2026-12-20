// Makes flirone-4frames.bin: four synthetic frames of a FLIR ONE Gen 3 in the
// format of its USB stream (see crates/isotherm-core/src/flirone.rs), behind 9
// bytes of rubbish. Modelled on a real recording (a ceiling with a wooden beam
// and a box), but drawn here with noise: no real picture goes into the repo.
//
//   node crates/isotherm-core/tests/data/make-flirone-sample.ts
//   (needs sharp for the JPEGs: cd batch && npm ci)
//
// Deterministic: the same file every time.

import { writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const sharp = createRequire(new URL('../../../../batch/package.json', import.meta.url))('sharp')

// --- the camera ---------------------------------------------------------------
const W = 80, H = 60, ROW_WORDS = 82, ROWS = H + 3
const CAM_W = 1440, CAM_H = 1080
// Planck curve of a FLIR ONE Gen 3 (as in flirone.rs).
const R1 = 16495.186, B = 1426.9, F = 1, O = -1835, R2 = 0.011747577
const signal = (k: number) => R1 / (R2 * (Math.exp(B / k) - F)) - O
// The Lepton's own calibration differs a little from FLIR's published curve
// (by about this much in the real recording).
const LEPTON_VS_CURVE_K = 0.67
// Thermal pixel → visual picture: both centred, fields of view 50° and 60°
// (as align.ts assumes), plus a little parallax.
const K = CAM_W / 2 / Math.tan((30 * Math.PI) / 180) / (W / 2 / Math.tan((25 * Math.PI) / 180))
const PARALLAX = { x: 18, y: -12 }

// --- the scene (in pixels of the visual picture) --------------------------------
type Pt = [number, number]
const beam: Pt[] = [[60, 1080], [415, 815], [490, 810], [500, 880], [390, 1080]]
const box = { x0: 1210, y0: 850 }
function inside(p: Pt[], x: number, y: number) {
  let c = false
  for (let i = 0, j = p.length - 1; i < p.length; j = i++)
    if (p[i][1] > y !== p[j][1] > y && x < ((p[j][0] - p[i][0]) * (y - p[i][1])) / (p[j][1] - p[i][1]) + p[i][0]) c = !c
  return c
}
type Thing = 'ceiling' | 'beam' | 'box'
const what = (x: number, y: number, dx: number): Thing => (inside(beam, x - dx, y) ? 'beam' : x >= box.x0 + dx && y >= box.y0 ? 'box' : 'ceiling')
/** True temperature (°C): warmer near the top (the warm air), the beam a bit warmer. */
function celsius(x: number, y: number, dx: number) {
  const t = what(x, y, dx)
  if (t === 'beam') return 26.5
  if (t === 'box') return 25.5
  return 25.75 + 0.7 * (1 - y / CAM_H) ** 2
}

// --- noise ------------------------------------------------------------------------
let seed = 0x150_7e4
function rand() {
  seed = (seed + 0x6d2b79f5) | 0
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296
}
const gauss = () => Math.sqrt(-2 * Math.log(1 - rand())) * Math.cos(2 * Math.PI * rand())

// --- one frame ----------------------------------------------------------------------
interface Spec {
  counter: number
  /** Shutter closed (flat-field correction): no scene. */
  ffc: boolean
  shutterK: number
  fpaK: number
  /** The camera moved a little between the frames (visual pixels). */
  dx: number
  time: number
}

async function frame(s: Spec): Promise<Buffer> {
  // Thermal image: the scene seen through the thermal optics, with sensor noise.
  const tempC = new Float64Array(W * H)
  for (let ty = 0; ty < H; ty++)
    for (let tx = 0; tx < W; tx++) {
      const x = CAM_W / 2 + (tx + 0.5 - W / 2) * K + PARALLAX.x
      const y = CAM_H / 2 + (ty + 0.5 - H / 2) * K + PARALLAX.y
      tempC[ty * W + tx] = (s.ffc ? s.shutterK - 273.15 : celsius(x, y, s.dx)) + 0.12 * gauss()
    }
  const counts = Uint16Array.from(tempC, (c) => Math.round(signal(c + 273.15 - LEPTON_VS_CURVE_K) / 4))
  const thermal = Buffer.alloc(ROWS * ROW_WORDS * 2)
  const put = (row: number, col: number, v: number) => thermal.writeUInt16LE(v & 0xffff, (row * ROW_WORDS + col) * 2)
  for (let r = 0; r < ROWS; r++) put(r, 0, r) // row id (the CRC stays 0)
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) put(y, x + 2, counts[y * W + x])
  // Telemetry rows A, B, C (80 words each after the row header).
  const A = (i: number, v: number) => put(H, i + 2, v)
  const Bt = (i: number, v: number) => put(H + 1, i + 2, v)
  const C = (i: number, v: number) => put(H + 2, i + 2, v)
  A(20, s.counter & 0xffff)
  A(21, s.counter >>> 16)
  A(22, Math.round(counts.reduce((a, b) => a + b, 0) / counts.length))
  A(24, Math.round(s.fpaK * 100))
  A(26, Math.round((s.fpaK - 0.8) * 100))
  A(29, 30038) // sensor temperature at the last flat-field correction
  Bt(19, 8192) // emissivity 1.0
  Bt(20, 29515) // background temperature
  if (!s.ffc) {
    // The Lepton's spot meter: the 2×2 pixels in the middle, its own calibration.
    const [r0, c0, r1, c1] = [29, 39, 30, 40]
    const spot = [tempC[r0 * W + c0], tempC[r0 * W + c1], tempC[r1 * W + c0], tempC[r1 * W + c1]].map((c) => c + 273.15)
    C(50, Math.round((spot.reduce((a, b) => a + b) / 4) * 100))
    C(51, Math.round(Math.max(...spot) * 100))
    C(52, Math.round(Math.min(...spot) * 100))
    C(53, 4)
    ;[r0, c0, r1, c1].forEach((v, i) => C(54 + i, v))
  }

  // Visual picture: grey ceiling with vignetting, brown beam, white box, noise.
  const px = Buffer.alloc(CAM_W * CAM_H * 3)
  for (let y = 0; y < CAM_H; y++)
    for (let x = 0; x < CAM_W; x++) {
      const t = what(x, y, s.dx)
      const r2 = ((x - CAM_W / 2) / CAM_W) ** 2 + ((y - CAM_H / 2) / CAM_H) ** 2
      const light = 1 - 0.35 * r2
      const base: [number, number, number] = t === 'beam' ? [112, 72, 40] : t === 'box' ? [232, 236, 238] : [208, 206, 200]
      const n = 5 * gauss()
      const i = (y * CAM_W + x) * 3
      for (let k = 0; k < 3; k++) px[i + k] = Math.max(0, Math.min(255, base[k] * light + n + 2 * gauss()))
    }
  const jpeg: Buffer = await sharp(px, { raw: { width: CAM_W, height: CAM_H, channels: 3 } })
    .jpeg({ quality: 70, progressive: false, chromaSubsampling: '4:2:0' })
    .toBuffer()

  const status = Buffer.from(
    JSON.stringify({
      shutterState: s.ffc ? 'FFC' : 'ON',
      shutterTemperature: s.shutterK,
      usbNotifiedTimestamp: s.time,
      usbEnqueuedTimestamp: s.time + 0.0015,
      ffcState: 'FFC_VALID_RAD',
    }) + '\0',
  )
  const head = Buffer.alloc(28)
  head.set([0xef, 0xbe, 0, 0])
  head.writeUInt32LE(1, 4)
  head.writeUInt32LE(thermal.length + jpeg.length + status.length, 8)
  head.writeUInt32LE(thermal.length, 12)
  head.writeUInt32LE(jpeg.length, 16)
  head.writeUInt32LE(status.length, 20)
  return Buffer.concat([head, thermal, jpeg, status])
}

const specs: Spec[] = [
  { counter: 1508, ffc: true, shutterK: 300.0, fpaK: 300.38, dx: 0, time: 1167609832.755 },
  { counter: 1510, ffc: false, shutterK: 300.12, fpaK: 300.4, dx: 0, time: 1167609832.985 },
  { counter: 1540, ffc: false, shutterK: 300.22, fpaK: 300.45, dx: 6, time: 1167609836.44 },
  { counter: 1570, ffc: false, shutterK: 300.25, fpaK: 300.5, dx: 12, time: 1167609839.89 },
]
// Rubbish first: the parser has to find the start of a frame.
const out = [Buffer.from([1, 2, 3, 4, 5, 6, 7, 8, 9])]
for (const s of specs) out.push(await frame(s))
const file = new URL('flirone-4frames.bin', import.meta.url)
writeFileSync(file, Buffer.concat(out))
console.log(`${file.pathname}: ${out.reduce((n, b) => n + b.length, 0)} bytes`)
