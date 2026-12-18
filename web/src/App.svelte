<script lang="ts">
  import { onMount } from 'svelte'
  import Viewer from './lib/Viewer.svelte'
  import type { Renderer } from './lib/renderer'
  import { palettes } from './lib/palettes'
  import { parseFrame, stats as frameStats, toC, fromC, type Frame, type Stats } from './lib/protocol'
  import { api, type Status, type SessionMeta, type Marker, type CalibrationReport } from './lib/api'

  // --- live stream -----------------------------------------------------------
  let frame: Frame | null = $state.raw(null)
  let stats: Stats | null = $state.raw(null)
  let wsState: 'connecting' | 'open' | 'closed' = $state('connecting')
  let clientFps = $state(0)
  let renderer = $state<Renderer | null>(null)

  // --- view settings (kept in localStorage) ----------------------------------
  const saved = JSON.parse(localStorage.getItem('isotherm.view') ?? '{}')
  let palette = $state<string>(saved.palette ?? 'iron')
  let smooth = $state<boolean>(saved.smooth ?? true)
  let flip = $state<boolean>(saved.flip ?? false)
  let rotate = $state<boolean>(saved.rotate ?? false)
  let showSpots = $state<boolean>(saved.showSpots ?? true)
  let autoRange = $state<boolean>(saved.autoRange ?? true)
  let manualLo = $state<number>(saved.manualLo ?? 15)
  let manualHi = $state<number>(saved.manualHi ?? 35)
  $effect(() => {
    localStorage.setItem(
      'isotherm.view',
      JSON.stringify({ palette, smooth, flip, rotate, showSpots, autoRange, manualLo, manualHi }),
    )
  })

  // Auto range follows the 1st/99th percentile, smoothed so it does not flicker.
  let autoLo = $state(fromC(15))
  let autoHi = $state(fromC(35))
  const MIN_SPAN = 64 // 1 K
  const lo = $derived(autoRange ? autoLo : fromC(Math.min(manualLo, manualHi - 0.5)))
  const hi = $derived(autoRange ? autoHi : fromC(Math.max(manualHi, manualLo + 0.5)))

  function lockRange() {
    manualLo = Math.round(toC(autoLo) * 10) / 10
    manualHi = Math.round(toC(autoHi) * 10) / 10
    autoRange = false
  }

  function connect() {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws'
    const ws = new WebSocket(`${proto}://${location.host}/ws`)
    ws.binaryType = 'arraybuffer'
    wsState = 'connecting'
    let count = 0
    let t0 = performance.now()
    let first = true
    ws.onopen = () => (wsState = 'open')
    ws.onmessage = (ev) => {
      const f = parseFrame(ev.data as ArrayBuffer)
      if (!f) return
      const s = frameStats(f)
      let a = s.p1, b = s.p99
      if (b - a < MIN_SPAN) {
        const m = (a + b) / 2
        a = m - MIN_SPAN / 2
        b = m + MIN_SPAN / 2
      }
      const k = first ? 1 : 0.15
      first = false
      autoLo += (a - autoLo) * k
      autoHi += (b - autoHi) * k
      frame = f
      stats = s
      count++
      const now = performance.now()
      if (now - t0 >= 1000) {
        clientFps = (count * 1000) / (now - t0)
        count = 0
        t0 = now
      }
    }
    ws.onclose = () => {
      wsState = 'closed'
      setTimeout(connect, 1500)
    }
  }

  // --- server status ---------------------------------------------------------
  let status = $state<Status | null>(null)
  let statusError = $state('')
  async function poll() {
    try {
      status = await api.status()
      statusError = ''
    } catch (e) {
      statusError = String(e)
    }
  }

  onMount(() => {
    connect()
    poll()
    loadSessions()
    const t = setInterval(poll, 1000)
    return () => clearInterval(t)
  })

  // --- calibration -----------------------------------------------------------
  let calibrating = $state(false)
  let calReport = $state<CalibrationReport | null>(null)
  let calError = $state('')
  let calFrames = $state(100)
  let calRadius = $state(6)

  async function calibrate() {
    calibrating = true
    calError = ''
    calReport = null
    try {
      calReport = await api.calibrate(calFrames, calRadius)
    } catch (e) {
      calError = (e as Error).message
    } finally {
      calibrating = false
      poll()
    }
  }
  async function toggleCorrection(on: boolean) {
    try {
      await api.setCorrection(on)
    } catch (e) {
      calError = (e as Error).message
    }
    poll()
  }
  async function clearCorrection() {
    if (!confirm('Kalibrierung löschen?')) return
    await api.clearCorrection()
    calReport = null
    poll()
  }

  // --- measurement session --------------------------------------------------------
  let sessionName = $state('')
  let sessionNotes = $state('')
  let recordEvery = $state(1)
  let place = $state('')
  let markNote = $state('')
  let sessionError = $state('')
  let markers = $state<Marker[]>([])
  let sessions = $state<SessionMeta[]>([])
  let openSession = $state<{ session: SessionMeta; markers: Marker[] } | null>(null)

  const recording = $derived(status?.recording ?? null)

  // Keep the marker list in step with the server (page reloads, other clients).
  let syncedMarkers = ''
  $effect(() => {
    const r = recording
    const key = r ? `${r.id}:${r.markers}` : ''
    if (!r || key === syncedMarkers) return
    syncedMarkers = key
    api.session(r.id).then((d) => (markers = [...d.markers].reverse().slice(0, 50))).catch(() => {})
  })

  async function loadSessions() {
    try {
      sessions = await api.sessions()
    } catch {
      /* server not up yet */
    }
  }

  async function startSession() {
    sessionError = ''
    try {
      await api.startSession(sessionName, sessionNotes, recordEvery)
      markers = []
      if (place.trim()) await addMarker('location', place.trim())
    } catch (e) {
      sessionError = (e as Error).message
    }
    poll()
  }

  async function stopSession() {
    sessionError = ''
    try {
      await api.stopSession()
    } catch (e) {
      sessionError = (e as Error).message
    }
    poll()
    loadSessions()
  }

  async function addMarker(kind: string, label: string, note = '') {
    if (!recording) return
    try {
      const m = await api.marker(label, kind, note)
      markers = [m, ...markers].slice(0, 50)
    } catch (e) {
      sessionError = (e as Error).message
    }
  }

  function setPlace() {
    if (place.trim()) addMarker('location', place.trim())
  }

  function addMark() {
    addMarker('mark', markNote.trim() || 'Markierung', place.trim())
    markNote = ''
  }

  // --- snapshot ----------------------------------------------------------------
  function snapshot() {
    if (!renderer || !frame || !stats) return
    const src = renderer.canvas
    const out = document.createElement('canvas')
    out.width = frame.width * 4
    out.height = frame.height * 4
    const ctx = out.getContext('2d')!
    ctx.save()
    ctx.translate(out.width / 2, out.height / 2)
    if (rotate) ctx.rotate(Math.PI)
    if (flip) ctx.scale(-1, 1)
    ctx.drawImage(src, -out.width / 2, -out.height / 2, out.width, out.height)
    ctx.restore()
    ctx.font = '600 22px ui-monospace, monospace'
    ctx.fillStyle = 'rgba(0,0,0,.6)'
    ctx.fillRect(0, out.height - 36, out.width, 36)
    ctx.fillStyle = '#fff'
    const t = new Date(frame.timeMs)
    ctx.fillText(
      `${t.toLocaleString('de-DE')}   max ${toC(stats.max.raw).toFixed(1)} °C   min ${toC(stats.min.raw).toFixed(1)} °C   Mitte ${toC(stats.center.raw).toFixed(1)} °C`,
      12,
      out.height - 11,
    )
    const stamp = t.toISOString().replace(/[:T]/g, '-').slice(0, 19)
    out.toBlob((b) => {
      if (!b) return
      const a = document.createElement('a')
      a.href = URL.createObjectURL(b)
      a.download = `isotherm-${stamp}.png`
      a.click()
      URL.revokeObjectURL(a.href)
    })
    if (recording) addMarker('photo', 'Foto', place.trim())
  }

  function onKey(e: KeyboardEvent) {
    const tag = (e.target as HTMLElement).tagName
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return
    if (e.key === 'm' || e.key === 'M') addMark()
    if (e.key === 'p' || e.key === 'P') snapshot()
  }

  // --- formatting --------------------------------------------------------------
  const fmtBytes = (b: number) =>
    b > 1e9 ? `${(b / 1e9).toFixed(2)} GB` : b > 1e6 ? `${(b / 1e6).toFixed(1)} MB` : `${(b / 1e3).toFixed(0)} kB`
  function fmtDuration(ms: number) {
    const s = Math.max(0, Math.floor(ms / 1000))
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60
    return `${h ? h + ':' : ''}${String(m).padStart(h ? 2 : 1, '0')}:${String(sec).padStart(2, '0')}`
  }
  const fmtTime = (ms: number) => new Date(ms).toLocaleTimeString('de-DE')
  const kindLabel: Record<string, string> = { location: 'Ort', mark: 'Markierung', photo: 'Foto' }

  let now = $state(Date.now())
  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(t)
  })
