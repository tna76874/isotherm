import { test } from 'node:test'
import assert from 'node:assert/strict'
import { IDENTITY, applyFix, corrected, dragged, makeFix, nudge, rewrite, stageZoom } from '../src/lib/realign.ts'
import { compose, invert, uvAffine } from '../src/lib/orient.ts'
import { moveAlign, uvMatrix } from '../src/lib/align.ts'
import type { CameraPic } from '../src/lib/camrec.svelte.ts'

const pic = (seq: number): CameraPic => ({
  seq, time_ms: seq, off: 0, len: 1, width: 640, height: 480,
  a: [0.6, 0, 0, 0.6], b: [0.2, 0.2], mode: 'blend', strength: 0.5,
})
// Camera uv the thermal image samples at sensor uv u.
const at = (p: CameraPic, u: [number, number]) => [p.a[0] * u[0] + p.a[2] * u[1] + p.b[0], p.a[1] * u[0] + p.a[3] * u[1] + p.b[1]]
const close = (a: number[], b: number[]) => a.forEach((x, i) => assert.ok(Math.abs(x - b[i]) < 1e-9, `${a} vs ${b}`))

test('moving the picture right samples further left', () => {
  const p = pic(0)
  const q = corrected(p, nudge(IDENTITY, p, { x: 0.01 }))
  close(at(q, [0.5, 0.5]), [at(p, [0.5, 0.5])[0] - 0.01, at(p, [0.5, 0.5])[1]])
})

test('bigger and turned keep the point under the middle of the thermal image', () => {
  const p = pic(0)
  for (const step of [{ k: 1.02 }, { rot: 3 }, { k: 0.9, rot: -7 }]) {
    const q = corrected(p, nudge(IDENTITY, p, step))
    close(at(q, [0.5, 0.5]), at(p, [0.5, 0.5]))
  }
  // Bigger picture: the thermal image covers less of it.
  const q = corrected(p, nudge(IDENTITY, p, { k: 2 }))
  const span = (x: CameraPic) => at(x, [1, 0.5])[0] - at(x, [0, 0.5])[0]
  assert.ok(Math.abs(span(q) - span(p) / 2) < 1e-9)
})

test('turning keeps right angles in pixels on a picture that is not square', () => {
  const p = pic(0)
  const q = corrected(p, nudge(IDENTITY, p, { rot: 30 }))
  const px = (u: number[]) => [u[0] * 640, u[1] * 480]
  const o = px(at(q, [0.5, 0.5])), x = px(at(q, [0.6, 0.5])), y = px(at(q, [0.5, 0.6]))
  const dot = (x[0] - o[0]) * (y[0] - o[0]) + (x[1] - o[1]) * (y[1] - o[1])
  // p maps sensor x and y with the same uv factor: not perpendicular in pixels
  // unless both were; compare with the uncorrected picture instead.
  const o0 = px(at(p, [0.5, 0.5])), x0 = px(at(p, [0.6, 0.5])), y0 = px(at(p, [0.5, 0.6]))
  const dot0 = (x0[0] - o0[0]) * (y0[0] - o0[0]) + (x0[1] - o0[1]) * (y0[1] - o0[1])
  assert.ok(Math.abs(dot - dot0) < 1e-6)
})

test('rewrite gives the same overlay to pictures held the same way, from the chosen frame on', () => {
  const index = new Map([0, 5, 10].map((s) => [s, pic(s)]))
  index.set(10, { ...pic(10), b: [0.3, 0.1] }) // the automatic had drifted
  index.set(15, { ...pic(15), width: 480, height: 640, a: [0, 0.6, -0.6, 0], b: [0.8, 0.2] }) // phone turned
  const n = corrected(pic(5), nudge(IDENTITY, pic(5), { x: 0.05 }))
  const fix = makeFix(pic(5), { M: n.a, m: n.b })
  const lines = rewrite(index, fix, 5).trim().split('\n').map((l) => JSON.parse(l))
  assert.deepEqual(lines.map((l) => l.seq), [0, 5, 10, 15])
  assert.deepEqual(lines[0].b, [0.2, 0.2])
  close(lines[1].b, [0.15, 0.2])
  close(lines[2].b, [0.15, 0.2])
  close(lines[3].a, [0, 0.6, -0.6, 0])
  close(lines[3].b, [0.75, 0.2])
})

test('steps one after another add up, none counts twice', () => {
  let shown = pic(0), fix = null
  for (let i = 0; i < 3; i++) {
    const n = corrected(shown, nudge(IDENTITY, shown, { x: 0.02, k: 1.1 }))
    fix = makeFix(pic(0), { M: n.a, m: n.b })
    shown = applyFix(pic(0), fix)
  }
  assert.ok(Math.abs(shown.a[0] - 0.6 / 1.1 ** 3) < 1e-9)
  assert.ok(Math.abs(at(shown, [0.5, 0.5])[0] - 0.44) < 1e-9)
})

test('dragging: the camera point under the pointer follows it, in every orientation', () => {
  for (const flip of [false, true])
    for (let turn = 0; turn < 4; turn++) {
      const o = { flip, turn }
      const s = compose({ M: [0.6, 0.02, -0.03, 0.6], m: [0.2, 0.2] }, uvAffine(o))
      const p = { ...pic(0), a: s.M, b: s.m }
      const [w, h] = turn % 2 ? [300, 400] : [400, 300]
      // Camera uv at a screen point.
      const seen = (q: CameraPic, x: number, y: number) => {
        const c = compose({ M: q.a, m: q.b }, invert(uvAffine(o)))
        return [c.M[0] * x / w + c.M[2] * y / h + c.m[0], c.M[1] * x / w + c.M[3] * y / h + c.m[1]]
      }
      const after = (g: object) => { const n = dragged(p, o, { w, h, at: [100, 80], ...g }); return { ...p, a: n.M, b: n.m } }
      close(seen(after({ by: [30, -20] }), 130, 60), seen(p, 100, 80))
      const z = after({ k: 2 })
      close(seen(z, 100, 80), seen(p, 100, 80))
      close(seen(z, 120, 80), seen(p, 110, 80))
      // A quarter clockwise: what was right of the pivot is now below it.
      close(seen(after({ rot: Math.PI / 2 }), 100, 110), seen(p, 130, 80))
    }
})

test('the stage shows the whole camera picture', () => {
  assert.ok(Math.abs(stageZoom(pic(0), { flip: false, turn: 0 }) - 1.03 / 0.6) < 1e-9)
})

test('the live alignment moves exactly like a stored picture', () => {
  const [tw, th, W, H] = [192, 256, 240, 320]
  const a = { k: 0.8, rot: 0.05, cx: 115, cy: 170 }
  const m = uvMatrix(a, W, H, tw, th)
  const o = { flip: false, turn: 0 }
  const p = { ...pic(0), width: W, height: H, a: m.A, b: m.b }
  const g = { w: 384, h: 512, at: [90, 300] as [number, number], by: [12, -7] as [number, number], k: 1.3, rot: 0.2 }
  const want = dragged(p, o, g), got = uvMatrix(moveAlign(a, g, tw, th), W, H, tw, th)
  close(got.A, want.M)
  close(got.b, want.m)
})
