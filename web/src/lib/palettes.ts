// Colour maps as gradients between control points, sampled to 256 RGBA entries.

type Stop = [number, string]

const defs: Record<string, { label: string; stops: Stop[] }> = {
  iron: {
    label: 'Eisen',
    stops: [[0, '#000004'], [0.2, '#2c0b5e'], [0.4, '#8a1c6e'], [0.6, '#d8452c'], [0.8, '#f9a21a'], [1, '#fffbe0']],
  },
  rainbow: {
    label: 'Regenbogen',
    stops: [[0, '#1b0c7a'], [0.2, '#1f5bd6'], [0.4, '#16c6c0'], [0.6, '#7ad63a'], [0.8, '#f6c629'], [1, '#d6201e']],
  },
  glow: {
    label: 'Glut',
    stops: [[0, '#000000'], [0.35, '#7a0d0d'], [0.65, '#e85a10'], [0.85, '#ffd23a'], [1, '#ffffff']],
  },
  arctic: {
    label: 'Arktis',
    stops: [[0, '#05071a'], [0.3, '#123a7a'], [0.6, '#1f9bc4'], [0.85, '#a8ecf0'], [1, '#ffffff']],
  },
  whitehot: { label: 'Weiß heiß', stops: [[0, '#000000'], [1, '#ffffff']] },
  blackhot: { label: 'Schwarz heiß', stops: [[0, '#ffffff'], [1, '#000000']] },
}

export type PaletteId = keyof typeof defs
export const palettes = Object.entries(defs).map(([id, d]) => ({ id, label: d.label }))

function hex(c: string): [number, number, number] {
  const n = parseInt(c.slice(1), 16)
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}

export function lut(id: string): Uint8Array {
  const stops = (defs[id] ?? defs.iron).stops
  const out = new Uint8Array(256 * 4)
  for (let i = 0; i < 256; i++) {
    const t = i / 255
    let k = 0
    while (k < stops.length - 2 && t > stops[k + 1][0]) k++
    const [t0, c0] = stops[k]
    const [t1, c1] = stops[k + 1]
    const f = Math.min(1, Math.max(0, (t - t0) / (t1 - t0)))
    const a = hex(c0), b = hex(c1)
    for (let j = 0; j < 3; j++) out[i * 4 + j] = Math.round(a[j] + (b[j] - a[j]) * f)
    out[i * 4 + 3] = 255
  }
  return out
}

export function cssGradient(id: string): string {
  const l = lut(id)
  const parts = []
  for (let i = 0; i <= 8; i++) {
    const k = Math.min(255, Math.round((i / 8) * 255)) * 4
    parts.push(`rgb(${l[k]},${l[k + 1]},${l[k + 2]}) ${(i / 8) * 100}%`)
  }
  return `linear-gradient(to top, ${parts.join(',')})`
}
