// Saving files from the browser. Inside the Android app, blob downloads do not
// work in a WebView; the app provides `IsothermAndroid.saveFile` instead.

declare global {
  interface Window {
    IsothermAndroid?: {
      saveFile(name: string, mime: string, base64: string): void
      /** JSON array of {url, name}: one after another. */
      download(list: string): void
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

/** Downloads from the server (large files: streamed, not held in memory). */
export async function saveUrls(files: { url: string; name: string }[]) {
  const bridge = window.IsothermAndroid
  if (bridge) return bridge.download(JSON.stringify(files.map((f) => ({ ...f, url: new URL(f.url, location.href).href }))))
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
}

/** Opens another web site, in the browser also from within the app. */
export function openExternal(url: string) {
  if (window.IsothermAndroid?.openUrl) window.IsothermAndroid.openUrl(url)
  else window.open(url, '_blank', 'noopener')
}
