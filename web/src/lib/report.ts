// The documentation package of a measurement: one ZIP with
//
//   Bericht.html   for people: overview, course of events (places, marks,
//                  what was said, text found), pictures
//   bericht.md     the same as Markdown, for agents and further processing
//   bilder/        per key moment: thermal image, camera picture, overlay
//   daten/         session.json, markers.jsonl, transcript.json, ocr.json,
//                  frames.csv, README.md, … (not the large raw files: those
//                  come with "Rohdaten")
//
// Built in the browser from what the store hands out, so it works in the app
// and in the web viewer alike.

import { store, type Marker, type SessionMeta, type Timeline } from './api'
import { loadCameraPic, type CameraPic } from './camrec.svelte'
import { kindLabel } from './format'
import type { OcrResult } from './ocr.svelte'
import { compose, invert, toSensor, uvAffine, viewSize, type Orient } from './orient'
import { scalePos, sessionScale, smartScale, squeezed, type Scale } from './colorrange'
import { cssGradient, lut } from './palettes'
import { toC, type Frame } from './protocol'
import type { Transcript } from './transcribe.svelte'
import { zip, type ZipEntry } from './zip'

export interface ReportInput {
  meta: SessionMeta
  markers: Marker[]
  transcript: Transcript | null
  ocr: OcrResult | null
  camIndex: Map<number, CameraPic> | null
  timeline: Timeline | null
  analysis: unknown
  palette: string
  /** The recorded frame nearest to time t. */
  frameAt(t: number): Promise<Frame | null>
  /** How the frame with this seq is shown upright. */
  orientAt(seq: number): Orient
  onProgress(text: string): void
}

interface Moment {
  t: number
  title: string
  kind: 'start' | 'hot' | 'marker' | 'text'
  ocrBoxes?: [number, number, number, number][]
  seq?: number
  files?: { thermal?: string; camera?: string; overlay?: string }
  caption?: string
}

const SCALE = 3
const MAX_MOMENTS = 40

const pad = (n: number, w = 2) => String(n).padStart(w, '0')
const clock = (ms: number) => new Date(ms).toLocaleTimeString('de-DE')
const since = (ms: number, start: number) => {
  const s = Math.max(0, Math.round((ms - start) / 1000))
  return `${Math.floor(s / 60)}:${pad(s % 60)}`
}
const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!)
const slug = (s: string) =>
  s.toLowerCase().replace(/[äöüß]/g, (c) => ({ ä: 'ae', ö: 'oe', ü: 'ue', ß: 'ss' })[c]!).replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 30) || 'bild'

async function jpeg(c: OffscreenCanvas, q = 0.88) {
  return new Uint8Array(await (await c.convertToBlob({ type: 'image/jpeg', quality: q })).arrayBuffer())
}

/** Thermal frame in colour, upright, with a caption line. */
/** range: the same for all pictures of the report, so their colours compare. */
function thermal(f: Frame, o: Orient, palette: string, range: Scale | null) {
  const [vw, vh] = viewSize(f.width, f.height, o)
  const sorted = Uint16Array.from(f.raw).sort()
  const q = (p: number) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))]
  const scale = range ?? smartScale({ min: q(0), max: q(1), p1: q(0.01), p25: q(0.25), p75: q(0.75), p99: q(0.99) })
  const pal = lut(palette)
  const img = new ImageData(vw, vh)
  for (let y = 0; y < vh; y++)
    for (let x = 0; x < vw; x++) {
      const [sx, sy] = toSensor(x, y, f.width, f.height, o)
      const v = f.raw[sy * f.width + sx]
      const k = Math.round(scalePos(scale, v) * 255) * 4
      const i = (y * vw + x) * 4
      img.data[i] = pal[k]
      img.data[i + 1] = pal[k + 1]
      img.data[i + 2] = pal[k + 2]
      img.data[i + 3] = 255
    }
  const small = new OffscreenCanvas(vw, vh)
  small.getContext('2d')!.putImageData(img, 0, 0)
  let min = 65535, max = 0
  for (const v of f.raw) (min = Math.min(min, v)), (max = Math.max(max, v))
  return { small, vw, vh, min: toC(min), max: toC(max) }
}

function withCaption(src: CanvasImageSource, w: number, h: number, text: string) {
  const c = new OffscreenCanvas(w, h + 34)
  const ctx = c.getContext('2d')!
  ctx.fillStyle = '#111317'
  ctx.fillRect(0, 0, w, h + 34)
  ctx.imageSmoothingEnabled = true
  ctx.drawImage(src, 0, 0, w, h)
  ctx.fillStyle = '#e8e8ea'
  ctx.font = '16px sans-serif'
  ctx.fillText(text, 10, h + 23)
  return c
}

