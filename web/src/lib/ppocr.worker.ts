// Reads text in photos with PP-OCRv5 (PaddleOCR, Apache-2.0) on ONNX Runtime:
// one network finds lines of text, also slanted ones, a second reads each line
// (Latin letters with umlauts, digits, signs). The models (13 MB) are fetched
// once from Hugging Face and kept in the browser; pictures stay on the device.

import * as ort from 'onnxruntime-web/webgpu'
import { LATIN } from './ppocr-latin'
import { ctcText, detSize, textBoxes, type TextBox } from './ppocr'

export interface ReadLine {
  text: string
  /** 0..1 */
  conf: number
  /** Around the text, 0..1 of the picture. */
  box: [number, number, number, number]
}
export type PpocrReq = { id: number; image: ImageBitmap | null }
export type PpocrMsg =
  | { id: number; lines: ReadLine[] }
  | { id: number; error: string }
  | { id: number; loaded: number; total: number }

const HF = 'https://huggingface.co/PaddlePaddle'
// Fixed revisions: the same model, whatever happens there.
const DET = `${HF}/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx`
const REC = `${HF}/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.onnx`
const TOTAL = 4826518 + 8042023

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

let nets: Promise<{ det: ort.InferenceSession; rec: ort.InferenceSession }> | null = null
function load(id: number) {
  nets ??= (async () => {
    let loaded = 0
    const add = (n: number) => post({ id, loaded: (loaded += n), total: TOTAL })
    const [d, r] = await Promise.all([model(DET, add), model(REC, add)])
    // CPU: every line has another width, for which a GPU would first have to prepare anew.
    const opt: ort.InferenceSession.SessionOptions = { executionProviders: ['wasm'], graphOptimizationLevel: 'all', logSeverityLevel: 3 }
    return { det: await ort.InferenceSession.create(d, opt), rec: await ort.InferenceSession.create(r, opt) }
  })()
  nets.catch(() => (nets = null))
  return nets
}

/** Canvas pixels as network input (planes blue, green, red), right side padded with 0. */
function tensor(px: Uint8ClampedArray, w: number, h: number, mean: number[], std: number[], W = w) {
  const out = new Float32Array(3 * W * h)
  for (let c = 0; c < 3; c++)
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) out[(c * h + y) * W + x] = (px[(y * w + x) * 4 + 2 - c] / 255 - mean[c]) / std[c]
  return new ort.Tensor('float32', out, [1, 3, h, W])
}

const HALF = [0.5, 0.5, 0.5]

/** Reads one line; turn: the crop is turned by this much more (text upside down). */
async function readLine(rec: ort.InferenceSession, img: ImageBitmap, b: TextBox, turn: number) {
  const H = 48
  const w = Math.max(16, Math.min(3200, Math.round((b.w / b.h) * H)))
  const c = new OffscreenCanvas(w, H)
  const ctx = c.getContext('2d', { willReadFrequently: true })!
  ctx.imageSmoothingQuality = 'high'
  ctx.translate(w / 2, H / 2)
  ctx.scale(w / b.w, H / b.h)
  ctx.rotate(-(b.angle + turn))
  ctx.translate(-b.cx, -b.cy)
  ctx.drawImage(img, 0, 0)
  const W = Math.max(320, Math.ceil(w / 32) * 32)
  const input = tensor(ctx.getImageData(0, 0, w, H).data, w, H, HALF, HALF, W)
  const out = (await rec.run({ [rec.inputNames[0]]: input }))[rec.outputNames[0]]
  return ctcText(out.data as Float32Array, out.dims[1], out.dims[2], LATIN)
}

async function read(id: number, img: ImageBitmap): Promise<ReadLine[]> {
  const { det, rec } = await load(id)
  const [w, h] = detSize(img.width, img.height)
  const c = new OffscreenCanvas(w, h)
  const ctx = c.getContext('2d', { willReadFrequently: true })!
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(img, 0, 0, w, h)
  const input = tensor(ctx.getImageData(0, 0, w, h).data, w, h, [0.485, 0.456, 0.406], [0.229, 0.224, 0.225])
  const map = (await det.run({ [det.inputNames[0]]: input }))[det.outputNames[0]]
  const kx = img.width / w, ky = img.height / h
  const lines: ReadLine[] = []
  for (const m of textBoxes(map.data as Float32Array, w, h)) {
    const b = { ...m, cx: m.cx * kx, cy: m.cy * ky, w: m.w * kx, h: m.h * ky }
    let best = await readLine(rec, img, b, 0)
    // Upside down, or running downwards instead of upwards: the surer one counts.
    if (best.conf < 0.85 || Math.abs(b.angle) > 1) {
      const other = await readLine(rec, img, b, Math.PI)
      if (other.conf > best.conf) best = other
    }
    if (!best.text) continue
    const ex = (Math.abs(Math.cos(b.angle)) * b.w + Math.abs(Math.sin(b.angle)) * b.h) / 2
    const ey = (Math.abs(Math.sin(b.angle)) * b.w + Math.abs(Math.cos(b.angle)) * b.h) / 2
    const r = (v: number) => Math.round(Math.min(1, Math.max(0, v)) * 1e4) / 1e4
    lines.push({ ...best, box: [r((b.cx - ex) / img.width), r((b.cy - ey) / img.height), r((b.cx + ex) / img.width), r((b.cy + ey) / img.height)] })
  }
  return lines
}

self.onmessage = async (e: MessageEvent<PpocrReq>) => {
  const { id, image } = e.data
  try {
    // Without a picture: only load the models.
    if (!image) await load(id)
    post({ id, lines: image ? await read(id, image) : [] })
  } catch (err) {
    post({ id, error: (err as Error).message })
  } finally {
    image?.close()
  }
}
