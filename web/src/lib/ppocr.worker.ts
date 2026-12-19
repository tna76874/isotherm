// Reads text in photos with PP-OCRv5 (PaddleOCR, Apache-2.0) on ONNX Runtime:
// one network finds lines of text, also slanted ones, a second reads each line
// (Latin letters with umlauts, digits, signs); see ppocr.ts. The models (13 MB)
// are fetched once from Hugging Face and kept in the browser; pictures stay on
// the device.

import * as ort from 'onnxruntime-web/webgpu'
import { DET_URL, OCR_BYTES, REC_URL, detSize, readPicture, type Nets, type Pixels, type ReadLine } from './ppocr'

export type { ReadLine }
export type PpocrReq = { id: number; image: ImageBitmap | null }
export type PpocrMsg =
  | { id: number; lines: ReadLine[] }
  | { id: number; error: string }
  | { id: number; loaded: number; total: number }

const post = (m: PpocrMsg) => (self as unknown as Worker).postMessage(m)

async function model(url: string, onbytes: (n: number) => void): Promise<Uint8Array> {
  // Not there in some private windows: then it is fetched every time.
  const cache = await caches.open('isotherm-ocr').catch(() => null)
  const hit = await cache?.match(url)
  if (hit) return new Uint8Array(await hit.arrayBuffer())
  const r = await fetch(url)
  if (!r.ok || !r.body) throw new Error(`Modell nicht geladen (HTTP ${r.status})`)
  const parts: Uint8Array[] = []
  const reader = r.body.getReader()
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    parts.push(value)
    onbytes(value.length)
  }
  const blob = new Blob(parts as BlobPart[])
  await cache?.put(url, new Response(blob)).catch(() => {})
  return new Uint8Array(await blob.arrayBuffer())
}

let nets: Promise<Nets> | null = null
function load(id: number) {
  nets ??= (async () => {
    let loaded = 0
    const add = (n: number) => post({ id, loaded: (loaded += n), total: OCR_BYTES })
    const [d, r] = await Promise.all([model(DET_URL, add), model(REC_URL, add)])
    // CPU: every line has another width, for which a GPU would first have to prepare anew.
    const opt: ort.InferenceSession.SessionOptions = { executionProviders: ['wasm'], graphOptimizationLevel: 'all', logSeverityLevel: 3 }
    const det = await ort.InferenceSession.create(d, opt), rec = await ort.InferenceSession.create(r, opt)
    const run = async (s: ort.InferenceSession, input: Float32Array, dims: number[]) =>
      (await s.run({ [s.inputNames[0]]: new ort.Tensor('float32', input, dims) }))[s.outputNames[0]]
    return {
      det: async (i, dims) => (await run(det, i, dims)).data as Float32Array,
      rec: async (i, dims) => {
        const o = await run(rec, i, dims)
        return { data: o.data as Float32Array, steps: o.dims[1], chars: o.dims[2] }
      },
    } satisfies Nets
  })()
  nets.catch(() => (nets = null))
  return nets
}

function pixels(img: ImageBitmap, width: number, height: number): Pixels {
  const ctx = new OffscreenCanvas(width, height).getContext('2d', { willReadFrequently: true })!
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(img, 0, 0, width, height)
  return { data: ctx.getImageData(0, 0, width, height).data, width, height, channels: 4 }
}

self.onmessage = async (e: MessageEvent<PpocrReq>) => {
  const { id, image } = e.data
  try {
    // Without a picture: only load the models.
    const n = await load(id)
    post({ id, lines: image ? await readPicture(n, pixels(image, image.width, image.height), pixels(image, ...detSize(image.width, image.height))) : [] })
  } catch (err) {
    post({ id, error: (err as Error).message })
  } finally {
    image?.close()
  }
}
