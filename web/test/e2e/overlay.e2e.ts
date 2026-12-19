// End-to-end check of the camera overlay on a simulated phone (portrait):
// the real server replays thermal footage, headless Chromium gets matching
// camera footage as its fake camera. Checks that the camera switches on by
// itself, that the 90° mounting is right and that the overlay lines up.
//
//   node test/e2e/overlay.e2e.ts <isotherm binary> <chrome binary> <out dir>
//   (make e2e)

import { spawn, type ChildProcess } from 'node:child_process'
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { CAM_H, CAM_W, cameraY4m, thermalDump, type Truth } from './fixture.ts'

const [bin, chromeBin, outArg] = process.argv.slice(2)
if (!bin || !chromeBin || !outArg) {
  console.error('usage: overlay.e2e.ts <isotherm> <chrome> <out dir>')
  process.exit(2)
}
const out = resolve(outArg)
rmSync(out, { recursive: true, force: true })
mkdirSync(out, { recursive: true })

// The thermal camera hangs below the phone: its image must turn by 90°, which
// is what the app starts with (MOUNT_VERSION in camera.svelte.ts).
const truth: Truth = JSON.parse(process.env.TRUTH ?? 'null') ?? { turn: 1, k: 1.75, cx: 252, cy: 304 }
writeFileSync(join(out, 'thermal.yuyv'), thermalDump(truth))
writeFileSync(join(out, 'camera.y4m'), cameraY4m())

const PORT = 8097
const procs: ChildProcess[] = []
const cleanup = () => procs.forEach((p) => p.kill())
process.on('exit', cleanup)
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

procs.push(
  spawn(bin, ['--listen', `127.0.0.1:${PORT}`, '--data', join(out, 'data'), '--replay', join(out, 'thermal.yuyv')], {
    stdio: 'ignore',
  }),
)
procs.push(
  spawn(
    chromeBin,
    [
      '--remote-debugging-port=9334',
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
    const list = (await (await fetch('http://127.0.0.1:9334/json')).json()) as { type: string; webSocketDebuggerUrl: string }[]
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
// A phone in portrait (Pixel 7 size), inside the Android app (bridge stub).
await send('Emulation.setDeviceMetricsOverride', {
  width: 412,
  height: 915,
  deviceScaleFactor: 2.625,
  mobile: true,
  screenOrientation: { type: 'portraitPrimary', angle: 0 },
})
await send('Emulation.setTouchEmulationEnabled', { enabled: true })
await send('Page.addScriptToEvaluateOnNewDocument', {
  source: `window.IsothermAndroid = {
    saveFile() {}, download() {}, openPermissions() {}, copyText() {},
    permissions() { return '{"usb":"granted","camera":"granted"}' },
  }`,
})
await send('Page.navigate', { url: `http://127.0.0.1:${PORT}/` })

// Wait for the alignment (camera must start and align without any click).
type Saved = { mount: number; mountSure: boolean; aligns: Record<string, { align: { k: number; rot: number; cx: number; cy: number }; gw: number; gh: number; score: number }> }
let saved: Saved | null = null
const t0 = Date.now()
while (Date.now() - t0 < 60000) {
  await sleep(1000)
  saved = JSON.parse((await evaluate(`localStorage.getItem('isotherm.camera')`)) ?? 'null')
  if (saved?.mountSure && saved.aligns?.['0']) break
}
const shot = await send('Page.captureScreenshot', { format: 'png' })
writeFileSync(join(out, 'portrait.png'), Buffer.from(shot.result.data, 'base64'))
const note = await evaluate(`document.body.innerText.match(/Wärmebild um[^\\n]*|Keine sichere[^\\n]*|Drehung nicht[^\\n]*|Übereinstimmung[^\\n]*/g)`)
const layout = await evaluate(`(() => { const c = document.querySelector('.frame'); const r = c?.getBoundingClientRect(); return r && { w: Math.round(r.width), h: Math.round(r.height), top: Math.round(r.top) } })()`)

const failures: string[] = []
const st = saved?.aligns?.['0']
console.log('notes:', note)
console.log('thermal image on screen:', layout, 'of 412×915')
if (!saved?.mountSure) failures.push('mounting not detected')
else if (saved.mount !== truth.turn) failures.push(`mounting ${saved.mount * 90}°, expected ${truth.turn * 90}°`)
if (!st) failures.push('no alignment stored')
else {
  // Alignment is stored in grey-image pixels (long side 320).
  const f = st.gw / CAM_W
  const a = st.align
  const err = { k: a.k / (truth.k * f) - 1, rot: (a.rot * 180) / Math.PI, pos: Math.hypot(a.cx / f - truth.cx, a.cy / f - truth.cy) }
  console.log(
    `alignment: score ${st.score.toFixed(2)}, scale error ${(err.k * 100).toFixed(1)} %, rotation ${err.rot.toFixed(1)}°, position error ${err.pos.toFixed(1)} px of ${CAM_W}×${CAM_H}`,
  )
  if (Math.abs(err.k) > 0.05) failures.push('scale off')
  if (Math.abs(err.rot) > 3) failures.push('rotation off')
  if (err.pos > 8) failures.push('position off')
}
// Uses the full width (beside the colour scale) or 40 % of the height.
if (layout && layout.w < 412 * 0.7 && layout.h < 915 * 0.4) failures.push(`thermal image too small in portrait (${layout.w}×${layout.h})`)
if (logs.length) console.log(logs.join('\n'))
console.log(failures.length ? `FAIL: ${failures.join('; ')}` : 'OK', `(screenshot: ${join(out, 'portrait.png')})`)
cleanup()
process.exit(failures.length ? 1 : 0)