/** Camera picture under the thermal image (half and half), at thermal view size × SCALE. */
function overlay(th: OffscreenCanvas, vw: number, vh: number, cam: ImageBitmap, p: CameraPic, o: Orient) {
  const W = vw * SCALE, H = vh * SCALE
  const cw = Math.min(cam.width, 1280), ch = Math.round((cam.height * cw) / cam.width)
  const cc = new OffscreenCanvas(cw, ch)
  cc.getContext('2d')!.drawImage(cam, 0, 0, cw, ch)
  const cd = cc.getContext('2d')!.getImageData(0, 0, cw, ch).data
  const tc = new OffscreenCanvas(W, H)
  const tctx = tc.getContext('2d')!
  tctx.imageSmoothingEnabled = false
  tctx.drawImage(th, 0, 0, W, H)
  const out = tctx.getImageData(0, 0, W, H)
  const t = compose({ M: p.a, m: p.b }, invert(uvAffine(o))) // view uv → camera uv
  for (let y = 0; y < H; y++)
    for (let x = 0; x < W; x++) {
      const u = (x + 0.5) / W, v = (y + 0.5) / H
      const cu = t.M[0] * u + t.M[2] * v + t.m[0], cv = t.M[1] * u + t.M[3] * v + t.m[1]
      if (cu < 0 || cv < 0 || cu >= 1 || cv >= 1) continue
      const j = (Math.floor(cv * ch) * cw + Math.floor(cu * cw)) * 4
      const i = (y * W + x) * 4
      for (let k = 0; k < 3; k++) out.data[i + k] = (out.data[i + k] + cd[j + k]) >> 1
    }
  tctx.putImageData(out, 0, 0)
  return tc
}

/** Camera picture with the recognised text framed. */
function framed(cam: ImageBitmap, boxes: [number, number, number, number][]) {
  const c = new OffscreenCanvas(cam.width, cam.height)
  const ctx = c.getContext('2d')!
  ctx.drawImage(cam, 0, 0)
  ctx.strokeStyle = '#ffcc00'
  ctx.lineWidth = Math.max(2, cam.width / 400)
  for (const [x0, y0, x1, y1] of boxes) ctx.strokeRect(x0 * cam.width, y0 * cam.height, (x1 - x0) * cam.width, (y1 - y0) * cam.height)
  return c
}

/** Key moments: start, hottest moment, every marker, every text found (first sighting). */
function moments(r: ReportInput): Moment[] {
  const out: Moment[] = [{ t: r.meta.started_ms, title: 'Beginn der Messung', kind: 'start' }]
  const tl = r.timeline
  if (tl?.max.length) {
    let k = 0
    tl.max.forEach((v, i) => v > tl.max[k] && (k = i))
    // The overview is in °C already.
    out.push({ t: tl.time_ms[k], title: `Heißester Moment (${tl.max[k].toFixed(1)} °C)`, kind: 'hot' })
  }
  // Sound tracks are in the course of events as text.
  for (const m of r.markers.filter((m) => m.kind !== 'voice'))
    out.push({ t: m.time_ms, title: `${kindLabel[m.kind] ?? m.kind}: ${m.label}${m.note && m.kind !== 'location' ? ` – ${m.note}` : ''}`, kind: 'marker' })
  for (const tx of r.ocr?.texts.slice(0, 15) ?? []) {
    const seq = tx.seqs[0]
    out.push({
      t: tx.first_ms,
      title: `Text: „${tx.text}“`,
      kind: 'text',
      seq,
      // Boxes are drawn on the camera picture: not those read in a phone picture.
      ocrBoxes: r.ocr!.lines.filter((l) => l.seq === seq && !l.source).map((l) => l.box),
    })
  }
  out.sort((a, b) => a.t - b.t)
  // Moments within 2 s of each other share pictures; text only with text
  // read on the same picture (its picture shows where the text is).
  const kept: Moment[] = []
  for (const m of out) {
    const prev = kept[kept.length - 1]
    const near = prev && m.t - prev.t < 2000
    const same = near && (m.kind === 'text' || prev.kind === 'text' ? m.kind === prev.kind && m.seq === prev.seq : true)
    if (same) {
      prev.title += ` · ${m.title}`
      continue
    }
    kept.push(m)
  }
  return kept.slice(0, MAX_MOMENTS)
}

