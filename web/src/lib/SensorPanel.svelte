<script lang="ts">
  // All phone sensors of a measurement: the values at the current picture,
  // what they mean (direction, tilt, movement, floor, way), and every single
  // sensor as a curve. Sources: frames.csv (derived, one row per picture),
  // motion.csv (every reading), sensors.jsonl (GPS), sensors.json (devices).
  import CopyError from './CopyError.svelte'
  import TimeChart, { type ChartMarker, type ChartSeries } from './TimeChart.svelte'
  import { store } from './api'
  import { deviceTurn, frameColumns, gpsTrack, thin, trackMetres, type GpsFix, type SensorCurve, type SensorSummary } from './sensorlog'
  import type { SensorReq } from './sensorlog.worker'

  interface Props {
    id: string
    /** Time of the picture shown. */
    time: number
    from: number
    to: number
    markers: ChartMarker[]
    onseek: (t: number) => void
  }
  let { id, time, from, to, markers, onseek }: Props = $props()

  interface Info {
    device?: string
    android?: string
    source?: string
    sensors?: { sensor: string; unit?: string; values?: string; name?: string; vendor?: string; max_range?: number; resolution?: number; power_ma?: number; source?: string }[]
  }
  type Cols = Record<string, (number | null)[]>
  type Now = Record<string, { v: (number | null)[]; age: number }>

  let cols = $state.raw<Cols | null>(null)
  let info = $state.raw<Info | null>(null)
  let gps = $state.raw<GpsFix[]>([])
  let summary = $state.raw<SensorSummary[]>([])
  let curves = $state.raw<SensorCurve[]>([])
  let now = $state.raw<Now>({})
  let loading = $state(true)
  let error = $state('')

  const withTurn = (c: Cols): Cols => ({ ...c, turn: (c.pitch_deg ?? []).map((p, i) => deviceTurn(p, c.roll_deg?.[i])) })

  // --- worker --------------------------------------------------------------------
  let worker: Worker | null = null
  let nextId = 0
  const open = new Map<number, { ok: (v: any) => void; no: (e: Error) => void }>()
  function ask<T>(req: SensorReq): Promise<T> {
    return new Promise((ok, no) => {
      if (!worker) return no(new Error('geschlossen'))
      open.set(++nextId, { ok, no })
      worker.postMessage({ id: nextId, req })
    })
  }

  $effect(() => {
    const sid = id
    let gone = false
    const w = new Worker(new URL('./sensorlog.worker.ts', import.meta.url), { type: 'module' })
    worker = w
    w.onmessage = (e) => {
      const p = open.get(e.data.id)
      open.delete(e.data.id)
      if (e.data.error) p?.no(new Error(e.data.error))
      else p?.ok(e.data.result)
    }
    loading = true
    error = ''
    cols = null
    info = null
    gps = []
    summary = []
    curves = []
    now = {}
    const text = (name: string) => store.mediaText(sid, name).catch(() => null)
    Promise.all([
      text('frames.csv').then((t) => !gone && t && (cols = withTurn(frameColumns(t)))),
      text('sensors.json').then((t) => !gone && t && (info = JSON.parse(t))),
      text('sensors.jsonl').then((t) => !gone && t && (gps = gpsTrack(t))),
      store
        .mediaUrl(sid, 'motion.csv')
        .catch(() => '')
        .then((u) => (u && !gone ? ask<SensorSummary[]>({ op: 'load', url: new URL(u, location.href).href }) : []))
        .then((s) => !gone && (summary = s)),
    ])
      .catch((e) => !gone && (error = (e as Error).message))
      .finally(() => !gone && (loading = false))
    return () => {
      gone = true
      w.terminate()
      open.clear()
      if (worker === w) worker = null
    }
  })

  // --- time range of the curves -----------------------------------------------------
  let span = $state<0 | 10 | 60>(0)
  /** Centre of the cut-out: moves on when the picture leaves its middle. */
  let centre = $state(0)
  $effect(() => {
    if (span && Math.abs(time - centre) > span * 250) centre = time
  })
  const range = $derived.by((): [number, number] => {
    const all = to - from
    if (!span || span * 1000 >= all) return [from, to]
    const a = Math.min(Math.max(from, centre - span * 500), to - span * 1000)
    return [a, a + span * 1000]
  })
  $effect(() => {
    const [a, b] = range
    if (!summary.length) return
    let old = false
    ask<SensorCurve[]>({ op: 'curves', from: a, to: b, n: 800 }).then((c) => !old && (curves = c), () => {})
    return () => (old = true)
  })
  $effect(() => {
    const t = time
    if (!summary.length) return
    let old = false
    ask<Now>({ op: 'at', t }).then((v) => !old && (now = v), () => {})
    return () => (old = true)
  })

  // --- derived (frames.csv) -----------------------------------------------------------
  const row = $derived.by(() => {
    const t = cols?.time_ms
    if (!t?.length) return -1
    let a = 0, b = t.length - 1
    while (a < b) {
      const m = (a + b + 1) >> 1
      if ((t[m] ?? 0) <= time) a = m
      else b = m - 1
    }
    return a
  })
  const val = (name: string) => (row < 0 ? null : (cols?.[name]?.[row] ?? null))
  const has = (name: string) => !!cols?.[name]?.some((v) => v != null)

  const COLORS = ['#f08a24', '#4aa3ff', '#5fd08a', '#d48cff', '#ffd166']
  const DERIVED: { title: string; unit: string; lines: [string, string][]; circular?: boolean; hint?: string }[] = [
    { title: 'Blickrichtung der Kamera', unit: '°', lines: [['camera_heading_deg', 'Himmelsrichtung']], circular: true, hint: '0° Norden, 90° Osten, 180° Süden, 270° Westen' },
    { title: 'Neigung', unit: '°', lines: [['camera_elevation_deg', 'Kamera auf/ab']], hint: '0° waagerecht, +90° zur Decke, −90° zum Boden' },
    { title: 'Handy gedreht', unit: '°', lines: [['turn', 'Drehung']], circular: true, hint: '0° hochkant, ±90° quer' },
    { title: 'Bewegung', unit: 'm/s²', lines: [['motion_rms_ms2', 'Beschleunigung']], hint: 'ab etwa 0,35 wird das Gerät bewegt' },
    { title: 'Schritte', unit: '', lines: [['steps', 'Schritte seit Beginn']] },
    { title: 'Höhe', unit: 'm', lines: [['rel_height_m', 'Höhe über Beginn']], hint: 'aus dem Luftdruck' },
    { title: 'Stockwerk', unit: '', lines: [['floor_est', 'geschätzt, 0 = Beginn']] },
  ]
  const charts = $derived.by(() => {
    const t = cols?.time_ms
    if (!t) return []
    const a = t.findIndex((x) => x != null && x >= range[0])
    if (a < 0) return []
    let b = t.length
    while (b > a && (t[b - 1] ?? Infinity) > range[1]) b--
    return DERIVED.filter((d) => d.lines.some(([c]) => has(c))).map((d) => ({
      ...d,
      times: thin(t.slice(a, b), 1000) as number[],
      series: d.lines
        .filter(([c]) => has(c))
        .map(([c, label], i): ChartSeries => ({ label, color: COLORS[i], values: thin(cols![c].slice(a, b), 1000, d.circular) })),
    }))
  })

  // --- every sensor (motion.csv) ---------------------------------------------------
  const XYZ = ['x', 'y', 'z', 'w', 'Genauigkeit']
  const NAMES: Record<string, { label: string; unit: string; ch?: string[] }> = {
    accelerometer: { label: 'Beschleunigung (mit Schwerkraft)', unit: 'm/s²', ch: XYZ },
    linear_acceleration: { label: 'Beschleunigung (ohne Schwerkraft)', unit: 'm/s²', ch: XYZ },
    gravity: { label: 'Schwerkraft', unit: 'm/s²', ch: XYZ },
    gyroscope: { label: 'Drehung (Gyroskop)', unit: 'rad/s', ch: XYZ },
    magnetometer: { label: 'Magnetfeld (Kompass)', unit: 'µT', ch: XYZ },
    rotation_vector: { label: 'Lage im Raum (mit Kompass)', unit: '', ch: XYZ },
    game_rotation_vector: { label: 'Lage im Raum (ohne Kompass)', unit: '', ch: XYZ },
    geomagnetic_rotation_vector: { label: 'Lage im Raum (nur Kompass)', unit: '', ch: XYZ },
    pressure: { label: 'Luftdruck', unit: 'hPa' },
    light: { label: 'Helligkeit', unit: 'lx' },
    proximity: { label: 'Abstand vorn', unit: 'cm' },
    ambient_temperature: { label: 'Lufttemperatur', unit: '°C' },
    relative_humidity: { label: 'Luftfeuchte', unit: '%' },
    step_counter: { label: 'Schrittzähler (seit Handystart)', unit: '' },
    step_detector: { label: 'Schritt erkannt', unit: '' },
  }
  const ORDER = Object.keys(NAMES)
  const rank = (s: string) => (ORDER.includes(s) ? ORDER.indexOf(s) : 99)
  const meta = (s: string) => info?.sensors?.find((x) => x.sensor === s)
  const label = (s: string) => NAMES[s]?.label ?? meta(s)?.name ?? s
  const unit = (s: string) => NAMES[s]?.unit ?? meta(s)?.unit ?? ''
  const channel = (s: string, i: number, n: number) => NAMES[s]?.ch?.[i] ?? (n === 1 ? label(s) : `Wert ${i + 1}`)
  const raw = $derived(
    [...curves]
      .sort((a, b) => rank(a.sensor) - rank(b.sensor) || a.sensor.localeCompare(b.sensor))
      .map((c) => ({
        sensor: c.sensor,
        times: c.times,
        series: c.mean.map((m, i): ChartSeries => ({ label: channel(c.sensor, i, c.mean.length), color: COLORS[i], values: m, lo: c.lo[i], hi: c.hi[i] })),
      })),
  )
  const sensorsSorted = $derived([...summary].sort((a, b) => rank(a.sensor) - rank(b.sensor) || a.sensor.localeCompare(b.sensor)))
  /** In sensors.json, but without a single reading. */
  const silent = $derived((info?.sensors ?? []).filter((s) => !summary.some((x) => x.sensor === s.sensor)))

  const fmt = (v: number | null | undefined, d = 1) => (v == null ? '–' : v.toLocaleString('de-DE', { maximumFractionDigits: d, useGrouping: false }))
  const digits = (v: number) => (Math.abs(v) >= 100 ? 1 : Math.abs(v) >= 1 ? 2 : 3)
  const WIND = ['Norden', 'Nordosten', 'Osten', 'Südosten', 'Süden', 'Südwesten', 'Westen', 'Nordwesten']
  const wind = (d: number) => WIND[Math.round(d / 45) % 8]
  const tilt = (e: number) => (e > 60 ? 'zur Decke' : e > 20 ? 'schräg nach oben' : e < -60 ? 'zum Boden' : e < -20 ? 'schräg nach unten' : 'geradeaus')
  /** One-value readings of the moment; old ones (a light sensor only reports changes) count on. */
  const live = (s: string) => now[s]?.v[0] ?? null

  // --- way (GPS) ---------------------------------------------------------------------
  const here = $derived(gps.findLast((g) => g.t <= time) ?? gps[0] ?? null)
  const way = $derived.by(() => {
    if (!gps.length) return null
    const { xy, length } = trackMetres(gps)
    const xs = xy.map((p) => p[0]), ys = xy.map((p) => p[1])
    const min = (a: number[]) => a.reduce((m, v) => Math.min(m, v)), max = (a: number[]) => a.reduce((m, v) => Math.max(m, v))
    const cx = (min(xs) + max(xs)) / 2, cy = (min(ys) + max(ys)) / 2
    const size = Math.max(10, max(xs) - min(xs), max(ys) - min(ys)) * 1.15
    // North up, 100×100.
    const at = xy.map(([x, y]) => [50 + ((x - cx) / size) * 100, 50 - ((y - cy) / size) * 100])
    return { at, length, size }
  })
  const nothing = $derived(!loading && !summary.length && !gps.length && !charts.length)
