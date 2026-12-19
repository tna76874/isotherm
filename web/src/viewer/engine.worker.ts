/// <reference lib="webworker" />
// Web viewer engine: owns the browser storage (OPFS) and the analysis
// (WebAssembly, crates/isotherm-wasm: the same code as the server). Runs as
// a worker, because it reads frames.isr synchronously (FileReaderSync) and
// writes through sync access handles, which every current browser offers
// there.
//
// Storage: sessions/<id>/<files>, as in the server's data folder.

import wasmUrl from './isotherm.wasm?url'
import { listTar, plainName, type TarEntry } from '../lib/tar'

type Req =
  | { op: 'import'; file: Blob }
  | { op: 'write'; id: string; name: string; text: string }
  | { op: 'removeFile'; id: string; name: string }
  | { op: 'delete'; id: string }
  | { op: 'timeline'; id: string; max: number }
  | { op: 'frame'; id: string; index: number; raw: boolean }
  | { op: 'track'; id: string; req: unknown }

const reader = new FileReaderSync()
const readBytes = (f: Blob, off: number, len: number) =>
  new Uint8Array(reader.readAsArrayBuffer(f.slice(off, Math.min(off + len, f.size))))

// --- storage ------------------------------------------------------------------------

async function sessionsDir() {
  return (await navigator.storage.getDirectory()).getDirectoryHandle('sessions', { create: true })
}

async function writeFile(dir: FileSystemDirectoryHandle, name: string, data: Uint8Array | ((write: (b: Uint8Array) => void) => void)) {
  const fh = await dir.getFileHandle(name, { create: true })
  const h = await fh.createSyncAccessHandle()
  try {
    h.truncate(0)
    let at = 0
    const write = (b: Uint8Array) => {
      let done = 0
      while (done < b.length) done += h.write(b.subarray(done), { at: at + done })
      at += b.length
    }
    if (typeof data === 'function') data(write)
    else write(data)
    h.flush()
  } finally {
    h.close()
  }
}

async function exists(dir: FileSystemDirectoryHandle, name: string) {
  try {
    await dir.getDirectoryHandle(name)
    return true
  } catch {
    return false
  }
}

async function readText(dir: FileSystemDirectoryHandle, name: string): Promise<string | null> {
  try {
    return await (await (await dir.getFileHandle(name)).getFile()).text()
  } catch {
    return null
  }
}

/** Unpacks a "Rohdaten" archive; resolves with the session id. */
async function importTar(file: Blob, progress: (f: number) => void): Promise<string> {
  const entries = listTar(file.size, (off, len) => readBytes(file, off, len))
  const meta = entries.find((e) => e.name === 'session.json')
  if (!meta || !entries.some((e) => e.name === 'frames.isr'))
    throw new Error('Das ist kein Isotherm-Messungsarchiv (session.json oder frames.isr fehlt).')
  if (new Set(entries.map((e) => e.dir)).size > 1) throw new Error('Das Archiv enthält mehr als eine Messung.')
  const m = JSON.parse(new TextDecoder().decode(readBytes(file, meta.offset, meta.size)))
  let id: string = plainName(String(m.id ?? '')) ? m.id : meta.dir || `import-${Date.now()}`
  const root = await sessionsDir()
  // Same id: the same measurement again, or another one that needs a new id.
  for (let n = 2; await exists(root, id); n++) {
    const other = JSON.parse((await readText(await root.getDirectoryHandle(id), 'session.json')) ?? '{}')
    if (other.started_ms === m.started_ms) throw new Error(`Die Messung „${m.name ?? id}“ ist schon vorhanden.`)
    id = `${String(m.id).replace(/-\d+$/, '')}-${n}`
  }
  m.id = id
  const dir = await root.getDirectoryHandle(id, { create: true })
  try {
    const total = entries.reduce((s, e) => s + e.size, 0) || 1
    let done = 0
    for (const e of entries as TarEntry[]) {
      if (e.name === 'index.bin' || e.name.endsWith('.tmp')) continue
      if (e.name === 'session.json') {
        await writeFile(dir, e.name, new TextEncoder().encode(JSON.stringify(m, null, 2)))
        continue
      }
      await writeFile(dir, e.name, (write) => {
        for (let off = 0; off < e.size; off += 8 << 20) {
          write(readBytes(file, e.offset + off, Math.min(8 << 20, e.size - off)))
          done += Math.min(8 << 20, e.size - off)
          progress(done / total)
        }
      })
    }
  } catch (err) {
    await root.removeEntry(id, { recursive: true }).catch(() => {})
    const q = err as DOMException
    throw new Error(q.name === 'QuotaExceededError' ? 'Nicht genug Speicherplatz im Browser.' : q.message)
  }
  return id
}

// --- analysis (WebAssembly) ------------------------------------------------------------

interface Exports {
  memory: WebAssembly.Memory
  alloc(n: number): number
  out_ptr(): number
  out_len(): number
  open(): number
  add_flatfield(seq: number, p: number, n: number): number
  use_flatfields(): number
  load_index(p: number, n: number, len: number, ffs: number): number
  refresh(): number
  index_bytes(len: number, ffs: number): number
  timeline(max: number): number
  frame(i: number, corrected: number): number
  track(p: number, n: number): number
}

