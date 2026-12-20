// Transcribes the sound tracks of all measurements in a folder, reads the text
// in their camera pictures and writes a short summary of each, without the app.
// Same code and same files as the app (transcript.json, ocr.json); sound tracks
// are deleted once their text is saved, unless --ton-behalten.
//
// Started by packaging/nachbereiten.sh, which fetches Node and the packages.

import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { parseArgs } from 'node:util'
import { hear, understood } from '../web/src/lib/whisper.ts'
import { OCR_ENGINE, detSize, readPicture } from '../web/src/lib/ppocr.ts'
import { SAMPLE, SCAN_LONG, choose, ocrResult, plausible, scenesOf, seen } from '../web/src/lib/ocrscan.ts'
import type { OcrLine, OcrResult, Seen } from '../web/src/lib/ocrscan.ts'
import type { Transcript } from '../web/src/lib/transcribe.svelte.ts'
import { MODELS, decodeAudio, ocrNets, pixels, whisper } from './engines.ts'
import { listTar } from '../web/src/lib/tar.ts'
import { clean, json, lines, refreshTable, refreshReadme, writeWhole } from './files.ts'
import { overview, summary, type Row } from './summary.ts'

const HELP = `Isotherm-Messungen nachbereiten: Ton transkribieren, Schrift in den Kamerabildern
lesen, Zusammenfassungen schreiben.

  nachbereiten [ORDNER …]     Ordner mit Messungen (auch mit Unterordnern) oder
                              exportierten .tar-Dateien (auch in
                              Teilen: .tar.001, .tar.002, …); ohne Angabe: der aktuelle

  --ton-behalten      Tonspuren nicht löschen (sonst: nach dem Transkribieren weg,
                      außer es wurde kaum etwas verstanden)
  --nur-ton           nur transkribieren
  --nur-text          nur Schrift in den Bildern lesen
  --modell NAME       ${Object.keys(MODELS).join(', ')} (Vorgabe: genau)
  --sprache NAME      german, english, … oder auto (Vorgabe: german)
  --neu               Schrift noch einmal lesen, auch wenn sie schon gelesen ist
  --probe             nur zeigen, was zu tun wäre

Ergebnis je Messung: transcript.json, ocr.json, summary.md; im Ordner: overview.md.
Fertiges wird übersprungen, ein abgebrochener Lauf macht beim nächsten Mal weiter.`

const { values: opt, positionals } = (() => {
  try {
    return parseArgs({
      allowPositionals: true,
      options: {
        'ton-behalten': { type: 'boolean' },
        'nur-ton': { type: 'boolean' },
        'nur-text': { type: 'boolean' },
        modell: { type: 'string', default: 'genau' },
        sprache: { type: 'string', default: 'german' },
        neu: { type: 'boolean' },
        probe: { type: 'boolean' },
        help: { type: 'boolean', short: 'h' },
      },
    })
  } catch (e) {
    console.error(`${(e as Error).message}\n\n${HELP}`)
    process.exit(2)
  }
})()
if (opt.help) {
  console.log(HELP)
  process.exit(0)
}
const model = MODELS[opt.modell!]
if (!model) {
  console.error(`Unbekanntes Modell „${opt.modell}“. Es gibt: ${Object.keys(MODELS).join(', ')}`)
  process.exit(2)
}
const language = opt.sprache === 'auto' ? null : opt.sprache!

/** Running progress only for people watching; logs and agents get the results. */
const tty = process.stderr.isTTY
const progress = (s: string) => tty && process.stderr.write(`\r\x1b[2K  ${s}`)
const clear = () => tty && process.stderr.write('\r\x1b[2K')

interface Meta {
  format: string
  id: string
  name: string
  started_ms: number
  ended_ms: number | null
}
interface Marker {
  time_ms: number
  audio?: string
  duration_ms?: number
}
interface CameraPic {
  seq: number
  time_ms: number
  off: number
  len: number
  width: number
  height: number
  dt_ms?: number
}

const isSession = (dir: string) => json<Meta>(path.join(dir, 'session.json'))?.format?.startsWith('isotherm-session/') ?? false

/** Measurement folders below `dir`; exported .tar files are unpacked next to themselves. */
function find(dir: string, depth = 0): string[] {
  if (isSession(dir)) return [dir]
  if (depth > 5) return []
  const out = new Set<string>()
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name)
    if (e.isDirectory() && !e.name.startsWith('.') && e.name !== 'node_modules' && e.name !== 'isotherm-werkzeug') for (const s of find(p, depth + 1)) out.add(s)
    // An export, or the first part of one (….tar.001, ….tar.002, …).
    else if (e.isFile() && /\.tar(\.0*1)?$/.test(e.name)) {
      const s = unpack(p)
      if (s) out.add(s)
    }
  }
  return [...out].sort()
}

