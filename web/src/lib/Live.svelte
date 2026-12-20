<script lang="ts">
  import CopyError from './CopyError.svelte'
  import { onMount, untrack } from 'svelte'
  import Viewer, { type RegionView } from './Viewer.svelte'
  import TimeChart, { type ChartSeries } from './TimeChart.svelte'
  import type { Renderer } from './renderer'
  import { palettes } from './palettes'
  import { linearScale, smartScale } from './colorrange'
  import { layout } from './layout.svelte'
  import Section from './Section.svelte'
  import Remote from './Remote.svelte'
  import NewProjects from './NewProjects.svelte'
  import { command, isClient, onRemoteState, remote, serveRemote } from './remote.svelte'
  import { pack, runCommon, unpack } from './mirror.svelte'
  import { toC, fromC } from './protocol'
  import { api, type Marker, type CalibrationReport } from './api'
  import { live, useLive, onFrame } from './live.svelte'
  import { server, poll } from './status.svelte'
  import { newRegion, measure, seriesCsv, describe, type Region } from './regions'
  import { snapshotPng } from './snapshot'
  import { saveBlob, inAndroidApp } from './save'
  import { screenTurn } from './orient'
  import { sensors, startSensors, setGps, sensorRecord, sensorCaption } from './sensors.svelte'
  import {
    camera,
    cameraSupported,
    startCamera,
    stopCamera,
    switchOffCamera,
    thermalOrient,
    turnMount,
    needsAlign,
    fitZoom,
    setZoom,
    overlay,
    align as alignCamera,
    nudge,
    moveCamera,
    resetAlign,
    alignInfo,
    saveCameraSettings,
    GOOD_SCORE,
    cameraVideo,
    pictureOn,
    alignKey,
    phoneOverlay,
  } from './camera.svelte'
  import { compose, uvAffine } from './orient'
  import { zoomFor, type Gesture } from './realign'
  import { fmtBytes, fmtDuration, fmtTime, kindLabel } from './format'
  import { motion, resumeMotion, startMotion, stopMotion } from './motion.svelte'
  import { camrec, capture, flushCamrec, resetCamrec, saveCamrecSettings } from './camrec.svelte'
  import { voice, voiceSupported, startVoice, stopVoice, resumeVoice, saveVoiceSettings } from './voice.svelte'

  interface Props {
    onopensession?: (id: string) => void
  }
  let { onopensession }: Props = $props()

  let renderer = $state<Renderer | null>(null)
  const frame = $derived(live.frame)
  const stats = $derived(live.stats)
  const status = $derived(server.status)

  onMount(() => useLive())

  /** Wide screen: side panel with all sections open; phones open only the important ones. */
  // --- options: tabs on phones, side column otherwise ------------------------------
  const TABS = [
    { id: 'messung', label: 'Messung', icon: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18Zm0 5.5a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7Z' },
    { id: 'punkte', label: 'Punkte', icon: 'M12 2v5M12 17v5M2 12h5M17 12h5M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10Z' },
    { id: 'anzeige', label: 'Anzeige', icon: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 4.5v5M9 14.5v5' },
    { id: 'kamera', label: 'Kamera', icon: 'M3 8h4l2-3h6l2 3h4v11H3ZM12 9.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7Z' },
    { id: 'mehr', label: 'Mehr', icon: 'M5 12h.01M12 12h.01M19 12h.01' },
  ]
  let tab = $state(TABS.find((t) => t.id === localStorage.getItem('isotherm.tab'))?.id ?? 'messung')
  let optionsEl = $state<HTMLElement>()
  function showTab(id: string) {
    tab = id
    localStorage.setItem('isotherm.tab', id)
    optionsEl?.scrollTo({ top: 0 })
    // The drawing tools belong to their tab.
    if (id !== 'punkte') tool = null
  }

  // --- view settings (kept in localStorage) ----------------------------------
  const saved = JSON.parse(localStorage.getItem('isotherm.view') ?? '{}')
  let palette = $state<string>(saved.palette ?? 'iron')
  let smooth = $state<boolean>(saved.smooth ?? true)
  let flip = $state<boolean>(saved.flip ?? false)
  let showSpots = $state<boolean>(saved.showSpots ?? true)
  /** Turn the thermal image with the phone so it stays upright (like the camera image). */
  let follow = $state<boolean>(saved.follow ?? inAndroidApp())
  let autoRange = $state<boolean>(saved.autoRange ?? true)
  /** Squeeze very hot and cold spots, so the usual range keeps its colours. */
  let squeeze = $state<boolean>(saved.squeeze ?? true)
  let manualLo = $state<number>(saved.manualLo ?? 15)
  let manualHi = $state<number>(saved.manualHi ?? 35)
  $effect(() => {
    localStorage.setItem(
      'isotherm.view',
      JSON.stringify({ palette, smooth, flip, follow, showSpots, autoRange, squeeze, manualLo, manualHi }),
    )
  })

  // --- remote control -----------------------------------------------------------
  // On the phone: takes the commands of other devices. On another device: shows
  // the phone's state (the functions called here send commands by themselves).
  onMount(() => {
    if (isClient()) {
      onRemoteState((s) => {
        unpack(s)
        flip = s.view.flip
        follow = s.view.follow
        if (s.view.lastStopped !== lastStopped) lastStopped = s.view.lastStopped
        if (s.view.error !== phoneError) phoneError = s.view.error
      })
      return
    }
    return serveRemote({
      state: () => pack({ flip, follow, lastStopped, error: sessionError }),
      picture: () => {
        const v = camOverlay?.video
        return v && !(v instanceof ImageBitmap) ? { video: v, A: [...camOverlay!.A], b: [...camOverlay!.b] } : null
      },
      run,
    })
  })
  /** Something went wrong with the measurement on the phone (shown on the client). */
  let phoneError = $state('')
  let showRemote = $state(false)

  function run(name: string, args: unknown[]) {
    if (runCommon(name, args, recording?.id)) return
    const a = args[0] as any
    if (name === 'start') {
      // Only what was filled in over there; the rest stays as set on the phone.
      if (a.name) sessionName = a.name
      if (a.notes) sessionNotes = a.notes
      if (a.place) place = a.place
      if (a.regions?.length) regions = a.regions
      startSession(a.every)
    } else if (name === 'stop') stopSession()
    else if (name === 'marker') addMarker(String(args[0]), String(args[1]), String(args[2] ?? ''))
    else if (name === 'align') alignNow('full')
    else if (name === 'nudge') adjust(a)
    else if (name === 'move') camGesture(a)
    else if (name === 'fitZoom') frame && fitZoom(frame, view, sensors.screenAngle)
    else if (name === 'flip') flip = !!a
    else if (name === 'follow') follow = !!a
  }

  // --- phone sensors and camera overlay --------------------------------------
  onMount(() => {
    if (isClient()) return // the phone has them
    startSensors()
    // In the app the camera image is on unless switched off once.
    if ((camera.wanted ?? inAndroidApp()) && cameraSupported() && camera.status !== 'on') startCamera()
    return () => stopCamera()
  })
  /** Quarter turns from the phone's orientation (thermal image stays upright). */
  const screenQ = $derived(follow ? screenTurn(sensors.screenAngle) : 0)
  /** All turns of the thermal view: mounting plus phone orientation. */
  const view = $derived(thermalOrient(flip, screenQ))
  const turn = $derived(view.turn)
  /** Height per width of the thermal view (portrait phones size the image by it). */
  const viewAspect = $derived(view.turn % 2 ? 256 / 192 : 192 / 256)
  const camOverlay = $derived(pictureOn() ? overlay(frame, view, sensors.screenAngle) : null)
  // One camera picture per thermal frame of a measurement (see camrec.svelte.ts).
  // With a FLIR ONE the server stores its own picture of every frame; the
  // phone camera, if on, goes besides in full resolution.
  $effect(() => {
    const ov = camOverlay, f = frame
    if (!ov || !f || !recording || !camrec.auto) return
    const v = cameraVideo()
    if (!camera.own) {
      if (v) untrack(() => capture(v, f.seq, ov, view, recording!))
      return
    }
    const pv = untrack(() => phoneOverlay(f, view, sensors.screenAngle))
    if (v && pv) untrack(() => capture(v, f.seq, pv, view, recording!, 'phone'))
  })
  // The server needs to know how the FLIR ONE's picture lies under the thermal image.
  // At most every 300 ms, the latest state (the alignment may follow every frame).
  let viewSent = ''
  let viewNext: { text: string; v: Parameters<typeof api.setPictureView>[0] } | null = null
  let viewTimer: ReturnType<typeof setTimeout> | undefined
  $effect(() => {
    const ov = camOverlay
    if (!ov || !camera.own || isClient()) return
    const s = compose({ M: ov.A, m: ov.b }, uvAffine(view))
    const v = { a: s.M.map((x) => +x.toFixed(6)), b: s.m.map((x) => +x.toFixed(6)), mode: ov.mode, strength: +ov.strength.toFixed(3) }
    const text = JSON.stringify(v)
    if (text === viewSent) return
    viewNext = { text, v }
    viewTimer ??= setTimeout(() => {
      viewTimer = undefined
      const n = viewNext!
      viewSent = n.text
      api.setPictureView(n.v).catch(() => (viewSent = ''))
    }, 300)
  })
  $effect(() => {
    // Persist overlay settings when they change.
    void [camera.mode, camera.strength, camera.track]
    saveCameraSettings()
  })

  function alignNow(kind: 'full' | 'track') {
    if (frame) alignCamera(frame, flip, screenQ, sensors.screenAngle, kind, follow)
  }
  function adjust(d: { x?: number; y?: number; k?: number; rot?: number }) {
    if (frame) nudge(frame, view, sensors.screenAngle, d)
  }
  /** Aligning right in the image: the whole camera picture shows around the thermal image. */
  let aligning = $state(false)
  let stage = $state(1.5)
  function toggleAligning() {
    aligning = !aligning && !!camOverlay
    if (!aligning) return
    tool = null
    if (camera.strength < 0.2 || camera.strength > 0.8) camera.strength = 0.5
    stage = zoomFor({ M: camOverlay!.A, m: camOverlay!.b })
  }
  $effect(() => {
    if (!camOverlay) aligning = false
  })
  // Zoomed: the camera picture covers another area, show all of it again.
  $effect(() => {
    void camera.zoomOf
    untrack(() => {
      if (aligning && camOverlay) stage = zoomFor({ M: camOverlay.A, m: camOverlay.b })
    })
  })
  const camGesture = (g: Gesture) => {
    if (frame) moveCamera(frame, view, sensors.screenAngle, g)
  }
  const fadeBy = (by: number) => (camera.strength = Math.min(1, Math.max(0, camera.strength + by)))
  const camStored = $derived(camera.aligns[alignKey(sensors.screenAngle)] ?? null)

  // Aligns by itself as soon as camera and thermal image are there; then
  // small corrections every few seconds (the distance changes the offset).
  onMount(() => {
    if (isClient()) return
    const t = setInterval(() => {
      if (!pictureOn() || camera.busy || !frame) return
      if (needsAlign(sensors.screenAngle)) alignNow('full')
      else if (camera.track && camera.aligns[alignKey(sensors.screenAngle)]) alignNow('track')
    }, 1500)
    return () => clearInterval(t)
  })

  const screenName: Record<number, string> = { 0: 'hochkant', 90: 'quer, links gedreht', 180: 'kopfüber', 270: 'quer, rechts gedreht' }
  /** Phone held upright in landscape (gravity along the long side across). */
  const heldSideways = $derived(
    !!sensors.pose && Math.abs(sensors.pose.gamma) > 55 && Math.abs(sensors.pose.beta) < 35,
  )

  onMount(() => resumeVoice())

  /** Sensor data stored with markers and in the recording. */
  const sensorData = () => sensorRecord({ view_turn: view.turn, camera: alignInfo(sensors.screenAngle) })

  // While recording: sensors once a second into sensors.jsonl.
  onMount(() => {
    if (isClient()) return
    const t = setInterval(() => {
      if (recording && (sensors.pose || sensors.gps)) api.sensors(sensorData()).catch(() => {})
    }, 1000)
    return () => clearInterval(t)
  })

  const colors = $derived(
    !autoRange
      ? linearScale(fromC(Math.min(manualLo, manualHi - 0.5)), fromC(Math.max(manualHi, manualLo + 0.5)))
      : squeeze
        ? smartScale(live.spread)
        : linearScale(live.autoLo, live.autoHi),
  )

  function lockRange() {
    manualLo = Math.round(toC(colors.a) * 10) / 10
    manualHi = Math.round(toC(colors.b) * 10) / 10
    autoRange = false
  }

  // --- full screen -------------------------------------------------------------
  let viewEl: HTMLElement
  let fullscreen = $state(false)
  function toggleFullscreen() {
    if (document.fullscreenElement) document.exitFullscreen()
    else viewEl.requestFullscreen?.().catch(() => {})
  }
  onMount(() => {
    const h = () => (fullscreen = document.fullscreenElement === viewEl)
    document.addEventListener('fullscreenchange', h)
    return () => document.removeEventListener('fullscreenchange', h)
  })

  // --- measuring regions with a rolling log -----------------------------------
  let regions = $state<Region[]>(JSON.parse(localStorage.getItem('isotherm.regions') ?? '[]'))
  let tool = $state<'spot' | 'rect' | null>(null)
  let selected = $state<string | null>(null)
  $effect(() => localStorage.setItem('isotherm.regions', JSON.stringify(regions)))

  /** Samples per second kept in the log, and how long it reaches back. */
  const LOG_HZ = 5
  let logMinutes = $state(5)
  type LogRow = { t: number; v: ({ min: number; max: number; mean: number } | null)[] }
  let log = $state.raw<LogRow[]>([])
  let lastLog = 0

  onMount(() =>
    onFrame((f) => {
      if (!regions.length || f.timeMs - lastLog < 1000 / LOG_HZ) return
      lastLog = f.timeMs
      const row = { t: f.timeMs, v: regions.map((g) => measure(f, g)) }
      const keep = logMinutes * 60 * LOG_HZ
      log = log.length >= keep ? [...log.slice(log.length - keep + 1), row] : [...log, row]
    }),
  )

  function clearLog() {
    log = []
  }

  function addRegion(s: { kind: 'spot' | 'rect'; x: number; y: number; w: number; h: number }) {
    const g = newRegion(s.kind, regions, s.kind === 'spot' ? { x: s.x, y: s.y, r: 1 } : s)
    regions = [...regions, g]
    selected = g.id
    tool = null
    clearLog()
  }
  function removeRegion(id: string) {
    regions = regions.filter((g) => g.id !== id)
    if (selected === id) selected = null
    clearLog()
  }

  const regionViews = $derived<RegionView[]>(
    regions.map((g) => {
      const m = frame ? measure(frame, g) : null
      return { ...g, value: m ? `${(g.kind === 'spot' ? m.mean : m.max).toFixed(1)}°` : '' }
    }),
  )

  // Log columns: index of region in the current list.
  const chartTimes = $derived(log.map((r) => r.t))
  const chartSeries = $derived<ChartSeries[]>(
    regions.map((g, i) => ({
      label: g.label,
      color: g.color,
      values: log.map((r) => r.v[i]?.mean ?? null),
      lo: g.kind === 'rect' ? log.map((r) => r.v[i]?.min ?? null) : undefined,
      hi: g.kind === 'rect' ? log.map((r) => r.v[i]?.max ?? null) : undefined,
    })),
  )

  function downloadLog() {
    const csv = seriesCsv(
      chartTimes,
      log.map(() => null),
      regions,
      regions.map((_, i) => ({
        min: log.map((r) => r.v[i]?.min ?? null),
        max: log.map((r) => r.v[i]?.max ?? null),
        mean: log.map((r) => r.v[i]?.mean ?? null),
      })),
    )
    const stamp = new Date().toISOString().replace(/[:T]/g, '-').slice(0, 19)
    saveBlob(`isotherm-live-${stamp}.csv`, new Blob([csv], { type: 'text/csv' }))
  }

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
  let lastStopped = $state<string | null>(null)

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

  // --- simple mode -----------------------------------------------------------------
  // Default: one big button. Name, rate, regions, alignment, calibration: all
  // optional, and can be done in the analysis afterwards. "Mehr Optionen"
  // shows everything (remembered on this device).
  let expert = $state(localStorage.getItem('isotherm.expert') === '1')
  $effect(() => localStorage.setItem('isotherm.expert', expert ? '1' : '0'))
  onMount(() => {
    // The phone camera comes along by itself unless it was switched off on purpose.
    if (!isClient() && !expert && camera.wanted !== false && cameraSupported() && camera.status !== 'on') startCamera()
  })
  /** Simple mode: 5 pictures per second are plenty for documenting and keep files small. */
  const SIMPLE_EVERY = 5
  let starting = $state(false)
  async function simpleStart() {
    if (starting) return
    starting = true
    try {
      await startSession()
    } finally {
      starting = false
    }
  }
  let markCount = 0
  function quickMark() {
    markCount++
    addMarker('mark', `Markierung ${markCount}`, place.trim())
  }

  /** On another device: the phone does it; done when the server says so. */
  async function viaPhone(what: () => void, done: () => boolean) {
    sessionError = ''
    what()
    for (let i = 0; i < 40; i++) {
      await new Promise((r) => setTimeout(r, 200))
      if (i % 2) await poll()
      if (done() || phoneError) return
    }
    sessionError = 'Das Handy antwortet nicht. Ist die App dort offen?'
  }

  async function startSession(every = expert ? recordEvery : SIMPLE_EVERY) {
    if (recording) return
    if (isClient()) {
      markCount = 0
      const wish = { name: sessionName, notes: sessionNotes, place: place.trim(), every, regions: $state.snapshot(regions) }
      return viaPhone(() => command('start', wish), () => !!server.status?.recording)
    }
    sessionError = ''
    lastStopped = null
    markCount = 0
    try {
      const meta = await api.startSession(sessionName, sessionNotes, every, { ...view })
      markers = []
      resetCamrec()
      startMotion(meta.id)
      if (voice.auto && voiceSupported()) startVoice(meta.id)
      // The analysis opens with the measuring regions placed here.
      if (regions.length) await api.putAnalysis(meta.id, { regions, from: 0 }).catch(() => {})
      if (place.trim()) await addMarker('location', place.trim())
    } catch (e) {
      sessionError = (e as Error).message
    }
    poll()
  }

  $effect(() => {
    const id = recording?.id
    if (id && !isClient()) untrack(() => resumeMotion(id))
  })

  // The measurement keeps which way round the image was shown.
  const viewKey = $derived(`${view.turn}:${view.flip}`)
  $effect(() => {
    void viewKey
    if (recording?.id && !isClient()) untrack(() => api.setOrientation({ ...view }).catch(() => {}))
  })

  async function stopSession() {
    // The phone's page still has to finish sound and pictures; without it, at least end the measurement.
    if (isClient() && remote.linked) return viaPhone(() => command('stop'), () => !server.status?.recording)
    sessionError = ''
    // A note being spoken still belongs to this measurement.
    await stopVoice()
    await flushCamrec()
    await stopMotion()
    try {
      const meta = await api.stopSession()
      lastStopped = meta.id
    } catch (e) {
      sessionError = (e as Error).message
    }
    poll()
  }

  // The server ends a measurement itself before the disk is full: sound,
  // pictures and sensors of this page have to end with it.
  const ended = $derived(status?.storage?.stopped ?? null)
  let lastRecording: string | null = null
  $effect(() => {
    const id = recording?.id ?? null
    const s = ended
    untrack(() => {
      if (!id && s && lastRecording === s.id && !isClient()) {
        lastStopped = s.id
        stopVoice()
        flushCamrec()
        stopMotion()
      }
      lastRecording = id
    })
  })
  /** Seconds until the disk is full, when that is soon. */
  const spaceLeft = $derived.by(() => {
    const s = recording && status?.storage?.remaining_s
    return typeof s === 'number' && s < 3600 ? s : null
  })

  async function addMarker(kind: string, label: string, note = '') {
    if (!recording || command('marker', kind, label, note)) return
    try {
      const m = await api.marker(label, kind, note, sensorData())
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
    if (!renderer || !frame || !stats || aligning) return
    snapshotPng(renderer, frame, stats, { flip, rotate: false, turn, regions: regionViews, info: sensorCaption() || undefined })
    if (recording) addMarker('photo', 'Foto', place.trim())
  }

  function onKey(e: KeyboardEvent) {
    const tag = (e.target as HTMLElement).tagName
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return
    if (e.ctrlKey || e.metaKey || e.altKey) return
    const k = e.key.toLowerCase()
    if (k === 'm') expert ? addMark() : quickMark()
    else if (k === 'p') snapshot()
    else if (k === 'f') toggleFullscreen()
    else if (k === 'escape') tool = null
    else if ((k === 'delete' || k === 'backspace') && selected) removeRegion(selected)
  }

  let now = $state(Date.now())
  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(t)
  })
</script>

{#snippet zoomBar()}
  {#if camera.zoom && !recording && !camera.own}
    {@const z = camera.zoom}
    <div class="zoom">
      <span>Kamera-Zoom {z.value.toFixed(1).replace('.', ',')}×</span>
      <input
        type="range"
        min={Math.log(z.min)}
        max={Math.log(z.max)}
        step="any"
        value={Math.log(z.value)}
        oninput={(e) => setZoom(Math.exp(+e.currentTarget.value))}
        aria-label="Kamera-Zoom"
      />
      <button
        onclick={() => frame && fitZoom(frame, view, sensors.screenAngle)}
        disabled={!frame}
        title="Zoomt so, dass die Kamera genau den Ausschnitt des Wärmebilds zeigt: mehr Einzelheiten, nichts fehlt am Rand">Passend</button
      >
    </div>
  {:else if camera.zoom && !camera.own}
    <p class="hint">Kamera-Zoom {camera.zoom.value.toFixed(1).replace('.', ',')}× (während der Messung fest)</p>
  {:else if !camera.own}
    <p class="hint">Diese Kamera lässt sich hier nicht zoomen.</p>
  {/if}
{/snippet}

<svelte:window onkeydown={onKey} />

<main class:simple-main={!expert} class:phone={layout.phone && !fullscreen} class:tabbed={expert && layout.phone && !fullscreen}>
  <section class="view" class:fs={fullscreen} bind:this={viewEl}>
    <div class="toolbar">
      {#if expert && layout.phone && !fullscreen}
        <button class="back" onclick={() => (expert = false)} title="Zurück zur einfachen Ansicht">← Einfach</button>
      {/if}
      {#if expert}
      {#if !layout.phone || fullscreen || tab === 'punkte'}
      <div class="seg">
        <button class:active={tool === 'spot'} onclick={() => (tool = tool === 'spot' ? null : 'spot')} title="Messpunkt: ins Bild klicken">
          ⊙ Punkt
        </button>
        <button class:active={tool === 'rect'} onclick={() => (tool = tool === 'rect' ? null : 'rect')} title="Messfeld: im Bild aufziehen">
          ▭ Feld
        </button>
      </div>
      {/if}
      {#if tool}<span class="hint">{tool === 'spot' ? 'Ins Bild klicken' : 'Rechteck im Bild aufziehen'} · Esc bricht ab</span>{/if}
      {:else if status?.camera.connected && frame}
        <button class="turn" onclick={() => turnMount(1)} title="Steht das Wärmebild schief? Jeder Tipp dreht es um 90°, auch während der Messung">↻ Bild drehen</button>
      {/if}
      <span class="grow"></span>
      {#if fullscreen && recording}
        <span class="rec"><i></i> REC {fmtDuration(now - recording.started_ms)}</span>
      {/if}
      {#if recording && voiceSupported()}
        <button
          class="voice"
          class:active={voice.active}
          disabled={voice.busy}
          onclick={() => (voice.active ? stopVoice() : startVoice(recording!.id))}
          title={voice.active
            ? 'Ton läuft (Diktiergerät) – tippen zum Ausschalten'
            : 'Ton einschalten: was gesagt wird, gehört zu den Bildern, die gleichzeitig entstehen'}
        >
          {#if voice.active}🎙 {fmtDuration(now - voice.localStart)}{:else}🎙<span class="lbl"> Ton an</span>{/if}
        </button>
      {/if}
      {#if expert}
        {#if !layout.phone || tab !== 'punkte'}<button onclick={() => turnMount(1)} title="Wärmebild um 90° drehen">↻ 90°</button>{/if}
        <button onclick={snapshot} title="Foto speichern (Taste P)">Foto</button>
      {/if}
      <button onclick={toggleFullscreen} title="Vollbild (Taste F, Doppelklick ins Bild)">{fullscreen ? '✕' : '⤢'}<span class="lbl"> {fullscreen ? 'Vollbild beenden' : 'Vollbild'}</span></button>
    </div>
    {#if voice.error}<CopyError text={voice.error} context="Sprachnotiz" />{/if}
    <div class="image" style:--ar={viewAspect} ondblclick={() => !tool && !aligning && toggleFullscreen()} role="presentation">
      <Viewer
        {frame}
        {stats}
        {colors}
        {palette}
        {smooth}
        {flip}
        rotate={false}
        {turn}
        camera={camOverlay}
        stage={aligning ? stage : 1}
        ongesture={aligning ? camGesture : null}
        onpinch={camOverlay ? camGesture : null}
        onfade={camOverlay ? fadeBy : null}
        {showSpots}
        bind:renderer
        regions={regionViews}
        {selected}
        {tool}
        oncreate={addRegion}
        onselect={(id) => (selected = id)}
      />
      {#if status && !status.camera.connected}
        <div class="nocam">
          <b>Wärmebildkamera nicht verbunden</b>
          <p>Kamera per USB-C anstecken – das Bild erscheint dann von selbst.</p>
          <a class="button primary" href="#/auswertung">Gespeicherte Messungen ansehen</a>
          {#if window.IsothermAndroid?.openPermissions}
            <button onclick={() => window.IsothermAndroid?.openPermissions?.()}>Freigaben prüfen</button>
          {/if}
          {#if status.camera.error}
            <details class="nocam-details">
              <summary>Technische Details</summary>
              <CopyError text={status.camera.error} context="USB-Kamera" code />
            </details>
          {/if}
        </div>
      {/if}
    </div>
    {#if expert && pictureOn() && !fullscreen && status?.camera.connected && frame && (!layout.phone || tab === 'kamera' || aligning)}
      <!-- Fine alignment right under the image, so the effect is visible while adjusting. -->
      <div class="nudge" aria-label="Kamerabild ausrichten">
        {#if !layout.phone}<button onclick={() => turnMount(1)} title="Wärmebild um 90° drehen">↻ 90°</button>{/if}
        <button onclick={() => adjust({ x: 0.01 })} title="Kamerabild nach links">←</button>
        <button onclick={() => adjust({ y: 0.01 })} title="Kamerabild nach oben">↑</button>
        <button onclick={() => adjust({ y: -0.01 })} title="Kamerabild nach unten">↓</button>
        <button onclick={() => adjust({ x: -0.01 })} title="Kamerabild nach rechts">→</button>
        <button onclick={() => adjust({ k: 1 / 1.02 })} title="Kamerabild größer">+</button>
        <button onclick={() => adjust({ k: 1.02 })} title="Kamerabild kleiner">−</button>
        <button onclick={() => adjust({ rot: 0.5 })} title="Kamerabild gegen den Uhrzeigersinn drehen">↺</button>
        <button onclick={() => adjust({ rot: -0.5 })} title="Kamerabild im Uhrzeigersinn drehen">↻</button>
        <button class:active={aligning} onclick={toggleAligning} title="Kamerabild im Bild mit Maus oder Finger zurechtziehen">✥ Ziehen</button>
        <button onclick={() => alignNow('full')} disabled={camera.busy || !frame} title="Automatisch ausrichten">
          {camera.busy ? '…' : 'Auto'}
        </button>
        <button class="ghost" onclick={() => resetAlign(sensors.screenAngle)} title="Ausrichtung zurücksetzen">⟲</button>
        <span class="match" class:good={(camStored?.score ?? 0) >= GOOD_SCORE}>
          {camStored ? `${Math.round(camStored.score * 100)} %` : '–'}
        </span>
      </div>
    {/if}
    {#if stats}
      <div class="readouts">
        <div><span>Max</span><b class="hot">{toC(stats.max.raw).toFixed(1)} °C</b></div>
        <div><span>Mitte</span><b>{toC(stats.center.raw).toFixed(1)} °C</b></div>
        <div><span>Min</span><b class="cold">{toC(stats.min.raw).toFixed(1)} °C</b></div>
        <div><span>Mittel</span><b>{toC(stats.meanRaw).toFixed(1)} °C</b></div>
        <div><span>Spanne</span><b>{((stats.max.raw - stats.min.raw) / 64).toFixed(1)} K</b></div>
      </div>
    {/if}
    {#if !expert && !fullscreen}
      <div class="simple">
        {#if aligning}
          <div class="alignbar">
            <p class="hint">
              <b>Kamerabild mit dem Finger oder der Maus auf das Wärmebild schieben.</b><br />
              Größer, kleiner, drehen: zwei Finger (Maus: Rad, Umschalt + ziehen). Der weiße Rahmen ist das Wärmebild.
            </p>
            <div class="actions">
              <button onclick={() => alignNow('full')} disabled={camera.busy}>{camera.busy ? 'Suche …' : 'Automatisch'}</button>
              <button class="primary done" onclick={() => (aligning = false)}>✓ Passt so</button>
            </div>
            {@render zoomBar()}
            {#if camera.note}<p class="hint">{camera.note}</p>{/if}
          </div>
        {:else if pictureOn() && frame}
          <button onclick={toggleAligning}>✥ Kamerabild ausrichten</button>
          <p class="hint">Rechts im Bild hoch/runter wischen: Kamerabild ↔ Wärmebild · Zwei Finger: Kamerabild zurechtrücken</p>
        {:else if cameraSupported() && camera.status !== 'starting'}
          <button onclick={startCamera}>📷 Kamerabild einschalten</button>
          {#if camera.error}<p class="hint">{camera.error}</p>{/if}
        {/if}
        {#if !recording}
          <button class="big start" onclick={simpleStart} disabled={!status?.camera.connected || starting}>
            <span class="icon">●</span> Messung starten
          </button>
          <NewProjects />
          {#if lastStopped}
            <div class="saved">
              ✓ Messung gespeichert.
              <button class="primary" onclick={() => onopensession?.(lastStopped!)}>Ansehen und auswerten</button>
            </div>
          {:else if status?.camera.connected}
            <p class="hint">
              Antippen und losgehen. Kamerabild{voiceSupported() && voice.auto ? ', Ton' : ''} und Sensoren werden mitgespeichert.
              Alles Weitere (Messpunkte, Beschriftung, Transkription) geht hinterher in der Auswertung.
            </p>
          {/if}
        {:else}
          <div class="running">
            <span class="rec"><i></i> {fmtDuration(now - recording.started_ms)}</span>
            {#if spaceLeft !== null}<span class="warn-text">Speicher reicht noch etwa {Math.max(1, Math.floor(spaceLeft / 60))} min</span>{/if}
            {#if voice.active}<span class="hint">🎙 Ton läuft – einfach dazu sprechen</span>{/if}
          </div>
          <div class="actions">
            <button class="big" onclick={quickMark} title="Diesen Moment markieren (Taste M)">📍 Markieren</button>
            <button class="big" onclick={snapshot} disabled={aligning} title="Foto speichern (Taste P)">📷 Foto</button>
            <button class="big stop" onclick={stopSession}>■ Beenden</button>
          </div>
          {#if markers.length}<p class="hint">Zuletzt: {markers[0].label} um {fmtTime(markers[0].time_ms)}</p>{/if}
        {/if}
        {#if ended && !recording}<p class="warn-text">{ended.reason}</p>{/if}
        {#if sessionError}<CopyError text={sessionError} context="Messung" />{/if}
        {#if recording?.error}<CopyError text={recording.error} context="Aufnahme" />{/if}
        {#if phoneError}<CopyError text={phoneError} context="Messung" />{/if}
        <div class="links">
          <button class="link-btn more" onclick={() => (expert = true)}>Mehr Optionen …</button>
          {#if remote.available}<button class="link-btn" onclick={() => (showRemote = !showRemote)}>Fernsteuerung …</button>{/if}
        </div>
        {#if remote.available && showRemote}<Remote />{/if}
      </div>
    {/if}
    {#if regions.length && !fullscreen}
      <div class="livechart">
        <TimeChart times={chartTimes} series={chartSeries} height={130} clock />
      </div>
    {/if}
  </section>

  {#if expert}
  <aside>
    <div class="options" bind:this={optionsEl}>
    {#if !layout.phone}<button class="link-btn" onclick={() => (expert = false)}>← Einfache Ansicht</button>{/if}
    <!-- Measurement ------------------------------------------------------------>
    <Section id="messung" title="Messung" tab="messung" current={tab}>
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
        <NewProjects />
        {#if cameraSupported()}
          <label class="check" title="Bei laufender Kamera wird zu jedem gespeicherten Wärmebild ein Kamerabild mitgespeichert, samt Lage unter dem Wärmebild: so oft wie möglich in voller Auflösung, dazwischen verkleinert."
            ><input type="checkbox" bind:checked={camrec.auto} onchange={saveCamrecSettings} /> Kamerabild mitspeichern (je Wärmebild)</label
          >
        {/if}
        {#if voiceSupported()}
          <label class="check" title="Was während der Messung gesagt wird, gehört zu den Bildern, die gleichzeitig entstehen. Mit 🎙 über dem Bild aus- und wieder einschalten."
            ><input type="checkbox" bind:checked={voice.auto} onchange={saveVoiceSettings} /> Ton mitschneiden (Diktiergerät)</label
          >
        {/if}
        <button class="primary rec-btn" onclick={() => startSession()} disabled={!status?.camera.connected}>
          ● Messung starten
        </button>
        {#if status && !status.camera.connected}
          <p class="hint">Zum Aufnehmen die Wärmebildkamera anschließen. Gespeicherte Messungen: Reiter „Messungen“.</p>
        {/if}
        {#if lastStopped}
          <button class="link-btn" onclick={() => onopensession?.(lastStopped!)}>→ Gerade beendete Messung auswerten</button>
        {/if}
        {#if !status?.correction.available}
          <p class="hint">Tipp: Vor der Messung die Halo-Korrektur kalibrieren (unten).</p>
        {/if}
      {:else}
        <div class="recbox">
          <div class="kv"><span>Messung</span><b>{recording.name}</b></div>
          <div class="kv"><span>Dauer</span><b>{fmtDuration(now - recording.started_ms)}</b></div>
          <div class="kv"><span>Bilder</span><b>{recording.frames.toLocaleString('de-DE')}</b></div>
          <div class="kv"><span>Größe</span><b>{fmtBytes(recording.bytes)}</b></div>
          {#if camera.own}
            <div class="kv" title="Die FLIR ONE hat eine eigene Kamera: ihr Bild wird mit jedem Wärmebild gespeichert, in voller Auflösung.">
              <span>Kamerabilder</span><b>FLIR ONE, je Wärmebild</b>
            </div>
            {#if camrec.phone}
              <div class="kv" title="Bilder der Handykamera in voller Auflösung, zusätzlich zum Bild der FLIR ONE (zum genaueren Ansehen).">
                <span>Handyfotos (HD)</span><b>{camrec.phone.toLocaleString('de-DE')}</b>
              </div>
            {/if}
          {:else if camrec.stored}
            <div class="kv" title="Gespeicherte Kamerabilder und wie viele davon in voller Auflösung; die übrigen sind verkleinert.">
              <span>Kamerabilder</span><b>{camrec.stored.toLocaleString('de-DE')} · {camrec.full.toLocaleString('de-DE')} voll</b>
            </div>
          {/if}
          {#if camrec.error}<CopyError text={camrec.error} context="Kamerabild" />{/if}
          {#if motion.error}<CopyError text={motion.error} context="Sensoren" />{/if}
          {#if status?.disk}
            <div class="kv" class:warn={spaceLeft !== null}>
              <span>Frei</span><b>{fmtBytes(status.disk.free)}{status.storage?.remaining_s != null ? ` · reicht noch ${fmtDuration(status.storage.remaining_s * 1000)}` : ''}</b>
            </div>
          {/if}
          {#if recording.dropped > 0}
            <div class="kv warn"><span>Verworfen</span><b>{recording.dropped}</b></div>
          {/if}
          {#if recording.error}<CopyError text={recording.error} context="Aufnahme" />{/if}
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
        <div class="row stop-row">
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
      {#if ended && !recording}<p class="warn-text">{ended.reason}</p>{/if}
      {#if sessionError || phoneError}<CopyError text={sessionError || phoneError} context="Messung" />{/if}
    </Section>

    <!-- Measuring regions --------------------------------------------------->
    <Section id="punkte" title="Messpunkte ({regions.length})" tab="punkte" current={tab}>
      {#if !regions.length}
        <p class="hint">
          Mit <b>⊙ Punkt</b> oder <b>▭ Feld</b> über dem Bild Stellen markieren, deren Temperatur verfolgt werden soll. Der
          Verlauf erscheint unter dem Bild; bei einer Messung werden die Punkte für die Auswertung übernommen.
        </p>
      {:else}
        <ul class="regions">
          {#each regions as g, i (g.id)}
            {@const m = frame ? measure(frame, g) : null}
            <li class:sel={selected === g.id}>
              <i class="swatch" style:background={g.color}></i>
              <input class="name" bind:value={regions[i].label} onfocus={() => (selected = g.id)} />
              <span class="val">
                {#if m}{m.mean.toFixed(1)}°{#if g.kind === 'rect'}<small> {m.min.toFixed(1)}…{m.max.toFixed(1)}</small>{/if}{/if}
              </span>
              {#if g.kind === 'spot'}
                <select bind:value={regions[i].r} title="Größe des Messpunkts">
                  <option value={0}>1 px</option>
                  <option value={1}>3 px</option>
                  <option value={2}>5 px</option>
                  <option value={4}>9 px</option>
                </select>
              {/if}
              <button class="ghost x" onclick={() => removeRegion(g.id)} title="Entfernen">✕</button>
              <small class="desc">{describe(g)}</small>
            </li>
          {/each}
        </ul>
        <div class="row">
          <label
            >Verlauf
            <select bind:value={logMinutes}>
              <option value={1}>1 min</option>
              <option value={5}>5 min</option>
              <option value={15}>15 min</option>
              <option value={30}>30 min</option>
            </select></label
          >
          <button onclick={downloadLog} disabled={!log.length}>CSV</button>
          <button class="ghost" onclick={clearLog}>Leeren</button>
        </div>
        <p class="hint">Live-Verlauf: 5 Werte/s, nur in diesem Browserfenster. Vollständig und mit Objektverfolgung: Messung aufnehmen und auswerten.</p>
      {/if}
    </Section>

    <!-- Display ----------------------------------------------------------->
    <Section id="anzeige" title="Anzeige" tab="anzeige" current={tab}>
      <div class="palettes">
        {#each palettes as p (p.id)}
          <button class:active={palette === p.id} onclick={() => (palette = p.id)}>{p.label}</button>
        {/each}
      </div>
      <div class="row">
        <label class="check"><input type="checkbox" bind:checked={autoRange} /> Auto-Bereich</label>
        {#if autoRange}
          <label class="check" title="Der übliche Bereich bekommt die meisten Farben; sehr Heißes und Kaltes (Herd, Lampe, Fenster) wird gestaucht, statt alles andere einfarbig zu machen"
            ><input type="checkbox" bind:checked={squeeze} /> Heißes/Kaltes stauchen</label
          >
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
        <label class="check"><input type="checkbox" bind:checked={flip} onchange={() => command('flip', flip)} /> Spiegeln</label>
        <label class="check" title="Dreht das Wärmebild mit dem Handy, damit es aufrecht bleibt wie das Kamerabild"
          ><input type="checkbox" bind:checked={follow} onchange={() => command('follow', follow)} /> Folgt Handylage</label
        >
      </div>
      <div class="row">
        <button onclick={() => turnMount(1)} title="Wenn das Wärmebild gegenüber dem Kamerabild verdreht ist"
          >↻ Wärmebild drehen</button
        >
        <span class="hint">Montage {camera.mount * 90}°{camera.mountSure ? '' : ' (wird beim Ausrichten erkannt)'}</span>
      </div>
    </Section>

    <!-- Phone camera overlay ---------------------------------------------->
    <Section id="kamera" title="Kamerabild" tab="kamera" current={tab}>
      {#if !cameraSupported()}
        <p class="hint">{isClient() ? 'Das Handy hat keine Kamera für die App freigegeben.' : 'Nur direkt auf dem Gerät verfügbar (Android-App oder localhost), nicht über das Netzwerk per http.'}</p>
      {:else}
        {#if camera.own}
          <p class="hint">
            <b>Kamerabild der FLIR ONE:</b> Ihre eigene Kamera liegt unter dem Wärmebild und wird mit jedem Wärmebild
            gespeichert. Die Handykamera kann zusätzlich laufen: Ihre Bilder werden in voller Auflösung daneben
            gespeichert, zum genaueren Ansehen (Auswertung: „Handyfoto“). Texterkennung liest beide.
          </p>
        {/if}
        <div class="row">
          {#if camera.on}
            <button onclick={switchOffCamera}>{camera.own ? 'Handykamera aus' : 'Kamera aus'}</button>
          {:else}
            <button class={camera.own ? '' : 'primary'} onclick={startCamera}>{camera.own ? 'Handykamera zusätzlich (HD)' : 'Kamerabild einblenden'}</button>
          {/if}
        </div>
        {#if camera.status === 'starting'}<p class="hint">Kamera startet …</p>{/if}
        {#if camera.status === 'error'}<CopyError text={camera.error} context="Kamerabild" />{/if}
        {#if pictureOn()}
          <div class="seg">
            <button class:active={camera.mode === 'blend'} onclick={() => (camera.mode = 'blend')}>Überblenden</button>
            <button class:active={camera.mode === 'edges'} onclick={() => (camera.mode = 'edges')}>Kanten</button>
          </div>
          <label class="slider"
            >Stärke {Math.round(camera.strength * 100)} %
            <input type="range" min="0" max="1" step="0.01" bind:value={camera.strength} /></label
          >
          {@render zoomBar()}
          <div class="row">
            <button onclick={() => alignNow('full')} disabled={camera.busy || !frame}>
              {camera.busy ? 'Richte aus …' : 'Automatisch ausrichten'}
            </button>
            <label class="check" title="Alle 3 s kleine Korrektur: der Versatz hängt vom Abstand ab"
              ><input type="checkbox" bind:checked={camera.track} onchange={() => command('track', camera.track)} /> Nachführen</label
            >
          </div>
          <p class="hint">
            {#if camStored}
              Übereinstimmung {Math.round(camStored.score * 100)} % –
              {camStored.score >= GOOD_SCORE ? 'gut' : 'unsicher, ggf. unten nachjustieren'}.
            {:else}
              {camera.busy ? 'Suche die Ausrichtung …' : 'Noch nicht ausgerichtet:'} Motiv mit klaren Kanten (Fenster,
              Türrahmen, Personen) anvisieren – die Ausrichtung läuft automatisch.
            {/if}
            {#if camera.note}<br />{camera.note}{/if}
            {#if camera.last && !camera.last.accepted}Letzte Suche verworfen ({Math.round(camera.last.score * 100)} %).{/if}
          </p>
          <p class="hint">Feinjustieren mit den Knöpfen direkt unter dem Bild. Die Ausrichtung wird je Handylage gespeichert und mit Messungen, Markierungen und Fotos abgelegt.</p>
        {/if}
      {/if}
    </Section>

    <!-- Phone sensors ----------------------------------------------------->
    <Section id="lage" title="Lage und GPS" tab="mehr" current={tab} open={false}>
      <div class="row">
        <label class="check"><input type="checkbox" checked={sensors.gpsOn} onchange={(e) => setGps(e.currentTarget.checked)} /> GPS</label>
      </div>
      {#if sensors.gpsError}<CopyError text={sensors.gpsError} context="GPS" />{/if}
      <dl class="sensors">
        {#if sensors.gps}
          <dt>Ort</dt>
          <dd>{sensors.gps.lat.toFixed(6)}, {sensors.gps.lon.toFixed(6)} (±{Math.round(sensors.gps.accuracy)} m)</dd>
        {:else if sensors.gpsOn}
          <dt>Ort</dt>
          <dd>wird gesucht …</dd>
        {/if}
        {#if sensors.pose}
          {#if sensors.pose.heading !== null}<dt>Blickrichtung</dt><dd>{Math.round(sensors.pose.heading)}°</dd>{/if}
          <dt>Neigung</dt>
          <dd>vor/zurück {Math.round(sensors.pose.beta - 90)}°, seitlich {Math.round(sensors.pose.gamma)}°</dd>
        {:else}
          <dt>Lage</dt>
          <dd>kein Lagesensor</dd>
        {/if}
        <dt>Bildschirm</dt>
        <dd>{sensors.screenAngle}° ({screenName[sensors.screenAngle] ?? ''})</dd>
      </dl>
      {#if heldSideways && sensors.screenAngle % 180 === 0}
        <p class="hint warn-text">
          Das Handy wird quer gehalten, der Bildschirm dreht sich aber nicht mit – vermutlich ist „Automatisch drehen“
          ausgeschaltet. Das Wärmebild folgt dann nicht der Handylage.
        </p>
      {/if}
      <p class="hint">Während einer Messung werden Lage, GPS und Kamera-Ausrichtung jede Sekunde mitgeschrieben (sensors.jsonl), außerdem an jeder Markierung und im Foto.</p>
    </Section>

    {#if remote.available}
      <Section id="fern" title="Fernsteuerung" tab="mehr" current={tab} open={false}>
        <Remote />
      </Section>
    {/if}

    <!-- Calibration ------------------------------------------------------->
    <Section id="halo" title="Halo-Korrektur" tab="mehr" current={tab}>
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
      {#if calError}<CopyError text={calError} context="Halo-Korrektur" />{/if}
    </Section>

    {#if server.error}<CopyError text={`Server: ${server.error}`} context="Verbindung" />{/if}
    </div>
    {#if layout.phone}
      <div class="tabbar" role="tablist" aria-label="Optionen">
        {#each TABS as t (t.id)}
          <button role="tab" aria-selected={tab === t.id} class:active={tab === t.id} onclick={() => showTab(t.id)}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d={t.icon} /></svg>
            {t.label}
            {#if t.id === 'messung' && recording}<i class="dot"></i>{/if}
            {#if t.id === 'punkte' && regions.length}<i class="count">{regions.length}</i>{/if}
          </button>
        {/each}
      </div>
    {/if}
  </aside>
  {/if}
</main>

<style>
  .links {
    display: flex;
    justify-content: center;
    flex-wrap: wrap;
    gap: 0 28px;
  }
  .view {
    position: relative;
  }
  main.simple-main {
    grid-template-columns: 1fr;
  }
  .simple {
    display: grid;
    gap: 10px;
    justify-items: center;
    padding: 6px 0 4px;
  }
  .simple .big {
    font-size: 20px;
    font-weight: 700;
    padding: 16px 26px;
    border-radius: 14px;
    min-height: 60px;
  }
  .simple .start {
    background: var(--danger, #e5484d);
    border-color: transparent;
    color: #fff;
    width: min(100%, 420px);
    font-size: 22px;
  }
  .simple .start:disabled {
    opacity: 0.45;
  }
  .simple .start .icon {
    margin-right: 6px;
  }
  .simple .actions {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    justify-content: center;
  }
  .simple .alignbar {
    display: grid;
    gap: 8px;
    justify-items: center;
  }
  .simple .alignbar .done {
    width: auto;
  }
  .simple .stop {
    background: #3a1d1f;
    border-color: var(--danger, #e5484d);
    color: #fff;
  }
  .simple .running {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  .simple .running .rec {
    font-size: 22px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .simple .running .rec i {
    display: inline-block;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--danger, #e5484d);
    margin-right: 6px;
    animation: blink 1s steps(2) infinite;
  }
  @keyframes blink {
    50% {
      opacity: 0.2;
    }
  }
  .simple .saved {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    justify-content: center;
  }
  .simple .hint {
    text-align: center;
    max-width: 560px;
  }
  .simple .more {
    font-size: 13px;
  }
  /* Phone with options: the window is filled exactly; the image stays in view,
     the options scroll below it (beside it when held sideways), tabs at the bottom. */
  :global(.app:has(main.tabbed)) {
    height: 100%;
    min-height: 0;
  }
  main.tabbed {
    flex: 1;
    min-height: 0;
    grid-template: auto minmax(0, 1fr) / minmax(0, 1fr);
  }
  .tabbed aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    padding: 0;
    overflow: hidden;
    border-top: 1px solid var(--line);
  }
  .tabbed .options {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 0 16px;
  }
  .tabbar {
    flex: none;
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    border-top: 1px solid var(--line);
    background: var(--panel);
    padding-bottom: env(safe-area-inset-bottom);
  }
  .tabbar button {
    position: relative;
    display: grid;
    justify-items: center;
    align-content: center;
    gap: 3px;
    min-height: 56px;
    padding: 6px 0;
    border: none;
    border-radius: 0;
    background: none;
    color: var(--muted);
    font-size: 12px;
    font-weight: 600;
    touch-action: manipulation;
  }
  .tabbar button.active {
    color: var(--accent);
  }
  .tabbar button.active::before {
    content: '';
    position: absolute;
    inset: 0 22% auto;
    height: 3px;
    border-radius: 0 0 3px 3px;
    background: var(--accent);
  }
  .tabbar svg {
    width: 24px;
    height: 24px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .tabbar i {
    position: absolute;
    top: 6px;
    left: calc(50% + 9px);
    min-width: 16px;
    height: 16px;
    border-radius: 8px;
    background: var(--accent);
    color: #1a0f00;
    font: 700 11px/16px var(--mono);
    text-align: center;
  }
  .tabbar i.dot {
    min-width: 10px;
    height: 10px;
    background: var(--red);
    animation: blink 1s steps(2) infinite;
  }
  /* Large enough for fingers; 16 px so that no browser zooms into a field. */
  .tabbed .options :global(:is(button, select, input:not([type='checkbox'], [type='range']))) {
    min-height: 44px;
    font-size: 16px;
    border-radius: 8px;
  }
  .tabbed .options :global(:is(textarea)) {
    font-size: 16px;
    border-radius: 8px;
  }
  .tabbed .options :global(label) {
    font-size: 14px;
  }
  .tabbed .options :global(label.check) {
    min-height: 44px;
    gap: 10px;
    font-size: 15px;
  }
  .tabbed .options :global(input[type='checkbox']) {
    width: 22px;
    height: 22px;
    flex: none;
    accent-color: var(--accent);
  }
  .tabbed .options :global(input[type='range']) {
    height: 36px;
    accent-color: var(--accent);
  }
  .tabbed .options :global(.hint) {
    margin: 0;
    font-size: 13px;
  }
  .tabbed .options :global(.row) {
    flex-wrap: wrap;
    gap: 10px;
    align-items: center;
  }
  .tabbed .options :global(.palettes) {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(100px, 1fr));
    gap: 8px;
  }
  .tabbed .options :global(.palettes button) {
    padding: 4px;
    font-size: 15px;
  }
  /* Start and stop first: no scrolling to them. */
  .tabbed .options :global(h2) {
    order: -2;
  }
  .tabbed .options :global(:is(.rec-btn, .stop-row)) {
    order: -1;
  }
  .tabbed .options :global(.rec-btn) {
    min-height: 54px;
    font-size: 18px;
  }
  .tabbed .image {
    flex: none;
    height: min(40svh, calc((100vw - 24px - 80px) * var(--ar, 0.75)));
    min-height: 150px;
  }
  /* Little height: the picture shows the hottest and coldest spot anyway. */
  @media (max-height: 640px) {
    .tabbed .readouts {
      display: none;
    }
    .tabbed .image {
      min-height: 100px;
    }
  }
  @media (orientation: landscape) {
    /* Simple view on its side: picture on the left, buttons on the right. */
    :global(.app:has(main.phone.simple-main)) {
      height: 100%;
      min-height: 0;
    }
    main.phone.simple-main {
      flex: 1;
      min-height: 0;
      grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    }
    .phone.simple-main .view {
      display: grid;
      grid-template: auto minmax(0, 1fr) / minmax(0, 1fr) minmax(270px, 40%);
      grid-auto-rows: auto;
      gap: 6px 14px;
      padding: 8px 12px;
    }
    .phone.simple-main .view > :global(*) {
      grid-column: 1;
    }
    .phone.simple-main .view > .image {
      grid-row: 2;
      height: auto;
      min-height: 0;
    }
    .phone.simple-main .view > .readouts {
      flex-wrap: nowrap;
    }
    .phone.simple-main .view > .simple {
      grid-column: 2;
      grid-row: 1 / span 3;
      align-content: safe center;
      overflow-y: auto;
      min-height: 0;
    }
    main.tabbed {
      grid-template: minmax(0, 1fr) / minmax(0, 1fr) minmax(300px, 42%);
    }
    .tabbed aside {
      border-top: none;
      border-left: 1px solid var(--line);
    }
    .tabbed .image {
      flex: 1;
      height: auto;
    }
    .tabbar button {
      min-height: 46px;
    }
    .tabbar svg {
      width: 20px;
      height: 20px;
    }
  }
  .image {
    flex: 1;
    min-height: 0;
    position: relative;
  }
  @media (max-width: 820px) {
    /* Narrow screens (phone upright): the image as wide as possible, colour
       scale beside it (≈ 80 px), at most 70 % of the screen height. */
    main:not(.tabbed) .image {
      flex: none;
      height: min(70svh, calc((100vw - 24px - 80px) * var(--ar, 0.75)));
      min-height: 200px;
    }
    .view:not(.fs) {
      padding: 8px 12px;
      gap: 6px;
    }
    .view:not(.fs) .readouts {
      flex-wrap: nowrap;
      gap: 4px;
    }
    .view:not(.fs) .readouts :global(div) {
      min-width: 0;
      flex: 1;
      padding: 3px 2px;
    }
    .view:not(.fs) .readouts :global(span) {
      font-size: 9px;
    }
    .view:not(.fs) .readouts :global(b) {
      font-size: clamp(10px, 3.2vw, 13px);
      white-space: nowrap;
    }
  }
  .zoom {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    font-size: 13px;
  }
  .zoom span {
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  .zoom input {
    flex: 1;
    min-width: 60px;
    height: 32px;
  }
  .toolbar .turn {
    font-weight: 600;
    padding: 9px 14px;
  }
  .toolbar .voice.active {
    background: var(--red);
    border-color: var(--red);
    color: #fff;
    font-variant-numeric: tabular-nums;
    animation: none;
  }
  @media (max-width: 820px) {
    /* Phone: the toolbar fits in one row. */
    .toolbar .lbl {
      display: none;
    }
  }
  .nocam {
    position: absolute;
    inset: 0;
    z-index: 2;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    padding: 18px;
    border-radius: 6px;
    background: var(--bg);
    border: 1px solid var(--line);
    text-align: center;
  }
  .nocam b {
    font-size: 17px;
  }
  .nocam p {
    margin: 0;
    color: var(--muted);
    max-width: 30em;
  }
  .nocam .button,
  .nocam button {
    min-height: 44px;
    min-width: min(100%, 280px);
  }
  .nocam-details {
    max-width: 100%;
    color: var(--muted);
    font-size: 12px;
  }
  .livechart {
    flex: none;
    padding: 6px 8px 0;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 6px;
  }
  /* Full screen: image fills the screen, readouts float over it. */
  .view.fs {
    background: #000;
    padding: 0;
    gap: 0;
  }
  .view.fs .toolbar {
    position: absolute;
    top: 10px;
    left: 10px;
    right: 10px;
    z-index: 3;
    opacity: 0.25;
    transition: opacity 0.2s;
  }
  .view.fs .toolbar:hover {
    opacity: 1;
  }
  .view.fs .readouts {
    position: absolute;
    bottom: 14px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 3;
    flex-wrap: nowrap;
  }
  .view.fs .readouts div {
    background: rgb(0 0 0 / 0.55);
    border-color: transparent;
    backdrop-filter: blur(4px);
  }
  .view.fs .image {
    padding: 8px;
  }
  ul.regions {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  ul.regions li {
    display: grid;
    grid-template-columns: 12px 1fr auto auto auto;
    gap: 2px 6px;
    align-items: center;
    padding: 5px 4px;
    border-top: 1px solid var(--line);
  }
  ul.regions li.sel {
    background: rgb(255 255 255 / 0.03);
  }
  .swatch {
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }
  .name {
    padding: 3px 6px !important;
    font-weight: 600;
  }
  .val {
    font: 600 14px var(--mono);
    text-align: right;
  }
  .val small {
    display: block;
    font: 11px var(--mono);
    color: var(--muted);
  }
  ul.regions select {
    width: auto;
    padding: 3px 4px;
    font-size: 12px;
  }
  ul.regions li > .x {
    padding: 3px 7px;
    grid-column: 5;
  }
  .desc {
    grid-column: 2 / -1;
    color: var(--muted);
    font-size: 11px;
  }
</style>
