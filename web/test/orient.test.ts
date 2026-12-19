import { test } from 'node:test'
import assert from 'node:assert/strict'
import { toSensor, toView, viewSize, uvAffine, compose, invert, orientOf } from '../src/lib/orient.ts'

test('view and sensor mapping are inverse for every orientation', () => {
  const w = 6, h = 4
  for (const flip of [false, true])
    for (let turn = 0; turn < 4; turn++) {
      const o = { flip, turn }
      const [vw, vh] = viewSize(w, h, o)
      const seen = new Set<string>()
      for (let y = 0; y < h; y++)
        for (let x = 0; x < w; x++) {
          const [vx, vy] = toView(x, y, w, h, o)
          assert.ok(vx >= 0 && vy >= 0 && vx < vw && vy < vh)
          seen.add(`${vx},${vy}`)
          assert.deepEqual(toSensor(vx, vy, w, h, o), [x, y])
        }
      assert.equal(seen.size, w * h)
    }
})

test('a quarter turn is clockwise', () => {
  // Top-left sensor pixel ends up top-right.
  assert.deepEqual(toView(0, 0, 6, 4, { flip: false, turn: 1 }), [3, 0])
})

test('matches the old flip/180° mapping', () => {
  const w = 6, h = 4
  for (const flip of [false, true])
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) {
        const mx = flip !== true
        assert.deepEqual(toView(x, y, w, h, { flip, turn: 2 }), [mx ? w - 1 - x : x, h - 1 - y])
      }
})

test('uv mapping matches the pixel mapping for every orientation', () => {
  const w = 8, h = 6
  for (const flip of [false, true])
    for (let turn = 0; turn < 4; turn++) {
      const o = { flip, turn }
      const { M, m } = uvAffine(o)
      const [vw, vh] = viewSize(w, h, o)
      for (const [x, y] of [[0, 0], [3, 1], [7, 5]]) {
        const u = (x + 0.5) / w, v = (y + 0.5) / h
        const [px, py] = toView(x, y, w, h, o)
        const vu = M[0] * u + M[2] * v + m[0], vv = M[1] * u + M[3] * v + m[1]
        assert.ok(Math.abs(vu - (px + 0.5) / vw) < 1e-9 && Math.abs(vv - (py + 0.5) / vh) < 1e-9, `${flip} ${turn}`)
        const back = compose(invert({ M, m }), { M, m })
        assert.ok(Math.abs(back.M[0] - 1) + Math.abs(back.M[1]) + Math.abs(back.m[0]) + Math.abs(back.m[1]) < 1e-9)
      }
    }
})

test('orientation is recovered from the camera transform', () => {
  // Alignment as in practice: smaller, shifted, up to 10° rotated.
  for (const deg of [-10, 0, 10])
    for (const flip of [false, true])
      for (let turn = 0; turn < 4; turn++) {
        const c = 0.6 * Math.cos((deg * Math.PI) / 180), s = 0.6 * Math.sin((deg * Math.PI) / 180)
        const view = { M: [c, s, -s, c], m: [0.2, 0.15] }
        assert.deepEqual(orientOf(compose(view, uvAffine({ flip, turn }))), { flip, turn })
      }
})
