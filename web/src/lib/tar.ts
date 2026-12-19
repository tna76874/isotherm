// The tar layout of "Rohdaten": <id>/<file>, ustar headers, 512-byte blocks
// (as crates/isotherm-server/src/archive.rs / session.rs import_tar).

export interface TarEntry {
  /** Name inside the session folder. */
  name: string
  /** Top folder (the session id), '' without one. */
  dir: string
  /** Position of the data and its size. */
  offset: number
  size: number
}

const text = new TextDecoder()

function cstr(b: Uint8Array): string {
  const end = b.indexOf(0)
  return text.decode(end < 0 ? b : b.subarray(0, end))
}

function octal(b: Uint8Array): number {
  const t = cstr(b).trim()
  if (!t) return 0
  if (!/^[0-7]+$/.test(t)) throw new Error('kaputter tar-Kopf')
  return parseInt(t, 8)
}

/** Size of an entry: octal, or binary from 8 GiB on (as GNU tar does it). */
function sizeField(b: Uint8Array): number {
  if (!(b[0] & 0x80)) return octal(b)
  const n = [...b.subarray(1)].reduce((s, x) => s * 256 + x, 0)
  if (b[0] !== 0x80 || !Number.isSafeInteger(n)) throw new Error('kaputter tar-Kopf')
  return n
}

export const plainName = (n: string) => !!n && !n.startsWith('.') && !/[/\\:\0]/.test(n)

/** Reads the entries of a tar; `read(off, len)` returns bytes of the archive. */
export function listTar(size: number, read: (off: number, len: number) => Uint8Array): TarEntry[] {
  const out: TarEntry[] = []
  const incomplete = () => new Error('Das Archiv ist unvollständig (abgebrochener Download, oder es fehlt ein Teil).')
  let pos = 0
  let ended = false
  while (pos + 512 <= size) {
    const h = read(pos, 512)
    if (h.every((b) => b === 0)) {
      ended = true
      break
    }
    let name = cstr(h.subarray(0, 100))
    const prefix = cstr(h.subarray(345, 500))
    if (text.decode(h.subarray(257, 262)) === 'ustar' && prefix) name = `${prefix}/${name}`
    const len = sizeField(h.subarray(124, 136))
    const type = String.fromCharCode(h[156] || 48)
    pos += 512
    if (type === '0' || type === '\0') {
      const parts = name.replace(/^\.\//, '').split('/').filter(Boolean)
      if (parts.length > 2 || !parts.length) throw new Error(`unerwarteter Pfad im Archiv: ${name}`)
      const file = parts[parts.length - 1]
      const dir = parts.length === 2 ? parts[0] : ''
      if (!plainName(file) || (dir && !plainName(dir))) throw new Error(`unerwarteter Name im Archiv: ${name}`)
      if (pos + len > size) throw incomplete()
      out.push({ name: file, dir, offset: pos, size: len })
    } else if (type !== '5') {
      throw new Error(`Eintragstyp ${type} im Archiv nicht erlaubt`)
    }
    pos += Math.ceil(len / 512) * 512
  }
  // Empty blocks mark the end: without them something is missing.
  if (!ended) throw incomplete()
  return out
}

/** Header block for `name` with `size` bytes. */
export function tarHeader(name: string, size: number, mtime = Math.floor(Date.now() / 1000)): Uint8Array {
  const h = new Uint8Array(512)
  const enc = new TextEncoder()
  const put = (off: number, len: number, s: string) => h.set(enc.encode(s).subarray(0, len), off)
  let base = name, prefix = ''
  if (enc.encode(name).length > 100) {
    const i = name.lastIndexOf('/')
    prefix = name.slice(0, i)
    base = name.slice(i + 1)
  }
  put(0, 100, base)
  put(100, 8, '0000644\0')
  put(108, 8, '0000000\0')
  put(116, 8, '0000000\0')
  if (size < 2 ** 33) put(124, 12, size.toString(8).padStart(11, '0') + '\0')
  else {
    h[124] = 0x80
    new DataView(h.buffer).setBigUint64(128, BigInt(size))
  }
  put(136, 12, mtime.toString(8).padStart(11, '0') + '\0')
  put(148, 8, '        ')
  h[156] = 48
  put(257, 6, 'ustar\0')
  put(263, 2, '00')
  put(345, 155, prefix)
  let sum = 0
  for (const b of h) sum += b
  put(148, 8, sum.toString(8).padStart(6, '0') + '\0 ')
  return h
}

/** A session folder as tar (the files are not copied: Blob parts). */
export function buildTar(id: string, files: { name: string; blob: Blob }[]): Blob {
  const parts: BlobPart[] = []
  for (const f of files) {
    parts.push(tarHeader(`${id}/${f.name}`, f.blob.size) as BlobPart, f.blob)
    const pad = (512 - (f.blob.size % 512)) % 512
    if (pad) parts.push(new Uint8Array(pad) as BlobPart)
  }
  parts.push(new Uint8Array(1024) as BlobPart)
  return new Blob(parts, { type: 'application/x-tar' })
}
