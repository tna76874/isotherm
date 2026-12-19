import { test } from 'node:test'
import assert from 'node:assert/strict'
import { linearScale, scalePos, scaleTicks, scaleValue, sessionScale, smartScale, squeezed } from '../src/lib/colorrange.ts'
import { fromC, toC } from '../src/lib/protocol.ts'

const flat = { min: [18, 12, 15], max: [25, 30, 28], spread: [13, 18.5, 23, 29] as [number, number, number, number] }
// A walk through a flat: window 5 °C, rooms 19–23 °C, radiators, a stove with 240 °C.
const stove = { min: [12, 5, 15], max: [25, 240, 28], spread: [12, 19.5, 22.5, 48] as [number, number, number, number] }
const at = (s: NonNullable<ReturnType<typeof sessionScale>>, c: number) => scalePos(s, fromC(c))

test('one scale covers the whole measurement; without outliers it is linear', () => {
  const s = sessionScale(flat)!
  assert.ok(Math.abs(toC(s.lo) - 12) < 0.02 && Math.abs(toC(s.hi) - 30) < 0.02)
  assert.ok(!squeezed(s))
  for (const c of [12, 16, 21, 30]) assert.ok(Math.abs(at(s, c) - (c - 12) / 18) < 2e-3, `${c}`)
  assert.equal(sessionScale(null), null)
})

test('a hot stove leaves the room most of the palette', () => {
  const s = sessionScale(stove)!, even = sessionScale(stove, true)!
  const room = at(s, 24) - at(s, 18)
  assert.ok(room > 0.2 && room > 8 * (at(even, 24) - at(even, 18)), `room ${room}`)
  // Hot things still differ from each other, up to the hottest.
  assert.ok(at(s, 60) - at(s, 35) > 0.03 && at(s, 240) - at(s, 60) > 0.05)
  assert.ok(Math.abs(at(s, 240) - 1) < 1e-9 && Math.abs(at(s, 5)) < 1e-9)
})

test('the scale rises everywhere, has no step or kink, and can be read backwards', () => {
  const s = sessionScale(stove)!
  let last = -1, slope = 0
  for (let v = s.lo; v <= s.hi; v += 4) {
    const t = scalePos(s, v)
    assert.ok(t > last || v === s.lo)
    if (v > s.lo + 8 && slope) assert.ok((t - last) / slope > 0.8 && (t - last) / slope < 1.25, `kink at ${toC(v)}`)
    slope = v > s.lo ? t - last : 0
    last = t
    assert.ok(Math.abs(scaleValue(s, t) - v) < 0.01)
  }
})

test('labels rise and mark where the squeezing begins', () => {
  const t = scaleTicks(sessionScale(stove)!)
  assert.ok(t.every((x, i) => !i || (x.t - t[i - 1].t > 0.05 && x.v > t[i - 1].v)))
  assert.equal(t.filter((x) => x.knee).length, 2)
  assert.deepEqual(scaleTicks(linearScale(0, 400)).map((x) => x.v), [0, 100, 200, 300, 400])
})

test('an even picture is not stretched to noise, also with one hot pixel', () => {
  const r = fromC(20)
  const s = smartScale({ min: r, max: r, p1: r, p25: r, p75: r, p99: r })
  assert.ok(s.hi - s.lo >= 64)
  const h = smartScale({ min: r, max: r + 6400, p1: r, p25: r, p75: r, p99: r })
  assert.ok(h.b - h.a >= 63.9 && h.a >= h.lo - 1e-6 && scalePos(h, r) < 0.01 && scalePos(h, r + 6400) > 0.999999)
})
