// Turns thermal frames into what the games need: a coarse grid of
// temperatures, a mask of "warm body" cells, and per-zone measures (how much
// body, how much movement, where the warmest spot is).
//
// Cells are 4x4 sensor pixels (64x48 grid for a 256x192 sensor). A cell
// counts as body when it is clearly warmer than the background: either a
// captured empty-scene background (per cell), or, without one, the median of
// the scene. The image is mirrored so players see themselves like in a mirror.

import { toC, type Frame } from '../lib/protocol'

export const CELL = 4

export interface Zone {
  /** Grid columns [x0, x1) belonging to this player. */
  x0: number
  x1: number
}

export interface ZoneInfo {
  /** Fraction of the zone's cells that are body (0..1). */
  area: number
  /** Body cells. */
  cells: number
  /** Movement: fraction of the zone's cells that changed between frames (0..1). */
  motion: number
  /** Movement relative to the body size (changed cells / body cells). */
  wiggle: number
  /** Centre of the body cells (grid coordinates), or null. */
  cx: number | null
  cy: number | null
  /** Top of the body (smallest grid y with body), or null. */
  top: number | null
  /** Warmest body cell temperature, °C. */
  hottest: number
}

export interface Vision {
  gw: number
  gh: number
  /** Cell temperatures in °C, row-major. */
  temp: Float32Array
  /** 1 = body. */
  mask: Uint8Array
  zones: ZoneInfo[]
  /** Mirrored frame (for drawing and fine measurements). */
  frame: Frame
}

export interface VisionSettings {
  /** Kelvin above background that counts as body. */
  delta: number
  mirror: boolean
  rotate: boolean
}

/** Mirrors/rotates a frame for display; returns a new frame. */
export function orient(f: Frame, mirror: boolean, rotate: boolean): Frame {
  if (!mirror && !rotate) return f
  const { width: w, height: h, raw } = f
  const out = new Uint16Array(raw.length)
  const mx = mirror !== rotate
  for (let y = 0; y < h; y++) {
    const sy = rotate ? h - 1 - y : y
    const row = sy * w
    const o = y * w
    if (mx) for (let x = 0; x < w; x++) out[o + x] = raw[row + w - 1 - x]
    else out.set(raw.subarray(row, row + w), o)
  }
  return { ...f, raw: out }
}

export class Analyzer {
  gw = 0
  gh = 0
  private bg: Float32Array | null = null
  private prevMask: Uint8Array | null = null
  private bgFrames: Float32Array[] = []
  private bgTarget = 0
  private onBgDone: (() => void) | null = null

  get hasBackground() {
    return this.bg !== null
  }
  get capturing() {
    return this.bgTarget > 0
  }

  /** Records the empty scene over the next `frames` frames. */
  captureBackground(frames = 20, done?: () => void) {
    this.bgFrames = []
    this.bgTarget = frames
    this.onBgDone = done ?? null
  }

  clearBackground() {
    this.bg = null
  }

  private grid(f: Frame): Float32Array {
    this.gw = Math.floor(f.width / CELL)
    this.gh = Math.floor(f.height / CELL)
    const t = new Float32Array(this.gw * this.gh)
    for (let gy = 0; gy < this.gh; gy++)
      for (let gx = 0; gx < this.gw; gx++) {
        let s = 0
        for (let y = 0; y < CELL; y++) {
          const row = (gy * CELL + y) * f.width + gx * CELL
          for (let x = 0; x < CELL; x++) s += f.raw[row + x]
        }
        t[gy * this.gw + gx] = toC(s / (CELL * CELL))
      }
    return t
  }

  analyze(f: Frame, zones: Zone[], s: VisionSettings, learn: boolean): Vision {
    const frame = orient(f, s.mirror, s.rotate)
    const temp = this.grid(frame)
    const n = temp.length

    if (this.bgTarget > 0) {
      this.bgFrames.push(temp)
      if (this.bgFrames.length >= this.bgTarget) {
        // Per-cell median of the captured frames.
        const bg = new Float32Array(n)
        const col = new Float32Array(this.bgFrames.length)
        for (let i = 0; i < n; i++) {
          this.bgFrames.forEach((b, k) => (col[k] = b[i]))
          col.sort()
          bg[i] = col[col.length >> 1]
        }
        this.bg = bg
        this.bgTarget = 0
        this.bgFrames = []
        this.onBgDone?.()
      }
    }

    // Threshold: per-cell background, or the scene median.
    let median = 0
    if (!this.bg) {
      const sorted = Float32Array.from(temp).sort()
      median = sorted[n >> 1]
    }
    const mask = new Uint8Array(n)
    for (let i = 0; i < n; i++) {
      const base = this.bg ? this.bg[i] : median
      mask[i] = temp[i] > base + s.delta ? 1 : 0
    }
    // Remove isolated cells (noise) and fill single holes.
    const clean = new Uint8Array(n)
    const { gw, gh } = this
    for (let y = 0; y < gh; y++)
      for (let x = 0; x < gw; x++) {
        let c = 0
        for (let dy = -1; dy <= 1; dy++)
          for (let dx = -1; dx <= 1; dx++) {
            const xx = x + dx, yy = y + dy
            if (xx >= 0 && yy >= 0 && xx < gw && yy < gh) c += mask[yy * gw + xx]
          }
        clean[y * gw + x] = c >= 5 || (mask[y * gw + x] && c >= 3) ? 1 : 0
      }

    // Slowly follow changes of the empty scene (sun, heating) outside bodies.
    if (this.bg && learn) {
      for (let i = 0; i < n; i++) if (!clean[i]) this.bg[i] += (temp[i] - this.bg[i]) * 0.01
    }

    const prev = this.prevMask
    this.prevMask = clean
    const infos = zones.map((z) => {
      let cells = 0, changed = 0, sx = 0, sy = 0, top: number | null = null, hottest = -Infinity
      for (let y = 0; y < gh; y++)
        for (let x = z.x0; x < z.x1; x++) {
          const i = y * gw + x
          if (prev && prev[i] !== clean[i]) changed++
          if (!clean[i]) continue
          cells++
          sx += x
          sy += y
          if (top === null) top = y
          if (temp[i] > hottest) hottest = temp[i]
        }
      const total = (z.x1 - z.x0) * gh
      return {
        area: cells / total,
        cells,
        motion: changed / total,
        wiggle: changed / Math.max(cells, 40),
        cx: cells ? sx / cells : null,
        cy: cells ? sy / cells : null,
        top,
        hottest: cells ? hottest : -Infinity,
      }
    })
    return { gw, gh, temp, mask: clean, zones: infos, frame }
  }
}

/** Highest temperature (°C) in a grid rectangle, at full sensor resolution. */
export function hottestIn(v: Vision, gx0: number, gy0: number, gx1: number, gy1: number): number {
  const f = v.frame
  let m = 0
  for (let y = Math.max(0, gy0 * CELL); y < Math.min(f.height, gy1 * CELL); y++)
    for (let x = Math.max(0, gx0 * CELL); x < Math.min(f.width, gx1 * CELL); x++) {
      const r = f.raw[y * f.width + x]
      if (r > m) m = r
    }
  return toC(m)
}
