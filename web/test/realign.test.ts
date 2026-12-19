import { test } from 'node:test'
import assert from 'node:assert/strict'
import { IDENTITY, corrected, nudge, rewrite } from '../src/lib/realign.ts'
import { compose } from '../src/lib/orient.ts'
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

test('rewrite applies the correction only from the chosen frame on', () => {
  const index = new Map([0, 5, 10].map((s) => [s, pic(s)]))
  const d = nudge(IDENTITY, pic(0), { x: 0.05 })
  const lines = rewrite(index, d, 5).trim().split('\n').map((l) => JSON.parse(l))
  assert.deepEqual(lines.map((l) => l.seq), [0, 5, 10])
  assert.deepEqual(lines[0].b, [0.2, 0.2])
  close(lines[1].b, compose(d, { M: pic(5).a, m: pic(5).b }).m)
  close(lines[2].a, lines[1].a)
})
