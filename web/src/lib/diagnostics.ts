// Error reports to paste into a chat or an issue: the message plus what is
// needed to understand it (versions, device, camera state, recent server log).

import { server } from './status.svelte'
import { camera } from './camera.svelte'
import { sensors } from './sensors.svelte'

interface ServerDiag {
  version: string
  os: string
  arch: string
  log: string[]
}

export async function errorReport(message: string, context = ''): Promise<string> {
  const diag = await fetch('/api/diagnostics')
    .then((r) => (r.ok ? (r.json() as Promise<ServerDiag>) : null))
    .catch(() => null)
  const android = window.IsothermAndroid?.permissions?.()
  const lines = [
    `Isotherm-Fehlerbericht ${new Date().toISOString()}`,
    `Fehler: ${message}`,
    context ? `Bereich: ${context}` : null,
    `Server: ${diag ? `${diag.version} (${diag.os}/${diag.arch})` : 'nicht erreichbar'}`,
    `Browser: ${navigator.userAgent}`,
    `Bildschirm: ${screen.width}×${screen.height} @${devicePixelRatio}, Lage ${sensors.screenAngle}°`,
    android ? `Android-Freigaben: ${android}` : null,
    `Kamerabild: ${camera.status}${camera.error ? ` (${camera.error})` : ''}`,
    '',
    'Status:',
    JSON.stringify(server.status, null, 1),
    '',
    'Server-Log (Unix-ms, neueste unten):',
    ...(diag?.log ?? ['–']),
  ]
  return lines.filter((l) => l !== null).join('\n')
}

/** Copies text; inside the Android app through the app, as the WebView clipboard is unreliable. */
export async function copyText(text: string): Promise<boolean> {
  const bridge = window.IsothermAndroid
  if (bridge?.copyText) {
    bridge.copyText('Isotherm-Fehlerbericht', text)
    return true
  }
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    // Fallback for plain http: a selected textarea.
    const ta = document.createElement('textarea')
    ta.value = text
    ta.style.position = 'fixed'
    ta.style.opacity = '0'
    document.body.appendChild(ta)
    ta.select()
    const ok = document.execCommand('copy')
    ta.remove()
    return ok
  }
}
