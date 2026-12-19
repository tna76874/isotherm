// Around the two networks of PP-OCR (ppocr.worker.ts): text areas out of the
// detector's probability map, and text out of the recogniser's output.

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
