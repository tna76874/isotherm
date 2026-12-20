// Wire format ISO1, see crates/isotherm-core/src/lib.rs (mod wire).

export const RAW_PER_KELVIN = 64

export interface Frame {
  width: number
  height: number
  seq: number
  timeMs: number
  raw: Uint16Array
}

export function parseFrame(buf: ArrayBuffer): Frame | null {
  if (buf.byteLength < 24) return null
  const dv = new DataView(buf)
  if (dv.getUint32(0, false) !== 0x49534f31) return null // "ISO1"
  const width = dv.getUint16(4, true)
  const height = dv.getUint16(6, true)
  const seq = dv.getUint32(8, true)
  const timeMs = Number(dv.getBigUint64(16, true))
  if (buf.byteLength !== 24 + width * height * 2) return null
  return { width, height, seq, timeMs, raw: new Uint16Array(buf, 24, width * height) }
}

/** Picture of the thermal camera's own visual camera (FLIR ONE), sent after its frame. */
export interface Picture {
  seq: number
  timeMs: number
  jpeg: Uint8Array
}

/** `ISJ1`, u32 seq, u64 time (ms), JPEG; see capture::picture_packet. */
export function parsePicture(buf: ArrayBuffer): Picture | null {
  if (buf.byteLength < 18) return null
  const dv = new DataView(buf)
  if (dv.getUint32(0, false) !== 0x49534a31) return null // "ISJ1"
  return { seq: dv.getUint32(4, true), timeMs: Number(dv.getBigUint64(8, true)), jpeg: new Uint8Array(buf, 16) }
}

export const toC = (raw: number) => raw / RAW_PER_KELVIN - 273.15
export const fromC = (c: number) => Math.round((c + 273.15) * RAW_PER_KELVIN)

export interface Spot {
  x: number
  y: number
  raw: number
}

export interface Stats {
  min: Spot
  max: Spot
  center: Spot
  meanRaw: number
  /** 1st/99th percentile, used for a stable automatic range. */
  p1: number
  p99: number
  /** Quartiles: the middle half of the values lies in between. */
  p25: number
  p75: number
}

export function stats(f: Frame): Stats {
  const { raw, width, height } = f
  let min = 65535, max = 0, imin = 0, imax = 0, sum = 0
  for (let i = 0; i < raw.length; i++) {
    const v = raw[i]
    if (v < min) { min = v; imin = i }
    if (v > max) { max = v; imax = i }
    sum += v
  }
  // Histogram percentiles over the occupied range (raw units are 1/64 K).
  const span = max - min + 1
  const hist = new Uint32Array(Math.min(span, 4096))
  const scale = hist.length / span
  for (let i = 0; i < raw.length; i++) hist[Math.floor((raw[i] - min) * scale)]++
  const pct = (q: number) => {
    const target = q * raw.length
    let acc = 0
    for (let b = 0; b < hist.length; b++) {
      acc += hist[b]
      if (acc >= target) return min + b / scale
    }
    return max
  }
  const cx = width >> 1, cy = height >> 1
  const spot = (i: number): Spot => ({ x: i % width, y: Math.floor(i / width), raw: raw[i] })
  return {
    min: spot(imin),
    max: spot(imax),
    center: { x: cx, y: cy, raw: raw[cy * width + cx] },
    meanRaw: sum / raw.length,
    p1: pct(0.01),
    p99: pct(0.99),
    p25: pct(0.25),
    p75: pct(0.75),
  }
}
