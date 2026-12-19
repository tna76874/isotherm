import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { buildTar, listTar, tarHeader } from '../src/lib/tar.ts'
import { gather } from '../src/lib/importfiles.ts'

const bytes = async (b: Blob) => new Uint8Array(await b.arrayBuffer())
const entries = (b: Uint8Array) => listTar(b.length, (o, n) => b.subarray(o, o + n))
const session = () =>
  buildTar('m', [
    { name: 'frames.isr', blob: new Blob([new Uint8Array(3000).fill(7)]) },
    { name: 'session.json', blob: new Blob(['{"id":"m"}']) },
  ])
const file = (data: BlobPart, name: string, path = '') => Object.defineProperty(new File([data], name), 'webkitRelativePath', { value: path })

test('parts of any size put together are the archive again, in any order', async () => {
  const whole = await bytes(session())
  for (const size of [100, 512, 513, 1000, 4096]) {
    const parts: File[] = []
    for (let i = 0; i * size < whole.length; i++) parts.push(file(whole.slice(i * size, (i + 1) * size), `x.tar.${String(i + 1).padStart(3, '0')}`))
    const [one, ...more] = await gather(parts.reverse())
    assert.equal(more.length, 0)
    assert.deepEqual(await bytes(one.blob), whole)
    if (parts.length > 2) {
      await assert.rejects(gather(parts.filter((p) => !p.name.endsWith('.002'))), /fehlt Teil 2/)
      // The last one: noticed when the archive is read.
      const [cut] = await gather(parts.slice(1))
      const rest = whole.slice(0, cut.blob.size)
      // Only a bit of the empty end is missing: the data is complete.
      if (whole.length - rest.length <= 512) assert.equal(entries(rest).length, 2)
      else assert.throws(() => entries(rest), /unvollständig/)
    }
  }
})

test('cut exactly between two files is noticed too', async () => {
  const whole = await bytes(session())
  assert.equal(entries(whole).length, 2)
  assert.throws(() => entries(whole.subarray(0, 512 + 3072)), /unvollständig/)
})

test('folders, several archives and wrong choices', async () => {
  const dir = (d: string, id: string) => [file(`{"id":"${id}"}`, 'session.json', `${d}/session.json`), file('abc', 'frames.isr', `${d}/frames.isr`), file('x', 'index.bin', `${d}/index.bin`)]
  const got = await gather([...dir('all/a', 'a'), ...dir('all/b', '../b'), file('x', 'foto.jpg', 'all/foto.jpg')])
  assert.deepEqual(got.map((g) => g.name), ['a', 'messung'])
  assert.deepEqual(entries(await bytes(got[0].blob)).map((e) => `${e.dir}/${e.name}`), ['a/session.json', 'a/frames.isr'])
  assert.equal((await gather([file('1', 'a.tar'), file('2', 'b.tar')])).length, 2)
  await assert.rejects(gather([file('1', 'x.jpg'), file('2', 'y.jpg')]), /Keine Messung/)
  await assert.rejects(gather([file('{"id":"a"}', 'session.json')]), /frames.isr/)
})

test('more than 8 GiB: the size is read back, also by tar', () => {
  for (const n of [0, 5, 2 ** 33 - 1, 2 ** 33, 50 * 2 ** 30]) {
    const h = tarHeader('m/frames.isr', n)
    // Only the size matters: the data would be missing.
    assert.throws(() => listTar(512, () => h), /unvollständig/)
    const dir = mkdtempSync(join(tmpdir(), 'isotherm-tar-'))
    try {
      writeFileSync(join(dir, 'x.tar'), h)
      let text = ''
      try {
        text = execFileSync('tar', ['tvf', join(dir, 'x.tar')], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
      } catch (e) {
        text = (e as { stdout: string }).stdout
      }
      assert.match(text, new RegExp(`\\b${n}\\b`))
    } finally {
      rmSync(dir, { recursive: true })
    }
  }
})
