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
//     text, conf, box: [x0, y0, x1, y1] (0..1 of the picture), source? }],
//     texts: [{ text, conf, seqs, first_ms }] }

import { store } from './api'
import type { CameraPic, PicStream } from './camrec.svelte'
import { OCR_ENGINE } from './ppocr'
import type { PpocrMsg, ReadLine } from './ppocr.worker'
import { SAMPLE, SCAN_LONG, choose, ocrResult, plausible, scenesOf, seen, type OcrLine, type OcrResult, type OcrText, type Seen } from './ocrscan'
export type { OcrLine, OcrResult, OcrText }

export const ocr = $state({ busy: false, status: '', progress: null as number | null, error: '', cancel: false })

export async function loadOcr(id: string): Promise<OcrResult | null> {
  const t = await store.mediaText(id, 'ocr.json').catch(() => null)
  try {
    return t ? (JSON.parse(t) as OcrResult) : null
  } catch {
    return null
  }
}

/** Pixels of a picture with its long side at `long`. */
async function smallOf(id: string, p: CameraPic, long: number, stream: PicStream) {
  const blob = new Blob([await store.mediaSlice(id, `${stream}.mjpg`, p.off, p.len)], { type: 'image/jpeg' })
  const s = Math.min(1, long / Math.max(p.width, p.height))
  const w = Math.max(9, Math.round(p.width * s)), h = Math.max(8, Math.round(p.height * s))
  const bmp = await createImageBitmap(blob, { resizeWidth: w, resizeHeight: h, resizeQuality: 'medium' })
  const c = new OffscreenCanvas(w, h)
  const ctx = c.getContext('2d', { willReadFrequently: true })!
  ctx.drawImage(bmp, 0, 0)
  bmp.close()
  return { data: ctx.getImageData(0, 0, w, h).data, width: w, height: h, channels: 4 as const }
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

/**
 * Reads the text in the camera pictures (`index`, camera.mjpg) and, with a
 * FLIR ONE, in the phone camera's pictures besides (`phone`, phone.mjpg;
 * those lines have `source: "phone"`).
 */
export async function ocrSession(id: string, index: Map<number, CameraPic> | null, phone: Map<number, CameraPic> | null = null): Promise<OcrResult | null> {
  if (ocr.busy) return null
  ocr.busy = true
  ocr.cancel = false
  ocr.error = ''
  ocr.progress = 0
  const readers: ReturnType<typeof reader>[] = []
  try {
    const streams = ([['camera', index], ['phone', phone]] as const).filter((s): s is readonly [PicStream, Map<number, CameraPic>] => !!s[1]?.size)
    const lines: OcrLine[] = []
    const n = { pictures: 0, scenes: 0, read: 0 }
    for (const [k, [stream, idx]] of streams.entries()) {
      const name = stream === 'phone' ? 'Handyfotos: ' : ''
      // Each stream gets its share of the progress bar.
      const part = (x: number) => (k + x) / streams.length
      // Own pictures only (a frame that refers to a neighbour's shows the same).
      const pics = [...idx.values()].filter((p) => !p.dt_ms).sort((a, b) => a.seq - b.seq)
      const step = Math.max(1, Math.ceil(pics.length / SAMPLE))
      const all: Seen<CameraPic>[] = []
      for (let i = 0; i < pics.length; i += step) {
        if (ocr.cancel) return null
        all.push(seen(pics[i], await smallOf(id, pics[i], SCAN_LONG, stream)))
        if (i % (step * 20) === 0) {
          ocr.status = `${name}Bilder sichten: ${Math.min(i + step, pics.length)} von ${pics.length} …`
          ocr.progress = part((0.3 * i) / pics.length)
          await tick()
        }
      }
      const scenes = scenesOf(all)
      const toRead = choose(scenes)
      n.pictures += pics.length
      n.scenes += scenes.length
      n.read += toRead.length
      if (!toRead.length) continue
      if (!readers.length) {
        ocr.status = 'Texterkennung wird geladen (einmalig ≈ 13 MB) …'
        const load = (x: number) => (ocr.status = `Texterkennung wird geladen (einmalig ≈ 13 MB): ${Math.round(x * 100)} % …`)
        // The first one fetches the models, the second finds them in the browser's storage.
        readers.push(reader(load))
        await readers[0].ask(null)
        if (toRead.length > 3 && (navigator.hardwareConcurrency ?? 1) >= 6) readers.push(reader(() => {}))
      }
      let next = 0, done = 0
      const work = async (rd: ReturnType<typeof reader>) => {
        while (next < toRead.length && !ocr.cancel) {
          const p = toRead[next++]
          const blob = new Blob([await store.mediaSlice(id, `${stream}.mjpg`, p.off, p.len)], { type: 'image/jpeg' })
          for (const l of await rd.ask(await createImageBitmap(blob))) {
            const conf = Math.round(l.conf * 100)
            if (plausible(l.text, conf)) lines.push({ seq: p.seq, time_ms: p.time_ms, text: l.text, conf, box: l.box, ...(stream === 'phone' ? { source: stream } : {}) })
          }
          done++
          ocr.status = `${name}Text lesen: Bild ${done} von ${toRead.length} …`
          ocr.progress = part(0.3 + (0.7 * done) / toRead.length)
        }
      }
      ocr.status = `${name}Text lesen: ${toRead.length} Bilder …`
      await Promise.all(readers.map(work))
      if (ocr.cancel) return null
    }
    lines.sort((a, b) => a.seq - b.seq)
    const result = ocrResult(OCR_ENGINE, n, lines)
    await store.putFile(id, 'ocr.json', JSON.stringify(result, null, 2))
    ocr.status = `Fertig: ${result.texts.length} Texte auf ${new Set(lines.map((l) => `${l.source ?? ''}${l.seq}`)).size} Bildern (${n.pictures} Bilder, ${n.scenes} Szenen, ${n.read} gelesen).`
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