/** The export `file` belongs to: itself, or all parts in order. */
function partsOf(file: string): string[] {
  const m = file.match(/^(.*\.tar)\.(\d+)$/)
  if (!m) return [file]
  const out: string[] = []
  for (let n = 1; ; n++) {
    const p = `${m[1]}.${String(n).padStart(m[2].length, '0')}`
    if (!fs.existsSync(p)) return out
    out.push(p)
  }
}

/** Unpacks an export (one folder) once; null if it is something else. */
function unpack(file: string): string | null {
  const parts: { fd: number; from: number; size: number }[] = []
  let size = 0
  let tmp = ''
  try {
    for (const p of partsOf(file)) {
      const fd = fs.openSync(p, 'r')
      parts.push({ fd, from: size, size: fs.fstatSync(fd).size })
      size += parts[parts.length - 1].size
    }
    const read = (at: number, len: number) => {
      const b = Buffer.alloc(len)
      let done = 0
      for (const p of parts) {
        while (done < len && at + done >= p.from && at + done < p.from + p.size) {
          const n = fs.readSync(p.fd, b, done, Math.min(len - done, p.from + p.size - at - done), at + done - p.from)
          if (!n) throw new Error('lässt sich nicht lesen')
          done += n
        }
      }
      return b
    }
    // Something else that is called .tar.
    if (size < 512 || read(257, 5).toString() !== 'ustar') return null
    const entries = listTar(size, read)
    const top = entries[0]?.dir
    if (!top || entries.some((e) => e.dir !== top)) return null
    const target = path.join(path.dirname(file), top)
    if (fs.existsSync(target)) return isSession(target) ? target : null
    if (opt.probe) {
      console.log(`${file}: würde entpackt`)
      return null
    }
    tmp = `${target}.entpacken`
    fs.rmSync(tmp, { recursive: true, force: true })
    fs.mkdirSync(tmp)
    for (const e of entries) {
      const out = fs.openSync(path.join(tmp, e.name), 'w')
      try {
        for (let done = 0; done < e.size; ) {
          const b = read(e.offset + done, Math.min(1 << 20, e.size - done))
          fs.writeFileSync(out, b)
          done += b.length
        }
      } finally {
        fs.closeSync(out)
      }
    }
    if (!isSession(tmp)) return null
    fs.renameSync(tmp, target)
    tmp = ''
    console.log(`Entpackt: ${file} (die .tar bleibt, auch mit ihrem Ton)`)
    return target
  } catch (e) {
    // One broken download does not stop the others.
    console.error(`${file}: ${(e as Error).message}`)
    return null
  } finally {
    for (const p of parts) fs.closeSync(p.fd)
    if (tmp) fs.rmSync(tmp, { recursive: true, force: true })
  }
}

/** Removes a sound track; its marker stays with `audio_deleted` (like the app does it). */
function deleteAudio(dir: string, name: string) {
  const file = path.join(dir, 'markers.jsonl')
  const out = fs
    .readFileSync(file, 'utf8')
    .split('\n')
    .map((l) => {
      try {
        const m = JSON.parse(l)
        if (m.audio !== name) return l
        delete m.audio
        return JSON.stringify({ ...m, audio_deleted: true })
      } catch {
        return l
      }
    })
  writeWhole(file, out.join('\n'))
  fs.rmSync(path.join(dir, name), { force: true })
}

interface Work {
  dir: string
  meta: Meta
  /** Sound tracks without text, and those with text that are still there. */
  tracks: Marker[]
  spoken: string[]
  ocr: boolean
}

