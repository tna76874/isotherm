import { test } from 'node:test'
import assert from 'node:assert/strict'
import { toSensor, toView, viewSize } from '../src/lib/orient.ts'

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
