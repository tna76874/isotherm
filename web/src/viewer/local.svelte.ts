// The web viewer's store (api.ts Store): measurements in the browser's own
// storage, analysed by the engine worker (WebAssembly). Nothing leaves the
// device.

import type { Marker, SessionMeta, Store, Timeline, TrackResult } from '../lib/api'
import { partName, saveBlob } from '../lib/save'
import { buildTar } from '../lib/tar'

export const engineState = $state({
  /** Reading a measurement for the first time (0..1), or null. */
  indexing: null as number | null,
})

const worker = new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' })
let nextId = 1
const pending = new Map<number, { resolve: (v: any) => void; reject: (e: Error) => void; progress?: (f: number) => void }>()
worker.onmessage = (e: MessageEvent<{ id: number; ok?: boolean; value?: unknown; error?: string; progress?: number }>) => {
  const p = pending.get(e.data.id)
  if (!p) return
  if (e.data.progress !== undefined) return p.progress?.(e.data.progress)
  pending.delete(e.data.id)
  if (e.data.ok) p.resolve(e.data.value)
  else p.reject(new Error(e.data.error))
}

function ask<T>(req: Record<string, unknown>, progress?: (f: number) => void): Promise<T> {
  const id = nextId++
  return new Promise<T>((resolve, reject) => {
    pending.set(id, { resolve, reject, progress })
    worker.postMessage({ id, req })
  })
}

/** Analysis requests: show the first reading of a long measurement. */
async function analysing<T>(req: Record<string, unknown>): Promise<T> {
  try {
    return await ask<T>(req, (f) => (engineState.indexing = f))
  } finally {
    engineState.indexing = null
  }
}

// --- reading (main thread) --------------------------------------------------------

async function sessionsDir() {
  return (await navigator.storage.getDirectory()).getDirectoryHandle('sessions', { create: true })
}
async function dirOf(id: string) {
  return (await sessionsDir()).getDirectoryHandle(id)
}
async function fileOf(id: string, name: string): Promise<File | null> {
  try {
    return await (await (await dirOf(id)).getFileHandle(name)).getFile()
  } catch {
    return null
  }
}
async function files(id: string): Promise<File[]> {
  const out: File[] = []
  for await (const h of (await dirOf(id)).values()) if (h.kind === 'file') out.push(await (h as FileSystemFileHandle).getFile())
  return out
}
async function readMeta(id: string): Promise<SessionMeta> {
  const f = await fileOf(id, 'session.json')
  if (!f) throw new Error('Messung nicht gefunden')
  return JSON.parse(await f.text())
}

async function archive(id: string): Promise<Blob> {
  const list = (await files(id)).filter((f) => f.name !== 'index.bin' && !f.name.endsWith('.tmp'))
  return buildTar(id, list.sort((a, b) => (a.name < b.name ? -1 : 1)).map((f) => ({ name: f.name, blob: f })))
}

const urls = new Map<string, string>()

