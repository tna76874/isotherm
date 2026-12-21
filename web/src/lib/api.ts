import type { Orient } from './orient'
import { partName, saveUrls, serverSaves, type SaveWay } from './save'
export interface CameraStatus {
  connected: boolean
  device: string | null
  card: string | null
  bus: string | null
  frames: number
  fps: number
  error: string | null
  /** The camera brings its own visual picture (FLIR ONE). */
  picture?: boolean
  /** How its temperatures are computed, if not given by the camera. */
  radiometry?: string | null
  width?: number
  height?: number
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
  /** First recorded frame (every record_every-th from there), null before it. */
  first_seq: number | null
  error: string | null
}

export interface Status {
  camera: CameraStatus
  correction: CorrectionStatus
  recording: RecordingStatus | null
  disk: { free: number; total: number } | null
  storage?: {
    /** The running measurement can go on for this long (s), null: unknown. */
    remaining_s: number | null
    /** The server had to end the last measurement. */
    stopped: { id: string; time_ms: number; reason: string } | null
  }
}

/** A project a measurement belongs to; the name goes along for other devices. */
export interface ProjectRef {
  id: string
  name: string
}

/** Where a measurement was recorded, and by whom. */
export interface DeviceInfo {
  id: string
  name: string
  operator?: string
  os: string
  model?: string
  app: string
}

/** This device's settings (device.json on the server). */
export interface DeviceSettings {
  id: string
  /** Empty: default_name. */
  name: string
  default_name: string
  operator: string
  /** For new measurements. */
  projects: ProjectRef[]
  info: DeviceInfo
}

export type SessionPatch = { name?: string; notes?: string; projects?: ProjectRef[] }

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
  camera?: { device: string | null; card: string | null; radiometry?: string; usb?: UsbInfo; model?: CameraModel; module?: CameraModule }
  flatfields?: { from_seq: number; file: string }[]
  /** How the image was shown while measuring, from which frame on. */
  orientation?: (Orient & { from_seq: number })[]
  projects?: ProjectRef[]
  device?: DeviceInfo
  /** Part of another measurement (made with "Ausschnitt"). */
  excerpt?: { of: string; from_ms: number; to_ms: number; every: number; pictures: boolean; sound: boolean; sensors: boolean; numpy?: boolean; created: string }
}

/** USB identity as the camera reports it. */
export interface UsbInfo {
  vendor_id: string
  product_id: string
  release?: string
  manufacturer?: string
  product?: string
  serial?: string
  source: string
}

/** What is known of the camera model (server: cameras.rs, docs/kameras.md). */
/** What an InfiRay module reported about itself when it connected (infiray.rs). */
export interface CameraModule {
  read_at?: string
  info?: Record<string, { text?: string; hex: string }>
  settings?: Record<string, { raw: number; value?: number | string; unit?: string }>
  errors?: string[]
}

/** Short text of the module's settings, for a tooltip. */
export function moduleText(m: CameraModule): string {
  const s = m.settings ?? {}
  const i = m.info ?? {}
  const v = (k: string) => (s[k] ? String(s[k].value ?? s[k].raw) : null)
  const parts = [
    i.fw_build_version?.text && `Firmware ${i.fw_build_version.text}`,
    i.serial_number?.text && `Seriennr. (Modul) ${i.serial_number.text}`,
    v('gain') && `Verstärkung ${v('gain') === 'high' ? 'hoch' : v('gain') === 'low' ? 'niedrig' : v('gain')}`,
    v('emissivity') && `Emissionsgrad in der Kamera ${v('emissivity')}`,
    v('reflected_temperature') && `reflektierte Temp. ${v('reflected_temperature')} °C`,
    v('air_temperature') && `Lufttemp. ${v('air_temperature')} °C`,
    v('transmission') && `Transmission ${v('transmission')}`,
    v('distance') && `Entfernung ${v('distance')} m`,
  ].filter(Boolean)
  if (!parts.length) return `Kamera-Einstellungen nicht lesbar${m.errors?.length ? `: ${m.errors[0]}` : ''}`
  return `Ausgelesen ${m.read_at ?? ''}: ${parts.join(', ')}`
}

export interface CameraModel {
  id: string
  name: string
  identified_by: string
  identification_note?: string
  datasheet: Record<string, string | number>
  temperature_method: string
  vendor_documented: boolean
  sources: { title: string; url: string; used_for: string; checked: string }[]
  docs: string
}

/** Options of an excerpt (server: excerpt.rs). */
export interface ExcerptOptions {
  from_ms?: number
  to_ms?: number
  every: number
  pictures: boolean
  sound: boolean
  sensors: boolean
  counts: boolean
  numpy: boolean
}

