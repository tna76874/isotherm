// Finding and reading text in the camera pictures of a measurement (signs,
// type plates, labels, notes), into ocr.json.
//
// Reading every picture would take hours, and most show the same scene or no
// text. So:
//  1. every picture (long measurements: a sample of at most SAMPLE) small:
//     a fingerprint (difference hash) and how sharp it is;
//  2. pictures with nearly the same fingerprint form a scene (at most 5 s);
//     per scene only the sharpest one counts (full size preferred);
//  3. a quick check for text: rows of small high-contrast edge blocks, as
//     lines of letters make them (at two scales, for small and large
//     print); scenes without are skipped;
//  4. only those go through Tesseract (German and English); uncertain lines
//     are dropped and the same text on many pictures is kept once.
//
// ocr.json:
//   { engine, lang, created, pictures, scenes, read, lines: [{ seq, time_ms,
//     text, conf, box: [x0, y0, x1, y1] (0..1 of the picture) }],
//     texts: [{ text, conf, seqs, first_ms }] }

import { store } from './api'
import type { CameraPic } from './camrec.svelte'
import { dhash, hamming, maybeText, mergeTexts, plausible, sharpness, type OcrLine, type OcrText } from './ocrscan'
export type { OcrLine, OcrText }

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

export const ocr = $state({ busy: false, status: '', progress: null as number | null, error: '', cancel: false })

export async function loadOcr(id: string): Promise<OcrResult | null> {
  const t = await store.mediaText(id, 'ocr.json').catch(() => null)
  try {
    return t ? (JSON.parse(t) as OcrResult) : null
  } catch {
    return null
  }
}

const SAMPLE = 800
/** Fingerprints further apart than this (of 256 bits): another scene. */
const SCENE_BITS = 28
/** A scene is cut after this long anyway (slow pans, a sign coming closer). */
const SCENE_MS = 5000
/** Pictures read at most. */
const MAX_READ = 300

/** Grey pixels of a picture with its long side at `long`. */
async function grayOf(id: string, p: CameraPic, long: number) {
  const blob = new Blob([await store.mediaSlice(id, 'camera.mjpg', p.off, p.len)], { type: 'image/jpeg' })
  const s = Math.min(1, long / Math.max(p.width, p.height))
  const w = Math.max(9, Math.round(p.width * s)), h = Math.max(8, Math.round(p.height * s))
  const bmp = await createImageBitmap(blob, { resizeWidth: w, resizeHeight: h, resizeQuality: 'medium' })
  const c = new OffscreenCanvas(w, h)
  const ctx = c.getContext('2d', { willReadFrequently: true })!
  ctx.drawImage(bmp, 0, 0)
  bmp.close()
  const px = ctx.getImageData(0, 0, w, h).data
  const g = new Float32Array(w * h)
  for (let i = 0; i < g.length; i++) g[i] = 0.299 * px[4 * i] + 0.587 * px[4 * i + 1] + 0.114 * px[4 * i + 2]
  return { g, w, h }
}

const tick = () => new Promise((r) => setTimeout(r, 0))

