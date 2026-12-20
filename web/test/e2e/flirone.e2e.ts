// End-to-end check with a FLIR ONE: the real server replays synthetic frames in
// its format (crates/isotherm-core/tests/data), headless Chromium plays a phone in the
// app with a fake phone camera. Checks that
//  - the FLIR ONE's own picture lies under the thermal image (not the phone's),
//  - the page tells the server how it lies (/api/camera/view),
//  - a measurement stores the FLIR picture of every frame in camera.mjpg with
//    that transform, and the phone camera besides in full size (phone.mjpg),
//  - the stored temperatures are those of the Planck conversion.
//
//   node test/e2e/flirone.e2e.ts <isotherm binary> <chrome binary> <out dir>
//   (make e2e)

import { spawn, type ChildProcess } from 'node:child_process'
import { mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { cameraY4m } from './fixture.ts'

const [bin, chromeBin, outArg] = process.argv.slice(2)
if (!bin || !chromeBin || !outArg) {
  console.error('usage: flirone.e2e.ts <isotherm> <chrome> <out dir>')
  process.exit(2)
}
const out = resolve(outArg)
rmSync(out, { recursive: true, force: true })
mkdirSync(out, { recursive: true })
writeFileSync(join(out, 'camera.y4m'), cameraY4m())
const dump = resolve(new URL('../../../crates/isotherm-core/tests/data/flirone-4frames.bin', import.meta.url).pathname)

const PORT = 8098
const base = `http://127.0.0.1:${PORT}`
const procs: ChildProcess[] = []
const cleanup = () => procs.forEach((p) => p.kill())
process.on('exit', cleanup)
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

procs.push(spawn(bin, ['--listen', `127.0.0.1:${PORT}`, '--data', join(out, 'data'), '--replay', dump], { stdio: 'ignore' }))
procs.push(
  spawn(
    chromeBin,
    [
      '--remote-debugging-port=9335',
      '--use-fake-device-for-media-stream',
      `--use-file-for-fake-video-capture=${join(out, 'camera.y4m')}`,
      '--use-fake-ui-for-media-stream',
      '--use-gl=angle',
      '--use-angle=swiftshader',
      '--enable-unsafe-swiftshader',
      `--user-data-dir=${join(out, 'profile')}`,
      'about:blank',
    ],
    { stdio: 'ignore' },
  ),
)

let ws: WebSocket | undefined
for (let i = 0; i < 50 && !ws; i++) {
  try {
    const list = (await (await fetch('http://127.0.0.1:9335/json')).json()) as { type: string; webSocketDebuggerUrl: string }[]
    const page = list.find((t) => t.type === 'page')
    if (page) ws = new WebSocket(page.webSocketDebuggerUrl)
  } catch {
    await sleep(200)
  }
}
if (!ws) throw new Error('Chromium not reachable')
await new Promise((r) => (ws!.onopen = r))
let id = 0
const waiting = new Map<number, (v: any) => void>()
const logs: string[] = []
ws.onmessage = (m) => {
  const d = JSON.parse(String(m.data))
  if (d.id && waiting.has(d.id)) {
    waiting.get(d.id)!(d)
    waiting.delete(d.id)
  }
  if (d.method === 'Runtime.exceptionThrown') logs.push('EXCEPTION ' + (d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text))
  if (d.method === 'Runtime.consoleAPICalled' && d.params.type === 'error')
    logs.push('console.error ' + d.params.args.map((a: any) => a.value ?? a.description).join(' '))
}
const send = (method: string, params: object = {}) =>
  new Promise<any>((r) => {
    const i = ++id
    waiting.set(i, r)
    ws!.send(JSON.stringify({ id: i, method, params }))
  })
const evaluate = async (expression: string) =>
  (await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })).result?.result?.value

