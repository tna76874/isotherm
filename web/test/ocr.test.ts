import { test } from 'node:test'
import assert from 'node:assert/strict'
import { dhash, hamming, mergeTexts, plausible, sharpness, similar } from '../src/lib/ocrscan.ts'

const W = 320, H = 240
function picture(draw: (x: number, y: number) => number) {
  const g = new Float32Array(W * H)
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) g[y * W + x] = draw(x, y)
  return g
}
// Bright card on grey; with "text": rows of thin dark strokes.
const card = (text: boolean, shift = 0) =>
  picture((x, y) => {
    const inCard = x > 40 + shift && x < 280 + shift && y > 50 && y < 190
    if (!inCard) return 130
    if (text && y % 30 > 8 && y % 30 < 22 && x % 7 < 2 && x > 60 + shift && x < 260 + shift) return 20
    return 235
  })

test('a picture of the same card with text is another scene, a small shake is not', () => {
  const a = dhash(card(false), W, H), b = dhash(card(true), W, H), c = dhash(card(false, 2), W, H)
  assert.ok(hamming(a, c) <= 28, `shake ${hamming(a, c)}`)
  assert.ok(hamming(a, b) > 28, `text ${hamming(a, b)}`)
})

test('sharper picture has the higher score', () => {
  const sharp = card(true)
  const blur = new Float32Array(sharp.length)
  for (let i = 1; i < sharp.length - 1; i++) blur[i] = (sharp[i - 1] + sharp[i] + sharp[i + 1]) / 3
  assert.ok(sharpness(sharp, W, H) > sharpness(blur, W, H))
})

test('lines: implausible ones dropped, the same text merged across pictures', () => {
  assert.ok(plausible('Baujahr 2014', 90))
  assert.ok(!plausible('Baujahr 2014', 40))
  assert.ok(plausible('3a', 97) && !plausible('es', 85))
  assert.ok(!plausible('|/ ~ ;', 95))
  assert.ok(similar('nennleistung 26 kw', 'nennleistung 26 kv') > 0.85)
  const t = mergeTexts([
    { seq: 5, time_ms: 5, text: 'Nennleistung 26 kV', conf: 80, box: [0, 0, 1, 1] },
    { seq: 9, time_ms: 9, text: 'Nennleistung 26 kW', conf: 95, box: [0, 0, 1, 1] },
    { seq: 9, time_ms: 9, text: 'Baujahr 2014', conf: 96, box: [0, 0, 1, 1] },
  ])
  assert.equal(t.length, 2)
  assert.deepEqual(t[0], { text: 'Nennleistung 26 kW', conf: 95, seqs: [5, 9], first_ms: 5 })
})