export interface Timeline {
  frames: number
  index: number[]
  time_ms: number[]
  min: number[]
  max: number[]
  mean: number[]
  /** 1st, 25th, 75th and 99th percentile of all pixels of all frames, °C. */
  spread?: [number, number, number, number] | null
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
  /** The sound track was deleted (after transcribing). */
  audio_deleted?: boolean
  duration_ms?: number
}

export const importSession = (file: Blob, onProgress: (fraction: number) => void) => store.importSession(file, onProgress)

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
function httpImport(file: Blob, onProgress: (fraction: number) => void): Promise<string> {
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

/** URL of a media file of a session (sound track, camera pictures). */
const mediaPath = (id: string, name: string) =>
  `/api/sessions/${encodeURIComponent(id)}/files/${encodeURIComponent(name)}`
const sid = (id: string) => encodeURIComponent(id)
const archiveBase = (id: string, excerpt?: string) => (excerpt ? `/api/excerpts/${encodeURIComponent(excerpt)}` : `/api/sessions/${sid(id)}`)

export type TrackRequest = { rois: TrackRoi[]; from?: number; to?: number; max_samples?: number; corrected?: boolean }

/**
 * Where stored measurements come from: the Isotherm server, or in the web
 * viewer the browser's own storage (see viewer/local.ts). The analysis only
 * talks to this.
 */
export interface Store {
  sessions(): Promise<SessionMeta[]>
  session(id: string): Promise<{ session: SessionMeta; markers: Marker[] }>
  updateSession(id: string, patch: SessionPatch): Promise<SessionMeta>
  deleteSession(id: string): Promise<unknown>
  timeline(id: string, max?: number): Promise<Timeline>
  track(id: string, req: TrackRequest): Promise<TrackResult>
  analysis(id: string): Promise<Record<string, unknown>>
  putAnalysis(id: string, data: unknown): Promise<unknown>
  /** Frame packet (protocol.ts), or null. */
  frame(id: string, index: number, raw?: boolean): Promise<ArrayBuffer | null>
  /**
   * Size of the raw data as .tar, and how many parts of `size` bytes it makes
   * (null: one file). `excerpt`: of that excerpt instead (key from excerpt()).
   */
  archive(id: string, size: number | null, excerpt?: string): Promise<{ bytes: number; parts: number; tag: string; id?: string }>
  /** Saves the raw data on the device: these parts (from 1). `tag`: from archive(). */
  download(id: string, size: number | null, parts: number[], tag: string, excerpt?: string): Promise<SaveWay>
  /** Makes a part of a measurement into one of its own, to download (not in the web viewer). */
  excerpt?(id: string, o: ExcerptOptions): Promise<{ key: string; session: SessionMeta }>
  importSession(file: Blob, onProgress: (fraction: number) => void): Promise<string>
  /** Text of a media file, or null when the session has none. */
  mediaText(id: string, name: string): Promise<string | null>
  /** Bytes off..off+len of a media file. */
  mediaSlice(id: string, name: string, off: number, len: number): Promise<ArrayBuffer>
  /** URL to play a media file from. */
  mediaUrl(id: string, name: string): Promise<string>
  /**
   * Writes a file of the measurement afterwards: camera.jsonl (adjusted
   * transform), camera.orig.jsonl (only once: as recorded), transcript.json,
   * ocr.json. False: not written (camera.orig.jsonl already there).
   */
  putFile(id: string, name: string, text: string): Promise<boolean>
  /** Deletes a sound track; its marker stays with audio_deleted. */
  deleteAudio(id: string, name: string): Promise<void>
}

const serverStore: Store = {
  sessions: () => call<SessionMeta[]>('GET', '/api/sessions'),
  session: (id) => call('GET', `/api/sessions/${sid(id)}`),
  updateSession: (id, patch) => call<SessionMeta>('PATCH', `/api/sessions/${sid(id)}`, patch),
  deleteSession: (id) => call<unknown>('DELETE', `/api/sessions/${sid(id)}`),
  timeline: (id, max = 1500) => call<Timeline>('GET', `/api/sessions/${sid(id)}/timeline?max=${max}`),
  track: (id, req) => call<TrackResult>('POST', `/api/sessions/${sid(id)}/track`, req),
  analysis: (id) => call<Record<string, unknown>>('GET', `/api/sessions/${sid(id)}/analysis`),
  putAnalysis: (id, data) => call<unknown>('PUT', `/api/sessions/${sid(id)}/analysis`, data),
  async frame(id, index, raw = false) {
    const r = await fetch(`/api/sessions/${sid(id)}/frames/${index}${raw ? '?raw=1' : ''}`)
    return r.ok ? r.arrayBuffer() : null
  },
  archive: (id, size, excerpt) => call('GET', `${archiveBase(id, excerpt)}/archive${size ? `?size=${size}` : ''}`),
  async download(id, size, parts, tag, excerpt) {
    const base = `${archiveBase(id, excerpt)}/download`
    // Asked for once more: a broken answer would only be seen in the file.
    const now = await this.archive(id, size, excerpt)
    if (now.tag !== tag) throw new Error('Die Messung wurde inzwischen geändert. Bitte alle Teile noch einmal laden.')
    const name = now.id ?? id
    // Desktop window: the server writes the files itself and reports how far.
    if (await serverSaves()) {
      await call('POST', '/api/save', { session: excerpt ? undefined : id, excerpt, size: size ?? undefined, parts: size ? parts : undefined, tag })
      return 'tracked'
    }
    if (!size) return saveUrls([{ url: base, name: partName(name, null), bytes: now.bytes }])
    const total = now.bytes
    return saveUrls(
      parts.map((n) => ({ url: `${base}?size=${size}&part=${n}&tag=${tag}`, name: partName(name, n), bytes: Math.max(0, Math.min(size, total - (n - 1) * size)) })),
    )
  },
  excerpt: (id, o) => call('POST', `/api/sessions/${sid(id)}/excerpt`, o),
  importSession: httpImport,
  async mediaText(id, name) {
    // Files written afterwards (camera.jsonl, transcript.json): never from the cache.
    const r = await fetch(mediaPath(id, name), { cache: 'no-store' })
    return r.ok ? r.text() : null
  },
  async mediaSlice(id, name, off, len) {
    const r = await fetch(mediaPath(id, name), { headers: { Range: `bytes=${off}-${off + len - 1}` } })
    if (!r.ok) throw new Error(`${name}: HTTP ${r.status}`)
    return r.arrayBuffer()
  },
  mediaUrl: async (id, name) => mediaPath(id, name),
  async putFile(id, name, text) {
    const r = await fetch(mediaPath(id, name), { method: 'PUT', body: text })
    const j = await r.json().catch(() => ({}))
    if (!r.ok) throw new Error(j.error ?? `${name}: HTTP ${r.status}`)
    return !!j.written
  },
  async deleteAudio(id, name) {
    const r = await fetch(mediaPath(id, name), { method: 'DELETE' })
    if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error ?? `HTTP ${r.status}`)
  },
}

