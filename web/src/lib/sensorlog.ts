// The sensor readings of a measurement (motion.csv, see motion.svelte.ts and
// SensorLogger.kt) in memory: fed piece by piece, then asked for the curve of a
// time range or for the values at one moment. Runs in sensorlog.worker.ts.

/** Values per reading in the file. */
const N = 5

class Column {
  n = 0
  t = new Float64Array(256)
  v = new Float32Array(256 * N)
  sorted = true
  /** Which of the five values ever held a number. */
  used = [false, false, false, false, false]
  add(t: number, f: string[]) {
    if (this.n === this.t.length) {
      const nt = new Float64Array(this.n * 2), nv = new Float32Array(this.n * 2 * N)
      nt.set(this.t)
      nv.set(this.v)
      this.t = nt
      this.v = nv
    }
    if (this.n && t < this.t[this.n - 1]) this.sorted = false
    this.t[this.n] = t
    for (let i = 0; i < N; i++) {
      const s = f[2 + i]
      const x = s ? Number(s) : NaN
      this.v[this.n * N + i] = x
      if (!Number.isNaN(x)) this.used[i] = true
    }
    this.n++
  }
  sort() {
    if (this.sorted) return
    const ix = Array.from({ length: this.n }, (_, i) => i).sort((a, b) => this.t[a] - this.t[b])
    const t = new Float64Array(this.n), v = new Float32Array(this.n * N)
    ix.forEach((from, to) => {
      t[to] = this.t[from]
      v.set(this.v.subarray(from * N, from * N + N), to * N)
    })
    this.t = t
    this.v = v
    this.sorted = true
  }
  /** Number of readings before time t. */
  before(t: number) {
    let a = 0, b = this.n
    while (a < b) {
      const m = (a + b) >> 1
      if (this.t[m] < t) a = m + 1
      else b = m
    }
    return a
  }
}

export interface SensorSummary {
  sensor: string
  count: number
  /** Readings per second. */
  hz: number
  channels: number
}

export interface SensorCurve {
  sensor: string
  times: number[]
  /** Per channel: mean, smallest and largest value of each piece of time. */
  mean: (number | null)[][]
  lo: (number | null)[][]
  hi: (number | null)[][]
}

export class SensorLog {
  private cols = new Map<string, Column>()
  private rest = ''

  push(text: string) {
    const lines = (this.rest + text).split('\n')
    this.rest = lines.pop()!
    for (const l of lines) this.line(l)
  }
  end() {
    // A last line without line end was cut off.
    this.rest = ''
    for (const c of this.cols.values()) c.sort()
  }
  private line(l: string) {
    const f = l.split(',')
    const t = Number(f[0])
    if (f.length < 7 || !f[1] || !Number.isFinite(t) || t <= 0) return // header, broken line
    let c = this.cols.get(f[1])
    if (!c) this.cols.set(f[1], (c = new Column()))
    c.add(t, f)
  }

  summary(): SensorSummary[] {
    return [...this.cols].map(([sensor, c]) => {
      const s = (c.t[c.n - 1] - c.t[0]) / 1000
      return { sensor, count: c.n, hz: s > 0 ? (c.n - 1) / s : 0, channels: c.used.lastIndexOf(true) + 1 }
    })
  }

  /** The curves between from and to in at most n pieces of time. */
  curves(from: number, to: number, n: number): SensorCurve[] {
    const step = Math.max(1, (to - from) / n)
    return [...this.cols].map(([sensor, c]) => {
      const ch = c.used.lastIndexOf(true) + 1
      const out: SensorCurve = { sensor, times: [], mean: [], lo: [], hi: [] }
      for (let k = 0; k < ch; k++) out.mean.push([]), out.lo.push([]), out.hi.push([])
      let i = c.before(from)
      const end = c.before(to + 1)
      while (i < end) {
        const bin = Math.floor((c.t[i] - from) / step)
        const a = i
        while (i < end && Math.floor((c.t[i] - from) / step) === bin) i++
        out.times.push((c.t[a] + c.t[i - 1]) / 2)
        for (let k = 0; k < ch; k++) {
          let s = 0, m = 0, lo = Infinity, hi = -Infinity
          for (let j = a; j < i; j++) {
            const x = c.v[j * N + k]
            if (Number.isNaN(x)) continue
            s += x
            m++
            if (x < lo) lo = x
            if (x > hi) hi = x
          }
          out.mean[k].push(m ? s / m : null)
          out.lo[k].push(m ? lo : null)
          out.hi[k].push(m ? hi : null)
        }
      }
      return out
    })
  }