export const localStore: Store = {
  async sessions() {
    const out: SessionMeta[] = []
    for await (const h of (await sessionsDir()).values()) {
      if (h.kind !== 'directory' || h.name.startsWith('.')) continue
      try {
        const m = await readMeta(h.name)
        m.bytes = (await files(h.name)).reduce((s, f) => s + f.size, 0)
        out.push(m)
      } catch {
        /* half imported or broken: left out */
      }
    }
    return out.sort((a, b) => b.started_ms - a.started_ms)
  },
  async session(id) {
    const session = await readMeta(id)
    const text = (await (await fileOf(id, 'markers.jsonl'))?.text()) ?? ''
    const markers: Marker[] = []
    for (const line of text.split('\n'))
      try {
        if (line.trim()) markers.push(JSON.parse(line))
      } catch {
        /* cut off */
      }
    return { session, markers }
  },
  async updateSession(id, patch) {
    const m = await readMeta(id)
    if (patch.name !== undefined) m.name = patch.name.trim() || 'Messung'
    if (patch.notes !== undefined) m.notes = patch.notes
    if (patch.projects !== undefined) m.projects = patch.projects
    await ask({ op: 'write', id, name: 'session.json', text: JSON.stringify(m, null, 2) })
    return m
  },
  deleteSession: (id) => ask({ op: 'delete', id }),
  timeline: (id, max = 1500) => analysing<Timeline>({ op: 'timeline', id, max }),
  track: (id, req) => analysing<TrackResult>({ op: 'track', id, req }),
  async analysis(id) {
    const f = await fileOf(id, 'analysis.json')
    return f ? JSON.parse(await f.text()) : {}
  },
  async putAnalysis(id, data) {
    await ask({ op: 'write', id, name: 'analysis.json', text: JSON.stringify(data, null, 2) })
    return data
  },
  frame: (id, index, raw = false) => analysing<ArrayBuffer>({ op: 'frame', id, index, raw }).catch(() => null),
  async archive(id, size) {
    const bytes = (await archive(id)).size
    const parts = size ? Math.ceil(bytes / size) : 1
    if (parts > 999) throw new Error('Die Teile sind zu klein gewählt (es wären mehr als 999)')
    return { bytes, parts, tag: '' }
  },
  async download(id, size, parts) {
    const tar = await archive(id)
    if (!size) {
      await saveBlob(partName(id, null), tar)
      return 'browser'
    }
    for (const n of parts) {
      await saveBlob(partName(id, n), tar.slice((n - 1) * size, n * size))
      // One after another, or the browser drops some.
      if (parts.length > 1) await new Promise((r) => setTimeout(r, 800))
    }
    return 'browser'
  },
  importSession: (file, onProgress) => ask<string>({ op: 'import', file }, onProgress),
  async mediaText(id, name) {
    const f = await fileOf(id, name)
    return f ? f.text() : null
  },
  async mediaSlice(id, name, off, len) {
    const f = await fileOf(id, name)
    if (!f) throw new Error(`${name} fehlt`)
    return f.slice(off, off + len).arrayBuffer()
  },
  async putFile(id, name, text) {
    if (!['camera.jsonl', 'camera.orig.jsonl', 'transcript.json', 'ocr.json'].includes(name)) throw new Error(`${name}: nicht beschreibbar`)
    if (name === 'camera.orig.jsonl' && (await fileOf(id, name))) return false
    await ask({ op: 'write', id, name, text })
    return true
  },
  async deleteAudio(id, name) {
    if (!/^voice-\d+\.\w+$/.test(name)) throw new Error(`${name}: keine Tonspur`)
    const text = (await (await fileOf(id, 'markers.jsonl'))?.text()) ?? ''
    const lines = text.split('\n').map((l) => {
      try {
        const m = JSON.parse(l)
        if (m.audio !== name) return l
        delete m.audio
        m.audio_deleted = true
        return JSON.stringify(m)
      } catch {
        return l
      }
    })
    await ask({ op: 'write', id, name: 'markers.jsonl', text: lines.join('\n') })
    await ask({ op: 'removeFile', id, name })
    const u = urls.get(`${id}/${name}`)
    if (u) URL.revokeObjectURL(u), urls.delete(`${id}/${name}`)
  },
  async mediaUrl(id, name) {
    const key = `${id}/${name}`
    let u = urls.get(key)
    if (!u) {
      const f = await fileOf(id, name)
      if (!f) throw new Error(`${name} fehlt`)
      u = URL.createObjectURL(f)
      urls.set(key, u)
    }
    return u
  },
}

/** Browser storage: used and available, and whether it is kept for sure. */
export async function storageInfo() {
  const e = await navigator.storage.estimate().catch(() => ({ usage: 0, quota: 0 }))
  const persisted = (await navigator.storage.persisted?.().catch(() => false)) ?? false
  return { usage: e.usage ?? 0, quota: e.quota ?? 0, persisted }
}
