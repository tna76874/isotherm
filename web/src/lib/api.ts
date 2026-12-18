export interface CameraStatus {
  connected: boolean
  device: string | null
  card: string | null
  bus: string | null
  frames: number
  fps: number
  error: string | null
}

export interface CorrectionStatus {
  available: boolean
  enabled: boolean
  created_ms: number | null
  frames: number | null
  smooth_radius: number | null
  halo_span_celsius: number | null
  residual_std_celsius: number | null
  scene_celsius: number | null
  calibrating: [number, number] | null
}

export interface RecordingStatus {
  id: string
  name: string
  started_ms: number
  frames: number
  bytes: number
  dropped: number
  markers: number
  record_every: number
  error: string | null
}

export interface Status {
  camera: CameraStatus
  correction: CorrectionStatus
  recording: RecordingStatus | null
}

export interface SessionMeta {
  id: string
  name: string
  notes: string
  started: string
  started_ms: number
  ended: string | null
  ended_ms: number | null
  frames: number
  bytes: number
  dropped: number
  markers: number
  record_every: number
}

export interface Marker {
  time_ms: number
  time: string
  seq: number
  label: string
  note: string
  kind: string
}

export interface CalibrationReport {
  frames: number
  scene_celsius: number
  halo_span_celsius: number
  residual_std_celsius: number
  temporal_std_celsius: number
  problems: string[]
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const r = await fetch(path, {
    method,
    headers: body === undefined ? {} : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const data = await r.json().catch(() => ({}))
  if (!r.ok) throw new Error(data.error ?? `${r.status} ${r.statusText}`)
  return data as T
}

export const api = {
  status: () => call<Status>('GET', '/api/status'),
  calibrate: (frames = 100, radius = 6) => call<CalibrationReport>('POST', '/api/calibrate', { frames, radius }),
  setCorrection: (enabled: boolean) => call<CorrectionStatus>('POST', '/api/correction', { enabled }),
  clearCorrection: () => call<CorrectionStatus>('DELETE', '/api/correction'),
  startSession: (name: string, notes: string, every: number) =>
    call<SessionMeta>('POST', '/api/session/start', { name, notes, every }),
  stopSession: () => call<SessionMeta>('POST', '/api/session/stop'),
  marker: (label: string, kind: string, note = '') => call<Marker>('POST', '/api/session/marker', { label, kind, note }),
  sessions: () => call<SessionMeta[]>('GET', '/api/sessions'),
  session: (id: string) => call<{ session: SessionMeta; markers: Marker[] }>('GET', `/api/sessions/${encodeURIComponent(id)}`),
}
