// Transcribing the sound tracks of a measurement (transcribe.worker.ts) into
// transcript.json, optionally deleting the audio afterwards.
//
// transcript.json:
//   { engine, model, language, created, tracks: [{ audio, start_ms,
//     duration_ms, segments: [{ start_ms, end_ms, text }] }] }
// Times are absolute (ms since 1970, same clock as the frames and
// frames.csv), so every segment belongs to the frames recorded meanwhile.

import { store, type Marker } from './api'
import type { TranscribeMsg } from './transcribe.worker'
import { understood } from './whisper'

export const MODELS = [
  { id: 'onnx-community/whisper-base', label: 'Schnell (≈ 80 MB)' },
  { id: 'onnx-community/whisper-small', label: 'Genau (≈ 250 MB, empfohlen)' },
  { id: 'onnx-community/whisper-large-v3-turbo', label: 'Sehr genau (≈ 760 MB, starker Rechner)' },
]

export interface Segment {
  start_ms: number
  end_ms: number
  text: string
}
export interface Track {
  audio: string
  start_ms: number
  duration_ms: number | null
  segments: Segment[]
}
export interface Transcript {
  engine: string
  model: string
  language: string | null
  created: string
  tracks: Track[]
}

const saved = JSON.parse(localStorage.getItem('isotherm.transcribe') ?? '{}')

export const tx = $state({
  model: (saved.model ?? MODELS[1].id) as string,
  language: (saved.language ?? 'german') as string | null,
  deleteAudio: (saved.deleteAudio ?? false) as boolean,
  busy: false,
  /** What is happening, for the user. */
  status: '',
  /** 0..1 or null. */
  progress: null as number | null,
  error: '',
})

export const saveTxSettings = () =>
  localStorage.setItem('isotherm.transcribe', JSON.stringify({ model: tx.model, language: tx.language, deleteAudio: tx.deleteAudio }))

export async function loadTranscript(id: string): Promise<Transcript | null> {
  const t = await store.mediaText(id, 'transcript.json').catch(() => null)
  try {
    return t ? (JSON.parse(t) as Transcript) : null
  } catch {
    return null
  }
}

/** The sound track as 16 kHz mono (the browser decodes and resamples). */
async function decode(id: string, name: string): Promise<Float32Array> {
  const url = await store.mediaUrl(id, name)
  const bytes = await (await fetch(url)).arrayBuffer()
  const ctx = new OfflineAudioContext(1, 1, 16000)
  const buf = await ctx.decodeAudioData(bytes)
  if (buf.numberOfChannels === 1) return buf.getChannelData(0).slice()
  const out = new Float32Array(buf.length)
  for (let c = 0; c < buf.numberOfChannels; c++) {
    const d = buf.getChannelData(c)
    for (let i = 0; i < d.length; i++) out[i] += d[i] / buf.numberOfChannels
  }
  return out
}

let worker: Worker | null = null

function run(audio: Float32Array, onSegment: (s: { start: number; end: number; text: string }) => void, onProgress: (f: number) => void) {
  worker ??= new Worker(new URL('./transcribe.worker.ts', import.meta.url), { type: 'module' })
  const w = worker
  return new Promise<string>((resolve, reject) => {
    const files = new Map<string, [number, number]>()
    w.onmessage = (e: MessageEvent<TranscribeMsg>) => {
      const m = e.data
      if (m.kind === 'download') {
        files.set(m.file, [m.loaded, m.total])
        const [l, t] = [...files.values()].reduce((a, b) => [a[0] + b[0], a[1] + b[1]], [0, 0])
        tx.status = `Modell wird geladen (einmalig): ${Math.round(l / 1e6)} von ${Math.round(t / 1e6)} MB`
        tx.progress = t ? l / t : null
      } else if (m.kind === 'progress') onProgress(m.total ? m.done / m.total : 0)
      else if (m.kind === 'segment') onSegment(m)
      else if (m.kind === 'done') resolve(m.device)
      else if (m.kind === 'error') reject(new Error(m.message))
    }
    w.postMessage({ model: tx.model, language: tx.language, audio }, [audio.buffer])
  })
}

/**
 * Transcribes every sound track of the measurement that is not transcribed
 * yet. Returns the transcript, or null when there was nothing to do.
 */
export async function transcribeSession(id: string, markers: Marker[]): Promise<Transcript | null> {
  if (tx.busy) return null
  tx.busy = true
  tx.error = ''
  tx.progress = null
  try {
    const old = await loadTranscript(id)
    const done = new Set(old?.tracks.map((t) => t.audio) ?? [])
    const todo = markers.filter((m) => m.audio && !done.has(m.audio)).sort((a, b) => a.time_ms - b.time_ms)
    if (!todo.length) {
      tx.status = 'Alle Tonspuren sind schon transkribiert.'
      return old
    }
    const t: Transcript = old ?? { engine: 'whisper (transformers.js)', model: tx.model, language: tx.language, created: '', tracks: [] }
    t.model = tx.model
    t.language = tx.language
    const deleted: string[] = []
    for (const [i, m] of todo.entries()) {
      const name = `${i + 1}/${todo.length}`
      tx.status = `Tonspur ${name} wird gelesen …`
      const audio = await decode(id, m.audio!)
      const track: Track = { audio: m.audio!, start_ms: m.time_ms, duration_ms: m.duration_ms ?? Math.round((audio.length / 16000) * 1000), segments: [] }
      tx.status = `Tonspur ${name} wird transkribiert …`
      const device = await run(
        audio,
        (s) => {
          const start_ms = Math.round(m.time_ms + s.start * 1000)
          track.segments.push({ start_ms, end_ms: Math.round(m.time_ms + s.end * 1000), text: s.text })
        },
        (f) => {
          tx.progress = (i + f) / todo.length
          tx.status = `Tonspur ${name} wird transkribiert … ${Math.round(f * 100)} %`
        },
      )
      t.engine = `whisper (transformers.js, ${device})`
      t.tracks = [...t.tracks.filter((x) => x.audio !== track.audio), track].sort((a, b) => a.start_ms - b.start_ms)
      t.created = new Date().toISOString()
      // Saved after every track: a long job that is cut off keeps what it has.
      await store.putFile(id, 'transcript.json', JSON.stringify(t, null, 2))
      if (tx.deleteAudio && understood(track.segments)) {
        await store.deleteAudio(id, m.audio!)
        deleted.push(m.audio!)
      }
    }
    const n = t.tracks.reduce((s, x) => s + x.segments.length, 0)
    tx.status = `Fertig: ${n} Abschnitte${deleted.length ? `, ${deleted.length} Tonspur${deleted.length > 1 ? 'en' : ''} gelöscht` : ''}.`
    tx.progress = 1
    return t
  } catch (e) {
    tx.error = `Transkription: ${(e as Error).message}`
    tx.status = ''
    return null
  } finally {
    tx.busy = false
  }
}
