// Runs the camera alignment off the main thread (a full search takes 1–2 s).

import { cameraPyramid, refine, searchFull, thermalGrad, type Align, type Found } from './align.ts'
import type { Orient } from './orient.ts'

export interface AlignJob {
  id: number
  /** full: search everything; track: small search around [start]. */
  kind: 'full' | 'track'
  /** Camera image, grey, gw×gh: these pixels are the camera coordinates of Align. */
  gray: Float32Array
  gw: number
  gh: number
  raw: Uint16Array
  w: number
  h: number
  o: Orient
  start?: Align
  turns?: number[]
}

export interface AlignResult {
  id: number
  found: Found
  ms: number
}

self.onmessage = (e: MessageEvent<AlignJob>) => {
  const j = e.data
  const t0 = performance.now()
  const t = thermalGrad(j.raw, j.w, j.h, j.o)
  const cam = cameraPyramid(j.gray, j.gw, j.gh, 1)
  const found =
    j.kind === 'full' || !j.start
      ? searchFull(t, cam, j.gw, j.gh, j.turns)
      : refine(t, cam, j.start, j.gw, j.gh, 0.4)
  const res: AlignResult = { id: j.id, found, ms: performance.now() - t0 }
  ;(self as unknown as Worker).postMessage(res)
}
