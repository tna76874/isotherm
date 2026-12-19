// Sound track of a measurement ("Diktiergerät"): starts with the measurement,
// so whatever is said belongs to the frames recorded at the same time. The
// 🎙 button switches it off and on again; every piece becomes its own track
// (an audio file in the session plus a marker where it begins).
//
// In the Android app the app records itself (in the service that keeps the
// measurement running), so the sound goes on with the screen off; in a browser
// the page records while it is open.

import { command, isClient } from './remote.svelte'
import { sensorRecord } from './sensors.svelte'

const saved = JSON.parse(localStorage.getItem('isotherm.voice') ?? '{}')

export const voice = $state<{
  /** Recording sound now. */
  active: boolean
  /** Local start, for the running clock. */
  localStart: number
  busy: boolean
  error: string
  /** Start the sound with every measurement. */
  auto: boolean
  /** Remote control: the phone can record sound. */
  has: boolean
}>({ has: false, active: false, localStart: 0, busy: false, error: '', auto: saved.auto ?? true })

export function saveVoiceSettings() {
  if (command('voiceAuto', voice.auto)) return
  localStorage.setItem('isotherm.voice', JSON.stringify({ auto: voice.auto, running: running }))
}

const bridge = () => (window.IsothermAndroid?.audioStart ? window.IsothermAndroid : null)

export const voiceSupported = () =>
  isClient() ? voice.has : !!bridge() || (!!navigator.mediaDevices?.getUserMedia && typeof MediaRecorder !== 'undefined')

/** The track being recorded: where it starts, for the marker. */
let running: { session: string; startMs: number; seq: number; native: boolean } | null = saved.running ?? null

/** Container the browser can record in, with the file extension the server expects. */
function format(): { mime: string; ext: string } {
  const options = [
    { mime: 'audio/webm;codecs=opus', ext: 'webm' },
    { mime: 'audio/webm', ext: 'webm' },
    { mime: 'audio/ogg;codecs=opus', ext: 'ogg' },
    { mime: 'audio/mp4', ext: 'm4a' },
  ]
  return options.find((o) => MediaRecorder.isTypeSupported(o.mime)) ?? { mime: '', ext: 'webm' }
}

let recorder: MediaRecorder | null = null
let stream: MediaStream | null = null
let chunks: Blob[] = []
let ext = 'webm'

/** After a reload of the page: the app may still be recording. */
export function resumeVoice() {
  if (isClient()) return
  const b = bridge()
  const state = b?.audioState?.()
  if (state && running?.native) {
    voice.active = true
    voice.localStart = JSON.parse(state).start_ms
  } else if (!state && running?.native) {
    running = null
    saveVoiceSettings()
  }
}

export async function startVoice(sessionId: string) {
  if (command('voice', true)) return
  if (voice.active || voice.busy) return
  voice.error = ''
  voice.busy = true
  try {
    const now = await fetch('/api/session/now').then((r) => r.json() as Promise<{ time_ms: number; seq: number }>)
    const b = bridge()
    if (b) {
      const r = b.audioStart!(sessionId, now.time_ms)
      if (r === 'permission') throw new Error('Mikrofon bitte freigeben, dann 🎙 noch einmal tippen.')
      if (r) throw new Error(r)
    } else {
      stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } })
      const f = format()
      ext = f.ext
      recorder = new MediaRecorder(stream, f.mime ? { mimeType: f.mime } : undefined)
      chunks = []
      recorder.ondataavailable = (e) => e.data.size && chunks.push(e.data)
      recorder.start(1000)
    }
    running = { session: sessionId, startMs: now.time_ms, seq: now.seq, native: !!b }
    saveVoiceSettings()
    voice.localStart = Date.now()
    voice.active = true
  } catch (e) {
    release()
    const err = e as Error
    voice.error = err.name === 'NotAllowedError' ? 'Mikrofon nicht freigegeben' : err.message
  } finally {
    voice.busy = false
  }
}

/** Stops the sound and stores the track (also right before the measurement ends). */
export async function stopVoice() {
  if (command('voice', false)) return
  if (!voice.active || !running) return
  voice.busy = true
  const track = running
  try {
    let body: Blob | null = null
    let duration = Date.now() - voice.localStart
    let fileExt = ext
    if (track.native) {
      const info = bridge()?.audioStop?.()
      if (!info) throw new Error('Die App hat keine Tonspur aufgenommen.')
      const j = JSON.parse(info) as { file: string; duration_ms: number }
      duration = j.duration_ms
      fileExt = j.file.split('.').pop() ?? 'ogg'
    } else if (recorder) {
      const r = recorder
      const stopped = new Promise<void>((res) => (r.onstop = () => res()))
      r.stop()
      await stopped
      body = new Blob(chunks, { type: r.mimeType || 'audio/webm' })
    }
    release()
    voice.active = false
    running = null
    saveVoiceSettings()
    const q = new URLSearchParams({
      start_ms: String(track.startMs),
      seq: String(track.seq),
      duration_ms: String(duration),
      ext: fileExt,
      sensors: JSON.stringify(sensorRecord({})),
    })
    // Native tracks are already in the session folder: only registered.
    const res = await fetch(`/api/sessions/${encodeURIComponent(track.session)}/voice?${q}`, {
      method: 'POST',
      body: body ?? new Blob([]),
    })
    if (!res.ok) throw new Error((await res.json().catch(() => ({}))).error ?? `HTTP ${res.status}`)
  } catch (e) {
    voice.error = `Tonspur nicht gespeichert: ${(e as Error).message}`
    voice.active = false
  } finally {
    voice.busy = false
  }
}

function release() {
  stream?.getTracks().forEach((t) => t.stop())
  stream = null
  recorder = null
}
