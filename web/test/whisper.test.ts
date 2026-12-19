import { test } from 'node:test'
import assert from 'node:assert/strict'
import { hear, understood } from '../src/lib/whisper.ts'

const on = () => {
  const out: string[] = []
  return { out, progress: () => {}, segment: (s: { text: string }) => void out.push(s.text) }
}
const tone = (s: number, a: number) => Float32Array.from({ length: s * 16000 }, (_, i) => a * Math.sin(i / 5))

test('silence is not transcribed, made-up credits are dropped, times go on across blocks', async () => {
  let calls = 0
  const asr = async () => ({ text: '', chunks: [{ timestamp: [1, 3] as [number, number], text: ' Hier ist die Küche.' }, { timestamp: [4, 5] as [number, number], text: 'Untertitel im Auftrag des ZDF' }] })
  const quiet = on()
  await hear(async (...a) => (calls++, asr()), tone(5, 0), 'german', quiet)
  assert.equal(calls, 0)
  const starts: number[] = []
  const r = on()
  await hear(asr, tone(130, 0.3), 'german', { ...r, segment: (s) => (starts.push(s.start), r.segment(s)) })
  assert.deepEqual(r.out, ['Hier ist die Küche.', 'Hier ist die Küche.'])
  assert.deepEqual(starts, [1, 121])
})

test('a word or two out of noise is not speech', () => {
  assert.ok(!understood([{ text: 'und' }]) && !understood([]) && !understood([{ text: 'Ja. Ja.' }]))
  assert.ok(understood([{ text: 'Das ist undicht.' }]))
})
