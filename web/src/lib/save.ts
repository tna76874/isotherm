// Saving files from the browser. Inside the Android app, blob downloads do not
// work in a WebView; the app provides `IsothermAndroid.saveFile` instead.

declare global {
  interface Window {
    IsothermAndroid?: {
      saveFile(name: string, mime: string, base64: string): void
      download(url: string, name: string): void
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
  setTimeout(() => URL.revokeObjectURL(a.href), 1000)
}

/** Downloads a server URL (large files: streamed, not held in memory). */
export function saveUrl(url: string, name: string) {
  const bridge = window.IsothermAndroid
  if (bridge) return bridge.download(new URL(url, location.href).href, name)
  const a = document.createElement('a')
  a.href = url
  a.download = name
  document.body.appendChild(a)
  a.click()
  a.remove()
}