export async function ocrSession(id: string, index: Map<number, CameraPic>): Promise<OcrResult | null> {
  if (ocr.busy) return null
  ocr.busy = true
  ocr.cancel = false
  ocr.error = ''
  ocr.progress = 0
  let worker: import('tesseract.js').Worker | null = null
  try {
    // Own pictures only (a frame that refers to a neighbour's shows the same).
    const pics = [...index.values()].filter((p) => !p.dt_ms).sort((a, b) => a.seq - b.seq)
    const full = pics.reduce((m, p) => Math.max(m, p.width * p.height), 0)
    const step = Math.max(1, Math.ceil(pics.length / SAMPLE))
    type Seen = { p: CameraPic; hash: Uint32Array; sharp: number }
    const scenes: { hash: Uint32Array; t: number; members: Seen[] }[] = []
    for (let i = 0; i < pics.length; i += step) {
      if (ocr.cancel) return null
      const p = pics[i]
      const { g, w, h } = await grayOf(id, p, 160)
      const s: Seen = { p, hash: dhash(g, w, h), sharp: sharpness(g, w, h) }
      const last = scenes[scenes.length - 1]
      if (last && hamming(last.hash, s.hash) <= SCENE_BITS && p.time_ms - last.t < SCENE_MS) last.members.push(s)
      else scenes.push({ hash: s.hash, t: p.time_ms, members: [s] })
      if (i % (step * 20) === 0) {
        ocr.status = `Bilder sichten: ${Math.min(i + step, pics.length)} von ${pics.length} …`
        ocr.progress = (0.3 * i) / pics.length
        await tick()
      }
    }
    // Per scene the sharpest picture; full size if nearly as sharp.
    const best = scenes.map((sc) => {
      const top = sc.members.reduce((a, b) => (b.sharp > a.sharp ? b : a))
      const fullOnes = sc.members.filter((m) => m.p.width * m.p.height >= full)
      const f = fullOnes.length ? fullOnes.reduce((a, b) => (b.sharp > a.sharp ? b : a)) : null
      return f && f.sharp >= top.sharp * 0.7 ? f.p : top.p
    })
    // Quick check for text.
    const candidates: CameraPic[] = []
    for (const [i, p] of best.entries()) {
      if (ocr.cancel) return null
      const { g, w, h } = await grayOf(id, p, 640)
      if (maybeText(g, w, h)) candidates.push(p)
      ocr.status = `Nach Schrift suchen: Szene ${i + 1} von ${best.length} …`
      ocr.progress = 0.3 + (0.2 * (i + 1)) / best.length
      await tick()
    }
    const toRead = candidates.slice(0, MAX_READ)
    const lines: OcrLine[] = []
    if (toRead.length) {
      ocr.status = 'Texterkennung wird geladen (einmalig ≈ 15 MB) …'
      const { createWorker } = await import('tesseract.js')
      worker = await createWorker(['deu', 'eng'], 1)
      for (const [i, p] of toRead.entries()) {
        if (ocr.cancel) return null
        ocr.status = `Text lesen: Bild ${i + 1} von ${toRead.length} …`
        ocr.progress = 0.5 + (0.5 * i) / toRead.length
        const blob = new Blob([await store.mediaSlice(id, 'camera.mjpg', p.off, p.len)], { type: 'image/jpeg' })
        const { data } = await worker.recognize(blob, {}, { blocks: true })
        for (const b of data.blocks ?? [])
          for (const para of b.paragraphs)
            for (const l of para.lines) {
              const text = l.text.replace(/\s+/g, ' ').trim()
              if (!plausible(text, l.confidence)) continue
              const r = (v: number, d: number) => Math.round((v / d) * 1e4) / 1e4
              lines.push({
                seq: p.seq,
                time_ms: p.time_ms,
                text,
                conf: Math.round(l.confidence),
                box: [r(l.bbox.x0, p.width), r(l.bbox.y0, p.height), r(l.bbox.x1, p.width), r(l.bbox.y1, p.height)],
              })
            }
      }
    }
    const result: OcrResult = {
      engine: 'tesseract.js',
      lang: 'deu+eng',
      created: new Date().toISOString(),
      pictures: pics.length,
      scenes: scenes.length,
      read: toRead.length,
      lines,
      texts: mergeTexts(lines),
    }
    await store.putFile(id, 'ocr.json', JSON.stringify(result, null, 2))
    ocr.status = `Fertig: ${result.texts.length} Texte auf ${new Set(lines.map((l) => l.seq)).size} Bildern (${pics.length} Bilder, ${scenes.length} Szenen, ${toRead.length} gelesen).`
    ocr.progress = 1
    return result
  } catch (e) {
    ocr.error = `Texterkennung: ${(e as Error).message}`
    ocr.status = ''
    return null
  } finally {
    await worker?.terminate().catch(() => {})
    if (ocr.cancel) ocr.status = 'Abgebrochen.'
    ocr.busy = false
  }
}

