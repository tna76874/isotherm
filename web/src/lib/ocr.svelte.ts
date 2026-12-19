// Finding and reading text in the camera pictures of a measurement (signs,
// type plates, labels, notes), into ocr.json.
//
// Reading every picture would take hours, and most show the same scene or no
// text. So:
//  1. every picture (long measurements: a sample of at most SAMPLE) small:
//     a fingerprint (difference hash) and how sharp it is;
//  2. pictures with nearly the same fingerprint form a scene (at most 5 s);
//  2. pictures with nearly the same fingerprint form a scene (at most 5 s);
//     per scene the two sharpest count (full size preferred): what one shows
//     blurred or with a reflection, the other often shows well;
//  3. those go through PP-OCRv5 (ppocr.worker.ts), which finds text in photos
//     also when it is slanted, small or dark; uncertain lines are dropped and
//     the same text on many pictures is kept once, as read best.
//
// ocr.json:
//   { engine, lang, created, pictures, scenes, read, lines: [{ seq, time_ms,
//     text, conf, box: [x0, y0, x1, y1] (0..1 of the picture) }],
//     texts: [{ text, conf, seqs, first_ms }] }

import { store } from './api'
import type { CameraPic } from './camrec.svelte'
import type { PpocrMsg, ReadLine } from './ppocr.worker'
import { dhash, hamming, mergeTexts, plausible, sharpness, type OcrLine, type OcrText } from './ocrscan'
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
const MAX_READ = 400
/** Two pictures of a scene at least this far apart (ms). */
const APART_MS = 400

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

/** One reader with its own copy of the networks. */
function reader(onload: (part: number) => void) {
  const w = new Worker(new URL('./ppocr.worker.ts', import.meta.url), { type: 'module' })
  let n = 0
  let fail: ((e: Error) => void) | null = null
  const ask = (image: ImageBitmap | null) =>
    new Promise<ReadLine[]>((ok, no) => {
      const id = ++n
      fail = no
      w.onerror = (e) => no(new Error(e.message || 'Texterkennung nicht gestartet'))
      w.onmessage = (e: MessageEvent<PpocrMsg>) => {
        const m = e.data
        if (m.id !== id) return
        if ('lines' in m) ok(m.lines)
        else if ('error' in m) no(new Error(m.error))
        else onload(m.loaded / m.total)
      }
      w.postMessage({ id, image }, image ? [image] : [])
    })
  return {
    ask,
    close: () => {
      w.terminate()
      fail?.(new Error('abgebrochen'))
    },
  }
}

const tick = () => new Promise((r) => setTimeout(r, 0))

export async function ocrSession(id: string, index: Map<number, CameraPic>): Promise<OcrResult | null> {
  if (ocr.busy) return null
  ocr.busy = true
  ocr.cancel = false
  ocr.error = ''
  ocr.progress = 0
  const readers: ReturnType<typeof reader>[] = []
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
    // Per scene the sharpest picture (full size if nearly as sharp), then a second one.
    const pick = (m: Seen[]) => {
      const top = m.reduce((a, b) => (b.sharp > a.sharp ? b : a))
      const fullOnes = m.filter((x) => x.p.width * x.p.height >= full)
      const f = fullOnes.length ? fullOnes.reduce((a, b) => (b.sharp > a.sharp ? b : a)) : null
      return f && f.sharp >= top.sharp * 0.7 ? f : top
    }
    const first: CameraPic[] = [], second: CameraPic[] = []
    for (const sc of scenes) {
      const one = pick(sc.members)
      first.push(one.p)
      const rest = sc.members.filter((m) => Math.abs(m.p.time_ms - one.p.time_ms) >= APART_MS)
      if (rest.length) second.push(pick(rest).p)
    }
    /** At most n of them, evenly over the measurement. */
    const spread = (a: CameraPic[], n: number) => (a.length <= n ? a : Array.from({ length: Math.max(0, n) }, (_, i) => a[Math.floor((i * a.length) / n)]))
    const one = spread(first, MAX_READ)
    const toRead = [...one, ...spread(second, MAX_READ - one.length)].sort((a, b) => a.seq - b.seq)
    const lines: OcrLine[] = []
    if (toRead.length) {
      ocr.status = 'Texterkennung wird geladen (einmalig ≈ 13 MB) …'
      const load = (part: number) => (ocr.status = `Texterkennung wird geladen (einmalig ≈ 13 MB): ${Math.round(part * 100)} % …`)
      // The first one fetches the models, the second finds them in the browser's storage.
      readers.push(reader(load))
      await readers[0].ask(null)
      if (toRead.length > 3 && (navigator.hardwareConcurrency ?? 1) >= 6) readers.push(reader(() => {}))
      let next = 0, done = 0
      const work = async (rd: ReturnType<typeof reader>) => {
        while (next < toRead.length && !ocr.cancel) {
          const p = toRead[next++]
          const blob = new Blob([await store.mediaSlice(id, 'camera.mjpg', p.off, p.len)], { type: 'image/jpeg' })
          for (const l of await rd.ask(await createImageBitmap(blob))) {
            const conf = Math.round(l.conf * 100)
            if (plausible(l.text, conf)) lines.push({ seq: p.seq, time_ms: p.time_ms, text: l.text, conf, box: l.box })
          }
          done++
          ocr.status = `Text lesen: Bild ${done} von ${toRead.length} …`
          ocr.progress = 0.3 + (0.7 * done) / toRead.length
        }
      }
      ocr.status = `Text lesen: ${toRead.length} Bilder …`
      await Promise.all(readers.map(work))
      if (ocr.cancel) return null
      lines.sort((a, b) => a.seq - b.seq)
    }
    const result: OcrResult = {
      engine: 'PP-OCRv5 (PaddleOCR)',
      lang: 'latin',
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
    readers.forEach((x) => x.close())
    if (ocr.cancel) ocr.status = 'Abgebrochen.'
    ocr.busy = false
  }
}

