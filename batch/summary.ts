// summary.md of a measurement and overview.md of a folder: short enough to be
// read first, by people and by agents, instead of the large files.

import path from 'node:path'
import type { OcrResult } from '../web/src/lib/ocrscan.ts'
import type { Transcript } from '../web/src/lib/transcribe.svelte.ts'
import { clean, json, lines, parseCsv, read, writeWhole } from './files.ts'

export interface Row {
  dir: string
  name: string
  started: number
  seconds: number
  range: string
  speech: number
  texts: number
  places: string[]
}

const clock = (t: number) => new Date(t).toLocaleTimeString('de-DE')
const since = (ms: number) => `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}`
const oneLine = (s: string) => s.replace(/\s+/g, ' ').trim()
const KIND: Record<string, string> = { location: 'Ort', mark: 'Markierung', photo: 'Foto' }

export function summary(dir: string): Row {
  const meta = json<{ id: string; name: string; notes?: string; started_ms: number; ended_ms: number | null; frames: number }>(path.join(dir, 'session.json'))!
  const tr = json<Transcript>(path.join(dir, 'transcript.json'))
  const ocr = json<OcrResult>(path.join(dir, 'ocr.json'))
  const markers = lines<{ time_ms: number; kind: string; label: string; note?: string }>(path.join(dir, 'markers.jsonl'))
  const [head = [], ...rows] = parseCsv(read(path.join(dir, 'frames.csv')) ?? '')
  const col = (c: string) => {
    const i = head.indexOf(c)
    return rows.map((r) => (i >= 0 && r[i] !== undefined && r[i] !== '' ? Number(r[i]) : NaN))
  }
  const time = col('time_ms'), min = col('min_c'), max = col('max_c'), mean = col('mean_c'), floor = col('floor_est')
  const known = (a: number[]) => a.filter(Number.isFinite)
  const low = (a: number[]) => known(a).reduce((x, y) => Math.min(x, y), Infinity)
  const high = (a: number[]) => known(a).reduce((x, y) => Math.max(x, y), -Infinity)
  const avg = (a: number[]) => known(a).reduce((x, y) => x + y, 0) / known(a).length
  const temps = (from: number, to: number) => {
    // The frames meanwhile, at least the nearest one.
    let ix = time.flatMap((t, i) => (t >= from && t <= to ? [i] : []))
    if (!ix.length && time.length) ix = [time.reduce((b, t, i) => (Math.abs(t - from) < Math.abs(time[b] - from) ? i : b), 0)]
    if (!ix.length || Math.abs(time[ix[0]] - from) > 5000) return ''
    const pick = (a: number[]) => ix.map((i) => a[i])
    const f = known(pick(floor))[0]
    return ` [Bild ${rows[ix[0]][head.indexOf('seq')]}; ${clean(low(pick(min)))}–${clean(high(pick(max)))} °C, Mittel ${clean(avg(pick(mean)))}${f ? `; Stockwerk ${f > 0 ? '+' : ''}${f}` : ''}]`
  }
  const end = meta.ended_ms ?? time.at(-1) ?? meta.started_ms
  const range = known(max).length ? `${clean(low(min))} bis ${clean(high(max))} °C` : ''

  const ev: { t: number; text: string }[] = []
  for (const m of markers)
    if (m.kind !== 'voice') ev.push({ t: m.time_ms, text: `**${KIND[m.kind] ?? (m.kind || 'Markierung')}:** ${oneLine(m.label)}${m.note ? ` – ${oneLine(m.note)}` : ''}${temps(m.time_ms, m.time_ms)}` })
  const said = (tr?.tracks ?? []).flatMap((t) => t.segments)
  for (const s of said) ev.push({ t: s.start_ms, text: `**Gesagt:** „${oneLine(s.text)}“${temps(s.start_ms, s.end_ms)}` })
  for (const x of ocr?.texts ?? []) ev.push({ t: x.first_ms, text: `**Text im Bild:** „${oneLine(x.text)}“ (${x.conf} %, ${x.seqs.length} Bild${x.seqs.length > 1 ? 'er' : ''} ab ${x.seqs[0]})` })
  ev.sort((a, b) => a.t - b.t)

  let s = `# ${oneLine(meta.name)}\n\n`
  s += `- Beginn ${new Date(meta.started_ms).toLocaleString('de-DE')}, Dauer ${since(end - meta.started_ms)} min, ${meta.frames} Wärmebilder\n`
  if (range) s += `- Temperaturen im Bild: ${range}, im Mittel ${clean(avg(mean))} °C\n`
  if (known(floor).length && high(floor) !== low(floor)) s += `- Stockwerke (aus dem Luftdruck, vom Start aus): ${low(floor)} bis ${high(floor)}\n`
  if (meta.notes?.trim()) s += `- Notizen: ${oneLine(meta.notes)}\n`
  const open = markers.filter((m) => (m as { audio?: string }).audio).length
  if (open) s += `- ${open} Tonspur${open > 1 ? 'en' : ''} im Ordner (nicht gelöscht)\n`
  s += `\nAutomatisch gehört und gelesen, kann Fehler enthalten. Einzelwerte: \`frames.csv\`, Erklärung aller Dateien: \`README.md\`.\n\n## Ablauf\n\n`
  s += ev.length ? ev.map((e) => `- ${clock(e.t)} (${since(Math.max(0, e.t - meta.started_ms))}) ${e.text}\n`).join('') : 'Keine Markierungen, nichts gesagt, kein Text erkannt.\n'
  writeWhole(path.join(dir, 'summary.md'), s)
  return {
    dir,
    name: oneLine(meta.name),
    started: meta.started_ms,
    seconds: (end - meta.started_ms) / 1000,
    range,
    speech: said.length,
    texts: ocr?.texts.length ?? 0,
    places: [...new Set(markers.filter((m) => m.kind === 'location').map((m) => oneLine(m.label)))],
  }
}

export function overview(root: string, rows: Row[]): string {
  const c = (s: string) => s.replace(/\|/g, '\\|')
  let s = `# Isotherm-Messungen\n\n${rows.length} Messungen, Stand ${new Date().toLocaleString('de-DE')}. Je Messung steht das Wichtigste in \`summary.md\`.\n\n`
  s += `| Beginn | Messung | Dauer | Temperaturen | Orte | Gesagt | Texte |\n|---|---|---|---|---|---|---|\n`
  for (const r of [...rows].sort((a, b) => a.started - b.started)) {
    const link = path.relative(root, path.join(r.dir, 'summary.md')).split(path.sep).map(encodeURIComponent).join('/')
    s += `| ${new Date(r.started).toLocaleString('de-DE')} | [${c(r.name)}](${link}) | ${since(r.seconds * 1000)} | ${r.range} | ${c(r.places.join(', '))} | ${r.speech} | ${r.texts} |\n`
  }
  return s
}
