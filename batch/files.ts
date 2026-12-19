// Reading and completing the files of a measurement folder.

import fs from 'node:fs'
import path from 'node:path'
import type { OcrResult } from '../web/src/lib/ocrscan.ts'
import type { Transcript } from '../web/src/lib/transcribe.svelte.ts'

export const read = (file: string) => {
  try {
    return fs.readFileSync(file, 'utf8')
  } catch {
    return null
  }
}

export function json<T>(file: string): T | null {
  try {
    return JSON.parse(read(file) ?? '') as T
  } catch {
    return null
  }
}

/** A .jsonl file; lines cut off by an abrupt end are left out. */
export const lines = <T>(file: string): T[] =>
  (read(file) ?? '').split('\n').flatMap((l) => {
    try {
      return [JSON.parse(l) as T]
    } catch {
      return []
    }
  })

/** Whole or not at all, and on the disk when this returns. */
export function writeWhole(file: string, data: string) {
  const tmp = `${file}.tmp`
  const fd = fs.openSync(tmp, 'w')
  try {
    fs.writeFileSync(fd, data)
    fs.fsyncSync(fd)
  } finally {
    fs.closeSync(fd)
  }
  fs.renameSync(tmp, file)
}

export const clean = (v: number, digits = 1) => v.toFixed(digits).replace('.', ',')

export function parseCsv(text: string): string[][] {
  const rows: string[][] = []
  for (const line of text.matchAll(/(?:"(?:[^"]|"")*"|[^\n"])+/g))
    rows.push([...line[0].replace(/\r$/, '').matchAll(/(?:^|,)(?:"((?:[^"]|"")*)"|([^,]*))/g)].map((m) => (m[1] !== undefined ? m[1].replace(/""/g, '"') : (m[2] ?? ''))))
  return rows
}
const cell = (s: string) => (/[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s)

/** Fills the columns speech and text_in_picture of frames.csv (as derive.rs does). */
export function refreshTable(dir: string) {
  const file = path.join(dir, 'frames.csv')
  const text = read(file)
  if (!text) return
  const [head, ...rows] = parseCsv(text)
  for (const c of ['speech', 'text_in_picture']) if (!head.includes(c)) head.push(c)
  const at = (c: string) => head.indexOf(c)
  const said = (json<Transcript>(path.join(dir, 'transcript.json'))?.tracks ?? []).flatMap((t) => t.segments).sort((a, b) => b.start_ms - a.start_ms)
  const texts = new Map<number, string[]>()
  for (const l of json<OcrResult>(path.join(dir, 'ocr.json'))?.lines ?? []) texts.set(l.seq, [...(texts.get(l.seq) ?? []), l.text])
  for (const r of rows) {
    while (r.length < head.length) r.push('')
    const t = Number(r[at('time_ms')])
    r[at('speech')] = said.find((s) => s.start_ms <= t && t <= s.end_ms)?.text ?? ''
    r[at('text_in_picture')] = texts.get(Number(r[at('seq')]))?.join(' | ') ?? ''
  }
  writeWhole(file, [head, ...rows].map((r) => r.map(cell).join(',')).join('\n') + '\n')
}

const NOTES: Record<string, string> = {
  'summary.md': '**The short version** (German): what was said, read and marked, in order of time, with temperatures.',
  'transcript.json': 'What was said, transcribed automatically (Whisper): `tracks[].segments[]` with `start_ms`, `end_ms` (absolute) and `text`. May contain mishearings.',
  'ocr.json': 'Text read automatically in the camera pictures (OCR): `lines[]` per picture (`seq`, `text`, `conf` %, `box` 0..1 of the picture) and `texts[]` (each text once, with all frames it was seen on). May contain misreadings.',
}

/** Lists the new files in the README.md of the measurement. */
export function refreshReadme(dir: string) {
  const file = path.join(dir, 'README.md')
  const old = read(file)
  if (!old?.includes('\n## Files\n\n')) return
  const add = Object.entries(NOTES).filter(([f]) => fs.existsSync(path.join(dir, f)) && !old.includes(`- \`${f}\``))
  let text = old.replace('\n## Files\n\n', () => `\n## Files\n\n${add.map(([f, n]) => `- \`${f}\`: ${n}\n`).join('')}`)
  const sound = fs.readdirSync(dir).some((f) => f.startsWith('voice-'))
  if (!sound) text = text.replace(/^- `voice-<ms>.*\n/m, '')
  // The hint to run this has done its job.
  text = text.replace(/\n## Not processed yet\n[\s\S]*?(?=\n## )/, '')
  if (text !== old) writeWhole(file, text)
}
