// What the user picked for "Messung importieren", put together to whole
// archives: a .tar, the parts of one (….tar.001, ….tar.002, …), or the files
// of a measurement's folder (as they lie in the Nextcloud). Nothing is copied:
// a Blob only refers to the files.

import { buildTar, plainName } from './tar.ts'

export interface Import {
  /** For the progress. */
  name: string
  blob: Blob
}

const PART = /^(.*\.tar)\.(\d{3,})$/i

const folderOf = (f: File) => (f.webkitRelativePath || '').split('/').slice(0, -1).join('/')

export async function gather(files: File[]): Promise<Import[]> {
  const out: Import[] = []
  const parts = new Map<string, { nr: number; file: File }[]>()
  const folders = new Map<string, File[]>()
  // A folder is one with a session.json; other files in it belong to it.
  const roots = new Set(files.filter((f) => f.name === 'session.json').map(folderOf))
  for (const f of files) {
    const m = f.name.match(PART)
    if (roots.has(folderOf(f))) folders.set(folderOf(f), [...(folders.get(folderOf(f)) ?? []), f])
    else if (m) parts.set(m[1], [...(parts.get(m[1]) ?? []), { nr: +m[2], file: f }])
    else if (/\.tar$/i.test(f.name) || files.length === 1) out.push({ name: f.name, blob: f })
  }
  for (const [name, list] of parts) out.push({ name, blob: join(name, list) })
  for (const [dir, list] of folders) {
    const meta = list.find((f) => f.name === 'session.json')!
    let id = ''
    try {
      id = String(JSON.parse(await meta.text()).id ?? '')
    } catch {
      throw new Error(`${dir ? dir + '/' : ''}session.json ist nicht lesbar.`)
    }
    if (!list.some((f) => f.name === 'frames.isr')) throw new Error('Es fehlt frames.isr: bitte alle Dateien des Messungsordners auswählen.')
    const own = list.filter((f) => plainName(f.name) && f.name !== 'index.bin' && f.name !== 'checksums.sha256' && !/\.(tmp|part)$/.test(f.name))
    const top = plainName(id) ? id : 'messung'
    out.push({ name: top, blob: buildTar(top, own.map((f) => ({ name: f.name, blob: f }))) })
  }
  if (!out.length) throw new Error('Keine Messung gefunden. Gebraucht wird eine .tar-Datei, alle ihre Teile (.tar.001, .tar.002, …) oder der Ordner einer Messung.')
  return out
}

/** Puts parts in order; says which one is missing. (A missing last one is noticed when unpacking.) */
function join(name: string, list: { nr: number; file: File }[]): Blob {
  list.sort((a, b) => a.nr - b.nr)
  const numbers = new Set(list.map((p) => p.nr))
  if (numbers.size !== list.length) throw new Error(`${name}: ein Teil ist doppelt ausgewählt.`)
  const last = list[list.length - 1].nr
  const missing = Array.from({ length: last }, (_, i) => i + 1).filter((n) => !numbers.has(n))
  if (missing.length) throw new Error(`${name}: es fehlt Teil ${missing.slice(0, 10).join(', ')}${missing.length > 10 ? ' …' : ''}. Bitte alle Teile zusammen auswählen.`)
  const size = list[0].file.size
  const wrong = list.find((p, i) => (i < list.length - 1 ? p.file.size !== size : p.file.size > size))
  if (wrong) throw new Error(`${name}: Teil ${wrong.nr} ist unvollständig geladen oder gehört zu einem anderen Export.`)
  return new Blob(list.map((p) => p.file))
}
