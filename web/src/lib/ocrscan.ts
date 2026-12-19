// Picture checks for finding text cheaply, and cleaning up what OCR read (ocr.svelte.ts).

export interface OcrLine {
  seq: number
  time_ms: number
  text: string
  conf: number
  box: [number, number, number, number]
}
export interface OcrText {
  text: string
  conf: number
  seqs: number[]
  first_ms: number
}
const MIN_LINE_CONF = 65

/** Grid of the difference hash: 17×16 area means, left/right comparisons = 256 bits. */
const HX = 17, HY = 16

/** Difference hash (256 bits) of a grey picture. */
export function dhash(g: Float32Array, w: number, h: number): Uint32Array {
  const cell = new Float32Array(HX * HY)
  for (let cy = 0; cy < HY; cy++)
    for (let cx = 0; cx < HX; cx++) {
      const x0 = Math.floor((cx * w) / HX), x1 = Math.max(x0 + 1, Math.floor(((cx + 1) * w) / HX))
      const y0 = Math.floor((cy * h) / HY), y1 = Math.max(y0 + 1, Math.floor(((cy + 1) * h) / HY))
      let s = 0
      for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) s += g[y * w + x]
      cell[cy * HX + cx] = s / ((x1 - x0) * (y1 - y0))
    }
  const out = new Uint32Array(((HX - 1) * HY) / 32)
  for (let i = 0; i < (HX - 1) * HY; i++) {
    const y = Math.floor(i / (HX - 1)), x = i % (HX - 1)
    if (cell[y * HX + x] > cell[y * HX + x + 1]) out[i >> 5] |= 1 << (i & 31)
  }
  return out
}

const popcount = (x: number) => {
  x -= (x >>> 1) & 0x55555555
  x = (x & 0x33333333) + ((x >>> 2) & 0x33333333)
  return (((x + (x >>> 4)) & 0x0f0f0f0f) * 0x01010101) >>> 24
}
export const hamming = (a: Uint32Array, b: Uint32Array) => a.reduce((s, x, i) => s + popcount(x ^ b[i]), 0)

/** Sharpness: variance of the Laplacian. */
export function sharpness(g: Float32Array, w: number, h: number) {
  let s = 0, s2 = 0, n = 0
  for (let y = 1; y < h - 1; y++)
    for (let x = 1; x < w - 1; x++) {
      const i = y * w + x
      const l = 4 * g[i] - g[i - 1] - g[i + 1] - g[i - w] - g[i + w]
      s += l
      s2 += l * l
      n++
    }
  return n ? s2 / n - (s / n) ** 2 : 0
}

/**
 * How much the picture looks like it holds text: blocks of 16×16 pixels with
 * many short high-contrast edges both ways (letter strokes), counted where at
 * least three of them sit side by side (a line of text). Returns the number of
 * such blocks.
 */
export function textBlocks(g: Float32Array, w: number, h: number): number {
  const B = 16, T = 25
  const bw = Math.floor(w / B), bh = Math.floor(h / B)
  let total = 0
  for (let by = 0; by < bh; by++) {
    let run = 0
    for (let bx = 0; bx <= bw; bx++) {
      let like = false
      if (bx < bw) {
        let edges = 0, vert = 0, trans = 0
        for (let y = by * B; y < by * B + B; y++) {
          let prev = 0
          for (let x = bx * B; x < bx * B + B; x++) {
            const i = y * w + x
            const gx = x + 1 < w ? g[i + 1] - g[i] : 0
            const gy = y + 1 < h ? g[i + w] - g[i] : 0
            if (Math.abs(gy) > T) vert++
            if (Math.abs(gx) > T) {
              edges++
              const sign = gx > 0 ? 1 : -1
              if (prev && sign !== prev) trans++
              prev = sign
            }
          }
        }
        const d = edges / (B * B)
        like = d > 0.06 && d < 0.45 && trans / B >= 1.5 && vert / (B * B) > 0.03
      }
      if (like) run++
      else {
        if (run >= 3) total += run
        run = 0
      }
    }
  }
  return total
}

const norm = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N} ]+/gu, ' ').replace(/\s+/g, ' ').trim()

/** Similarity 0..1 (Levenshtein). */
export function similar(a: string, b: string) {
  if (a === b) return 1
  if (!a.length || !b.length || Math.abs(a.length - b.length) > Math.max(a.length, b.length) * 0.3) return 0
  let prev = Array.from({ length: b.length + 1 }, (_, i) => i)
  for (let i = 1; i <= a.length; i++) {
    const cur = [i]
    for (let j = 1; j <= b.length; j++) cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1))
    prev = cur
  }
  return 1 - prev[b.length] / Math.max(a.length, b.length)
}

/** Whether a recognised line is worth keeping. */
export function plausible(text: string, conf: number) {
  const t = text.trim()
  const alnum = (t.match(/[\p{L}\p{N}]/gu) ?? []).length
  return conf >= MIN_LINE_CONF && alnum >= 3 && alnum / t.length >= 0.5
}

/** Same text on many pictures: once, with all frames it was seen on. */
export function mergeTexts(lines: OcrLine[]): OcrText[] {
  const out: (OcrText & { key: string })[] = []
  for (const l of lines) {
    const key = norm(l.text)
    const hit = out.find((t) => similar(t.key, key) >= 0.85)
    if (hit) {
      if (!hit.seqs.includes(l.seq)) hit.seqs.push(l.seq)
      if (l.conf > hit.conf) (hit.text = l.text), (hit.conf = l.conf), (hit.key = key)
    } else out.push({ key, text: l.text, conf: l.conf, seqs: [l.seq], first_ms: l.time_ms })
  }
  return out.map(({ key: _, ...t }) => t)
}


/** Half size (2×2 means). */
function half(g: Float32Array, w: number, h: number) {
  const W = w >> 1, H = h >> 1, out = new Float32Array(W * H)
  for (let y = 0; y < H; y++)
    for (let x = 0; x < W; x++) {
      const i = 2 * y * w + 2 * x
      out[y * W + x] = (g[i] + g[i + 1] + g[i + w] + g[i + w + 1]) / 4
    }
  return { g: out, w: W, h: H }
}

/** Text check at two scales: small print at full size, large letters at half size. */
export function maybeText(g: Float32Array, w: number, h: number) {
  if (textBlocks(g, w, h) >= 4) return true
  const s = half(g, w, h)
  return textBlocks(s.g, s.w, s.h) >= 4
}
