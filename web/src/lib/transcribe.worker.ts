// Speech to text with a local Whisper model (transformers.js / ONNX Runtime),
// off the main thread. The model is downloaded once from Hugging Face and then
// kept in the browser's cache; the audio never leaves the device.

import { env, pipeline, type AutomaticSpeechRecognitionPipeline } from '@huggingface/transformers'
import { CPU_TYPES, hear, type Asr } from './whisper'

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

async function load(model: string) {
  if (loaded?.model === model) return loaded
  const progress_callback = (p: { status: string; file?: string; loaded?: number; total?: number }) => {
    if (p.status === 'progress' && p.file) post({ kind: 'download', file: p.file, loaded: p.loaded ?? 0, total: p.total ?? 0 })
  }
  const gpu = 'gpu' in navigator && (await (navigator as any).gpu.requestAdapter().catch(() => null))
  const tries: [string, Record<string, string> | string][] = []
  if (gpu) tries.push(['webgpu', CPU_TYPES[model] ?? { encoder_model: 'fp32', decoder_model_merged: 'q4' }])
  tries.push(['wasm', CPU_TYPES[model] ?? 'q8'])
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

self.onmessage = async (e: MessageEvent<TranscribeJob>) => {
  try {
    const { model, language, audio } = e.data
    const { asr, device } = await load(model)
    await hear(asr as unknown as Asr, audio, language, {
      progress: (done, total) => post({ kind: 'progress', done, total }),
      segment: (s) => post({ kind: 'segment', ...s }),
    })
    post({ kind: 'done', device })
  } catch (err) {
    post({ kind: 'error', message: (err as Error)?.message ?? String(err) })
  }
}