function plan(dir: string): Work | string {
  const meta = json<Meta>(path.join(dir, 'session.json'))!
  const frames = path.join(dir, 'frames.isr')
  if (!meta.ended_ms && fs.existsSync(frames) && Date.now() - fs.statSync(frames).mtimeMs < 120_000) return 'läuft noch, übersprungen'
  const markers = lines<Marker>(path.join(dir, 'markers.jsonl')).filter((m) => m.audio && path.basename(m.audio) === m.audio && fs.existsSync(path.join(dir, m.audio)))
  const done = new Map((json<Transcript>(path.join(dir, 'transcript.json'))?.tracks ?? []).map((t) => [t.audio, t]))
  const old = json<OcrResult>(path.join(dir, 'ocr.json'))
  return {
    dir,
    meta,
    tracks: opt['nur-text'] ? [] : markers.filter((m) => !done.has(m.audio!)).sort((a, b) => a.time_ms - b.time_ms),
    // Only tracks that gave real text: else the sound may be all there is.
    spoken: opt['nur-text'] || opt['ton-behalten'] ? [] : markers.filter((m) => understood(done.get(m.audio!)?.segments ?? [])).map((m) => m.audio!),
    ocr: !opt['nur-ton'] && (fs.existsSync(path.join(dir, 'camera.mjpg')) || fs.existsSync(path.join(dir, 'phone.mjpg'))) && (opt.neu || old?.engine !== OCR_ENGINE),
  }
}

async function transcribe(w: Work, notes: string[]) {
  const file = path.join(w.dir, 'transcript.json')
  const t: Transcript = json<Transcript>(file) ?? { engine: '', model: '', language, created: '', tracks: [] }
  for (const [i, m] of w.tracks.entries()) {
    const name = `Ton ${i + 1}/${w.tracks.length}`
    progress(`${name}: lesen …`)
    const audio = await decodeAudio(path.join(w.dir, m.audio!))
    const asr = await whisper(model, progress)
    const segments: Transcript['tracks'][number]['segments'] = []
    const duration_ms = m.duration_ms ?? Math.round(audio.length / 16)
    await hear(asr, audio, language, {
      progress: (d, n) => progress(`${name}: transkribieren, ${Math.round((100 * d) / Math.max(1, n))} % von ${Math.round(audio.length / 16000)} s`),
      segment: (s) => segments.push({ start_ms: Math.round(m.time_ms + s.start * 1000), end_ms: Math.round(m.time_ms + s.end * 1000), text: s.text }),
    })
    Object.assign(t, { engine: 'whisper (transformers.js, cpu)', model: model.id, language, created: new Date().toISOString() })
    t.tracks = [...t.tracks.filter((x) => x.audio !== m.audio), { audio: m.audio!, start_ms: m.time_ms, duration_ms, segments }].sort((a, b) => a.start_ms - b.start_ms)
    writeWhole(file, JSON.stringify(t, null, 2))
    if (understood(segments)) w.spoken.push(m.audio!)
    else notes.push(`${m.audio}: kaum etwas verstanden${opt['ton-behalten'] ? '' : ', Ton bleibt'}`)
  }
}

/**
 * Text in the camera pictures (camera.mjpg) and, with a FLIR ONE, in the phone
 * camera's pictures besides (phone.mjpg, lines marked `source: "phone"`).
 */
async function readText(w: Work) {
  const found: OcrLine[] = []
  const n = { pictures: 0, scenes: 0, read: 0 }
  for (const stream of ['camera', 'phone'] as const) {
    if (!fs.existsSync(path.join(w.dir, `${stream}.mjpg`))) continue
    const r = await readStream(w, stream, found)
    n.pictures += r.pictures
    n.scenes += r.scenes
    n.read += r.read
  }
  writeWhole(path.join(w.dir, 'ocr.json'), JSON.stringify(ocrResult(OCR_ENGINE, n, found), null, 2))
}

async function readStream(w: Work, stream: 'camera' | 'phone', found: OcrLine[]) {
  const name = stream === 'phone' ? 'Handyfotos: ' : ''
  // Own pictures only (a frame that refers to a neighbour's shows the same).
  const pics = lines<CameraPic>(path.join(w.dir, `${stream}.jsonl`))
    .filter((p) => typeof p.seq === 'number' && p.len > 0 && !p.dt_ms)
    .sort((a, b) => a.seq - b.seq)
  const fd = fs.openSync(path.join(w.dir, `${stream}.mjpg`), 'r')
  try {
    const jpeg = (p: CameraPic) => {
      const b = Buffer.alloc(p.len)
      if (fs.readSync(fd, b, 0, p.len, p.off) < p.len) throw new Error(`${stream}.mjpg ist abgeschnitten`)
      return b
    }
    // A picture cut off by an abrupt end is left out.
    const step = Math.max(1, Math.ceil(pics.length / SAMPLE))
    const sample = pics.filter((_, i) => i % step === 0)
    const all: Seen<CameraPic>[] = []
    for (let i = 0; i < sample.length; i += 8) {
      progress(`${name}Bilder sichten: ${i} von ${sample.length}`)
      const part = await Promise.all(
        sample.slice(i, i + 8).map(async (p) => {
          const k = Math.min(1, SCAN_LONG / Math.max(p.width, p.height))
          try {
            return seen(p, await pixels(jpeg(p), Math.max(9, Math.round(p.width * k)), Math.max(8, Math.round(p.height * k))))
          } catch {
            return null
          }
        }),
      )
      for (const s of part) if (s) all.push(s)
    }
    const scenes = scenesOf(all)
    const toRead = choose(scenes)
    const nets = toRead.length ? await ocrNets(progress) : null
    for (const [i, p] of toRead.entries()) {
      progress(`${name}Schrift lesen: Bild ${i + 1} von ${toRead.length}`)
      const b = jpeg(p)
      const [img, small] = await Promise.all([pixels(b, p.width, p.height), pixels(b, ...detSize(p.width, p.height))])
      for (const l of await readPicture(nets!, img, small)) {
        const conf = Math.round(l.conf * 100)
        if (plausible(l.text, conf)) found.push({ seq: p.seq, time_ms: p.time_ms, text: l.text, conf, box: l.box, ...(stream === 'phone' ? { source: stream } : {}) })
      }
    }
    return { pictures: pics.length, scenes: scenes.length, read: toRead.length }
  } finally {
    fs.closeSync(fd)
  }
}

