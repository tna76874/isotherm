import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import test from 'node:test'
import { Analyzer, orient, orientFrame, type Turn } from '../src/game/vision.ts'
import { fromC, type Frame } from '../src/lib/protocol.ts'

const turns: Turn[] = [0, 1, 2, 3]

test('quarter turns go clockwise, then left and right are swapped', () => {
  const p = Uint16Array.from([1, 2, 3, 4, 5, 6]) // 1 2 3 / 4 5 6
  const t = (m: boolean, n: Turn) => [...orient(p, 3, 2, m, n)]
  assert.deepEqual(t(false, 1), [4, 1, 5, 2, 6, 3])
  assert.deepEqual(t(false, 2), [6, 5, 4, 3, 2, 1])
  assert.deepEqual(t(false, 3), [3, 6, 2, 5, 1, 4])
  assert.deepEqual(t(true, 0), [3, 2, 1, 6, 5, 4])
  assert.deepEqual(t(true, 1), [1, 4, 2, 5, 3, 6])
})

/** An uneven room, and somebody in one corner. */
function frame(person: boolean): Frame {
  const raw = new Uint16Array(256 * 192)
  for (let y = 0; y < 192; y++)
    for (let x = 0; x < 256; x++) raw[y * 256 + x] = fromC(person && x < 40 && y < 60 ? 34 : 18 + x / 32 + y / 64)
  return { width: 256, height: 192, raw } as unknown as Frame
}

test('the learned empty scene turns along', () => {
  for (const m0 of [false, true])
    for (const t0 of turns) {
      const a = new Analyzer()
      a.captureBackground(3)
      for (let i = 0; i < 3; i++) a.analyze(frame(false), [{ x0: 0, x1: 48 }], { delta: 2, mirror: m0, turn: t0 }, false)
      assert.ok(a.hasBackground)
      for (const mirror of [false, true])
        for (const turn of turns) {
          const s = { delta: 2, mirror, turn }
          assert.equal(a.analyze(frame(false), [{ x0: 0, x1: 48 }], s, false).mask.reduce((x, y) => x + y, 0), 0, `${m0} ${t0} -> ${mirror} ${turn}`)
          const v = a.analyze(frame(true), [{ x0: 0, x1: 48 }], s, false)
          assert.deepEqual([v.gw, v.gh], turn % 2 ? [48, 64] : [64, 48])
          assert.deepEqual([v.frame.width, v.frame.height], turn % 2 ? [192, 256] : [256, 192])
          const n = v.mask.reduce((x, y) => x + y, 0)
          assert.ok(Math.abs(n - 150) < 10, `${n} cells`)
        }
    }
  assert.equal(orientFrame(frame(false), false, 0).width, 256)
})

test('every emoji of the game is in its font', () => {
  const dir = new URL('../src/game/', import.meta.url)
  const range = readFileSync(new URL('emoji.css', dir), 'utf8').match(/unicode-range: ([^;]+);/)![1]
  const have = new Set(range.split(', ').map((u) => parseInt(u.slice(2), 16)))
  const text = readdirSync(dir).filter((f) => /\.(svelte|ts)$/.test(f)).map((f) => readFileSync(new URL(f, dir), 'utf8')).join('')
  const missing = [...new Set(text.match(/\p{Emoji_Presentation}|\p{Extended_Pictographic}(?=\uFE0F)/gu))].filter((c) => !have.has(c.codePointAt(0)!))
  assert.deepEqual(missing, [])
})

test('a FLIR ONE frame (80×60) gives the same play field', () => {
  const raw = new Uint16Array(80 * 60)
  // Somebody in the upper left corner, like in frame(true) above.
  for (let y = 0; y < 60; y++) for (let x = 0; x < 80; x++) raw[y * 80 + x] = fromC(x < 12 && y < 19 ? 34 : 20)
  const small = { width: 80, height: 60, raw } as unknown as Frame
  const v = new Analyzer().analyze(small, [{ x0: 0, x1: 64 }], { delta: 2, mirror: false, turn: 0 }, false)
  assert.deepEqual([v.gw, v.gh, v.frame.width, v.frame.height], [64, 48, 256, 192])
  const n = v.mask.reduce((x, y) => x + y, 0)
  assert.ok(Math.abs(n - 150) < 25, `${n} cells`)
  assert.equal(v.mask[0], 1)
  assert.equal(v.mask[47 * 64 + 63], 0)
})
