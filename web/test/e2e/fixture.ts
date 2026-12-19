// Test footage for the camera overlay: one scene, seen by the thermal camera
// (raw UVC dump for `isotherm --replay`) and by the phone camera (Y4M for
// Chrome's fake camera). As on a phone in portrait with the thermal camera in
// the USB-C port, the thermal sensor sees the scene turned by 90°.

import { toView } from '../../src/lib/orient.ts'

export interface Truth {
  /** Clockwise quarter turns that make the thermal image upright. */
  turn: number
  /** Camera pixels per thermal pixel, and where the thermal centre lands. */
  k: number
  cx: number
  cy: number
}

export const CAM_W = 480
export const CAM_H = 640

function rng(seed: number) {
  return () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32)
}

type Shape = { x: number; y: number; w: number; h: number; disc: boolean; vis: number; heat: number }

/** A room-like scene in camera pixels: wall, window, door, radiator, a person, objects. */
function scene(): Shape[] {
  const r = rng(11)
  const s: Shape[] = [
    { x: 40, y: 60, w: 180, h: 220, disc: false, vis: 230, heat: -4 }, // window: bright, cold
    { x: 58, y: 78, w: 144, h: 90, disc: false, vis: 200, heat: -6 },
    { x: 300, y: 120, w: 140, h: 420, disc: false, vis: 90, heat: 0.5 }, // door
    { x: 60, y: 420, w: 200, h: 90, disc: false, vis: 170, heat: 18 }, // radiator: warm
    { x: 250, y: 250, w: 60, h: 60, disc: true, vis: 60, heat: 14 }, // head
    { x: 215, y: 310, w: 130, h: 230, disc: false, vis: 70, heat: 11 }, // body
  ]
  for (let i = 0; i < 14; i++) {
    s.push({
      x: r() * CAM_W, y: r() * CAM_H, w: 15 + r() * 70, h: 15 + r() * 70,
      disc: r() < 0.4, vis: r() * 255, heat: r() < 0.5 ? (r() - 0.3) * 10 : 0,
    })
  }
  return s
}

function sample(s: Shape[], x: number, y: number, key: 'vis' | 'heat', bg: number) {
  let v = bg
  for (const o of s) {
    const inside = o.disc
      ? ((x - o.x) / (o.w / 2)) ** 2 + ((y - o.y) / (o.h / 2)) ** 2 < 1
      : x > o.x && x < o.x + o.w && y > o.y && y < o.y + o.h
    if (inside) v = o[key]
  }
  return v
}

/** Phone camera frame: grey Y plane plus neutral colour (Y4M 4:2:0, 25 fps, a few identical frames). */
export function cameraY4m(frames = 5): Uint8Array {
  const s = scene()
  const header = `YUV4MPEG2 W${CAM_W} H${CAM_H} F25:1 Ip A1:1 C420jpeg\n`
  const ySize = CAM_W * CAM_H, cSize = (CAM_W / 2) * (CAM_H / 2)
  const frame = new Uint8Array(6 + ySize + 2 * cSize)
  frame.set(new TextEncoder().encode('FRAME\n'))
  const r = rng(3)
  for (let y = 0; y < CAM_H; y++)
    for (let x = 0; x < CAM_W; x++) {
      // Wall brightness gradient (lighting), a little sensor noise.
      const v = sample(s, x, y, 'vis', 140 - y * 0.05) + (r() - 0.5) * 8
      frame[6 + y * CAM_W + x] = Math.max(0, Math.min(255, Math.round(v)))
    }
  frame.fill(128, 6 + ySize)
  const h = new TextEncoder().encode(header)
  const out = new Uint8Array(h.length + frames * frame.length)
  out.set(h)
  for (let i = 0; i < frames; i++) out.set(frame, h.length + i * frame.length)
  return out
}

/** Thermal camera: a raw 256×384 YUYV UVC frame (lower half = temperatures). */
export function thermalDump(t: Truth): Uint8Array {
  const s = scene()
  const w = 256, h = 192
  const o = { flip: false, turn: t.turn }
  const [vw, vh] = t.turn % 2 ? [h, w] : [w, h]
  const buf = new Uint8Array(w * h * 2 * 2)
  buf.fill(0x80, 0, w * h * 2)
  const dv = new DataView(buf.buffer)
  const r = rng(5)
  for (let sy = 0; sy < h; sy++)
    for (let sx = 0; sx < w; sx++) {
      // Where this sensor pixel is in the upright thermal view, and in the camera image.
      const [vx, vy] = toView(sx, sy, w, h, o)
      const cx = t.cx + t.k * (vx + 0.5 - vw / 2)
      const cy = t.cy + t.k * (vy + 0.5 - vh / 2)
      const c = 21 + sample(s, cx, cy, 'heat', 0) + (r() - 0.5) * 0.15
      dv.setUint16(w * h * 2 + (sy * w + sx) * 2, Math.round((c + 273.15) * 64), true)
    }
  return buf
}
