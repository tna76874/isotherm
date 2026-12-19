// Overlaying camera and thermal image afterwards: both are stored separately
// (camera.mjpg + camera.jsonl with the transform sensor uv → camera uv), so
// the transform can be corrected by hand or found again automatically, and
// saved for all pictures or from one frame on.
//
// A correction D works in camera uv on top of the stored transform:
// new = D ∘ S. One correction for many pictures keeps the small differences
// the live tracking found between them (distance, parallax).

import { compose, invert, uvAffine, viewSize, type Affine, type Orient } from './orient.ts'
import { uvMatrix, type Align } from './align.ts'
import type { CameraPic } from './camrec.svelte.ts'
import type { Frame } from './protocol.ts'

export const IDENTITY: Affine = { M: [1, 0, 0, 1], m: [0, 0] }
export const isIdentity = (d: Affine) =>
  Math.abs(d.M[0] - 1) + Math.abs(d.M[1]) + Math.abs(d.M[2]) + Math.abs(d.M[3] - 1) + Math.abs(d.m[0]) + Math.abs(d.m[1]) < 1e-9

const T = (p: CameraPic): Affine => ({ M: p.a, m: p.b })

/** The picture with correction D applied. */
export function corrected(p: CameraPic, d: Affine): CameraPic {
  if (isIdentity(d)) return p
  const n = compose(d, T(p))
  return { ...p, a: n.M, b: n.m }
}

/**
 * One step by hand, as seen on screen: move the camera picture by x/y (fraction
 * of the picture), make it bigger (k > 1), turn it clockwise (rot, degrees),
 * around the point under the middle of the thermal image. Returns the new D.
 */
export function nudge(d: Affine, p: CameraPic, step: { x?: number; y?: number; k?: number; rot?: number }): Affine {
  const s = compose(d, T(p))
  // Camera point under the centre of the thermal image.
  const c = [s.M[0] * 0.5 + s.M[2] * 0.5 + s.m[0], s.M[1] * 0.5 + s.M[3] * 0.5 + s.m[1]]
  // The thermal image samples the picture at D(u): moving the picture right
  // means sampling further left, bigger means sampling a smaller area, and
  // turning it clockwise means sampling turned the other way. In pixels, so
  // turning keeps angles on a picture that is not square.
  const f = 1 / (step.k ?? 1)
  const r = (-(step.rot ?? 0) * Math.PI) / 180
  const W = p.width, H = p.height
  const cs = Math.cos(r) * f, sn = Math.sin(r) * f
  // P⁻¹·f·R·P, column-major, with R = [cos −sin; sin cos] in image coordinates.
  const M = [cs, (sn * W) / H, (-sn * H) / W, cs]
  const m = [c[0] - (M[0] * c[0] + M[2] * c[1]) - (step.x ?? 0), c[1] - (M[1] * c[0] + M[3] * c[1]) - (step.y ?? 0)]
  return compose({ M, m }, d)
}

/** Grey picture with its long side at `long` pixels (the alignment works on these). */
function gray(img: ImageBitmap, long = 320) {
  const s = long / Math.max(img.width, img.height)
  const gw = Math.round(img.width * s), gh = Math.round(img.height * s)
  const c = new OffscreenCanvas(gw, gh)
  const ctx = c.getContext('2d', { willReadFrequently: true })!
  ctx.drawImage(img, 0, 0, gw, gh)
  const px = ctx.getImageData(0, 0, gw, gh).data
  const g = new Float32Array(gw * gh)
  for (let i = 0; i < g.length; i++) g[i] = 0.299 * px[4 * i] + 0.587 * px[4 * i + 1] + 0.114 * px[4 * i + 2]
  return { gray: g, gw, gh }
}

/** Align (thermal view px → grey px) of a stored transform, as start of a search. */
function alignOf(s: Affine, o: Orient, gw: number, gh: number, tw: number, th: number): Align {
  const v = compose(s, invert(uvAffine(o))) // view uv → camera uv
  const c = (v.M[0] * gw) / tw, sn = (v.M[1] * gh) / tw
  return {
    k: Math.hypot(c, sn),
    rot: Math.atan2(sn, c),
    cx: v.m[0] * gw + c * (tw / 2) - sn * (th / 2),
    cy: v.m[1] * gh + sn * (tw / 2) + c * (th / 2),
  }
}

export interface AutoResult {
  /** New correction for the stored transforms. */
  d: Affine
  score: number
  good: boolean
}

/**
 * Finds the overlay for this frame and picture again: a search over the whole
 * range and a finer one around the current overlay; the better one wins.
 * o: orientation the frame is shown in (camera picture upright).
 */
export async function autoAlign(img: ImageBitmap, frame: Frame, p: CameraPic, d: Affine, o: Orient): Promise<AutoResult> {
  // Loaded here: it brings the live camera state along, not needed for the rest.
  const { runAlign, GOOD_SCORE } = await import('./camera.svelte.ts')
  const g = gray(img)
  const [tw, th] = viewSize(frame.width, frame.height, o)
  const cur = compose(d, T(p))
  const job = { ...g, raw: frame.raw.slice(), w: frame.width, h: frame.height, o: { ...o } }
  const start = alignOf(cur, o, g.gw, g.gh, tw, th)
  const near = await runAlign({ ...job, kind: 'track', start })
  const wide = await runAlign({ ...job, kind: 'full', turns: [0], learned: start.k / (Math.max(g.gw, g.gh) / Math.max(tw, th)) })
  const best = wide.found.score > near.found.score + 0.02 ? wide.found : near.found
  const { A, b } = uvMatrix(best.align, g.gw, g.gh, tw, th)
  const s = compose({ M: A, m: b }, uvAffine(o)) // sensor uv → camera uv
  // D' with D'∘S = new.
  return { d: compose(s, invert(T(p))), score: best.score, good: best.score >= GOOD_SCORE }
}

/** camera.jsonl with correction d applied to the pictures from seq `from` to `to`. */
export function rewrite(index: Map<number, CameraPic>, d: Affine, from = -Infinity, to = Infinity): string {
  const r6 = (x: number) => Math.round(x * 1e6) / 1e6
  const lines: string[] = []
  for (const p of [...index.values()].sort((a, b) => a.seq - b.seq)) {
    const n = p.seq >= from && p.seq <= to ? corrected(p, d) : p
    lines.push(JSON.stringify({ ...n, a: n.a.map(r6), b: n.b.map(r6) }))
  }
  return lines.join('\n') + '\n'
}
