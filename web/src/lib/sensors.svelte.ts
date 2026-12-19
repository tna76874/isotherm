// Phone sensors for the live view: orientation (gyro/accelerometer/compass),
// screen rotation and GPS. They tag measurements and photos; the screen
// rotation also turns the thermal image so it stays upright like the camera.

import { command } from './remote.svelte'

export interface Pose {
  /** Tilt forward/backward, degrees (−180..180); 90 = phone upright. */
  beta: number
  /** Tilt left/right, degrees (−90..90). */
  gamma: number
  /** Rotation about the vertical axis, degrees (0..360). */
  alpha: number
  /** Compass heading of the phone's back camera, degrees from north, if known. */
  heading: number | null
}

export interface Fix {
  lat: number
  lon: number
  /** Metres. */
  accuracy: number
  altitude: number | null
  time_ms: number
}

export const sensors = $state<{
  pose: Pose | null
  /** screen.orientation.angle: 0, 90, 180, 270. */
  screenAngle: number
  gps: Fix | null
  gpsOn: boolean
  gpsError: string
}>({ pose: null, screenAngle: 0, gps: null, gpsOn: false, gpsError: '' })

let started = false

/** Starts listening to orientation and screen rotation (once). */
export function startSensors() {
  if (started) return
  started = true
  // In the app Android itself says how the screen is turned: the WebView's
  // screen.orientation can stay at its first value when the app handles
  // rotation itself (it does, so a recording is not interrupted).
  const readAngle = () =>
    (sensors.screenAngle = window.IsothermAndroid?.screenRotation?.() ?? screen.orientation?.angle ?? 0)
  readAngle()
  screen.orientation?.addEventListener('change', readAngle)
  window.addEventListener('isotherm-rotation', readAngle)
  window.addEventListener('resize', readAngle)

  // Prefer the absolute event (alpha relative to north) where available.
  let absolute = false
  const onOrient = (e: DeviceOrientationEvent, isAbsolute: boolean) => {
    if (e.beta === null || e.gamma === null) return
    if (isAbsolute) absolute = true
    else if (absolute) return
    const alpha = e.alpha ?? 0
    const ios = (e as DeviceOrientationEvent & { webkitCompassHeading?: number }).webkitCompassHeading
    sensors.pose = {
      alpha: round(alpha),
      beta: round(e.beta),
      gamma: round(e.gamma),
      heading: ios !== undefined ? round(ios) : isAbsolute && e.alpha !== null ? backHeading(alpha, e.beta, e.gamma) : null,
    }
  }
  window.addEventListener('deviceorientationabsolute', (e) => onOrient(e as DeviceOrientationEvent, true))
  window.addEventListener('deviceorientation', (e) => onOrient(e, e.absolute))
}

const round = (v: number) => Math.round(v * 10) / 10

/**
 * Compass direction the back camera looks at, from the device orientation
 * (Z-X'-Y'' Euler angles, W3C). The camera looks along −Z of the device.
 */
function backHeading(alpha: number, beta: number, gamma: number): number {
  const d = Math.PI / 180
  const a = alpha * d, b = beta * d, g = gamma * d
  // −Z axis of the device in earth coordinates (x east, y north).
  const x = -(Math.cos(a) * Math.sin(g) + Math.sin(a) * Math.sin(b) * Math.cos(g))
  const y = -(Math.sin(a) * Math.sin(g) - Math.cos(a) * Math.sin(b) * Math.cos(g))
  const h = Math.atan2(x, y) / d
  return round((h + 360) % 360)
}

let watch: number | null = null

/** GPS on/off; Android asks for the location permission the first time. */
export function setGps(on: boolean) {
  if (command('gps', on)) return
  sensors.gpsOn = on
  sensors.gpsError = ''
  if (!on) {
    if (watch !== null) navigator.geolocation.clearWatch(watch)
    watch = null
    sensors.gps = null
    return
  }
  if (!('geolocation' in navigator)) {
    sensors.gpsError = 'GPS wird hier nicht unterstützt'
    return
  }
  watch = navigator.geolocation.watchPosition(
    (p) => {
      sensors.gpsError = ''
      sensors.gps = {
        lat: Math.round(p.coords.latitude * 1e7) / 1e7,
        lon: Math.round(p.coords.longitude * 1e7) / 1e7,
        accuracy: Math.round(p.coords.accuracy * 10) / 10,
        altitude: p.coords.altitude === null ? null : Math.round(p.coords.altitude * 10) / 10,
        time_ms: p.timestamp,
      }
    },
    (e) => (sensors.gpsError = e.code === e.PERMISSION_DENIED ? 'Standort nicht freigegeben' : e.message),
    { enableHighAccuracy: true, maximumAge: 5000 },
  )
}

/** What is stored with a marker or a sensor log line. */
export function sensorRecord(extra: Record<string, unknown> = {}) {
  return {
    time_ms: Date.now(),
    screen_angle: sensors.screenAngle,
    pose: sensors.pose,
    gps: sensors.gps,
    ...extra,
  }
}

/** One caption line for photos. */
export function sensorCaption(): string {
  const parts: string[] = []
  const g = sensors.gps
  if (g) parts.push(`${g.lat.toFixed(6)}, ${g.lon.toFixed(6)} ±${Math.round(g.accuracy)} m`)
  const p = sensors.pose
  if (p) {
    if (p.heading !== null) parts.push(`Richtung ${Math.round(p.heading)}°`)
    parts.push(`Neigung ${Math.round(p.beta - 90)}°/${Math.round(p.gamma)}°`)
  }
  return parts.join('   ')
}
