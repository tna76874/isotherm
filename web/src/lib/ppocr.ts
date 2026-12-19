// Around the two networks of PP-OCR (ppocr.worker.ts): text areas out of the
// detector's probability map, and text out of the recogniser's output. Used by
// the browser (ppocr.worker.ts) and by batch/ (Node).

import { LATIN } from './ppocr-latin.ts'

/** A turned rectangle: centre, size along and across the text, direction (radians). */
export interface TextBox {
  cx: number
  cy: number
  w: number
  h: number
  angle: number
  score: number
}

/** Detector input size: multiples of 32, long side within 960…max (small print needs pixels). */
export function detSize(w: number, h: number, max = 1600): [number, number] {
  const long = Math.max(w, h)
  const k = Math.min(max, Math.max(960, long)) / long
  const r = (v: number) => Math.max(32, Math.round((v * k) / 32) * 32)
  return [r(w), r(h)]
}

type Pt = [number, number]

function hull(p: Pt[]): Pt[] {
  p.sort((a, b) => a[0] - b[0] || a[1] - b[1])
  const half = (pts: Pt[]) => {
    const o: Pt[] = []
    for (const q of pts) {
      while (o.length > 1) {
        const a = o[o.length - 2], b = o[o.length - 1]
        if ((b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]) > 0) break
        o.pop()
      }
      o.push(q)
    }
    o.pop()
    return o
  }
  return p.length < 3 ? p : [...half(p), ...half([...p].reverse())]
}

/** Smallest turned rectangle around the points; w is the longer side. */
function minRect(points: Pt[]): Omit<TextBox, 'score'> {
  const h = hull(points)
  let best: Omit<TextBox, 'score'> | null = null
  for (let i = 0; i < h.length; i++) {
    const a = h[i], b = h[(i + 1) % h.length]
    const t = Math.atan2(b[1] - a[1], b[0] - a[0])
    const c = Math.cos(t), s = Math.sin(t)
    let u0 = Infinity, u1 = -Infinity, v0 = Infinity, v1 = -Infinity
    for (const [x, y] of h) {
      const u = c * x + s * y, v = -s * x + c * y
      u0 = Math.min(u0, u), (u1 = Math.max(u1, u)), (v0 = Math.min(v0, v)), (v1 = Math.max(v1, v))
    }
    const w = u1 - u0, hh = v1 - v0
    if (!best || w * hh < best.w * best.h) {
      const u = (u0 + u1) / 2, v = (v0 + v1) / 2
      best = { cx: c * u - s * v, cy: s * u + c * v, w, h: hh, angle: t }
    }
  }
  const r = best ?? { cx: points[0][0], cy: points[0][1], w: 1, h: 1, angle: 0 }
  if (r.h > r.w) [r.w, r.h, r.angle] = [r.h, r.w, r.angle + Math.PI / 2]
  // Direction within −90°…90°, so text reads left to right.
  while (r.angle > Math.PI / 2 + 1e-6) r.angle -= Math.PI
  while (r.angle <= -Math.PI / 2 + 1e-6) r.angle += Math.PI
  return r
}

/**
 * Text lines in the probability map (DB post-processing): connected areas above
 * 0.3, kept when their mean reaches minScore, grown by the margin the network
 * was trained to leave off. Coordinates in pixels of the map.
 */
export function textBoxes(prob: Float32Array, w: number, h: number, minScore = 0.55): TextBox[] {
  const seen = new Uint8Array(w * h)
  const out: TextBox[] = []
  const stack: number[] = []
  for (let start = 0; start < prob.length; start++) {
    if (seen[start] || prob[start] <= 0.3) continue
    seen[start] = 1
    stack.push(start)
    let sum = 0, n = 0
    // Leftmost and rightmost pixel per row are enough for the hull.
    const rows = new Map<number, [number, number]>()
    while (stack.length) {
      const i = stack.pop()!
      const x = i % w, y = (i - x) / w
      sum += prob[i]
      n++
      const r = rows.get(y)
      if (!r) rows.set(y, [x, x])
      else if (x < r[0]) r[0] = x
      else if (x > r[1]) r[1] = x
      for (let dy = -1; dy <= 1; dy++)
        for (let dx = -1; dx <= 1; dx++) {
          const X = x + dx, Y = y + dy, j = Y * w + X
          if (X < 0 || Y < 0 || X >= w || Y >= h || seen[j] || prob[j] <= 0.3) continue
          seen[j] = 1
          stack.push(j)
        }
    }
    if (n < 12 || sum / n < minScore) continue
    const pts: Pt[] = []
    for (const [y, [a, b]] of rows) pts.push([a, y], [b + 1, y], [a, y + 1], [b + 1, y + 1])
    const r = minRect(pts)
    if (r.h < 3) continue
    const grow = (r.w * r.h * 1.5) / (2 * (r.w + r.h))
    out.push({ ...r, w: r.w + 2 * grow, h: r.h + 2 * grow, score: sum / n })
  }
  // Reading order: top to bottom, within a line left to right.
  return out.sort((a, b) => (Math.abs(a.cy - b.cy) < Math.min(a.h, b.h) / 2 ? a.cx - b.cx : a.cy - b.cy))
}