await send('Runtime.enable')
await send('Page.enable')
await send('Emulation.setDeviceMetricsOverride', {
  width: 412,
  height: 915,
  deviceScaleFactor: 2.625,
  mobile: true,
  screenOrientation: { type: 'portraitPrimary', angle: 0 },
})
await send('Page.addScriptToEvaluateOnNewDocument', {
  source: `window.IsothermAndroid = {
    saveFile() {}, download() {}, openPermissions() {}, copyText() {},
    permissions() { return '{"usb":"granted","camera":"granted"}' },
  }`,
})
await send('Page.navigate', { url: `${base}/` })

const failures: string[] = []
// The FLIR picture is aligned (or at least shown) and the phone camera runs.
type Saved = { aligns: Record<string, unknown>; mounts?: Record<string, unknown> }
let saved: Saved | null = null
const t0 = Date.now()
while (Date.now() - t0 < 30000) {
  await sleep(1000)
  saved = JSON.parse((await evaluate(`localStorage.getItem('isotherm.camera')`)) ?? 'null')
  if (Object.keys(saved?.aligns ?? {}).some((k) => k.startsWith('own:'))) break
}
const ownAligned = Object.keys(saved?.aligns ?? {}).some((k) => k.startsWith('own:'))
console.log('alignments stored:', Object.keys(saved?.aligns ?? {}))
const shot = await send('Page.captureScreenshot', { format: 'png' })
writeFileSync(join(out, 'live.png'), Buffer.from(shot.result.data, 'base64'))

// A measurement of a few seconds.
const post = (path: string, body: object) =>
  fetch(base + path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }).then((r) => r.json())
const started = await post('/api/session/start', { name: 'flir e2e' })
await sleep(5000)
await post('/api/session/stop', {})
const dir = join(out, 'data', 'sessions', started.id)
const files = readdirSync(dir)
console.log('files:', files.join(' '))
const jsonl = (name: string) =>
  files.includes(name)
    ? readFileSync(join(dir, name), 'utf8')
        .split('\n')
        .filter(Boolean)
        .map((l) => JSON.parse(l))
    : []
const cam = jsonl('camera.jsonl')
const phone = jsonl('phone.jsonl')
const flir = jsonl('flirone.jsonl')
const meta = JSON.parse(readFileSync(join(dir, 'session.json'), 'utf8'))
console.log(`frames ${meta.frames} (${meta.width}×${meta.height}), FLIR pictures ${cam.filter((p) => !p.dt_ms).length}, phone pictures ${phone.filter((p) => !p.dt_ms).length}`)
if (meta.width !== 80 || meta.height !== 60) failures.push('session is not 80×60')
if (!meta.camera?.radiometry?.includes('Planck')) failures.push('radiometry not noted in session.json')
if (!cam.length || cam.some((p) => p.width !== 1440 || p.height !== 1080)) failures.push('FLIR pictures missing or not in full size')
if (cam.filter((p) => !p.dt_ms).length < meta.frames * 0.9) failures.push('not every frame has its own FLIR picture')
// The page sent how the picture lies; the server default is a = 0.8.
if (cam.length && cam.every((p) => Math.abs(p.a[0] - 0.8) < 1e-6 && Math.abs(p.b[0] - 0.1) < 1e-6)) failures.push('transform of the page never reached the server')
if (!phone.some((p) => !p.dt_ms)) failures.push('no phone pictures besides the FLIR ONE')
// Same size as the fake camera: stored in full size.
if (phone.some((p) => !p.dt_ms && p.width < 480)) failures.push('phone pictures not in full size')
if (!ownAligned) failures.push('FLIR picture was not aligned under the thermal image')
const spot = flir.filter((l) => l.spot_c != null)
const worst = Math.max(...spot.map((l) => Math.abs(l.spot_c - l.spot_conv_c)))
console.log(`conversion vs. Lepton spot meter: worst ${worst.toFixed(3)} K over ${spot.length} frames`)
if (!spot.length || worst > 0.3) failures.push('conversion does not match the spot meter')
if (logs.length) console.log(logs.join('\n'))
console.log(failures.length ? `FAIL: ${failures.join('; ')}` : 'OK', `(screenshot: ${join(out, 'live.png')})`)
cleanup()
process.exit(failures.length ? 1 : 0)
