// Telling scenes and sharpness of pictures apart, and cleaning up what OCR read. Used by
// the app (ocr.svelte.ts) and by batch/.

import type { Pixels } from './ppocr.ts'

export interface OcrLine {
  seq: number
  time_ms: number
  text: string
  conf: number
  /** Where in the picture, 0..1. */
  box: [number, number, number, number]
  /** "phone": read in phone.mjpg (phone camera besides a FLIR ONE); else camera.mjpg. */
  source?: 'phone'
}
export interface OcrText {
  text: string
  conf: number
  seqs: number[]
  first_ms: number
}
/** The recogniser is above 90 nearly always when it is right. */
const MIN_LINE_CONF = 80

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
  // Two characters ("3a", "26") only when quite sure.
  return conf >= (alnum < 3 ? 93 : MIN_LINE_CONF) && alnum >= 2 && alnum / t.length >= 0.5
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

export interface OcrResult {
  engine: string
  lang: string
  created: string
  /** Pictures in the measurement, scenes found, pictures read. */
  pictures: number
  scenes: number
  read: number
  lines: OcrLine[]
  texts: OcrText[]
}

export function ocrResult(engine: string, n: { pictures: number; scenes: number; read: number }, lines: OcrLine[]): OcrResult {
  lines.sort((a, b) => a.seq - b.seq)
  return { engine, lang: 'latin', created: new Date().toISOString(), ...n, lines, texts: mergeTexts(lines) }
}

/** Pictures looked at for scenes, at most. */
export const SAMPLE = 800
/** Long side of the small picture that is looked at. */
export const SCAN_LONG = 160
/** Fingerprints further apart than this (of 256 bits): another scene. */
const SCENE_BITS = 28
/** A scene is cut after this long anyway (slow pans, a sign coming closer). */
const SCENE_MS = 5000
/** Pictures read at most. */
const MAX_READ = 400
/** Two pictures of a scene at least this far apart (ms). */
const APART_MS = 400

type Pic = { seq: number; time_ms: number; width: number; height: number }
export interface Seen<P extends Pic> {
  p: P
  hash: Uint32Array
  sharp: number
}

/** Fingerprint and sharpness of a picture, from a small copy of it. */
export function seen<P extends Pic>(p: P, { data, width: w, height: h, channels: ch }: Pixels): Seen<P> {
  const g = new Float32Array(w * h)
  for (let i = 0; i < g.length; i++) g[i] = 0.299 * data[ch * i] + 0.587 * data[ch * i + 1] + 0.114 * data[ch * i + 2]
  return { p, hash: dhash(g, w, h), sharp: sharpness(g, w, h) }
}

/** Neighbouring pictures that show the same. */
export function scenesOf<P extends Pic>(pics: Seen<P>[]): Seen<P>[][] {
  const out: Seen<P>[][] = []
  for (const s of pics) {
    const last = out[out.length - 1]
    if (last && hamming(last[0].hash, s.hash) <= SCENE_BITS && s.p.time_ms - last[0].p.time_ms < SCENE_MS) last.push(s)
    else out.push([s])
  }
  return out
}

/** Per scene the sharpest picture (full size if nearly as sharp) and a second one, in time order. */
export function choose<P extends Pic>(scenes: Seen<P>[][], max = MAX_READ): P[] {
  const size = (p: Pic) => p.width * p.height
  const full = scenes.reduce((m, sc) => sc.reduce((n, x) => Math.max(n, size(x.p)), m), 0)
  const sharpest = (m: Seen<P>[]) => m.reduce((a, b) => (b.sharp > a.sharp ? b : a))
  const pick = (m: Seen<P>[]) => {
    const top = sharpest(m), big = m.filter((x) => size(x.p) >= full)
    const f = big.length ? sharpest(big) : null
    return f && f.sharp >= top.sharp * 0.7 ? f : top
  }
  const first: P[] = [], second: P[] = []
  for (const sc of scenes) {
    const one = pick(sc)
    first.push(one.p)
    const rest = sc.filter((m) => Math.abs(m.p.time_ms - one.p.time_ms) >= APART_MS)
    if (rest.length) second.push(pick(rest).p)
  }
  /** At most n of them, evenly over the measurement. */
  const spread = (a: P[], n: number) => (a.length <= n ? a : Array.from({ length: Math.max(0, n) }, (_, i) => a[Math.floor((i * a.length) / n)]))
  const one = spread(first, max)
  return [...one, ...spread(second, max - one.length)].sort((a, b) => a.seq - b.seq)
}
