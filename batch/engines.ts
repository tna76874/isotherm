// The programs that listen and read, for Node: Whisper and PP-OCR on ONNX
// Runtime, ffmpeg for sound, sharp for pictures. Models are fetched once into
// ISOTHERM_MODELLE.

import { execFile } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import * as ort from 'onnxruntime-node'
import sharp from 'sharp'
import { env, pipeline } from '@huggingface/transformers'
import { CPU_TYPES, type Asr } from '../web/src/lib/whisper.ts'
import { DET_URL, REC_URL, type Nets, type Pixels } from '../web/src/lib/ppocr.ts'

export const MODELS: Record<string, { id: string }> = {
  schnell: { id: 'onnx-community/whisper-base' },
  genau: { id: 'onnx-community/whisper-small' },
  'sehr-genau': { id: 'onnx-community/whisper-large-v3-turbo' },
}

const store = path.resolve(process.env.ISOTHERM_MODELLE ?? path.join(import.meta.dirname, 'modelle'))

let asr: Promise<Asr> | null = null
export function whisper(model: { id: string }, progress: (s: string) => void): Promise<Asr> {
  env.allowLocalModels = false
  env.cacheDir = store
  const files = new Map<string, [number, number]>()
  return (asr ??= pipeline('automatic-speech-recognition', model.id, {
    device: 'cpu',
    dtype: (CPU_TYPES[model.id] ?? 'q8') as unknown as 'q8',
    progress_callback: (p: { status: string; file?: string; loaded?: number; total?: number }) => {
      if (p.status !== 'progress' || !p.file) return
      files.set(p.file, [p.loaded ?? 0, p.total ?? 0])
      const [l, t] = [...files.values()].reduce((a, b) => [a[0] + b[0], a[1] + b[1]], [0, 0])
      progress(`Sprachmodell laden (einmalig): ${Math.round(l / 1e6)} von ${Math.round(t / 1e6)} MB`)
    },
  }) as unknown as Promise<Asr>)
}

async function fetched(url: string): Promise<string> {
  const file = path.join(store, 'ppocr', `${url.split('/')[4]}.onnx`)
  if (!fs.existsSync(file)) {
    const r = await fetch(url)
    if (!r.ok) throw new Error(`Modell nicht geladen (HTTP ${r.status})`)
    fs.mkdirSync(path.dirname(file), { recursive: true })
    fs.writeFileSync(`${file}.tmp`, Buffer.from(await r.arrayBuffer()))
    fs.renameSync(`${file}.tmp`, file)
  }
  return file
}

let nets: Promise<Nets> | null = null
export function ocrNets(progress: (s: string) => void): Promise<Nets> {
  return (nets ??= (async () => {
    progress('Lesemodell laden (einmalig, 13 MB) …')
    const open = async (url: string) => ort.InferenceSession.create(await fetched(url), { graphOptimizationLevel: 'all', logSeverityLevel: 3 })
    const [det, rec] = await Promise.all([open(DET_URL), open(REC_URL)])
    const run = async (s: ort.InferenceSession, input: Float32Array, dims: number[]) =>
      (await s.run({ [s.inputNames[0]]: new ort.Tensor('float32', input, dims) }))[s.outputNames[0]]
    return {
      det: async (i, dims) => (await run(det, i, dims)).data as Float32Array,
      rec: async (i, dims) => {
        const o = await run(rec, i, dims)
        return { data: o.data as Float32Array, steps: o.dims[1], chars: o.dims[2] }
      },
    } satisfies Nets
  })())
}

export async function pixels(jpeg: Buffer, width: number, height: number): Promise<Pixels> {
  const { data, info } = await sharp(jpeg)
    .resize(width, height, { fit: 'fill' })
    .toColourspace('srgb')
    .removeAlpha()
    .raw()
    .toBuffer({ resolveWithObject: true })
  if (info.channels !== 3) throw new Error(`unerwartetes Bildformat (${info.channels} Kanäle)`)
  return { data, width: info.width, height: info.height, channels: 3 }
}

/** Sound track as mono with 16 kHz. */
export async function decodeAudio(file: string): Promise<Float32Array> {
  const { default: ffmpeg } = await import('@ffmpeg-installer/ffmpeg')
  const run = (program: string) =>
    new Promise<Buffer>((ok, no) =>
      execFile(
        program,
        ['-v', 'error', '-nostdin', '-i', file, '-vn', '-ac', '1', '-ar', '16000', '-f', 'f32le', '-'],
        { encoding: 'buffer', maxBuffer: 2 ** 31 },
        (e, out, err) => (e ? no(Object.assign(new Error(err.toString().trim().split('\n').at(-1) || e.message), { code: e.code })) : ok(out)),
      ),
    )
  // The one of the system is newer, if there is one.
  const out = await run('ffmpeg').catch((e) => {
    if (e.code === 'ENOENT') return run(ffmpeg.path)
    throw e
  })
  if (out.length < 4) throw new Error(`${path.basename(file)} enthält keinen Ton`)
  return new Float32Array(new Uint8Array(out).buffer, 0, out.length >> 2)
}