</script>

<svelte:window onkeydown={onKey} />

<div class="app">
  <header>
    <div class="brand">
      <img src="/favicon.svg" alt="" width="22" height="22" />
      <strong>Isotherm</strong>
    </div>
    <div class="state">
      {#if recording}
        <span class="rec"><i></i> REC {fmtDuration(now - recording.started_ms)}</span>
      {/if}
      {#if status?.correction.enabled}
        <span class="pill ok" title="Flat-Field-Korrektur aktiv">Halo-Korrektur</span>
      {/if}
      {#if wsState !== 'open'}
        <span class="pill warn">Verbindung {wsState === 'connecting' ? 'wird aufgebaut' : 'getrennt'}</span>
      {:else if status && !status.camera.connected}
        <span class="pill warn" title={status.camera.error ?? ''}>Keine Kamera</span>
      {:else if status}
        <span class="pill">{status.camera.card ?? 'Kamera'} · {clientFps.toFixed(0)} fps</span>
      {/if}
    </div>
  </header>

  <main>
    <section class="view">
      <Viewer {frame} {stats} {lo} {hi} {palette} {smooth} {flip} {rotate} {showSpots} bind:renderer />
      {#if stats}
        <div class="readouts">
          <div><span>Max</span><b class="hot">{toC(stats.max.raw).toFixed(1)} °C</b></div>
          <div><span>Mitte</span><b>{toC(stats.center.raw).toFixed(1)} °C</b></div>
          <div><span>Min</span><b class="cold">{toC(stats.min.raw).toFixed(1)} °C</b></div>
          <div><span>Mittel</span><b>{toC(stats.meanRaw).toFixed(1)} °C</b></div>
          <div><span>Spanne</span><b>{((stats.max.raw - stats.min.raw) / 64).toFixed(1)} K</b></div>
        </div>
      {/if}
    </section>

    <aside>
      <!-- Measurement ------------------------------------------------------------>
      <details open>
        <summary>Messung</summary>
        {#if !recording}
          <label>Bezeichnung <input bind:value={sessionName} placeholder="z. B. Objekt, Bauteil, Versuch" /></label>
          <label>Notizen <textarea bind:value={sessionNotes} rows="2" placeholder="Bedingungen, Umgebungstemperatur, Aufbau …"></textarea></label>
          <label
            >Aufnahmerate
            <select bind:value={recordEvery}>
              <option value={1}>25 fps (jedes Bild)</option>
              <option value={5}>5 fps</option>
              <option value={25}>1 fps</option>
            </select>
          </label>
          <label>Ort <input bind:value={place} placeholder="optional, z. B. Prüfstand 2" /></label>
          <button class="primary rec-btn" onclick={startSession} disabled={!status?.camera.connected}>
            ● Messung starten
          </button>
          {#if !status?.correction.available}
            <p class="hint">Tipp: Vor der Messung die Halo-Korrektur kalibrieren (unten).</p>
          {/if}
        {:else}
          <div class="recbox">
            <div class="kv"><span>Messung</span><b>{recording.name}</b></div>
            <div class="kv"><span>Dauer</span><b>{fmtDuration(now - recording.started_ms)}</b></div>
            <div class="kv"><span>Bilder</span><b>{recording.frames.toLocaleString('de-DE')}</b></div>
            <div class="kv"><span>Größe</span><b>{fmtBytes(recording.bytes)}</b></div>
            {#if recording.dropped > 0}
              <div class="kv warn"><span>Verworfen</span><b>{recording.dropped}</b></div>
            {/if}
            {#if recording.error}<p class="error">{recording.error}</p>{/if}
          </div>
          <div class="row">
            <input bind:value={place} placeholder="Ort / Abschnitt" onkeydown={(e) => e.key === 'Enter' && setPlace()} />
            <button onclick={setPlace}>Ort setzen</button>
          </div>
          <div class="row">
            <input
              bind:value={markNote}
              placeholder="Markierung, z. B. Auffälligkeit oben links"
              onkeydown={(e) => e.key === 'Enter' && addMark()}
            />
            <button onclick={addMark} title="Taste M">Markieren</button>
          </div>
          <div class="row">
            <button onclick={snapshot} title="Taste P">Foto</button>
            <button class="danger" onclick={stopSession}>■ Messung beenden</button>
          </div>
          {#if markers.length}
            <ul class="markers">
              {#each markers as m (m.time_ms)}
                <li>
                  <time>{fmtTime(m.time_ms)}</time>
                  <span class="kind {m.kind}">{kindLabel[m.kind] ?? m.kind}</span>
                  {m.label}{#if m.note && m.kind !== 'location'}<em> · {m.note}</em>{/if}
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
        {#if sessionError}<p class="error">{sessionError}</p>{/if}
      </details>

      <!-- Display ----------------------------------------------------------->
      <details open>
        <summary>Anzeige</summary>
        <div class="palettes">
          {#each palettes as p (p.id)}
            <button class:active={palette === p.id} onclick={() => (palette = p.id)}>{p.label}</button>
          {/each}
        </div>
        <div class="row">
          <label class="check"><input type="checkbox" bind:checked={autoRange} /> Auto-Bereich</label>
          {#if autoRange}
            <button onclick={lockRange} title="Aktuellen Bereich festhalten, damit Bilder vergleichbar bleiben">Fixieren</button>
          {/if}
        </div>
        {#if !autoRange}
          <div class="row">
            <label>Min °C <input type="number" step="0.5" bind:value={manualLo} /></label>
            <label>Max °C <input type="number" step="0.5" bind:value={manualHi} /></label>
          </div>
        {/if}
        <div class="checks">
          <label class="check"><input type="checkbox" bind:checked={smooth} /> Interpolieren</label>
          <label class="check"><input type="checkbox" bind:checked={showSpots} /> Min/Max zeigen</label>
          <label class="check"><input type="checkbox" bind:checked={flip} /> Spiegeln</label>
          <label class="check"><input type="checkbox" bind:checked={rotate} /> 180° drehen</label>
        </div>
        {#if !recording}
          <button onclick={snapshot} title="Taste P">Foto speichern</button>
        {/if}
      </details>

      <!-- Calibration ------------------------------------------------------->
      <details open={!status?.correction.available}>
        <summary>Halo-Korrektur</summary>
        <p class="hint">
          Kamera auf eine große, gleichmäßig temperierte Fläche richten (Innenwand, Tür, Karton) und während der
          Kalibrierung langsam darüber schwenken. Heizkörper, Fenster und Lampen nicht ins Bild nehmen. Am besten
          nach 10 Minuten Aufwärmzeit, bei größerer Umgebungsänderung wiederholen.
        </p>
        <div class="row">
          <label>Bilder <input type="number" min="10" max="500" bind:value={calFrames} /></label>
          <label title="Glättungsradius in Pixeln: größer = nur großflächiger Ring, kleiner = auch feine Muster"
            >Glättung <input type="number" min="0" max="30" bind:value={calRadius} /></label
          >
        </div>
        <button class="primary" onclick={calibrate} disabled={calibrating || !status?.camera.connected}>
          {#if calibrating}
            Kalibriere … {status?.correction.calibrating ? `${status.correction.calibrating[0]}/${status.correction.calibrating[1]}` : ''}
          {:else}
            Auf Fläche kalibrieren
          {/if}
        </button>
        {#if calReport}
          <div class="report" class:bad={calReport.problems.length > 0}>
            <div class="kv"><span>Fläche</span><b>{calReport.scene_celsius.toFixed(1)} °C</b></div>
            <div class="kv"><span>Halo-Spanne</span><b>{calReport.halo_span_celsius.toFixed(2)} K</b></div>
            <div class="kv"><span>Restrauschen</span><b>{calReport.residual_std_celsius.toFixed(2)} K</b></div>
            <div class="kv"><span>Schwenk/Rauschen</span><b>{calReport.temporal_std_celsius.toFixed(2)} K</b></div>
            {#each calReport.problems as p (p)}
              <p>⚠ {p}</p>
            {/each}
            {#if calReport.problems.length}
              <p>Kalibrierung ist trotzdem aktiv. Besser wiederholen oder ausschalten.</p>
            {/if}
          </div>
        {/if}
        {#if status?.correction.available}
          <div class="row">
            <label class="check"
              ><input
                type="checkbox"
                checked={status.correction.enabled}
                onchange={(e) => toggleCorrection(e.currentTarget.checked)}
              /> Korrektur aktiv</label
            >
            <button class="ghost" onclick={clearCorrection}>Löschen</button>
          </div>
          {#if status.correction.created_ms}
            <p class="hint">Kalibriert {new Date(status.correction.created_ms).toLocaleString('de-DE')}</p>
          {/if}
        {/if}
        {#if calError}<p class="error">{calError}</p>{/if}
      </details>

      <!-- Sessions ---------------------------------------------------------->
      <details>
        <summary>Messungen ({sessions.length})</summary>
        <button class="ghost" onclick={loadSessions}>Aktualisieren</button>
        <ul class="sessions">
          {#each sessions as s (s.id)}
            <li>
              <button class="link" onclick={async () => (openSession = await api.session(s.id))}>
                <b>{s.name}</b>
                <span>
                  {new Date(s.started_ms).toLocaleString('de-DE')} ·
                  {s.ended_ms ? fmtDuration(s.ended_ms - s.started_ms) : 'läuft/abgebrochen'} ·
                  {s.frames.toLocaleString('de-DE')} Bilder · {fmtBytes(s.bytes)} · {s.markers} Marker
                </span>
              </button>
            </li>
          {/each}
        </ul>
        {#if openSession}
          <div class="detail">
            <b>{openSession.session.name}</b>
            {#if openSession.session.notes}<p>{openSession.session.notes}</p>{/if}
            <code>isotherm export {openSession.session.id}</code>
            <ul class="markers">
              {#each openSession.markers as m (m.time_ms)}
                <li>
                  <time>{fmtTime(m.time_ms)}</time>
                  <span class="kind {m.kind}">{kindLabel[m.kind] ?? m.kind}</span>
                  {m.label}{#if m.note && m.kind !== 'location'}<em> · {m.note}</em>{/if}
                </li>
              {/each}
            </ul>
          </div>
        {/if}
      </details>

      {#if statusError}<p class="error">Server: {statusError}</p>{/if}
    </aside>
  </main>
</div>
