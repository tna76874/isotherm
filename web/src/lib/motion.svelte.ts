// All motion and environment sensors during a measurement, so the recording
// shows how the device was held, turned and carried (and e.g. which floor).
//
// In the Android app the app records natively (SensorLogger.kt: every sensor
// the phone has, also with the screen off). Elsewhere this page records what
// the browser offers, in the same format:
//
//   motion.csv    time_ms,sensor,v0,v1,v2,v3,v4,accuracy
//   sensors.json  which sensors there are, units, axes
//
// The server derives frames.csv (one row per thermal frame) from it when the
// measurement ends.

export const motion = $state({ active: false, sensors: [] as string[], error: '' })

const bridge = () => (window.IsothermAndroid?.sensorsStart ? window.IsothermAndroid : null)

let rows: string[] = []
let timer: ReturnType<typeof setInterval> | undefined
let stopFns: (() => void)[] = []
const last = new Map<string, number>()
let flushing: Promise<void> = Promise.resolve()

const num = (v: number | null | undefined) => (v == null || !Number.isFinite(v) ? '' : String(Math.round(v * 1e5) / 1e5))

/** One reading; at most `hz` per second and sensor. */
function row(sensor: string, values: (number | null | undefined)[], hz = 50) {
  const t = Date.now()
  if (t - (last.get(sensor) ?? 0) < 1000 / hz / 1.5) return
  last.set(sensor, t)
  const v = [0, 1, 2, 3, 4].map((i) => num(values[i]))
  rows.push(`${t},${sensor},${v.join(',')},`)
}

function flush() {
  if (!rows.length) return flushing
  const body = rows.join('\n') + '\n'
  rows = []
  flushing = flushing.then(() =>
    fetch('/api/session/motion', { method: 'POST', body }).then(
      (r) => void (r.ok || r.status === 409 || (motion.error = `Sensordaten: HTTP ${r.status}`)),
      () => {},
    ),
  )
  return flushing
}

type Info = { unit: string; values: string; source: string }

/** Units and meaning of what this page can record. */
const INFO: Record<string, Omit<Info, 'source'>> = {
  accelerometer: { unit: 'm/s²', values: 'x,y,z (device axes, includes gravity)' },
  linear_acceleration: { unit: 'm/s²', values: 'x,y,z (device axes, without gravity)' },
  gravity: { unit: 'm/s²', values: 'x,y,z (device axes)' },
  gyroscope: { unit: 'rad/s', values: 'x,y,z (device axes, counter-clockwise positive)' },
  magnetometer: { unit: 'µT', values: 'x,y,z (device axes)' },
  rotation_vector: { unit: '1', values: 'x,y,z,w quaternion device→earth (x east, y north, z up)' },
  game_rotation_vector: { unit: '1', values: 'x,y,z,w quaternion like rotation_vector, but not relative to north (heading drifts)' },
  light: { unit: 'lx', values: 'ambient light' },
}
/** Sensors that delivered readings, and from where. */
const seen = new Map<string, string>()
/** Sensors the Generic Sensor API delivers: the events are not used for them. */
const viaApi = new Set<string>()

/** Generic Sensor API (Chrome & Co.), where the device has it. */
function generic() {
  const w = window as unknown as Record<string, any>
  const use = (cls: string, sensor: string, read: (s: any) => (number | null)[], hz = 50) => {
    if (typeof w[cls] !== 'function') return
    try {
      const s = new w[cls]({ frequency: hz })
      s.addEventListener('reading', () => {
        viaApi.add(sensor)
        seen.set(sensor, cls)
        row(sensor, read(s), hz)
      })
      s.addEventListener('error', () => {})
      s.start()
      stopFns.push(() => s.stop())
    } catch {
      /* not allowed or not there */
    }
  }
  use('Accelerometer', 'accelerometer', (s) => [s.x, s.y, s.z])
  use('LinearAccelerationSensor', 'linear_acceleration', (s) => [s.x, s.y, s.z])
  use('GravitySensor', 'gravity', (s) => [s.x, s.y, s.z])
  use('Gyroscope', 'gyroscope', (s) => [s.x, s.y, s.z])
  use('Magnetometer', 'magnetometer', (s) => [s.x, s.y, s.z], 20)
  use('AbsoluteOrientationSensor', 'rotation_vector', (s) => s.quaternion ?? [])
  use('AmbientLightSensor', 'light', (s) => [s.illuminance], 5)
}

