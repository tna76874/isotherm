// Temperature → place on the colour palette.
//
// With one straight scale a hot stove or a lamp takes the whole palette and the
// room is one colour. So the usual range (walls, furniture, people) is linear
// and gets most of the palette; what lies outside is squeezed logarithmically
// into the rest. The squeezing starts with the slope of the linear part, so there
// is no step in the picture, and without outliers the scale is plainly linear.

import { fromC } from './protocol.ts'

/** Raw sensor values. */
export interface Scale {
  lo: number
  hi: number
  /** Linear between a and b. */
  a: number
  b: number
  /** Room for the parts below a and above b, in raw units of the linear part. */
  below: number
  above: number
  /** Bend of the logarithm there; 0: linear. */
  wBelow: number
  wAbove: number
}

/** Smallest and largest value, and how the values in between are spread (percentiles). */
export interface Spread {
  min: number
  max: number
  p1: number
  p25: number
  p75: number
  p99: number
}

const K = 64
/** Most room outliers may take, relative to the linear part. */
const ABOVE = 0.4
const BELOW = 0.2

export function linearScale(lo: number, hi: number): Scale {
  return { lo, hi, a: lo, b: hi, below: 0, above: 0, wBelow: 0, wAbove: 0 }
}

/** w with w·ln(1 + x/w) = room: slope 1 at the start, `room` at x. */
function bend(x: number, room: number) {
  let lo = 1e-3, hi = x * 1e3
  for (let i = 0; i < 60; i++) {
    const w = Math.sqrt(lo * hi)
    if (w * Math.log1p(x / w) < room) lo = w
    else hi = w
  }
  return Math.sqrt(lo * hi)
}

export function smartScale(s: Spread): Scale {
  // At least 1 K wide, else noise fills the palette.
  const mid = (s.min + s.max) / 2, half = Math.max(s.max - s.min, K) / 2
  const lo = mid - half, hi = mid + half
  // Usual: what is not far off the middle half of all values (a stove may well
  // fill more than one percent of the picture).
  const iqr = Math.max(s.p75 - s.p25, 2 * K)
  let a = Math.max(lo, s.p1, s.p25 - 1.5 * iqr), b = Math.min(hi, s.p99, s.p75 + 1.5 * iqr)
  if (b - a < K) {
    const m = Math.min(hi - K / 2, Math.max(lo + K / 2, (a + b) / 2))
    ;(a = m - K / 2), (b = m + K / 2)
  }
  const span = b - a
  const side = (x: number, share: number) => (x <= share * span ? { room: x, w: 0 } : { room: share * span, w: bend(x, share * span) })
  const up = side(hi - b, ABOVE), down = side(a - lo, BELOW)
  return { lo, hi, a, b, below: down.room, above: up.room, wBelow: down.w, wAbove: up.w }
}

/** Where a value lies on the palette, 0..1. The shader (renderer.ts) does the same. */
export function scalePos(s: Scale, v: number): number {
  v = Math.min(s.hi, Math.max(s.lo, v))
  const f = (x: number, w: number) => (w > 0 ? w * Math.log1p(x / w) : x)
  const y = v < s.a ? -f(s.a - v, s.wBelow) : v > s.b ? s.b - s.a + f(v - s.b, s.wAbove) : v - s.a
  return (y + s.below) / Math.max(1, s.below + s.b - s.a + s.above)
}

/** The value at a place of the palette (reverse of scalePos). */
export function scaleValue(s: Scale, t: number): number {
  const g = (y: number, w: number) => (w > 0 ? w * Math.expm1(y / w) : y)
  const y = t * Math.max(1, s.below + s.b - s.a + s.above) - s.below
  return y < 0 ? s.a - g(-y, s.wBelow) : y > s.b - s.a ? s.b + g(y - (s.b - s.a), s.wAbove) : s.a + y
}

export const squeezed = (s: Scale) => s.wBelow > 0 || s.wAbove > 0

/** Labels for the colour bar: place 0..1, raw value; knee: here the squeezing begins. */
export function scaleTicks(s: Scale): { t: number; v: number; knee: boolean }[] {
  if (!squeezed(s)) return [0, 0.25, 0.5, 0.75, 1].map((t) => ({ t, v: scaleValue(s, t), knee: false }))
  const at = (t: number, knee = false) => ({ t, v: scaleValue(s, t), knee })
  const ta = s.wBelow > 0 ? scalePos(s, s.a) : 0, tb = s.wAbove > 0 ? scalePos(s, s.b) : 1
  const out = [at(0)]
  if (ta > 0) out.push(at(ta, true))
  for (const f of [1 / 3, 2 / 3]) out.push(at(ta + (tb - ta) * f))
  if (tb < 1) out.push(at(tb, true), at((tb + 1) / 2))
  out.push(at(1))
  return out
}

export interface Overview {
  min: number[]
  max: number[]
  /** 1st, 25th, 75th and 99th percentile of all pixels of all frames, °C. */
  spread?: [number, number, number, number] | null
}

/**
 * One colour scale for a whole measurement: the same colour means the same
 * temperature in every frame. null: no overview yet.
 */
export function sessionScale(t: Overview | null, even = false): Scale | null {
  if (!t?.min.length || !t.max.length) return null
  // No spread into Math.min: the overview can be long.
  const min = fromC(t.min.reduce((a, b) => Math.min(a, b)))
  const max = fromC(t.max.reduce((a, b) => Math.max(a, b)))
  if (even || !t.spread) return linearScale(min, Math.max(max, min + K))
  const [p1, p25, p75, p99] = t.spread.map(fromC)
  return smartScale({ min, max, p1, p25, p75, p99 })
}
