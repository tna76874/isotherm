// Turning a sound track into text with a Whisper pipeline of transformers.js.
// Used by the browser (transcribe.worker.ts) and by batch/ (Node).

/** The speech recognition pipeline, as far as it is used here. */
export type Asr = (audio: Float32Array, options: Record<string, unknown>) => Promise<unknown>

export interface Heard {
  /** Seconds from the start of the track. */
  start: number
  end: number
  text: string
}

/** Whether a track gave real text. Whisper hears a word or two even in plain noise. */
export const understood = (segments: { text: string }[]) =>
  segments.reduce((n, s) => n + (s.text.match(/[\p{L}\p{N}]+/gu)?.length ?? 0), 0) >= 3

// Per model: what runs on an ordinary processor. Small models in 8 bits; the
// large one with 4-bit weights.
export const CPU_TYPES: Record<string, Record<string, string>> = {
  'onnx-community/whisper-large-v3-turbo': { encoder_model: 'q4', decoder_model_merged: 'q4' },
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

/** Transcribes mono audio with 16 kHz (which is normalised in place). */
export async function hear(
  asr: Asr,
  audio: Float32Array,
  language: string | null,
  on: { progress: (done: number, total: number) => void; segment: (s: Heard) => void },
) {
  // Normalise: phones record at very different levels.
  let peak = 0
  for (let i = 0; i < audio.length; i += 4) peak = Math.max(peak, Math.abs(audio[i]))
  if (peak > 0 && peak < 0.5) for (let i = 0; i < audio.length; i++) audio[i] /= peak * 2
  const block = BLOCK_S * RATE
  const total = Math.ceil(audio.length / block)
  for (let b = 0; b < total; b++) {
    on.progress(b, total)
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
    })) as { text: string; chunks?: { timestamp: [number, number | null]; text: string }[] }
    for (const c of out.chunks ?? [{ timestamp: [0, part.length / RATE], text: out.text }]) {
      const start = from / RATE + c.timestamp[0]
      const end = from / RATE + (c.timestamp[1] ?? c.timestamp[0] + 2)
      const text = c.text.trim()
      // The overlap second belongs to the next block.
      if (b < total - 1 && c.timestamp[0] >= BLOCK_S) continue
      if (!text || HALLUCINATION.test(text)) continue
      if (rms(audio, start * RATE, end * RATE) < QUIET / 2) continue
      on.segment({ start, end, text })
    }
  }
  on.progress(total, total)
}
