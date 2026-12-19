// Runs the camera alignment off the main thread (a full search takes 1–2 s).

import { cameraPyramid, refine, searchFull, searchQuarters, thermalGrad, type Align, type Found } from './align.ts'
import type { Orient } from './orient.ts'

export interface AlignJob {
  id: number
  /**
   * full: search everything (in [turns]); track: small search around [start];
   * quarters: full search per quarter turn, to find the mounting.
   */
  kind: 'full' | 'track' | 'quarters'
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
  /** Scale factor learned on this phone (defaultAlign), null: unknown. */
  learned?: number | null
  /** Zoom of the camera, 1: none. */
  zoom?: number
}

export interface AlignResult {
  id: number
  found: Found
  /** kind quarters: best match per quarter turn. */
  quarters?: Found[]
  ms: number
}

self.onmessage = (e: MessageEvent<AlignJob>) => {
  const j = e.data
  const t0 = performance.now()
  const t = thermalGrad(j.raw, j.w, j.h, j.o)
  const cam = cameraPyramid(j.gray, j.gw, j.gh, 1)
  let quarters: Found[] | undefined
  let found: Found
  if (j.kind === 'quarters') {
    quarters = searchQuarters(t, cam, j.gw, j.gh, j.learned ?? null, j.zoom)
    found = quarters.reduce((a, b) => (b.score > a.score ? b : a))
  } else if (j.kind === 'full' || !j.start) {
    found = searchFull(t, cam, j.gw, j.gh, j.turns, j.learned ?? null, j.zoom)
  } else {
    found = refine(t, cam, j.start, j.gw, j.gh, 0.4)
  }
  const res: AlignResult = { id: j.id, found, quarters, ms: performance.now() - t0 }
  ;(self as unknown as Worker).postMessage(res)
}
