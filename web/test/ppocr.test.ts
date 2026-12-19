import { test } from 'node:test'
import assert from 'node:assert/strict'
import { ctcText, detSize, textBoxes } from '../src/lib/ppocr.ts'
import { LATIN } from '../src/lib/ppocr-latin.ts'

/** Probability map with turned bars. */
function map(w: number, h: number, bars: { cx: number; cy: number; w: number; h: number; a: number; p?: number }[]) {
  const m = new Float32Array(w * h)
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++)
      for (const b of bars) {
        const dx = x + 0.5 - b.cx, dy = y + 0.5 - b.cy, c = Math.cos(b.a), s = Math.sin(b.a)
        if (Math.abs(c * dx + s * dy) < b.w / 2 && Math.abs(-s * dx + c * dy) < b.h / 2) m[y * w + x] = b.p ?? 0.9
      }
  return m
}

test('text areas: place, size and slant; weak ones and specks dropped', () => {
  for (const a of [0, 0.3, -0.6, 1.2]) {
    const [b, ...more] = textBoxes(map(400, 300, [{ cx: 200, cy: 150, w: 160, h: 12, a }, { cx: 40, cy: 20, w: 50, h: 10, a: 0, p: 0.4 }, { cx: 380, cy: 280, w: 3, h: 3, a: 0 }]), 400, 300)
    assert.equal(more.length, 0)
    assert.ok(Math.hypot(b.cx - 200, b.cy - 150) < 2, 'place')
    assert.ok(Math.abs(b.angle - a) < 0.03, `slant ${b.angle} ${a}`)
    // Grown by area·1.5/perimeter on every side.
    assert.ok(Math.abs(b.w - 177) < 5 && Math.abs(b.h - 29) < 4, `size ${b.w}×${b.h}`)
  }
})

test('text areas come in reading order', () => {
  const b = textBoxes(map(400, 200, [{ cx: 300, cy: 50, w: 100, h: 12, a: 0 }, { cx: 100, cy: 53, w: 100, h: 12, a: 0 }, { cx: 100, cy: 120, w: 100, h: 12, a: 0 }]), 400, 200)
  assert.deepEqual(b.map((x) => [Math.round(x.cx / 100), Math.round(x.cy / 100)]), [[1, 1], [3, 1], [1, 1]])
  assert.ok(b[0].cy < 60 && b[2].cy > 100)
})

test('recogniser output: repeats joined, blank keeps doubles, last class is the space', () => {
  const C = LATIN.length + 2
  const k = (c: string) => (c === ' ' ? C - 1 : LATIN.indexOf(c) + 1)
  const seq = [k('S'), k('S'), 0, k('S'), k('ü'), k('d'), k(' '), 0, k('3')]
  const p = new Float32Array(seq.length * C)
  seq.forEach((c, t) => (p[t * C + c] = 0.9))
  const r = ctcText(p, seq.length, C, LATIN)
  assert.equal(r.text, 'SSüd 3')
  assert.ok(Math.abs(r.conf - 0.9) < 1e-6)
})

test('detector size: multiples of 32, small pictures enlarged, large ones limited', () => {
  assert.deepEqual(detSize(640, 480), [960, 736])
  assert.deepEqual(detSize(1920, 1440), [1600, 1216])
  assert.deepEqual(detSize(1280, 960), [1280, 960])
})