let wasm: Exports | null = null
/** frames.isr of the open session. */
let frames: File | null = null
let openId = ''
let onProgress: (bytes: number) => void = () => {}

async function engine(): Promise<Exports> {
  if (wasm) return wasm
  const imports = {
    env: {
      file_len: () => frames?.size ?? 0,
      read_at: (off: number, ptr: number, len: number) => {
        if (!frames) return -1
        const b = readBytes(frames, off, len)
        new Uint8Array(wasm!.memory.buffer, ptr, b.length).set(b)
        return b.length
      },
      progress: (bytes: number) => onProgress(bytes),
    },
  }
  const bytes = await (await fetch(wasmUrl)).arrayBuffer()
  const { instance } = await WebAssembly.instantiate(bytes, imports)
  wasm = instance.exports as unknown as Exports
  return wasm
}

function put(w: Exports, data: Uint8Array): [number, number] {
  const p = w.alloc(data.length)
  new Uint8Array(w.memory.buffer, p, data.length).set(data)
  return [p, data.length]
}

function result(w: Exports, rc: number): Uint8Array {
  const out = new Uint8Array(w.memory.buffer, w.out_ptr(), w.out_len()).slice()
  if (rc < 0) throw new Error(new TextDecoder().decode(out))
  return out
}

/** Opens a session for the analysis; builds (or loads) its frame index. */
async function openSession(id: string, progress: (f: number) => void) {
  if (openId === id) return
  const w = await engine()
  const dir = await (await sessionsDir()).getDirectoryHandle(id)
  frames = await (await dir.getFileHandle('frames.isr')).getFile()
  openId = ''
  result(w, w.open())
  const meta = JSON.parse((await readText(dir, 'session.json')) ?? '{}')
  const ffs: { from_seq: number; file: string }[] = meta.flatfields ?? []
  for (const f of ffs) {
    try {
      const b = new Uint8Array(await (await (await dir.getFileHandle(f.file)).getFile()).arrayBuffer())
      w.add_flatfield(f.from_seq, ...put(w, b))
    } catch {
      /* missing correction: frames stay uncorrected */
    }
  }
  result(w, w.use_flatfields())
  let cached = false
  try {
    const b = new Uint8Array(await (await (await dir.getFileHandle('index.bin')).getFile()).arrayBuffer())
    cached = w.load_index(...put(w, b), frames.size, ffs.length) === 1
  } catch {
    /* no index yet */
  }
  if (!cached) {
    const size = frames.size || 1
    onProgress = (b) => progress(b / size)
    try {
      result(w, w.refresh())
    } finally {
      onProgress = () => {}
    }
    // Next time it opens at once.
    const bytes = result(w, w.index_bytes(frames.size, ffs.length))
    await writeFile(dir, 'index.bin', bytes).catch(() => {})
  }
  openId = id
}

const json = (b: Uint8Array) => JSON.parse(new TextDecoder().decode(b))

async function handle(r: Req, progress: (f: number) => void): Promise<unknown> {
  switch (r.op) {
    case 'import':
      return importTar(r.file, progress)
    case 'write': {
      const dir = await (await sessionsDir()).getDirectoryHandle(r.id)
      await writeFile(dir, r.name, new TextEncoder().encode(r.text))
      return null
    }
    case 'removeFile': {
      const dir = await (await sessionsDir()).getDirectoryHandle(r.id)
      await dir.removeEntry(r.name).catch(() => {})
      return null
    }
    case 'delete':
      if (openId === r.id) (openId = ''), (frames = null)
      await (await sessionsDir()).removeEntry(r.id, { recursive: true })
      return null
    case 'timeline': {
      await openSession(r.id, progress)
      const w = wasm!
      return json(result(w, w.timeline(r.max)))
    }
    case 'frame': {
      await openSession(r.id, progress)
      const w = wasm!
      return result(w, w.frame(r.index, r.raw ? 0 : 1)).buffer
    }
    case 'track': {
      await openSession(r.id, progress)
      const w = wasm!
      return json(result(w, w.track(...put(w, new TextEncoder().encode(JSON.stringify(r.req))))))
    }
  }
}

// One request after the other (the engine is not re-entrant).
let queue: Promise<unknown> = Promise.resolve()
self.onmessage = (e: MessageEvent<{ id: number; req: Req }>) => {
  const { id, req } = e.data
  queue = queue.then(async () => {
    let last = 0
    const progress = (f: number) => {
      const now = performance.now()
      if (now - last > 150) (last = now), self.postMessage({ id, progress: f })
    }
    try {
      const value = await handle(req, progress)
      self.postMessage({ id, ok: true, value }, value instanceof ArrayBuffer ? [value] : [])
    } catch (err) {
      self.postMessage({ id, ok: false, error: (err as Error).message ?? String(err) })
    }
  })
}
