// Measuring regions (spots and areas) in sensor pixel coordinates, shared by
// the live view and the analysis. The statistics match isotherm-core's
// `track::measure`.

import { toC, type Frame } from './protocol'

export type RegionKind = 'spot' | 'rect'

export interface Region {
  id: string
  kind: RegionKind
  label: string
  /** Spot: centre pixel. Rect: top-left pixel. */
  x: number
  y: number
  /** Spot radius in pixels (0 = single pixel). */
  r: number
  w: number
  h: number
  /** Follow the object when it moves (analysis only). */
  follow: boolean
  color: string
}

/** Categorical series colours, validated for the dark surface; assigned in order. */
export const SERIES_COLORS = ['#338ced', '#e76624', '#00a888', '#d28e05', '#e24d8b', '#0aac23', '#9887ef', '#eb6263']

export interface Reading {
  min: number
  max: number
  mean: number
}

let counter = 0
export function newRegion(kind: RegionKind, existing: Region[], shape: Partial<Region>): Region {
  const used = new Set(existing.map((r) => r.color))
  const color = SERIES_COLORS.find((c) => !used.has(c)) ?? SERIES_COLORS[existing.length % SERIES_COLORS.length]
  const n = existing.filter((r) => r.kind === kind).length + 1
  return {
    id: `${Date.now().toString(36)}-${(counter++).toString(36)}`,
    kind,
    label: kind === 'spot' ? `P${n}` : `F${n}`,
    x: 0,
    y: 0,
    r: 1,
    w: 1,
    h: 1,
    follow: false,
    color,
    ...shape,
  }
}

/** Temperatures (°C) inside a region of a frame, or null if it lies outside. */
export function measure(f: Frame, g: Pick<Region, 'kind' | 'x' | 'y' | 'r' | 'w' | 'h'>): Reading | null {
  const { width: w, height: h, raw } = f
  let min = 65535, max = 0, sum = 0, n = 0
  const add = (x: number, y: number) => {
    if (x < 0 || y < 0 || x >= w || y >= h) return
    const v = raw[y * w + x]
    if (v < min) min = v
    if (v > max) max = v
    sum += v
    n++
  }
  if (g.kind === 'spot') {
    const cx = Math.floor(g.x), cy = Math.floor(g.y), r = Math.max(0, g.r), ri = Math.ceil(r)
    for (let dy = -ri; dy <= ri; dy++)
      for (let dx = -ri; dx <= ri; dx++) if (dx * dx + dy * dy <= r * r + 0.01) add(cx + dx, cy + dy)
  } else {
    const x0 = Math.round(g.x), y0 = Math.round(g.y)
    const x1 = Math.max(x0 + 1, Math.round(g.x + g.w)), y1 = Math.max(y0 + 1, Math.round(g.y + g.h))
    for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) add(x, y)
  }
  if (!n) return null
  return { min: toC(min), max: toC(max), mean: toC(sum / n) }
}

export function describe(g: Region): string {
  return g.kind === 'spot'
    ? `Punkt (${g.x}, ${g.y})${g.r ? `, Ø ${2 * g.r + 1} px` : ''}`
    : `Feld ${g.w}×${g.h} px bei (${g.x}, ${g.y})`
}

/** Builds a CSV (semicolon-separated, decimal comma: opens directly in German spreadsheet apps). */
export function seriesCsv(
  times: number[],
  frames: (number | null)[],
  regions: Region[],
  values: { min: (number | null)[]; max: (number | null)[]; mean: (number | null)[] }[],
): string {
  const num = (v: number | null | undefined) => (v == null ? '' : v.toFixed(2).replace('.', ','))
  const esc = (s: string) => (/[;"\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s)
  const head = ['zeit', 'zeit_ms', 'sekunden', 'bild']
  for (const r of regions) head.push(`${esc(r.label)} mittel °C`, `${esc(r.label)} min °C`, `${esc(r.label)} max °C`)
  const lines = [head.join(';')]
  const t0 = times[0] ?? 0
  times.forEach((t, i) => {
    const row = [new Date(t).toLocaleString('de-DE'), String(t), num((t - t0) / 1000), frames[i] == null ? '' : String(frames[i])]
    values.forEach((v) => row.push(num(v.mean[i]), num(v.min[i]), num(v.max[i])))
    lines.push(row.join(';'))
  })
  return '\ufeff' + lines.join('\r\n') + '\r\n'
}