const roots = (positionals.length ? positionals : ['.']).map((p) => path.resolve(p.replace(/^~(?=\/|$)/, os.homedir())))
for (const r of roots)
  if (!fs.existsSync(r) || !fs.statSync(r).isDirectory()) {
    console.error(`Kein Ordner: ${r}`)
    process.exit(2)
  }

let failed = 0
const started = Date.now()
for (const root of roots) {
  const dirs = find(root)
  if (!dirs.length) {
    console.error(`Keine Messungen in ${root} gefunden (gesucht: Ordner mit session.json oder exportierte .tar).`)
    failed++
    continue
  }
  console.log(`${dirs.length} Messung${dirs.length > 1 ? 'en' : ''} in ${root}`)
  const rows: Row[] = []
  for (const [i, dir] of dirs.entries()) {
    const label = `[${i + 1}/${dirs.length}] ${path.relative(root, dir) || path.basename(dir)}`
    const w = plan(dir)
    if (typeof w === 'string') {
      console.log(`${label}: ${w}`)
      continue
    }
    if (opt.probe) {
      const todo = [w.tracks.length && `${w.tracks.length} × Ton transkribieren`, w.ocr && 'Schrift lesen', !opt['ton-behalten'] && w.tracks.length + w.spoken.length && `${w.tracks.length + w.spoken.length} × Ton löschen`]
      console.log(`${label}: ${todo.filter(Boolean).join(', ') || 'fertig'}`)
      continue
    }
    const notes: string[] = []
    // One broken measurement or step must not keep the others from being done.
    const step = async (what: string, f: () => unknown) => {
      try {
        await f()
        return true
      } catch (e) {
        failed++
        notes.push(`FEHLER ${what}: ${(e as Error).message}`)
        return false
      }
    }
    const t0 = Date.now()
    if (tty) progress(label)
    if (w.tracks.length) await step('Ton', () => transcribe(w, notes))
    // Deleted only after transcript.json is on the disk.
    let deleted = 0
    if (!opt['ton-behalten'])
      await step('Ton löschen', () => {
        for (const a of w.spoken) {
          deleteAudio(dir, a)
          deleted++
        }
      })
    if (w.ocr) await step('Schrift', () => readText(w))
    await step('Zusammenfassung', () => {
      if (w.tracks.length || w.ocr || deleted) refreshTable(dir)
      rows.push(summary(dir))
      refreshReadme(dir)
    })
    clear()
    const r = rows.at(-1)
    const s = r?.dir === dir ? `${r.speech} Sätze, ${r.texts} Texte` : ''
    const took = w.tracks.length || w.ocr ? `, ${Math.round((Date.now() - t0) / 1000)} s` : ', war schon fertig'
    console.log(`${label}: ${s}${deleted ? `, ${deleted} × Ton gelöscht` : ''}${took}${notes.map((n) => `\n    ${n}`).join('')}`)
  }
  if (rows.length && !isSession(root)) {
    const file = path.join(root, 'overview.md')
    writeWhole(file, overview(root, rows))
    console.log(`Übersicht: ${file}`)
  }
}
if (!opt.probe) console.log(`${failed ? `Fertig, aber ${failed} Fehler (siehe oben)` : 'Fertig'} nach ${clean((Date.now() - started) / 60000)} min.`)
process.exit(failed ? 1 : 0)
