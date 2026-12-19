import { test } from 'node:test'
import assert from 'node:assert/strict'
import { sessionRange } from '../src/lib/colorrange.ts'
import { toC } from '../src/lib/protocol.ts'

test('one colour range covers the whole measurement', () => {
  const r = sessionRange({ min: [18, 12, 15], max: [25, 30, 61] })!
  assert.ok(Math.abs(toC(r.lo) - 12) < 0.02 && Math.abs(toC(r.hi) - 61) < 0.02)
  const flat = sessionRange({ min: [20], max: [20] })!
  assert.equal(flat.hi - flat.lo, 64)
  assert.equal(sessionRange(null), null)
})
