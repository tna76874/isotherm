import { fromC } from './protocol.ts'

/**
 * One colour range for a whole measurement (raw values): the same colour means
 * the same temperature in every frame. From the coldest to the hottest value
 * of all frames, at least 1 °C wide. null: no overview yet.
 */
export function sessionRange(t: { min: number[]; max: number[] } | null): { lo: number; hi: number } | null {
  if (!t?.min.length || !t.max.length) return null
  // No spread into Math.min: the overview can be long.
  const lo = fromC(t.min.reduce((a, b) => Math.min(a, b)))
  const hi = fromC(t.max.reduce((a, b) => Math.max(a, b)))
  return { lo, hi: Math.max(hi, lo + 64) }
}