  /** The last reading of every sensor at time t, with its age in ms. */
  at(t: number): Record<string, { v: (number | null)[]; age: number }> {
    const out: Record<string, { v: (number | null)[]; age: number }> = {}
    for (const [sensor, c] of this.cols) {
      const i = c.before(t + 1) - 1
      if (i < 0) continue
      const v = Array.from(c.v.subarray(i * N, i * N + c.used.lastIndexOf(true) + 1), (x) => (Number.isNaN(x) ? null : x))
      out[sensor] = { v, age: t - c.t[i] }
    }
    return out
  }
}

/** Splits one CSV line; quotes as in frames.csv. */
export function csvLine(l: string): string[] {
  if (!l.includes('"')) return l.split(',')
  const out: string[] = []
  let cur = '', q = false
  for (let i = 0; i < l.length; i++) {
    const c = l[i]
    if (q) {
      if (c === '"' && l[i + 1] === '"') (cur += '"'), i++
      else if (c === '"') q = false
      else cur += c
    } else if (c === '"') q = true
    else if (c === ',') out.push(cur), (cur = '')
    else cur += c
  }
  out.push(cur)
  return out
}

/** Numeric columns of frames.csv by name; empty cells are null. */
export function frameColumns(text: string): Record<string, (number | null)[]> {
  const lines = text.split('\n')
  const names = csvLine(lines[0] ?? '')
  const out: Record<string, (number | null)[]> = Object.fromEntries(names.map((n) => [n, []]))
  for (const l of lines.slice(1)) {
    if (!l) continue
    const f = csvLine(l)
    names.forEach((n, i) => {
      const x = f[i] ? Number(f[i]) : NaN
      out[n].push(Number.isFinite(x) ? x : null)
    })
  }
  return out
}

/**
 * How far the device is turned about the camera's line of sight: 0° upright,
 * ±90° on its side (positive: top to the left). From pitch and roll as Android
 * defines them, where roll alone jumps for a phone held upright. Unknown when
 * the camera looks nearly straight up or down.
 */
export function deviceTurn(pitch: number | null | undefined, roll: number | null | undefined): number | null {
  if (pitch == null || roll == null) return null
  const d = Math.PI / 180
  // Earth's up in device axes: x to the right, y to the top.
  const x = -Math.sin(roll * d) * Math.cos(pitch * d), y = -Math.sin(pitch * d)
  return Math.hypot(x, y) < 0.35 ? null : Math.round((Math.atan2(x, y) / d) * 10) / 10 + 0
}

/** At most max rows, evenly; a compass crossing north (359° → 0°) breaks the line instead of drawing across. */
export function thin(values: (number | null)[], max: number, circular = false): (number | null)[] {
  const step = Math.max(1, Math.ceil(values.length / max))
  const out: (number | null)[] = []
  let last: number | null = null
  for (let i = 0; i < values.length; i += step) {
    const v = values[i]
    out.push(circular && v != null && last != null && Math.abs(v - last) > 180 ? null : v)
    last = v
  }
  return out
}

export interface GpsFix {
  t: number
  lat: number
  lon: number
  accuracy: number | null
  altitude: number | null
}

/** GPS positions from sensors.jsonl, each one once. */
export function gpsTrack(jsonl: string): GpsFix[] {
  const out: GpsFix[] = []
  let seen: unknown
  for (const l of jsonl.split('\n')) {
    try {
      const v = JSON.parse(l), g = v.gps
      if (typeof g?.lat !== 'number' || typeof g?.lon !== 'number') continue
      const key = g.time_ms ?? `${g.lat},${g.lon}`
      if (key === seen) continue
      seen = key
      out.push({ t: v.server_ms ?? v.time_ms, lat: g.lat, lon: g.lon, accuracy: g.accuracy ?? null, altitude: g.altitude ?? null })
    } catch {
      /* empty or cut off */
    }
  }
  return out
}

/** Track in metres east/north of its first point, and its length. */
export function trackMetres(p: GpsFix[]) {
  const R = 6371000, d = Math.PI / 180
  const xy = p.map((f) => [(f.lon - p[0].lon) * d * R * Math.cos(p[0].lat * d), (f.lat - p[0].lat) * d * R] as [number, number])
  let length = 0
  for (let i = 1; i < xy.length; i++) length += Math.hypot(xy[i][0] - xy[i - 1][0], xy[i][1] - xy[i - 1][1])
  return { xy, length }
}