/** Camera picture of the frame nearest to t (or of seq). */
function picNear(index: Map<number, CameraPic> | null, t: number, seq?: number): CameraPic | null {
  if (!index) return null
  if (seq != null && index.has(seq)) return index.get(seq)!
  let best: CameraPic | null = null
  for (const p of index.values()) if (!best || Math.abs(p.time_ms - t) < Math.abs(best.time_ms - t)) best = p
  return best && Math.abs(best.time_ms - t) < 3000 ? best : null
}

interface Event {
  t: number
  kind: string
  text: string
  moment?: Moment
}

function events(r: ReportInput, ms: Moment[]): Event[] {
  const ev: Event[] = []
  for (const m of r.markers) if (m.kind !== 'voice') ev.push({ t: m.time_ms, kind: kindLabel[m.kind] ?? m.kind, text: m.label + (m.note && m.kind !== 'location' ? ` – ${m.note}` : '') })
  for (const tr of r.transcript?.tracks ?? []) for (const s of tr.segments) ev.push({ t: s.start_ms, kind: 'Gesagt', text: s.text })
  for (const tx of r.ocr?.texts ?? []) ev.push({ t: tx.first_ms, kind: 'Text im Bild', text: tx.text })
  ev.sort((a, b) => a.t - b.t)
  for (const e of ev) e.moment = ms.find((m) => Math.abs(m.t - e.t) < 2000 && m.files)
  return ev
}

const STYLE = `body{font:15px/1.5 system-ui,sans-serif;max-width:1100px;margin:24px auto;padding:0 16px;color:#1d1f23;background:#fafafa}
h1{margin-bottom:0}.sub{color:#666;margin-top:4px}h2{margin-top:36px;border-bottom:2px solid #f08a24;padding-bottom:4px}
table{border-collapse:collapse;width:100%}td,th{border-bottom:1px solid #ddd;padding:6px 8px;text-align:left;vertical-align:top}
th{background:#f0f0f0}.k{white-space:nowrap;color:#666;font-variant-numeric:tabular-nums}.kind{font-size:12px;padding:1px 6px;border-radius:8px;background:#eee;white-space:nowrap}
.kind.Gesagt{background:#e3efff}.kind.Text{background:#fff3c4}.moment{margin:18px 0;padding:12px;background:#fff;border:1px solid #e3e3e3;border-radius:8px}
.moment .imgs{display:flex;gap:8px;flex-wrap:wrap}.moment img{max-height:300px;max-width:100%;border-radius:4px}
.facts{display:flex;gap:12px;flex-wrap:wrap}.facts div{background:#fff;border:1px solid #e3e3e3;border-radius:8px;padding:8px 14px}.facts b{display:block;font-size:20px}
a.thumb img{height:46px;border-radius:3px}code{background:#eee;padding:0 4px;border-radius:3px}`