</script>

<section class="card sensors">
  <div class="head">
    <h3>Handy-Sensoren <small>{info?.device ?? ''}</small></h3>
    {#if summary.length || charts.length}
      <select bind:value={span} title="Zeitbereich der Kurven">
        <option value={0}>Kurven: ganze Messung</option>
        <option value={60}>Kurven: 1 Minute um das Bild</option>
        <option value={10}>Kurven: 10 Sekunden um das Bild</option>
      </select>
    {/if}
  </div>
  {#if loading}<p class="hint">Sensordaten werden gelesen …</p>{/if}
  {#if error}<CopyError text={error} context="Sensordaten" />{/if}
  {#if nothing}<p class="hint">Zu dieser Messung wurden keine Sensordaten aufgezeichnet.</p>{/if}

  {#if !loading && !nothing}
    <p class="hint">Im Moment des angezeigten Bildes:</p>
    <div class="tiles">
      {#if val('camera_heading_deg') != null}
        {@const h = val('camera_heading_deg')!}
        <div class="tile">
          <svg viewBox="0 0 40 40" class="dial" aria-hidden="true">
            <circle cx="20" cy="20" r="18" /><text x="20" y="9">N</text>
            <path d="M20 7 L25 27 L20 23 L15 27 Z" transform="rotate({h} 20 20)" />
          </svg>
          <span>Blickrichtung{val('heading_absolute') === 0 ? ' (ohne Kompass)' : ''}</span>
          <b>{fmt(h, 0)}°{val('heading_absolute') === 0 ? '' : ` ${wind(h)}`}</b>
        </div>
      {/if}
      {#if val('camera_elevation_deg') != null}
        {@const e = val('camera_elevation_deg')!}
        <div class="tile">
          <svg viewBox="0 0 40 40" class="dial" aria-hidden="true">
            <circle cx="20" cy="20" r="18" /><line x1="4" y1="20" x2="36" y2="20" />
            <path d="M33 20 L13 25 L17 20 L13 15 Z" transform="rotate({-e} 20 20)" />
          </svg>
          <span>Kamera zeigt</span><b>{fmt(e, 0)}° {tilt(e)}</b>
        </div>
      {/if}
      {#if val('turn') != null}<div class="tile"><span>Handy gedreht</span><b>{fmt(val('turn'), 0)}°</b></div>{/if}
      {#if val('moving') != null}<div class="tile"><span>Bewegung</span><b>{val('moving') ? 'in Bewegung' : 'ruhig'}</b></div>{/if}
      {#if val('steps') != null}<div class="tile"><span>Schritte</span><b>{fmt(val('steps'), 0)}</b></div>{/if}
      {#if val('rel_height_m') != null}<div class="tile"><span>Höhe / Stockwerk</span><b>{fmt(val('rel_height_m'))} m / {fmt(val('floor_est'), 0)}</b></div>{/if}
      {#each ['pressure', 'light', 'proximity', 'ambient_temperature', 'relative_humidity'] as s (s)}
        {#if live(s) != null}<div class="tile"><span>{label(s)}</span><b>{fmt(live(s))} {unit(s)}</b></div>{/if}
      {/each}
      {#if here}
        <div class="tile">
          <span>GPS ±{fmt(here.accuracy, 0)} m{here.altitude == null ? '' : ` · ${fmt(here.altitude, 0)} m ü. M.`}</span>
          <b><a href="https://www.openstreetmap.org/?mlat={here.lat}&mlon={here.lon}#map=19/{here.lat}/{here.lon}" target="_blank" rel="noreferrer" title="Auf der Karte öffnen (OpenStreetMap)">{here.lat.toFixed(6)}, {here.lon.toFixed(6)}</a></b>
        </div>
      {/if}
    </div>

    <div class="grid">
      {#if way && gps.length > 1}
        <figure>
          <figcaption>Weg (GPS) <small>{fmt(way.length, 0)} m, Norden oben, Bildbreite {fmt(way.size, 0)} m</small></figcaption>
          <svg viewBox="0 0 100 100" class="way" role="img" aria-label="Weg nach GPS">
            <polyline points={way.at.map((p) => p.join(',')).join(' ')} />
            {#if here}
              {@const p = way.at[gps.indexOf(here)]}
              <circle cx={p[0]} cy={p[1]} r="2.5" />
            {/if}
          </svg>
        </figure>
      {/if}
      {#each charts as d (d.title)}
        <figure>
          <figcaption>{d.title} <small>{d.hint ?? ''}</small></figcaption>
          <TimeChart times={d.times} series={d.series} {markers} cursor={time} origin={from} height={120} unit={d.unit} {onseek} />
        </figure>
      {/each}
    </div>

    {#if raw.length}
      <details open>
        <summary>Alle Sensoren einzeln ({raw.length})</summary>
        <p class="hint">
          Geräteachsen bei aufrecht gehaltenem Handy: x nach rechts, y nach oben, z aus dem Bildschirm heraus. Linie: Mittelwert, Band: kleinster bis größter
          Wert. Klick springt zum Bild.
        </p>
        <div class="grid">
          {#each raw as r (r.sensor)}
            <figure>
              <figcaption>
                {label(r.sensor)}
                <small>{(now[r.sensor]?.v ?? []).map((v) => (v == null ? '–' : fmt(v, digits(v)))).join(' · ')} {unit(r.sensor)}</small>
              </figcaption>
              {#if r.times.length}
                <TimeChart times={r.times} series={r.series} {markers} cursor={time} origin={from} domain={range} height={130} unit={unit(r.sensor)} {onseek} />
              {:else}<p class="hint">Kein Messwert in diesem Zeitraum.</p>{/if}
            </figure>
          {/each}
        </div>
      </details>
    {/if}

    {#if summary.length || silent.length}
      <details>
        <summary>Sensoren des Geräts ({summary.length + silent.length})</summary>
        <div class="scroll">
          <table>
            <thead><tr><th>Sensor</th><th>Baustein</th><th>Einheit</th><th>Messwerte</th><th>pro Sekunde</th><th>Auflösung</th><th>Bereich bis</th></tr></thead>
            <tbody>
              {#each sensorsSorted as s (s.sensor)}
                {@const m = meta(s.sensor)}
                <tr><td>{label(s.sensor)}</td><td>{[m?.name, m?.vendor].filter(Boolean).join(', ') || (m?.source ?? '')}</td><td>{unit(s.sensor)}</td><td>{fmt(s.count, 0)}</td><td>{fmt(s.hz)}</td><td>{fmt(m?.resolution, 5)}</td><td>{fmt(m?.max_range)}</td></tr>
              {/each}
              {#each silent as m (m.sensor)}
                <tr class="off"><td>{label(m.sensor)}</td><td>{[m.name, m.vendor].filter(Boolean).join(', ')}</td><td>{unit(m.sensor)}</td><td colspan="4">kein Messwert geliefert</td></tr>
              {/each}
            </tbody>
          </table>
        </div>
        {#if info?.android}<p class="hint">Android {info.android}</p>{/if}
      </details>
    {/if}
  {/if}
</section>

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    justify-content: space-between;
    align-items: center;
  }
  .head select {
    width: auto;
  }
  small {
    color: var(--muted);
    font-weight: 400;
    font-size: 12px;
  }
  .tiles {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 6px 0 12px;
  }
  .tile {
    position: relative;
    display: grid;
    align-content: center;
    gap: 2px;
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 6px 10px;
    min-height: 48px;
  }
  .tile:has(.dial) {
    padding-left: 54px;
  }
  .tile span {
    color: var(--muted);
    font-size: 12px;
  }
  .tile b {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .dial {
    position: absolute;
    left: 8px;
    top: calc(50% - 19px);
    width: 38px;
    height: 38px;
  }
  .dial circle,
  .dial line {
    fill: none;
    stroke: var(--line);
    stroke-width: 1.5;
  }
  .dial path {
    fill: var(--accent);
  }
  .dial text {
    fill: var(--muted);
    font-size: 7px;
    text-anchor: middle;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 360px), 1fr));
    gap: 14px;
  }
  figure {
    margin: 0;
    min-width: 0;
  }
  figcaption {
    font-size: 13px;
    font-weight: 600;
    margin-bottom: 4px;
  }
  .way {
    width: 100%;
    height: 160px;
    background: rgb(255 255 255 / 0.03);
    border-radius: 6px;
  }
  .way polyline {
    fill: none;
    stroke: #4aa3ff;
    stroke-width: 1.2;
    stroke-linejoin: round;
  }
  .way circle {
    fill: var(--accent);
    stroke: #fff;
    stroke-width: 0.6;
  }
  details {
    margin-top: 14px;
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  .scroll {
    overflow-x: auto;
  }
  table {
    border-collapse: collapse;
    font-size: 13px;
    margin-top: 6px;
  }
  th,
  td {
    text-align: left;
    padding: 4px 12px 4px 0;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }
  .off {
    color: var(--muted);
  }
</style>
