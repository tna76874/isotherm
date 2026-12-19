// Speech to text with a local Whisper model (transformers.js / ONNX Runtime),
// off the main thread. The model is downloaded once from Hugging Face and then
// kept in the browser's cache; the audio never leaves the device.

import { env, pipeline, type AutomaticSpeechRecognitionPipeline } from '@huggingface/transformers'

env.allowLocalModels = false

export interface TranscribeJob {
  model: string
  /** 'german', 'english', … or null: detect. */
  language: string | null
  /** Mono, 16 kHz. */
  audio: Float32Array
}

export type TranscribeMsg =
  | { kind: 'download'; file: string; loaded: number; total: number }
  | { kind: 'progress'; done: number; total: number }
  | { kind: 'segment'; start: number; end: number; text: string }
  | { kind: 'done'; device: string }
  | { kind: 'error'; message: string }

const post = (m: TranscribeMsg) => (self as unknown as Worker).postMessage(m)

let loaded: { model: string; device: string; asr: AutomaticSpeechRecognitionPipeline } | null = null

// Per model: what fits in a browser. Small 8-bit files on the CPU; the large
// model with 4-bit weights.
const dtypes: Record<string, Record<string, string>> = {
  'onnx-community/whisper-large-v3-turbo': { encoder_model: 'q4', decoder_model_merged: 'q4' },
}

async function load(model: string) {
  if (loaded?.model === model) return loaded
  const progress_callback = (p: { status: string; file?: string; loaded?: number; total?: number }) => {
    if (p.status === 'progress' && p.file) post({ kind: 'download', file: p.file, loaded: p.loaded ?? 0, total: p.total ?? 0 })
  }
  const gpu = 'gpu' in navigator && (await (navigator as any).gpu.requestAdapter().catch(() => null))
  const tries: [string, Record<string, string> | string][] = []
  if (gpu) tries.push(['webgpu', dtypes[model] ?? { encoder_model: 'fp32', decoder_model_merged: 'q4' }])
  tries.push(['wasm', dtypes[model] ?? 'q8'])
  let last: unknown
  for (const [device, dtype] of tries) {
    try {
      const asr = (await pipeline('automatic-speech-recognition', model, {
        device: device as 'wasm' | 'webgpu',
        dtype: dtype as any,
        progress_callback,
      })) as AutomaticSpeechRecognitionPipeline
      loaded = { model, device, asr }
      return loaded
    } catch (e) {
      last = e
    }
  }
  throw last
}

// Whisper makes up text in silence, in German typically subtitle credits.
const HALLUCINATION = /untertitel|amara\.org|vielen dank (für|fürs) (zuschauen|zuhören)|swr \d|zdf|copyright|^\W*$/i

/** Loudness (RMS) of a stretch of audio. */
function rms(a: Float32Array, from: number, to: number) {
  let s = 0
  const i0 = Math.max(0, Math.floor(from)), i1 = Math.min(a.length, Math.ceil(to))
  for (let i = i0; i < i1; i++) s += a[i] * a[i]
  return i1 > i0 ? Math.sqrt(s / (i1 - i0)) : 0
}

const RATE = 16000
/** Pieces handed to Whisper at once (it splits them into 30 s windows itself). */
const BLOCK_S = 120
/** Quieter than this: nobody speaks (after normalising, see below). */
const QUIET = 0.01

self.onmessage = async (e: MessageEvent<TranscribeJob>) => {
  try {
    const { model, language, audio } = e.data
    const { asr, device } = await load(model)
    // Normalise: phones record at very different levels.
    let peak = 0
    for (let i = 0; i < audio.length; i += 4) peak = Math.max(peak, Math.abs(audio[i]))
    if (peak > 0 && peak < 0.5) for (let i = 0; i < audio.length; i++) audio[i] /= peak * 2
    const block = BLOCK_S * RATE
    const total = Math.ceil(audio.length / block)
    for (let b = 0; b < total; b++) {
      post({ kind: 'progress', done: b, total })
      const from = b * block
      const part = audio.subarray(from, Math.min(audio.length, from + block + RATE)) // 1 s overlap
      // Skip pieces in which nobody speaks: faster, and no made-up text.
      let loud = false
      for (let i = 0; i < part.length && !loud; i += RATE / 2) loud = rms(part, i, i + RATE / 2) > QUIET
      if (!loud) continue
      const out = (await asr(part, {
        language: language ?? undefined,
        task: 'transcribe',
        return_timestamps: true,
        chunk_length_s: 30,
        stride_length_s: 5,
      } as any)) as { text: string; chunks?: { timestamp: [number, number | null]; text: string }[] }
      for (const c of out.chunks ?? [{ timestamp: [0, part.length / RATE], text: out.text }]) {
        const start = from / RATE + c.timestamp[0]
        const end = from / RATE + (c.timestamp[1] ?? c.timestamp[0] + 2)
        const text = c.text.trim()
        // The overlap second belongs to the next block.
        if (b < total - 1 && c.timestamp[0] >= BLOCK_S) continue
        if (!text || HALLUCINATION.test(text)) continue
        if (rms(audio, start * RATE, end * RATE) < QUIET / 2) continue
        post({ kind: 'segment', start, end, text })
      }
    }
    post({ kind: 'progress', done: total, total })
    post({ kind: 'done', device })
  } catch (err) {
    post({ kind: 'error', message: (err as Error)?.message ?? String(err) })
  }
}