/** Most likely text of a recogniser output (T steps × C characters, CTC), and how sure (0..1). */
export function ctcText(p: Float32Array, steps: number, chars: number, dict: string[]): { text: string; conf: number } {
  let text = '', sum = 0, n = 0, prev = 0
  for (let t = 0; t < steps; t++) {
    let k = 0, best = -Infinity
    for (let c = 0; c < chars; c++) {
      const v = p[t * chars + c]
      if (v > best) (best = v), (k = c)
    }
    if (k !== 0 && k !== prev) {
      text += k <= dict.length ? dict[k - 1] : ' '
      sum += best
      n++
    }
    prev = k
  }
  return { text: text.replace(/\s+/g, ' ').trim(), conf: n ? sum / n : 0 }
}

/** Where the models come from. Fixed revisions: the same model, whatever happens there. */
export const DET_URL =
  'https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx'
export const REC_URL =
  'https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.onnx'
export const OCR_BYTES = 4826518 + 8042023
export const OCR_ENGINE = 'PP-OCRv5 (PaddleOCR)'

/** Picture: RGB or RGBA bytes, row by row. */
export interface Pixels {
  data: Uint8Array | Uint8ClampedArray
  width: number
  height: number
  channels: 3 | 4
}
/** The two networks; input planes blue, green, red. */
export interface Nets {
  det: (input: Float32Array, dims: number[]) => Promise<Float32Array>
  rec: (input: Float32Array, dims: number[]) => Promise<{ data: Float32Array; steps: number; chars: number }>
}
export interface ReadLine {
  text: string
  /** 0..1 */
  conf: number
  /** Around the text, 0..1 of the picture. */
  box: [number, number, number, number]
}

const LINE_H = 48

/** One line of text cut out of the picture, straightened, as network input (−1..1). */
function cutLine(img: Pixels, b: TextBox, turn: number): { input: Float32Array; width: number } {
  const w = Math.max(16, Math.min(3200, Math.round((b.w / b.h) * LINE_H)))
  const width = Math.max(320, Math.ceil(w / 32) * 32)
  const input = new Float32Array(3 * width * LINE_H)
  const c = Math.cos(b.angle + turn), s = Math.sin(b.angle + turn)
  // Large letters are reduced: several samples per pixel, else edges get ragged.
  const n = Math.max(1, Math.min(6, Math.ceil(b.h / LINE_H)))
  const { data, channels: ch, width: iw, height: ih } = img
  for (let y = 0; y < LINE_H; y++)
    for (let x = 0; x < w; x++) {
      let r = 0, g = 0, bl = 0
      for (let j = 0; j < n; j++)
        for (let i = 0; i < n; i++) {
          const u = ((x + (i + 0.5) / n) / w - 0.5) * b.w, v = ((y + (j + 0.5) / n) / LINE_H - 0.5) * b.h
          const px = Math.min(iw - 1, Math.max(0, b.cx + c * u - s * v - 0.5)), py = Math.min(ih - 1, Math.max(0, b.cy + s * u + c * v - 0.5))
          const x0 = Math.floor(px), y0 = Math.floor(py), fx = px - x0, fy = py - y0
          const a = (y0 * iw + x0) * ch, right = x0 + 1 < iw ? ch : 0, down = y0 + 1 < ih ? iw * ch : 0
          const wa = (1 - fx) * (1 - fy), wb = fx * (1 - fy), wc = (1 - fx) * fy, wd = fx * fy
          r += data[a] * wa + data[a + right] * wb + data[a + down] * wc + data[a + right + down] * wd
          g += data[a + 1] * wa + data[a + right + 1] * wb + data[a + down + 1] * wc + data[a + right + down + 1] * wd
          bl += data[a + 2] * wa + data[a + right + 2] * wb + data[a + down + 2] * wc + data[a + right + down + 2] * wd
        }
      const k = 1 / (127.5 * n * n), at = y * width + x
      input[at] = bl * k - 1
      input[at + LINE_H * width] = g * k - 1
      input[at + 2 * LINE_H * width] = r * k - 1
    }
  return { input, width }
}

const MEAN = [0.485, 0.456, 0.406], STD = [0.229, 0.224, 0.225]

/** Reads a picture; `small` is the same picture in detSize(). */
export async function readPicture(nets: Nets, img: Pixels, small: Pixels): Promise<ReadLine[]> {
  const { width: w, height: h, channels: ch, data } = small
  const input = new Float32Array(3 * w * h)
  for (let c = 0; c < 3; c++) for (let i = 0; i < w * h; i++) input[c * w * h + i] = (data[i * ch + 2 - c] / 255 - MEAN[c]) / STD[c]
  const map = await nets.det(input, [1, 3, h, w])
  const kx = img.width / w, ky = img.height / h
  const read = async (b: TextBox, turn: number) => {
    const l = cutLine(img, b, turn)
    const o = await nets.rec(l.input, [1, 3, LINE_H, l.width])
    return ctcText(o.data, o.steps, o.chars, LATIN)
  }
  const lines: ReadLine[] = []
  for (const m of textBoxes(map, w, h)) {
    const b = { ...m, cx: m.cx * kx, cy: m.cy * ky, w: m.w * kx, h: m.h * ky }
    let best = await read(b, 0)
    // Upside down, or running downwards instead of upwards: the surer one counts.
    if (best.conf < 0.85 || Math.abs(b.angle) > 1) {
      const other = await read(b, Math.PI)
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