export async function buildReport(r: ReportInput): Promise<Blob> {
  const { meta } = r
  const files: ZipEntry[] = []
  const ms = moments(r)
  const range = sessionScale(r.timeline)
  const usual = range && squeezed(range) ? `Gleichmäßig von ${toC(range.a).toFixed(1)} bis ${toC(range.b).toFixed(1)} °C, Kälteres und Heißeres gestaucht.` : ''
  // Pictures of the key moments.
  for (const [i, m] of ms.entries()) {
    r.onProgress(`Bilder: ${i + 1} von ${ms.length} …`)
    const f = await r.frameAt(m.t)
    if (!f) continue
    m.t = f.timeMs
    const o = r.orientAt(f.seq)
    const base = `bilder/${pad(i + 1)}-${slug(m.title)}`
    const th = thermal(f, o, r.palette, range)
    m.caption = `${clock(f.timeMs)} · ${since(f.timeMs, meta.started_ms)} · min ${th.min.toFixed(1)} °C · max ${th.max.toFixed(1)} °C`
    const big = new OffscreenCanvas(th.vw * SCALE, th.vh * SCALE)
    const bctx = big.getContext('2d')!
    bctx.imageSmoothingEnabled = true
    bctx.drawImage(th.small, 0, 0, big.width, big.height)
    m.files = { thermal: `${base}-waerme.jpg` }
    files.push({ name: m.files.thermal!, data: await jpeg(withCaption(big, big.width, big.height, m.caption)) })
    const p = picNear(r.camIndex, f.timeMs, m.seq ?? f.seq)
    if (p) {
      const cam = await loadCameraPic(meta.id, p).catch(() => null)
      if (cam) {
        m.files.camera = `${base}-kamera.jpg`
        files.push({ name: m.files.camera, data: await jpeg(m.ocrBoxes?.length && p.seq === m.seq ? framed(cam, m.ocrBoxes) : (() => {
          const c = new OffscreenCanvas(cam.width, cam.height)
          c.getContext('2d')!.drawImage(cam, 0, 0)
          return c
        })()) })
        m.files.overlay = `${base}-ueberlagert.jpg`
        const ov = overlay(th.small, th.vw, th.vh, cam, p, o)
        files.push({ name: m.files.overlay, data: await jpeg(withCaption(ov, ov.width, ov.height, m.caption)) })
        cam.close()
      }
    }
  }
  r.onProgress('Bericht schreiben …')
  const ev = events(r, ms)
  const dur = (meta.ended_ms ?? meta.started_ms) - meta.started_ms
  const tl = r.timeline
  const tMin = tl?.min.length ? Math.min(...tl.min) : null
  const tMax = tl?.max.length ? Math.max(...tl.max) : null
  const segs = r.transcript?.tracks.reduce((s, t) => s + t.segments.length, 0) ?? 0
  const facts: [string, string][] = [
    ['Dauer', since(meta.started_ms + dur, meta.started_ms)],
    ['Wärmebilder', meta.frames.toLocaleString('de-DE')],
    ...(tMin !== null && tMax !== null ? ([['Temperaturen', `${tMin.toFixed(1)} … ${tMax.toFixed(1)} °C`]] as [string, string][]) : []),
    ['Markierungen', String(r.markers.filter((m) => m.kind !== 'voice').length)],
    ['Gesprochen', segs ? `${segs} Abschnitte` : '–'],
    ['Texte im Bild', r.ocr ? String(r.ocr.texts.length) : '–'],
  ]
  const date = new Date(meta.started_ms).toLocaleString('de-DE', { dateStyle: 'full', timeStyle: 'short' })

  // --- HTML -----------------------------------------------------------------------
  const img = (src?: string, alt = '') => (src ? `<img src="${src}" alt="${esc(alt)}" loading="lazy">` : '')
  let h = `<!doctype html><html lang="de"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${esc(meta.name)}</title><style>${STYLE}</style></head><body>`
  h += `<h1>${esc(meta.name)}</h1><p class="sub">${esc(date)} · Isotherm-Messung <code>${esc(meta.id)}</code></p>`
  if (meta.notes?.trim()) h += `<p>${esc(meta.notes.trim()).replace(/\n/g, '<br>')}</p>`
  h += `<div class="facts">${facts.map(([k, v]) => `<div>${esc(k)}<b>${esc(v)}</b></div>`).join('')}</div>`
  h += `<h2>Ablauf</h2>`
  if (ev.length) {
    h += `<table><tr><th>Uhrzeit</th><th>Min.</th><th></th><th>Was</th><th>Bild</th></tr>`
    for (const e of ev)
      h += `<tr><td class="k">${clock(e.t)}</td><td class="k">${since(e.t, meta.started_ms)}</td><td><span class="kind ${esc(e.kind.split(' ')[0])}">${esc(e.kind)}</span></td><td>${esc(e.text)}</td><td>${e.moment?.files ? `<a class="thumb" href="#m${ms.indexOf(e.moment) + 1}">${img(e.moment.files.overlay ?? e.moment.files.thermal)}</a>` : ''}</td></tr>`
    h += `</table>`
  } else h += `<p>Keine Markierungen, kein Ton, kein Text erkannt.</p>`
  h += `<h2>Bilder</h2>`
  if (range)
    h += `<p class="sub">Gleiche Farben in allen Bildern: ${toC(range.lo).toFixed(1)} °C <span style="display:inline-block;width:180px;height:12px;vertical-align:middle;border-radius:3px;background:${cssGradient(r.palette).replace('to top', 'to right')}"></span> ${toC(range.hi).toFixed(1)} °C. ${usual}</p>`
  for (const [i, m] of ms.entries()) {
    if (!m.files) continue
    h += `<div class="moment" id="m${i + 1}"><b>${i + 1}. ${esc(m.title)}</b><div class="sub">${esc(m.caption ?? '')}</div><div class="imgs">${img(m.files.thermal, 'Wärmebild')}${img(m.files.overlay, 'Überlagert')}${img(m.files.camera, 'Kamerabild')}</div></div>`
  }
  if (r.transcript?.tracks.length) {
    h += `<h2>Gesprochenes (vollständig)</h2><p class="sub">Automatisch transkribiert (${esc(r.transcript.engine)}, ${esc(r.transcript.model)}) – kann Hörfehler enthalten.</p><table>`
    for (const tr of r.transcript.tracks) for (const s of tr.segments) h += `<tr><td class="k">${clock(s.start_ms)}</td><td>${esc(s.text)}</td></tr>`
    h += `</table>`
  }
  if (r.ocr?.texts.length) {
    h += `<h2>Erkannte Texte</h2><p class="sub">Automatisch gelesen (${esc(r.ocr.engine)}) aus ${r.ocr.read} von ${r.ocr.pictures} Kamerabildern – kann Lesefehler enthalten.</p><table><tr><th>Text</th><th>Zuerst</th><th>Auf Bildern</th><th>Sicherheit</th></tr>`
    for (const t of r.ocr.texts) h += `<tr><td>${esc(t.text)}</td><td class="k">${clock(t.first_ms)}</td><td>${t.seqs.length}</td><td>${t.conf} %</td></tr>`
    h += `</table>`
  }
  h += `<h2>Dateien</h2><p>Im Ordner <code>daten/</code>: die Messdaten zum Weiterverarbeiten (<code>README.md</code> erklärt jede Datei und Spalte). Die vollständigen Rohdaten (alle Wärme- und Kamerabilder, Ton) gibt es in der Isotherm-App über „Rohdaten“.</p>`
  h += `</body></html>`
  files.push({ name: 'Bericht.html', data: h })

  // --- Markdown ---------------------------------------------------------------------
  let md = `# ${meta.name}\n\n${date} · Isotherm-Messung \`${meta.id}\`\n\n`
  if (meta.notes?.trim()) md += `${meta.notes.trim()}\n\n`
  md += facts.map(([k, v]) => `- **${k}:** ${v}`).join('\n') + '\n\n## Ablauf\n\n'
  md += `Zeiten: Uhrzeit (Minute seit Beginn). Alle Zeitstempel in daten/ sind ms seit 1970 auf derselben Uhr.\n\n`
  for (const e of ev) md += `- ${clock(e.t)} (${since(e.t, meta.started_ms)}) **${e.kind}:** ${e.text}${e.moment?.files ? ` → Bild ${ms.indexOf(e.moment) + 1}` : ''}\n`
  md += `\n## Bilder\n\n`
  if (range) md += `Farbskala in allen Bildern gleich: ${toC(range.lo).toFixed(1)} … ${toC(range.hi).toFixed(1)} °C. ${usual}\n\n`
  for (const [i, m] of ms.entries()) {
    if (!m.files) continue
    md += `### ${i + 1}. ${m.title}\n\n${m.caption}\n\n`
    for (const [k, f] of Object.entries(m.files)) md += `![${k}](${f})\n`
    md += '\n'
  }
  if (r.transcript?.tracks.length) {
    md += `## Gesprochenes (vollständig, automatisch transkribiert)\n\n`
    for (const tr of r.transcript.tracks) for (const s of tr.segments) md += `- ${clock(s.start_ms)}: ${s.text}\n`
    md += '\n'
  }
  if (r.ocr?.texts.length) {
    md += `## Erkannte Texte (automatisch gelesen)\n\n| Text | zuerst | Bilder | Sicherheit |\n|---|---|---|---|\n`
    for (const t of r.ocr.texts) md += `| ${t.text.replace(/\|/g, '\\|')} | ${clock(t.first_ms)} | ${t.seqs.length} | ${t.conf} % |\n`
  }
  files.push({ name: 'bericht.md', data: md })

  // --- data -------------------------------------------------------------------------
  files.push({ name: 'daten/session.json', data: JSON.stringify(meta, null, 2) })
  files.push({ name: 'daten/markers.jsonl', data: r.markers.map((m) => JSON.stringify(m)).join('\n') + '\n' })
  if (r.analysis && Object.keys(r.analysis as object).length) files.push({ name: 'daten/analysis.json', data: JSON.stringify(r.analysis, null, 2) })
  for (const name of ['transcript.json', 'ocr.json', 'frames.csv', 'README.md', 'sensors.json', 'camera.jsonl', 'motion.csv']) {
    const t = await store.mediaText(meta.id, name).catch(() => null)
    if (t !== null && t.length < 64 << 20) files.push({ name: `daten/${name}`, data: t })
  }
  return zip(files)
}
