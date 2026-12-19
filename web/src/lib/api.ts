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
  disk: { free: number; total: number } | null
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
  camera?: { device: string | null; card: string | null }
  flatfields?: { from_seq: number; file: string }[]
}

export interface Timeline {
  frames: number
  index: number[]
  time_ms: number[]
  min: number[]
  max: number[]
  mean: number[]
}

export interface TrackRoi {
  kind: 'spot' | 'rect'
  x: number
  y: number
  r?: number
  w?: number
  h?: number
  follow?: boolean
}

export interface TrackSeries {
  min: (number | null)[]
  max: (number | null)[]
  mean: (number | null)[]
  x: (number | null)[]
  y: (number | null)[]
}

export interface TrackResult {
  index: number[]
  time_ms: number[]
  series: TrackSeries[]
}

export interface Marker {
  time_ms: number
  time: string
  seq: number
  label: string
  note: string
  kind: string
  /** Phone sensors at that moment (see sensors.svelte.ts). */
  sensors?: Record<string, unknown>
  /** Voice note (kind "voice"): file in the session, length. */
  audio?: string
  duration_ms?: number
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

/**
 * Uploads a measurement archive (.tar from "Rohdaten"); XHR for the progress.
 * Resolves with the new session id.
 */
export function importSession(file: File, onProgress: (fraction: number) => void): Promise<string> {
  return new Promise((resolve, reject) => {
    const x = new XMLHttpRequest()
    x.open('POST', '/api/sessions/import')
    x.setRequestHeader('Content-Type', 'application/x-tar')
    x.upload.onprogress = (e) => e.lengthComputable && onProgress(e.loaded / e.total)
    x.onload = () => {
      let body: { id?: string; error?: string } = {}
      try {
        body = JSON.parse(x.responseText)
      } catch {
        /* not JSON */
      }
      if (x.status >= 200 && x.status < 300 && body.id) resolve(body.id)
      else reject(new Error(body.error ?? `Import fehlgeschlagen (HTTP ${x.status})`))
    }
    x.onerror = () => reject(new Error('Verbindung zum Server unterbrochen'))
    x.send(file)
  })
}

/** URL of a media file of a session (sound track, camera video, camera.jsonl). */
export const mediaUrl = (id: string, name: string) =>
  `/api/sessions/${encodeURIComponent(id)}/files/${encodeURIComponent(name)}`

export const api = {
  status: () => call<Status>('GET', '/api/status'),
  calibrate: (frames = 100, radius = 6) => call<CalibrationReport>('POST', '/api/calibrate', { frames, radius }),
  setCorrection: (enabled: boolean) => call<CorrectionStatus>('POST', '/api/correction', { enabled }),
  clearCorrection: () => call<CorrectionStatus>('DELETE', '/api/correction'),
  startSession: (name: string, notes: string, every: number) =>
    call<SessionMeta>('POST', '/api/session/start', { name, notes, every }),
  stopSession: () => call<SessionMeta>('POST', '/api/session/stop'),
  marker: (label: string, kind: string, note = '', sensors?: Record<string, unknown>) =>
    call<Marker>('POST', '/api/session/marker', { label, kind, note, sensors }),
  sensors: (data: Record<string, unknown>) => call<void>('POST', '/api/session/sensors', data),
  sessions: () => call<SessionMeta[]>('GET', '/api/sessions'),
  updateSession: (id: string, patch: { name?: string; notes?: string }) =>
    call<SessionMeta>('PATCH', `/api/sessions/${encodeURIComponent(id)}`, patch),
  deleteSession: (id: string) => call<unknown>('DELETE', `/api/sessions/${encodeURIComponent(id)}`),
  timeline: (id: string, max = 1500) => call<Timeline>('GET', `/api/sessions/${encodeURIComponent(id)}/timeline?max=${max}`),
  track: (id: string, req: { rois: TrackRoi[]; from?: number; to?: number; max_samples?: number; corrected?: boolean }) =>
    call<TrackResult>('POST', `/api/sessions/${encodeURIComponent(id)}/track`, req),
  analysis: (id: string) => call<Record<string, unknown>>('GET', `/api/sessions/${encodeURIComponent(id)}/analysis`),
  putAnalysis: (id: string, data: unknown) => call<unknown>('PUT', `/api/sessions/${encodeURIComponent(id)}/analysis`, data),
  frameUrl: (id: string, index: number, raw = false) =>
    `/api/sessions/${encodeURIComponent(id)}/frames/${index}${raw ? '?raw=1' : ''}`,
  downloadUrl: (id: string) => `/api/sessions/${encodeURIComponent(id)}/download`,
  session: (id: string) => call<{ session: SessionMeta; markers: Marker[] }>('GET', `/api/sessions/${encodeURIComponent(id)}`),
}