/** The store in use; the web viewer replaces it before the page starts. */
export let store: Store = serverStore
export function useStore(s: Store) {
  store = s
}
/** True in the web viewer (no server, no camera). */
export const offline = () => store !== serverStore

export const api = {
  status: () => call<Status>('GET', '/api/status'),
  calibrate: (frames = 100, radius = 6) => call<CalibrationReport>('POST', '/api/calibrate', { frames, radius }),
  setCorrection: (enabled: boolean) => call<CorrectionStatus>('POST', '/api/correction', { enabled }),
  clearCorrection: () => call<CorrectionStatus>('DELETE', '/api/correction'),
  startSession: (name: string, notes: string, every: number, orientation: Orient) =>
    call<SessionMeta>('POST', '/api/session/start', { name, notes, every, orientation }),
  /** The view was turned or mirrored during the measurement. */
  setOrientation: (o: Orient) => call<unknown>('POST', '/api/session/orientation', o),
  stopSession: () => call<SessionMeta>('POST', '/api/session/stop'),
  /** How the camera's own picture (FLIR ONE) lies under the thermal image; stored with its pictures. */
  setPictureView: (v: { a: number[]; b: number[]; mode: string; strength: number }) => call<unknown>('POST', '/api/camera/view', v),
  device: () => call<DeviceSettings>('GET', '/api/device'),
  setDevice: (patch: { name?: string; operator?: string; projects?: ProjectRef[] }) => call<DeviceSettings>('POST', '/api/device', patch),
  marker: (label: string, kind: string, note = '', sensors?: Record<string, unknown>) =>
    call<Marker>('POST', '/api/session/marker', { label, kind, note, sensors }),
  sensors: (data: Record<string, unknown>) => call<void>('POST', '/api/session/sensors', data),
  // Stored measurements: through the store (server or browser).
  sessions: () => store.sessions(),
  updateSession: (id: string, patch: SessionPatch) => store.updateSession(id, patch),
  deleteSession: (id: string) => store.deleteSession(id),
  timeline: (id: string, max = 1500) => store.timeline(id, max),
  track: (id: string, req: TrackRequest) => store.track(id, req),
  analysis: (id: string) => store.analysis(id),
  putAnalysis: (id: string, data: unknown) => store.putAnalysis(id, data),
  frame: (id: string, index: number, raw = false) => store.frame(id, index, raw),
  session: (id: string) => store.session(id),
}
