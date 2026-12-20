// Turns thermal frames into what the games need: a coarse grid of
// temperatures, a mask of "warm body" cells, and per-zone measures (how much
// body, how much movement, where the warmest spot is).
//
// Cells are 4x4 sensor pixels (64x48 grid for a 256x192 sensor). A cell
// counts as body when it is clearly warmer than the background: either a
// captured empty-scene background (per cell), or, without one, the median of
// the scene. The image is mirrored so players see themselves like in a mirror.

import { toC, type Frame } from '../lib/protocol.ts'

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
  turn: Turn
}

/** Quarter turns clockwise, for a camera mounted on its side or upside down. */
export type Turn = 0 | 1 | 2 | 3

/** Turns a picture of any kind (w × h, row by row) clockwise, then mirrors it. */
export function orient<T extends Uint16Array | Float32Array>(src: T, w: number, h: number, mirror: boolean, turn: Turn): T {
  if (!mirror && !turn) return src
  const out = new (src.constructor as new (n: number) => T)(src.length)
  const [ow, oh] = turn % 2 ? [h, w] : [w, h]
  for (let y = 0; y < oh; y++)
    for (let x = 0; x < ow; x++) {
      const tx = mirror ? ow - 1 - x : x
      const [sx, sy] = turn === 0 ? [tx, y] : turn === 1 ? [y, h - 1 - tx] : turn === 2 ? [w - 1 - tx, h - 1 - y] : [w - 1 - y, tx]
      out[y * ow + x] = src[sy * w + sx]
    }
  return out
}

/** Grid of the games: 64×48 cells (48×64 on its side), whatever the sensor. */
export const GAME_W = 256
export const GAME_H = 192

/**
 * Brings a frame of a smaller sensor (FLIR One: 80×60) to 256×192 by bilinear
 * interpolation, so that the play field, buttons and games stay the same.
 */
export function toGameSize(f: Frame): Frame {
  if (f.width === GAME_W && f.height === GAME_H) return f
  const raw = new Uint16Array(GAME_W * GAME_H)
  const sx = f.width / GAME_W, sy = f.height / GAME_H
  for (let y = 0; y < GAME_H; y++) {
    const fy = Math.min(f.height - 1, Math.max(0, (y + 0.5) * sy - 0.5))
    const y0 = Math.floor(fy), y1 = Math.min(f.height - 1, y0 + 1), wy = fy - y0
    for (let x = 0; x < GAME_W; x++) {
      const fx = Math.min(f.width - 1, Math.max(0, (x + 0.5) * sx - 0.5))
      const x0 = Math.floor(fx), x1 = Math.min(f.width - 1, x0 + 1), wx = fx - x0
      const a = f.raw[y0 * f.width + x0] * (1 - wx) + f.raw[y0 * f.width + x1] * wx
      const b = f.raw[y1 * f.width + x0] * (1 - wx) + f.raw[y1 * f.width + x1] * wx
      raw[y * GAME_W + x] = Math.round(a * (1 - wy) + b * wy)
    }
  }
  return { ...f, width: GAME_W, height: GAME_H, raw }
}

export function orientFrame(f: Frame, mirror: boolean, turn: Turn): Frame {
  const [width, height] = turn % 2 ? [f.height, f.width] : [f.width, f.height]
  return { ...f, width, height, raw: orient(f.raw, f.width, f.height, mirror, turn) }
}

export class Analyzer {
  gw = 0
  gh = 0
  private bg: Float32Array | null = null
  private prevMask: Uint8Array | null = null
  private mirror = false
  private turn: Turn = 0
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

  /** The learned empty scene turns along with the image: no need to learn it again. */
  private follow(mirror: boolean, turn: Turn) {
    if (mirror === this.mirror && turn === this.turn) return
    if (this.bg) {
      // Back to how the camera sees it, then the new way. (Turned and mirrored
      // twice is as before; only turned has to be turned on to the full circle.)
      const back = this.mirror ? this.turn : (((4 - this.turn) % 4) as Turn)
      const plain = orient(this.bg, this.gw, this.gh, this.mirror, back)
      const [w, h] = this.turn % 2 ? [this.gh, this.gw] : [this.gw, this.gh]
      this.bg = orient(plain, w, h, mirror, turn)
    }
    this.mirror = mirror
    this.turn = turn
    this.prevMask = null
    this.bgFrames = []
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
    this.follow(s.mirror, s.turn)
    const frame = orientFrame(toGameSize(f), s.mirror, s.turn)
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
