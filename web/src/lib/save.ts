// Saving files from the browser. Inside the Android app, blob downloads do not
// work in a WebView; the app provides `IsothermAndroid.saveFile` instead.

declare global {
  interface Window {
    IsothermAndroid?: {
      saveFile(name: string, mime: string, base64: string): void
      /**
       * JSON array of {url, name, bytes?}: one after another. Newer apps
       * return "" or why not (e.g. already busy); progress: downloadState().
       */
      download(list: string): string | void
      /** JSON {active, done, total, current, files, error, dir}. */
      downloadState?(): string
      downloadCancel?(): void
      openUrl(url: string): void
      openPermissions?(): void
      permissions?(): string
      copyText?(label: string, text: string): void
      /** Screen rotation from Android, degrees (0, 90, 180, 270) like screen.orientation.angle. */
      screenRotation?(): number
      /** Sound track recorded by the app itself (goes on with the screen off). */
      audioStart?(sessionId: string, startMs: number): string
      audioStop?(): string
      audioState?(): string
      /** All phone sensors into the session folder (motion.csv, sensors.json). */
      sensorsStart?(sessionId: string): string
      sensorsStop?(): void
    }
  }
}

export const inAndroidApp = () => typeof window.IsothermAndroid !== 'undefined'

export async function saveBlob(name: string, blob: Blob) {
  const bridge = window.IsothermAndroid
  if (bridge) {
    const buf = new Uint8Array(await blob.arrayBuffer())
    let bin = ''
    for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
    bridge.saveFile(name, blob.type || 'application/octet-stream', btoa(bin))
    return
  }
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = name
  document.body.appendChild(a)
  a.click()
  a.remove()
  setTimeout(() => URL.revokeObjectURL(a.href), 60_000)
}

/** File name of a measurement's raw data, or of one part of it. */
export const partName = (id: string, part: number | null) => `isotherm-${id}.tar${part ? `.${String(part).padStart(3, '0')}` : ''}`

/** How far saving is, where the app or the server does it itself. */
export interface SaveProgress {
  active: boolean
  /** Bytes written and to write, all files together. */
  done: number
  total: number
  current: string
  /** Files finished. */
  files: string[]
  error: string | null
  /** Where they go (folder, as the system names it). */
  dir: string
}

/**
 * Who saves: 'tracked' – the Android app or the server of the desktop
 * window, with progress via saveProgress(); 'browser' – the browser's own
 * download (its download bar shows how far).
 */
export type SaveWay = 'tracked' | 'browser'

/** Downloads from the server (large files: streamed, not held in memory). */
export async function saveUrls(files: { url: string; name: string; bytes?: number }[]): Promise<SaveWay> {
  const bridge = window.IsothermAndroid
  if (bridge) {
    const r = bridge.download(JSON.stringify(files.map((f) => ({ ...f, url: new URL(f.url, location.href).href }))))
    if (r) throw new Error(r)
    return bridge.downloadState ? 'tracked' : 'browser'
  }
  for (const [i, f] of files.entries()) {
    // Started at once, browsers drop some.
    if (i) await new Promise((r) => setTimeout(r, 800))
    const a = document.createElement('a')
    a.href = f.url
    a.download = f.name
    document.body.appendChild(a)
    a.click()
    a.remove()
  }
  return 'browser'
}

/** Progress of the saving that runs (Android app or desktop window), or null. */
export async function saveProgress(): Promise<SaveProgress | null> {
  const bridge = window.IsothermAndroid
  if (bridge) return bridge.downloadState ? (JSON.parse(bridge.downloadState()) as SaveProgress) : null
  const r = await fetch('/api/save').catch(() => null)
  const j = r?.ok ? await r.json() : null
  return j?.available ? (j as SaveProgress) : null
}

export async function cancelSave() {
  const bridge = window.IsothermAndroid
  if (bridge) return bridge.downloadCancel?.()
  await fetch('/api/save', { method: 'DELETE' })
}

/** The server saves itself (desktop window: no download bar there). */
export async function serverSaves(): Promise<boolean> {
  if (window.IsothermAndroid) return false
  const r = await fetch('/api/save').catch(() => null)
  return !!(r?.ok && (await r.json()).available)
}

/** Opens another web site, in the browser also from within the app. */
export function openExternal(url: string) {
  if (window.IsothermAndroid?.openUrl) window.IsothermAndroid.openUrl(url)
  else window.open(url, '_blank', 'noopener')
}