/** Quaternion device→earth from W3C device orientation (Z-X'-Y'' Euler, degrees). */
function quaternion(alpha: number, beta: number, gamma: number): number[] {
  const d = Math.PI / 360
  const cz = Math.cos(alpha * d), sz = Math.sin(alpha * d)
  const cx = Math.cos(beta * d), sx = Math.sin(beta * d)
  const cy = Math.cos(gamma * d), sy = Math.sin(gamma * d)
  return [
    sx * cy * cz - cx * sy * sz,
    cx * sy * cz + sx * cy * sz,
    cx * cy * sz + sx * sy * cz,
    cx * cy * cz - sx * sy * sz,
  ]
}

/** Device motion / orientation events (phone browsers), for what the Generic Sensor API does not give. */
function events() {
  const ev = (sensor: string, values: (number | null | undefined)[], source: string) => {
    if (viaApi.has(sensor) || values.every((v) => v == null)) return
    seen.set(sensor, source)
    row(sensor, values)
  }
  const onMotion = (e: DeviceMotionEvent) => {
    const g = e.accelerationIncludingGravity, a = e.acceleration, r = e.rotationRate
    const rad = Math.PI / 180
    if (g) ev('accelerometer', [g.x, g.y, g.z], 'DeviceMotionEvent')
    if (a) ev('linear_acceleration', [a.x, a.y, a.z], 'DeviceMotionEvent')
    // rotationRate is in °/s: beta about x, gamma about y, alpha about z.
    if (r && r.alpha != null) ev('gyroscope', [(r.beta ?? 0) * rad, (r.gamma ?? 0) * rad, r.alpha * rad], 'DeviceMotionEvent')
  }
  // Prefer the event relative to north where the browser has it.
  let absolute = false
  const orient = (e: DeviceOrientationEvent, abs: boolean) => {
    if (e.alpha == null || e.beta == null || e.gamma == null) return
    if (abs) absolute = true
    else if (absolute) return
    ev(abs ? 'rotation_vector' : 'game_rotation_vector', quaternion(e.alpha, e.beta, e.gamma), 'DeviceOrientationEvent')
  }
  const absOrient = (e: Event) => orient(e as DeviceOrientationEvent, true)
  const onOrient = (e: DeviceOrientationEvent) => orient(e, e.absolute)
  window.addEventListener('devicemotion', onMotion)
  window.addEventListener('deviceorientationabsolute', absOrient)
  window.addEventListener('deviceorientation', onOrient)
  stopFns.push(() => {
    window.removeEventListener('devicemotion', onMotion)
    window.removeEventListener('deviceorientationabsolute', absOrient)
    window.removeEventListener('deviceorientation', onOrient)
  })
}

/** sensors.json: the sensors that delivered readings. */
function postInfo() {
  const sensors = [...seen].map(([sensor, source]) => ({ sensor, ...INFO[sensor], source }))
  motion.sensors = sensors.map((x) => x.sensor)
  return fetch('/api/session/motion-info', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      source: 'browser',
      device: navigator.userAgent,
      axes: 'Device axes: x to the right, y to the top, z out of the screen (towards the viewer), with the device held upright. The back camera looks along −z.',
      sensors,
    }),
  }).catch(() => {})
}

/** After a reload of the page during a measurement: the browser goes on (the app never stopped). */
export function resumeMotion(sessionId: string) {
  if (!bridge() && !motion.active) startMotion(sessionId)
}

/** Starts recording the sensors for the running measurement. */
export async function startMotion(sessionId: string) {
  if (motion.active) return
  motion.error = ''
  const b = bridge()
  if (b) {
    const r = b.sensorsStart!(sessionId)
    if (r) motion.error = r
    else motion.active = true
    return
  }
  seen.clear()
  viaApi.clear()
  generic()
  events()
  motion.active = true
  let ticks = 0
  timer = setInterval(() => {
    flush()
    // Every 10 s, so a measurement that is never ended still says what it has.
    if (++ticks % 10 === 3) postInfo()
  }, 1000)
}

/** Ends it; resolves when everything is stored. */
export async function stopMotion() {
  const b = bridge()
  // The app may still record from before a reload of this page.
  if (b) {
    motion.active = false
    return b.sensorsStop?.()
  }
  if (!motion.active) return
  motion.active = false
  clearInterval(timer)
  stopFns.forEach((f) => f())
  stopFns = []
  await flush()
  await postInfo()
}
