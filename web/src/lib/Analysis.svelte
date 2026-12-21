<script lang="ts">
  import { isClient } from './remote.svelte'
  import Export from './Export.svelte'
  import Nextcloud from './Nextcloud.svelte'
  import { cloud, cloudAvailable, cloudReady, cloudText, endpointName, evict, fetchSession, loadCloud, projectName, syncNow } from './nextcloud.svelte'
  import ProjectPicker from './ProjectPicker.svelte'
  import { gather } from './importfiles'
  import { inAndroidApp } from './save'
  import CopyError from './CopyError.svelte'
  import SensorPanel from './SensorPanel.svelte'
  import { camera } from './camera.svelte'
  import { loadCameraBlob, loadCameraIndex, loadCameraPic, overlayFor, type CameraPic } from './camrec.svelte'
  import { orientOf, quarter, type Orient } from './orient'
  import { IDENTITY, applyFix, autoAlign, corrected as withFix, dragged, makeFix, nudge, rewrite, stageZoom, type Fix, type Gesture } from './realign'
  import { sessionScale, smartScale } from './colorrange'
  import { onMount, untrack } from 'svelte'
  import Viewer, { type RegionView } from './Viewer.svelte'
  import TimeChart, { type ChartSeries, type ChartMarker } from './TimeChart.svelte'
  import type { Renderer } from './renderer'
  import { palettes } from './palettes'
  import { parseFrame, stats as frameStats, toC, fromC, type Frame, type Stats } from './protocol'
  import { api, importSession, moduleText, store, offline, type ProjectRef, type SessionMeta, type Marker, type Timeline, type TrackResult } from './api'
  import { server, poll } from './status.svelte'
  import { newRegion, measure, seriesCsv, describe, type Region } from './regions'
  import { snapshotPng } from './snapshot'
  import { saveBlob } from './save'
  import { fmtBytes, fmtDuration, fmtDate, fmtTime, kindLabel } from './format'
  import { MODELS, loadTranscript, saveTxSettings, transcribeSession, tx, type Transcript } from './transcribe.svelte'
  import { loadOcr, ocr, ocrSession, type OcrResult } from './ocr.svelte'
  import { buildReport } from './report'

  interface Props {
    sessionId: string | null
    onselect: (id: string | null) => void
  }
  let { sessionId, onselect }: Props = $props()

  // --- session list ------------------------------------------------------------
  let sessions = $state<SessionMeta[]>([])
  let filter = $state('')
  let listError = $state('')
  async function loadSessions() {
    try {
      sessions = await api.sessions()
      listError = ''
    } catch (e) {
      listError = (e as Error).message
    }
  }
  onMount(() => {
    loadSessions()
    poll()
    loadCloud()
    const t = setInterval(loadCloud, 3000)
    return () => clearInterval(t)
  })

  // --- Nextcloud -----------------------------------------------------------------
  let cloudDialog = $state<HTMLDialogElement>()
  let cloudOpen = $state(false)
  let exportDialog = $state<HTMLDialogElement>()
  let exportOpen = $state(false)
  /** Open the export with "Ausschnitt" chosen. */
  let exportPart = $state(false)
  function openExport(part: boolean) {
    exportPart = part
    exportOpen = true
    exportDialog?.showModal()
  }
  const synced = $derived(new Set(cloudReady() ? cloud.state!.synced : []))
  /** Measurements came or went through the Nextcloud: look again. */
  const syncedKey = $derived([...synced].join())
  $effect(() => {
    if (syncedKey) untrack(loadSessions)
  })
  function openCloud() {
    cloudOpen = true
    cloudDialog?.showModal()
  }

  // --- import (.tar from "Rohdaten", e.g. phone → PC) ---------------------------
  let importInput = $state<HTMLInputElement | null>(null)
  let importing = $state<{ name: string; progress: number } | null>(null)
  let importError = $state('')
  let folderInput = $state<HTMLInputElement | null>(null)
  /** One measurement or several: .tar files, all parts of one, or folders. */
  async function importFiles(list: FileList | null | undefined) {
    const files = [...(list ?? [])]
    if (!files.length) return
    importError = ''
    const failed: string[] = []
    let id: string | null = null
    try {
      for (const f of await gather(files)) {
        importing = { name: f.name, progress: 0 }
        try {
          id = await importSession(f.blob, (p) => importing && (importing.progress = p))
        } catch (e) {
          failed.push(`${f.name}: ${(e as Error).message}`)
        }
      }
      await loadSessions()
      if (id) onselect(id)
    } catch (e) {
      failed.push((e as Error).message)
    } finally {
      importing = null
      importError = failed.join('\n')
      if (importInput) importInput.value = ''
      if (folderInput) folderInput.value = ''
    }
  }
  const recordingId = $derived(server.status?.recording?.id ?? null)
  /** Project names, who and where: also found by the search. */
  const inProjects = (p: ProjectRef[] | undefined, q: string) => (p ?? []).some((x) => projectName(x).toLowerCase().includes(q))
  const shown = $derived(
    sessions.filter((s) => {
      const q = filter.trim().toLowerCase()
      const who = `${s.device?.name ?? ''} ${s.device?.operator ?? ''}`.toLowerCase()
      return !q || s.name.toLowerCase().includes(q) || s.notes.toLowerCase().includes(q) || s.id.includes(q) || inProjects(s.projects, q) || who.includes(q)
    }),
  )
  const projectsText = (p: ProjectRef[] | undefined) => (p ?? []).map(projectName).join(', ')
  /** Where a measurement is in the Nextcloud, for a tooltip. */
  const placesText = (id: string) => {
    const st = cloud.state
    const eps = st?.places[id] ?? []
    return st && eps.length ? `In der Nextcloud: ${eps.map((e) => endpointName(st, e)).join(', ')}` : 'Auch in der Nextcloud'
  }
  /** Measurements that are only in the cloud, in between the others. */
  const listed = $derived.by(() => {
    const here = new Set(sessions.map((s) => s.id))
    const q = filter.trim().toLowerCase()
    const away = cloudReady() ? cloud.state!.cloud.filter((c) => !here.has(c.id) && (!q || c.name.toLowerCase().includes(q) || c.id.includes(q) || inProjects(c.projects, q))) : []
    return [...shown.map((s) => ({ s, c: null })), ...away.map((c) => ({ s: null, c }))].sort((a, b) => (b.s ?? b.c)!.started_ms - (a.s ?? a.c)!.started_ms)
  })
  const totalBytes = $derived(sessions.reduce((a, s) => a + s.bytes, 0))

  // --- the open session --------------------------------------------------------
  let meta = $state<SessionMeta | null>(null)
  let markers = $state<Marker[]>([])
  let timeline = $state.raw<Timeline | null>(null)
  let loadError = $state('')
  let loading = $state(false)
  let cur = $state(0)
  let frame = $state.raw<Frame | null>(null)
  let stats = $state.raw<Stats | null>(null)
  let renderer = $state<Renderer | null>(null)

  let regions = $state<Region[]>([])
  let from = $state(0)
  let to = $state<number | null>(null)
  let corrected = $state(true)
  let result = $state.raw<TrackResult | null>(null)
  let resultKey = $state('')
  let tracking = $state(false)
  let trackError = $state('')
  let valueKind = $state<'mean' | 'max' | 'min'>('mean')
  let tool = $state<'spot' | 'rect' | null>(null)
  let selected = $state<string | null>(null)
  let loadedFor = ''
  let savedKey = ''

  const frames = $derived(timeline?.frames ?? 0)
  const last = $derived(Math.max(0, frames - 1))
  const toIdx = $derived(to == null ? last : Math.min(to, last))

  async function open(id: string) {
    loading = true
    loadError = ''
    result = null
    timeline = null
    frame = null
    stats = null
    playing = false
    camIndex = null
    phoneIndex = null
    closePhone()
    clearCamCache()
    tool = null
    selected = null
    loadedFor = ''
    try {
      const [d, a] = await Promise.all([api.session(id), api.analysis(id)])
      meta = d.session
      markers = d.markers
      resolveTracks(id, d.markers)
      regions = Array.isArray(a.regions) ? (a.regions as Region[]) : []
      from = typeof a.from === 'number' ? a.from : 0
      to = typeof a.to === 'number' ? a.to : null
      corrected = a.corrected !== false
      turnBy = typeof a.turnBy === 'number' ? quarter(a.turnBy) : 0
      timeline = await api.timeline(id)
      camIndex = await loadCameraIndex(id).catch(() => null)
      phoneIndex = await loadCameraIndex(id, 'phone').catch(() => null)
      camFix = null
      camMsg = ''
      camEdit = false
      soundError = ''
      if (camIndex) checkOrig(id)
      transcript = null
      ocrResult = null
      reportStatus = ''
      loadDocs(id)
      cur = Math.min(from, Math.max(0, timeline.frames - 1))
      loadedFor = id
      savedKey = JSON.stringify({ regions: $state.snapshot(regions), from, to, corrected, turnBy })
      if (regions.length && timeline.frames) runTrack()
    } catch (e) {
      loadError = (e as Error).message
      meta = null
    } finally {
      loading = false
    }
  }

  $effect(() => {
    const id = sessionId
    untrack(() => {
      if (id && id !== meta?.id) open(id)
      if (!id) meta = null
    })
  })

  // Save regions and range with the session (debounced).
  let saveTimer: ReturnType<typeof setTimeout> | undefined
  $effect(() => {
    const data = { regions: $state.snapshot(regions), from, to, corrected, turnBy }
    const id = meta?.id
    if (!id || id !== loadedFor) return
    // Only looked at: nothing to write (and to synchronise).
    const key = JSON.stringify(data)
    if (key === savedKey) return
    savedKey = key
    clearTimeout(saveTimer)
    saveTimer = setTimeout(() => api.putAnalysis(id, data).catch(() => {}), 700)
  })

  // --- frames ------------------------------------------------------------------
  const cache = new Map<string, Frame>()
  let wanted = ''
  let inflight = false
  async function fetchFrame(i: number) {
    if (!meta) return
    const key = `${meta.id}:${i}:${corrected ? 1 : 0}`
    wanted = key
    const hit = cache.get(key)
    if (hit) return show(hit)
    if (inflight) return // the loop below picks up `wanted` when done
    inflight = true
    try {
      while (true) {
        const k = wanted
        const [id, idx, c] = k.split(':')
        const buf = await api.frame(id, +idx, c === '0').catch(() => null)
        const f = buf ? parseFrame(buf) : null
        if (f) {
          cache.set(k, f)
          if (cache.size > 120) cache.delete(cache.keys().next().value!)
          // Thermal and camera picture appear together.
          if (k === wanted) await camFor(id, f.seq).catch(() => {})
          if (k === wanted) show(f)
        }
        if (k === wanted) break
      }
    } finally {
      inflight = false
    }
  }
  function show(f: Frame) {
    frame = f
    stats = frameStats(f)
  }
  $effect(() => {
    void corrected
    if (meta && frames) fetchFrame(Math.min(cur, last))
  })

  // --- playback ----------------------------------------------------------------
  let playing = $state(false)
  let speed = $state(1)
  $effect(() => {
    if (!playing || !timeline) return
    let raf = 0
    let tPrev = performance.now()
    let pos = untrack(() => cur)
    const tl = timeline
    // Frame rate of the recording, from the overview (index per time).
    const span = tl.time_ms[tl.time_ms.length - 1] - tl.time_ms[0]
    const fps = span > 0 ? (tl.frames - 1) / (span / 1000) : 25
    const step = (now: number) => {
      pos += ((now - tPrev) / 1000) * fps * speed
      tPrev = now
      if (pos >= toIdx) {
        cur = toIdx
        playing = false
        return
      }
      if (!inflight) cur = Math.floor(pos)
      raf = requestAnimationFrame(step)
    }
    raf = requestAnimationFrame(step)
    return () => cancelAnimationFrame(raf)
  })

  /** Frame index at time t, from the overview (close, not always exact). */
  function indexAt(t: number) {
    if (!timeline || !timeline.time_ms.length) return 0
    const ts = timeline.time_ms, ix = timeline.index
    let k = 0
    while (k < ts.length - 1 && ts[k + 1] <= t) k++
    const a = ts[k], b = k + 1 < ts.length ? ts[k + 1] : a
    const ia = ix[k], ib = k + 1 < ix.length ? ix[k + 1] : last
    const f = b > a ? Math.min(1, Math.max(0, (t - a) / (b - a))) : 0
    return Math.round(ia + (ib - ia) * f)
  }
  function seekTime(t: number) {
    if (!timeline || !timeline.time_ms.length) return
    cur = indexAt(t)
  }
  /** The recorded frame nearest to t (one correction step after the estimate). */
  async function frameAt(t: number): Promise<Frame | null> {
    if (!meta) return null
    const id = meta.id
    const get = async (i: number) => {
      const b = await api.frame(id, Math.max(0, Math.min(last, i)), !corrected).catch(() => null)
      return b ? parseFrame(b) : null
    }
    let i = indexAt(t)
    let f = await get(i)
    const dt = frames > 1 ? ((meta.ended_ms ?? meta.started_ms) - meta.started_ms) / frames : 0
    if (f && dt > 0 && Math.abs(f.timeMs - t) > dt) {
      i += Math.round((t - f.timeMs) / dt)
      f = (await get(i)) ?? f
    }
    return f
  }
  /** Approximate time of frame i, from the overview. */
  function timeOf(i: number) {
    if (frame && i === cur) return frame.timeMs
    if (!timeline || !timeline.index.length) return 0
    const ix = timeline.index, ts = timeline.time_ms
    let k = 0
    while (k < ix.length - 1 && ix[k + 1] <= i) k++
    const ib = k + 1 < ix.length ? ix[k + 1] : last
    const tb = k + 1 < ts.length ? ts[k + 1] : ts[ts.length - 1]
    return ib > ix[k] ? ts[k] + ((tb - ts[k]) * (i - ix[k])) / (ib - ix[k]) : ts[k]
  }

  // --- sound tracks (Diktiergerät) --------------------------------------------------
  // Played along with the frames at 1×: the track covering the current frame
  // runs from the matching point and is pulled back if it drifts.
  const tracks = $derived(markers.filter((m) => m.audio && m.duration_ms))
  /** Playable URLs of the sound tracks (the browser store hands out object URLs). */
  let trackUrls = new Map<string, string>()
  async function resolveTracks(id: string, ms: Marker[]) {
    const m = new Map<string, string>()
    for (const t of ms) if (t.audio) m.set(t.audio, await store.mediaUrl(id, t.audio).catch(() => ''))
    trackUrls = m
  }
  let soundOn = $state(true)
  let sound: HTMLAudioElement | null = null
  let soundSrc = ''
  $effect(() => {
    const t = timeOf(cur)
    const on = playing && speed === 1 && soundOn
    untrack(() => syncSound(t, on))
  })
  $effect(() => () => sound?.pause())
  function syncSound(t: number, on: boolean) {
    const tr = on && meta ? tracks.find((m) => t >= m.time_ms && t < m.time_ms + m.duration_ms!) : undefined
    if (!tr) {
      if (sound && !sound.paused) sound.pause()
      return
    }
    sound ??= new Audio()
    const src = trackUrls.get(tr.audio!)
    if (!src) return
    const at = (t - tr.time_ms) / 1000
    if (soundSrc !== src) {
      soundSrc = src
      sound.src = src
      sound.currentTime = at
      sound.play().catch(() => {})
    } else if (sound.paused) {
      sound.currentTime = at
      sound.play().catch(() => {})
    } else if (Math.abs(sound.currentTime - at) > 0.5) {
      sound.currentTime = at
    }
  }
  /** Plays a sound track with its frames. */
  function playTrack(m: Marker) {
    seekTime(m.time_ms)
    speed = 1
    soundOn = true
    playing = true
  }

  // --- camera pictures (one per thermal frame, see camrec.svelte.ts) --------------
  let camIndex = $state<Map<number, CameraPic> | null>(null)
  let camShow = $state(true)
  /** Pixels of the full-size pictures. */
  const camFull = $derived([...(camIndex?.values() ?? [])].reduce((m, p) => Math.max(m, p.width * p.height), 0))
  /** Fade from thermal (0) to camera (1); edges: camera outlines on the thermal image. */
  let camStrength = $state(0.5)
  let camEdges = $state(false)
  /** Pictures by "<session>:<seq>". */
  const camCache = new Map<string, ImageBitmap>()
  let camVersion = $state(0)
  function clearCamCache() {
    camCache.forEach((b) => b.close())
    camCache.clear()
  }
  async function camFor(id: string, seq: number): Promise<ImageBitmap | null> {
    const p = camShow ? camIndex?.get(seq) : undefined
    if (!p) return null
    const key = `${id}:${seq}`
    const hit = camCache.get(key)
    if (hit) return hit
    const img = await loadCameraPic(id, p)
    camCache.set(key, img)
    if (camCache.size > 40) {
      const old = camCache.keys().next().value!
      camCache.get(old)?.close()
      camCache.delete(old)
    }
    camVersion++
    return img
  }
  // Frame from the cache: load its picture afterwards if needed.
  $effect(() => {
    const f = frame, id = meta?.id
    if (f && id && camShow && camIndex?.has(f.seq) && !camCache.has(`${id}:${f.seq}`)) camFor(id, f.seq).catch(() => {})
  })
  // --- phone pictures besides a FLIR ONE's own (phone.mjpg), in full size -------------
  let phoneIndex = $state<Map<number, CameraPic> | null>(null)
  /** The phone picture shown large: its address and what was read in it. */
  let phoneView = $state<{ url: string; p: CameraPic; lines: string[] } | null>(null)
  let phoneBusy = $state(false)
  function closePhone() {
    if (phoneView) URL.revokeObjectURL(phoneView.url)
    phoneView = null
  }
  async function openPhone() {
    const p = frame && phoneIndex?.get(frame.seq)
    if (!p || !meta || phoneBusy) return
    phoneBusy = true
    try {
      const blob = await loadCameraBlob(meta.id, p, 'phone')
      closePhone()
      const lines = (ocrResult?.lines ?? []).filter((l) => l.source === 'phone' && l.seq === (p.seq)).map((l) => l.text)
      phoneView = { url: URL.createObjectURL(blob), p, lines }
    } catch (e) {
      loadError = `Handyfoto: ${(e as Error).message}`
    } finally {
      phoneBusy = false
    }
  }

  // --- documentation: transcript, text in pictures, package ------------------------
  let transcript = $state.raw<Transcript | null>(null)
  let ocrResult = $state.raw<OcrResult | null>(null)
  let reportBusy = $state(false)
  let reportStatus = $state('')
  let reportError = $state('')
  const audioTracks = $derived(markers.filter((m) => m.audio))
  const untranscribed = $derived(audioTracks.filter((m) => !transcript?.tracks.some((t) => t.audio === m.audio)))
  async function loadDocs(id: string) {
    const [t, o] = await Promise.all([loadTranscript(id), loadOcr(id)])
    if (meta?.id !== id) return
    transcript = t
    ocrResult = o
  }
  async function runTranscribe() {
    if (!meta) return
    const id = meta.id
    const t = await transcribeSession(id, markers)
    if (t && meta?.id === id) transcript = t
    // Sound tracks may be gone now.
    if (tx.deleteAudio && meta?.id === id) markers = (await api.session(id)).markers
  }
  // Sound tracks can go at any time, with or without a transcript.
  let soundBusy = $state(false)
  let soundError = $state('')
  async function deleteSound(list: Marker[]) {
    if (!meta || soundBusy || tx.busy || !list.length) return
    const id = meta.id
    const open = list.filter((m) => untranscribed.includes(m)).length
    const what = list.length === 1 ? 'Tonspur' : `${list.length} Tonspuren`
    const warn = open ? (list.length === 1 ? ' Sie ist noch nicht transkribiert.' : ` ${open} davon sind noch nicht transkribiert.`) : ' Das Transkript bleibt.'
    if (!confirm(`${what} endgültig löschen?${warn}`)) return
    soundBusy = true
    soundError = ''
    playing = false
    sound?.pause()
    soundSrc = ''
    try {
      for (const m of list) await store.deleteAudio(id, m.audio!)
    } catch (e) {
      soundError = `Tonspur löschen: ${(e as Error).message}`
    }
    try {
      const d = await api.session(id)
      if (meta?.id === id) {
        markers = d.markers
        resolveTracks(id, d.markers)
      }
      loadSessions()
    } catch (e) {
      soundError ||= (e as Error).message
    } finally {
      soundBusy = false
    }
  }
  const hasTranscript = (m: Marker) => !!transcript?.tracks.some((t) => t.start_ms === m.time_ms)
  async function runOcr() {
    if (!meta || (!camIndex && !phoneIndex)) return
    const id = meta.id
    const r = await ocrSession(id, camIndex, phoneIndex)
    if (r && meta?.id === id) ocrResult = r
  }
  async function downloadReport() {
    if (!meta || reportBusy) return
    reportBusy = true
    reportError = ''
    try {
      const blob = await buildReport({
        meta,
        markers,
        transcript,
        ocr: ocrResult,
        camIndex,
        timeline,
        analysis: await api.analysis(meta.id).catch(() => ({})),
        palette,
        frameAt,
        orientAt,
        onProgress: (t) => (reportStatus = t),
      })
      await saveBlob(`Dokumentation-${meta.id}.zip`, blob)
      reportStatus = `Fertig (${fmtBytes(blob.size)}).`
    } catch (e) {
      reportError = `Dokumentation: ${(e as Error).message}`
      reportStatus = ''
    } finally {
      reportBusy = false
    }
  }

  // --- overlay afterwards (realign.ts) --------------------------------------------
  /** New overlay, not saved yet. */
  let camFix = $state.raw<Fix | null>(null)
  let camEdit = $state(false)
  let camBusy = $state(false)
  let camMsg = $state('')
  let camHasOrig = $state(false)
  const camDirty = $derived(!!camFix)
  /** While aligning: zoomed out so far that the whole camera picture shows. */
  let camStage = $state(1.5)
  async function checkOrig(id: string) {
    camHasOrig = (await store.mediaText(id, 'camera.orig.jsonl').catch(() => null)) !== null
  }
  /** Every step starts from the overlay as shown now. */
  function camSet(to: { M: number[]; m: number[] }) {
    if (!camPic) return
    camFix = makeFix(camPic.stored, to)
    camMsg = ''
  }
  function camNudge(step: { x?: number; y?: number; k?: number; rot?: number }) {
    if (!camPic) return
    const n = withFix(camPic.p, nudge(IDENTITY, camPic.p, step))
    camSet({ M: n.a, m: n.b })
  }
  function camGesture(g: Gesture) {
    if (camPic && !camBusy) camSet(dragged(camPic.p, upright, g))
  }
  function toggleCamEdit() {
    camEdit = !camEdit
    if (!camEdit) return
    playing = false
    tool = null
    if (camStrength < 0.2 || camStrength > 0.8) camStrength = 0.5
    const p = camPic?.p ?? (frame && camIndex?.get(frame.seq))
    if (p) camStage = stageZoom(p, upright)
  }
  async function camAuto() {
    if (!camPic || !frame || camBusy) return
    camBusy = true
    camMsg = 'Suche …'
    try {
      const { stored } = camPic
      const r = await autoAlign(camPic.img, frame, camPic.p, upright)
      if (r.good) {
        camFix = makeFix(stored, r.s)
        camMsg = `Gefunden (${Math.round(r.score * 100)} %). Speichern nicht vergessen.`
      } else {
        camMsg = `Keine sichere Übereinstimmung (${Math.round(r.score * 100)} %): ein Bild mit klaren Umrissen wählen oder von Hand justieren.`
      }
    } catch (e) {
      camMsg = `Fehler: ${(e as Error).message}`
    } finally {
      camBusy = false
    }
  }
  async function camSave(scope: 'all' | 'from') {
    if (!meta || !camIndex || !frame || !camFix) return
    const id = meta.id
    camBusy = true
    try {
      // The transform as recorded stays in camera.orig.jsonl (only written the first time).
      const orig = await store.mediaText(id, 'camera.jsonl')
      if (orig !== null) await store.putFile(id, 'camera.orig.jsonl', orig)
      await store.putFile(id, 'camera.jsonl', rewrite(camIndex, camFix, scope === 'from' ? frame.seq : -Infinity))
      camIndex = await loadCameraIndex(id)
      camFix = null
      camHasOrig = true
      camMsg = scope === 'all' ? 'Gespeichert für alle Bilder.' : `Gespeichert ab Bild ${cur + 1}.`
    } catch (e) {
      camMsg = `Nicht gespeichert: ${(e as Error).message}`
    } finally {
      camBusy = false
    }
  }
  async function camRestore() {
    if (!meta) return
    const id = meta.id
    const orig = await store.mediaText(id, 'camera.orig.jsonl')
    if (orig === null) return
    await store.putFile(id, 'camera.jsonl', orig)
    camIndex = await loadCameraIndex(id)
    camFix = null
    camMsg = 'Ausrichtung wie aufgenommen wiederhergestellt.'
  }

  /** The picture of exactly this frame, or nothing. */
  const camPic = $derived.by(() => {
    void camVersion
    if (!frame || !meta || !camShow || !camIndex) return null
    const p = camIndex.get(frame.seq)
    const img = p && camCache.get(`${meta.id}:${frame.seq}`)
    return p && img ? { p: applyFix(p, camFix), img, stored: p } : null
  })

  // --- display -----------------------------------------------------------------
  const view = JSON.parse(localStorage.getItem('isotherm.view') ?? '{}')
  let palette = $state<string>(view.palette ?? 'iron')
  let smooth = $state<boolean>(view.smooth ?? true)
  // Which way round the image was shown while measuring: stored with the
  // recording (it may change when the phone is turned). Older recordings: from
  // how the camera picture lies, else the setting of this device.
  const recorded = $derived.by((): (Orient & { from_seq: number })[] => {
    if (meta?.orientation?.length) return meta.orientation
    const out: (Orient & { from_seq: number })[] = []
    for (const p of camIndex?.values() ?? []) {
      const o = orientOf({ M: p.a, m: p.b }), l = out[out.length - 1]
      if (!l || l.turn !== o.turn || l.flip !== o.flip) out.push({ from_seq: p.seq, ...o })
    }
    return out.length ? out : [{ from_seq: 0, flip: view.flip ?? false, turn: camera.mount }]
  })
  /** Quarter turns added by hand, saved with the analysis. */
  let turnBy = $state(0)
  function orientAt(seq: number): Orient {
    let o = recorded[0]
    for (const r of recorded) if (r.from_seq <= seq) o = r
    return { flip: o.flip, turn: quarter(o.turn + turnBy) }
  }
  const upright = $derived(orientAt(frame?.seq ?? 0))
  const flip = $derived(upright.flip)
  const turn = $derived(upright.turn)
  const camOverlay = $derived(
    camPic
      ? { ...overlayFor(camPic.img, camPic.p, upright, camStrength), mode: camEdges ? ('edges' as const) : ('blend' as const) }
      : null,
  )
  let showSpots = $state<boolean>(view.showSpots ?? true)
  /**
   * session: one scale for the whole measurement (same colour, same
   * temperature), outliers squeezed; even: the same without squeezing; frame:
   * a scale per frame.
   */
  let rangeMode = $state<'frame' | 'session' | 'even'>('session')
  const colors = $derived(
    (rangeMode !== 'frame' ? sessionScale(timeline, rangeMode === 'even') : null) ??
      (stats
        ? smartScale({ ...stats, min: stats.min.raw, max: stats.max.raw })
        : smartScale({ min: fromC(15), max: fromC(35), p1: fromC(16), p25: fromC(20), p75: fromC(25), p99: fromC(34) })),
  )

  // --- regions -------------------------------------------------------------------
  const regionsKey = $derived(JSON.stringify({ r: regions.map(({ kind, x, y, r, w, h, follow }) => ({ kind, x, y, r, w, h, follow })), from, to, corrected }))
  const stale = $derived(!!result && resultKey !== regionsKey)

  function addRegion(s: { kind: 'spot' | 'rect'; x: number; y: number; w: number; h: number }) {
    const g = newRegion(s.kind, regions, s.kind === 'spot' ? { x: s.x, y: s.y, r: 1 } : s)
    // Regions are placed in the start frame of the analysis.
    if (cur !== from) from = cur
    regions = [...regions, g]
    selected = g.id
    tool = null
  }
  function removeRegion(id: string) {
    regions = regions.filter((g) => g.id !== id)
    if (selected === id) selected = null
  }

  /** Position of each region in the current frame (following regions move). */
  function placed(g: Region, i: number): Region {
    if (!result || stale || !g.follow) return g
    const k = nearestSample(cur)
    const x = result.series[i]?.x[k], y = result.series[i]?.y[k]
    if (k < 0 || x == null || y == null) return g
    return g.kind === 'spot' ? { ...g, x: Math.round(x), y: Math.round(y) } : { ...g, x: Math.round(x - g.w / 2), y: Math.round(y - g.h / 2) }
  }
  function nearestSample(i: number) {
    if (!result) return -1
    const ix = result.index
    let a = 0, b = ix.length - 1
    if (b < 0 || i < ix[0] || i > ix[b]) return -1
    while (b - a > 1) {
      const m = (a + b) >> 1
      if (ix[m] <= i) a = m
      else b = m
    }
    return ix[b] <= i ? b : a
  }

  const placedRegions = $derived(regions.map((g, i) => placed(g, i)))
  const regionViews = $derived<RegionView[]>(
    placedRegions.map((g) => {
      const m = frame ? measure(frame, g) : null
      return { ...g, value: m ? `${(g.kind === 'spot' ? m.mean : m.max).toFixed(1)}°` : '' }
    }),
  )

  async function runTrack() {
    if (!meta || !regions.length) return
    tracking = true
    trackError = ''
    const key = regionsKey
    try {
      result = await api.track(meta.id, {
        rois: regions.map(({ kind, x, y, r, w, h, follow }) => ({ kind, x, y, r, w, h, follow })),
        from,
        to: toIdx,
        max_samples: 3000,
        corrected,
      })
      resultKey = key
    } catch (e) {
      trackError = (e as Error).message
    } finally {
      tracking = false
    }
  }

  interface RegionStats {
    min: number
    max: number
    mean: number
    first: number
    last: number
    /** Linear trend of the mean, K per minute. */
    slope: number
  }
  const regionStats = $derived.by<(RegionStats | null)[]>(() => {
    if (!result) return []
    const t = result.time_ms
    return result.series.map((s) => {
      let min = Infinity, max = -Infinity, sum = 0, n = 0, first: number | null = null, lastV = 0
      let st = 0, sv = 0, stt = 0, stv = 0
      for (let i = 0; i < t.length; i++) {
        const v = s.mean[i]
        if (v == null) continue
        if (first == null) first = v
        lastV = v
        min = Math.min(min, s.min[i] ?? v)
        max = Math.max(max, s.max[i] ?? v)
        sum += v
        n++
        const x = (t[i] - t[0]) / 60000
        st += x
        sv += v
        stt += x * x
        stv += x * v
      }
      if (!n || first == null) return null
      const den = n * stt - st * st
      return { min, max, mean: sum / n, first, last: lastV, slope: den > 0 ? (n * stv - st * sv) / den : 0 }
    })
  })

  const resultSeries = $derived<ChartSeries[]>(
    result
      ? regions.slice(0, result.series.length).map((g, i) => ({
          label: g.label,
          color: g.color,
          values: result!.series[i][valueKind],
          lo: g.kind === 'rect' && valueKind === 'mean' ? result!.series[i].min : undefined,
          hi: g.kind === 'rect' && valueKind === 'mean' ? result!.series[i].max : undefined,
        }))
      : [],
  )
  const chartMarkers = $derived<ChartMarker[]>(markers.map((m) => ({ t: m.time_ms, label: `${kindLabel[m.kind] ?? m.kind}: ${m.label}` })))
  const overviewSeries = $derived<ChartSeries[]>(
    timeline
      ? [
          { label: 'Max', color: '#e76624', values: timeline.max },
          { label: 'Mittel', color: '#9c9c9c', values: timeline.mean },
          { label: 'Min', color: '#338ced', values: timeline.min },
        ]
      : [],
  )

  function downloadCsv() {
    if (!result || !meta) return
    const csv = seriesCsv(result.time_ms, result.index, regions, result.series)
    saveBlob(`isotherm-${meta.id}-verlauf.csv`, new Blob([csv], { type: 'text/csv' }))
  }

  // --- session management --------------------------------------------------------
  let nameDraft = $state('')
  let notesDraft = $state('')
  $effect(() => {
    nameDraft = meta?.name ?? ''
    notesDraft = meta?.notes ?? ''
  })
  async function saveMeta() {
    if (!meta) return
    if (nameDraft === meta.name && notesDraft === meta.notes) return
    try {
      meta = { ...meta, ...(await api.updateSession(meta.id, { name: nameDraft, notes: notesDraft })) }
      loadSessions()
    } catch (e) {
      loadError = (e as Error).message
    }
  }
  let editProjects = $state(false)
  async function saveProjects(projects: ProjectRef[]) {
    if (!meta) return
    try {
      meta = { ...meta, ...(await api.updateSession(meta.id, { projects })) }
      loadSessions()
      // Goes to the endpoints of its projects now.
      if (cloudAvailable() && cloudReady()) syncNow()
    } catch (e) {
      loadError = (e as Error).message
    }
  }
  async function remove() {
    if (!meta) return
    const size = `Messung „${meta.name}“ (${fmtBytes(meta.bytes)})`
    const inCloud = synced.has(meta.id)
    const text = inCloud
      ? `${size} von diesem Gerät löschen?\n\nSie bleibt in der Nextcloud und lässt sich von dort wieder laden.`
      : `${size} endgültig löschen?${cloudReady() ? '\n\nSie ist noch NICHT vollständig in der Nextcloud gesichert.' : ''}`
    if (!confirm(text)) return
    try {
      if (!inCloud) await api.deleteSession(meta.id)
      else if (!(await evict(meta.id))) throw new Error(cloud.error)
      meta = null
      onselect(null)
      loadSessions()
      poll()
    } catch (e) {
      loadError = (e as Error).message
    }
  }
  function snapshot() {
    if (!renderer || !frame || !stats || !meta || (camShow && camEdit)) return
    snapshotPng(renderer, frame, stats, {
      flip,
      rotate: false,
      turn,
      regions: regionViews,
      name: `isotherm-${meta.id}-bild-${cur}.png`,
    })
  }

  // --- full screen ---------------------------------------------------------------
  let viewEl = $state<HTMLElement>()
  let fullscreen = $state(false)
  function toggleFullscreen() {
    if (document.fullscreenElement) document.exitFullscreen()
    else viewEl?.requestFullscreen?.().catch(() => {})
  }
  onMount(() => {
    const h = () => (fullscreen = !!viewEl && document.fullscreenElement === viewEl)
    document.addEventListener('fullscreenchange', h)
    return () => document.removeEventListener('fullscreenchange', h)
  })

  function onKey(e: KeyboardEvent) {
    if (phoneView) {
      if (e.key === 'Escape') closePhone()
      return
    }
    const tag = (e.target as HTMLElement).tagName
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || !meta) return
    if (e.ctrlKey || e.metaKey || e.altKey) return
    const n = e.shiftKey ? 25 : 1
    if (e.key === ' ') {
      e.preventDefault()
      playing = !playing
    } else if (e.key === 'ArrowRight') cur = Math.min(last, cur + n)
    else if (e.key === 'ArrowLeft') cur = Math.max(0, cur - n)
    else if (e.key === 'Home') cur = 0
    else if (e.key === 'End') cur = last
    else if (e.key === 'f' || e.key === 'F') toggleFullscreen()
    else if (e.key === 'p' || e.key === 'P') snapshot()
    else if (e.key === 'Escape') tool = null
    else if ((e.key === 'Delete' || e.key === 'Backspace') && selected) removeRegion(selected)
  }

  const isRecording = $derived(!!meta && meta.id === recordingId)
  const duration = $derived(meta ? (meta.ended_ms ?? Date.now()) - meta.started_ms : 0)
</script>

<svelte:window onkeydown={onKey} />

<dialog bind:this={cloudDialog} class="sheet" onclose={() => (cloudOpen = false)} onclick={(e) => e.target === cloudDialog && cloudDialog?.close()}>
  <div>
    <header class="plain"><b>Nextcloud</b><button onclick={() => cloudDialog?.close()} aria-label="Schließen">✕</button></header>
    {#if cloudOpen}<Nextcloud />{/if}
  </div>
</dialog>
<dialog bind:this={exportDialog} class="sheet" onclose={() => (exportOpen = false)} onclick={(e) => e.target === exportDialog && exportDialog?.close()}>
  <div>
    <header class="plain"><b>Rohdaten laden</b><button onclick={() => exportDialog?.close()} aria-label="Schließen">✕</button></header>
    {#if exportOpen && meta}<Export {meta} range={timeline && (from > 0 || to != null) ? { from_ms: timeOf(from), to_ms: timeOf(toIdx) } : null} part={exportPart} />{/if}
  </div>
</dialog>

<div class="analysis" class:has-open={!!sessionId}>
  <!-- Session list ------------------------------------------------------------>
  <nav class="list">
    <div class="list-head">
      <input type="search" bind:value={filter} placeholder="Messungen durchsuchen …" />
      <button class="ghost" onclick={loadSessions} title="Aktualisieren">↻</button>
    </div>
    <div class="import">
      {#if cloudAvailable() && cloud.state}
        {@const t = cloudText(cloud.state)}
        <button class="cloud {t.kind}" onclick={openCloud} title="Abgleich mit der Nextcloud">☁ {t.kind === 'ok' ? '✓ ' : ''}{t.text}</button>
      {/if}
      <button onclick={() => importInput?.click()} disabled={!!importing} title="Eine Messung von einem anderen Gerät übernehmen: .tar-Datei, oder alle Teile davon zusammen auswählen">
        ⤒ Messung importieren
      </button>
      {#if !inAndroidApp()}
        <button class="link-btn" onclick={() => folderInput?.click()} disabled={!!importing} title="Ordner einer oder mehrerer Messungen, z. B. aus der Nextcloud">Ordner importieren …</button>
        <input bind:this={folderInput} type="file" webkitdirectory hidden onchange={(e) => importFiles(e.currentTarget.files)} />
      {/if}
      <input bind:this={importInput} type="file" multiple hidden onchange={(e) => importFiles(e.currentTarget.files)} />
      {#if importing}
        <div class="import-progress">
          <span>{importing.progress < 1 ? `Lade ${importing.name} … ${Math.round(importing.progress * 100)} %` : 'Entpacke …'}</span>
          <progress max="1" value={importing.progress}></progress>
        </div>
      {/if}
      {#if importError}<CopyError text={importError} context="Import" />{/if}
    </div>
    <ul>
      {#each listed as { s, c } (s?.id ?? c!.id)}
        {#if s}
          <li class:active={s.id === sessionId}>
            <button onclick={() => onselect(s.id)}>
              <b>{s.name}{#if s.id === recordingId}<span class="live-dot" title="Wird gerade aufgenommen"></span>{/if}</b>
              <span>{fmtDate(s.started_ms)} · {s.ended_ms ? fmtDuration(s.ended_ms - s.started_ms) : s.id === recordingId ? 'läuft' : 'abgebrochen'}</span>
              <span>{s.frames.toLocaleString('de-DE')} Bilder · {fmtBytes(s.bytes)}{s.markers ? ` · ${s.markers} Markierungen` : ''}{#if synced.has(s.id)}<i class="in-cloud" title={placesText(s.id)}>{' · ☁ ✓'}</i>{/if}</span>
              {#if s.projects?.length}<span class="proj">▣ {projectsText(s.projects)}</span>{/if}
            </button>
          </li>
        {:else if c}
          {@const now = cloud.state?.current?.id === c.id ? cloud.state.current : null}
          <li class="away">
            <button onclick={() => fetchSession(c.id)} disabled={c.wanted} title="Aus der Nextcloud auf dieses Gerät laden">
              <b>☁ {c.name}</b>
              <span>{fmtDate(c.started_ms)}{c.ended_ms ? ` · ${fmtDuration(c.ended_ms - c.started_ms)}` : ''} · {fmtBytes(c.bytes)}</span>
              {#if c.projects?.length}<span class="proj">▣ {projectsText(c.projects)}</span>{/if}
              <span class="get"
                >{now ? `Wird geladen … ${Math.floor((now.done / (now.total || 1)) * 100)} %` : !c.wanted ? '⤓ Auf dieses Gerät laden' : cloud.state?.waiting_wifi ? 'Wartet auf WLAN' : cloud.state?.no_space ? 'Zu wenig Platz auf dem Gerät' : 'Wird gleich geladen'}</span
              >
            </button>
          </li>
        {/if}
      {:else}
        <li class="empty">{sessions.length ? 'Keine Treffer.' : 'Noch keine Messungen. Im Live-Tab „Messung starten“ oder oben eine Messung importieren.'}</li>
      {/each}
    </ul>
    <footer>
      {sessions.length} Messungen · {fmtBytes(totalBytes)}
      {#if server.status?.disk}<br />{fmtBytes(server.status.disk.free)} frei von {fmtBytes(server.status.disk.total)}{/if}
      {#if listError}<CopyError text={listError} context="Messungen" />{/if}
    </footer>
  </nav>

  <!-- Detail -------------------------------------------------------------->
  <div class="detail">
    {#if !sessionId}
      <div class="placeholder">Links eine Messung auswählen.</div>
    {:else if loading && !meta}
      <div class="placeholder">Lade Messung … (beim ersten Öffnen werden alle Bilder einmal gelesen)</div>
    {:else if loadError && !meta}
      <div class="placeholder error">{loadError}</div>
    {:else if meta}
      <div class="head">
        <button class="ghost back" onclick={() => onselect(null)}>← Messungen</button>
        <input class="title" bind:value={nameDraft} onblur={saveMeta} onkeydown={(e) => e.key === 'Enter' && (e.currentTarget as HTMLInputElement).blur()} />
        <div class="actions">
          <button onclick={() => openExport(false)} title="Alle Rohdaten als .tar, auf Wunsch in mehreren Teilen, oder nur einen Ausschnitt">⤓ Rohdaten</button>
          {#if !isClient()}<button class="danger" onclick={remove} disabled={isRecording} title={isRecording ? 'Läuft noch' : 'Messung löschen'}>{synced.has(meta.id) ? 'Vom Gerät löschen' : 'Löschen'}</button>{/if}
        </div>
      </div>
      <div class="facts">
        <span>{fmtDate(meta.started_ms)}</span>
        <span>{fmtDuration(duration)}</span>
        <span>{frames.toLocaleString('de-DE')} Bilder{meta.record_every > 1 ? ` (jedes ${meta.record_every}.)` : ''}</span>
        <span>{fmtBytes(meta.bytes)}</span>
        {#if meta.flatfields?.length}<span>Halo-Korrektur aufgezeichnet</span>{/if}
        {#if meta.device}
          <span title={`Aufgenommen mit ${meta.device.name}${meta.device.model ? ` (${meta.device.model})` : ''}, ${meta.device.os}, Isotherm ${meta.device.app}\nGeräte-ID ${meta.device.id}`}
            >📱 {meta.device.name}{meta.device.operator ? ` · ${meta.device.operator}` : ''}</span
          >
        {/if}
        {#if meta.camera?.model}
          {@const m = meta.camera.model}
          {@const u = meta.camera.usb}
          <span
            title={`${m.name}\nErkannt an: ${m.identified_by}${u ? `\nUSB ${u.vendor_id}:${u.product_id}${u.release ? ` Rev. ${u.release}` : ''}${u.manufacturer ? `, ${u.manufacturer}` : ''}${u.product ? `, ${u.product}` : ''}${u.serial ? `, Seriennr. ${u.serial}` : ''}` : ''}\nGenauigkeit laut Hersteller: ${m.datasheet.accuracy ?? '–'}\nTemperaturen: ${m.temperature_method}${meta.camera.module ? `\n${moduleText(meta.camera.module)}` : ''}`}
            >📷 {m.name}{u?.serial ? ` · ${u.serial}` : ''}</span
          >
        {:else if meta.camera?.card}
          <span title={meta.camera.radiometry ?? ''}>📷 {meta.camera.card}</span>
        {/if}
        {#if meta.excerpt}
          <span title={`Ausschnitt aus ${meta.excerpt.of}${meta.excerpt.every > 1 ? `, jedes ${meta.excerpt.every}. Bild` : ''}${meta.excerpt.pictures ? '' : ', ohne Kamerabilder'}${meta.excerpt.sound ? '' : ', ohne Ton'}${meta.excerpt.sensors ? '' : ', ohne Sensordaten'}`}
            >✂ Ausschnitt aus {meta.excerpt.of}</span
          >
        {/if}
        {#if isRecording}<span class="warn">wird noch aufgenommen</span>{/if}
      </div>
      <div class="facts projects-row">
        {#if meta.projects?.length}
          {#each meta.projects as p (p.id)}<span class="chip">▣ {projectName(p)}</span>{/each}
        {:else if cloudAvailable() || isClient()}
          <span>Kein Projekt</span>
        {/if}
        {#if !offline()}<button class="link-btn" onclick={() => (editProjects = !editProjects)}>{editProjects ? 'fertig' : meta.projects?.length ? 'Projekte ändern' : 'Projekt zuordnen'}</button>{/if}
      </div>
      {#if editProjects}
        <div class="project-edit">
          <ProjectPicker value={meta.projects ?? []} onchange={saveProjects} />
        </div>
      {/if}

      {#if frames === 0}
        <div class="placeholder">Diese Messung enthält keine Bilder.</div>
      {:else}
        <section class="player" class:fs={fullscreen} bind:this={viewEl}>
          <div class="toolbar">
            <div class="seg">
              <button class:active={tool === 'spot'} onclick={() => (tool = tool === 'spot' ? null : 'spot')} title="Messpunkt setzen">⊙ Punkt</button>
              <button class:active={tool === 'rect'} onclick={() => (tool = tool === 'rect' ? null : 'rect')} title="Messfeld aufziehen">▭ Feld</button>
            </div>
            <button onclick={() => (turnBy = quarter(turnBy + 1))} title="Bild um 90° drehen (wird mit der Auswertung gespeichert)">↻ 90°</button>
            {#if tool}<span class="hint">{tool === 'spot' ? 'Ins Bild klicken' : 'Rechteck aufziehen'} · Esc</span>{/if}
            <span class="grow"></span>
            <select bind:value={palette} title="Farbpalette">
              {#each palettes as p (p.id)}<option value={p.id}>{p.label}</option>{/each}
            </select>
            <select bind:value={rangeMode} title="Farbbereich">
              <option value="session">Farben fest (ganze Messung)</option>
              <option value="even">Farben fest, gleichmäßig (nicht gestaucht)</option>
              <option value="frame">Farben je Bild (mehr Kontrast)</option>
            </select>
            <button onclick={snapshot} disabled={camShow && camEdit} title="Bild als PNG (Taste P)">Foto</button>
            <button onclick={toggleFullscreen} title="Vollbild (F)">{fullscreen ? '✕' : '⤢'}</button>
          </div>
          <div class="image">
            <Viewer
              {frame}
              {stats}
              {colors}
              {palette}
              {smooth}
              {flip}
              rotate={false}
              {turn}
              {showSpots}
              bind:renderer
              camera={camOverlay}
              stage={camShow && camEdit ? camStage : 1}
              ongesture={camShow && camEdit ? camGesture : null}
              regions={regionViews}
              {selected}
              {tool}
              oncreate={addRegion}
              onselect={(id) => (selected = id)}
            />
          </div>
          {#if camIndex}
            <div class="camfade">
              <label class="check cam" title="Kamerabild, das zu genau diesem Wärmebild aufgenommen wurde">
                <input type="checkbox" bind:checked={camShow} /> 📷 Kamerabild
              </label>
              {#if camShow}
                <button onclick={() => (camStrength = 0)} title="Nur Wärmebild">Wärme</button>
                <input type="range" min="0" max="1" step="0.01" bind:value={camStrength} title="Überblenden: Wärmebild ↔ Kamerabild" />
                <button onclick={() => (camStrength = 1)} title="Nur Kamerabild: was dort zu sehen war">Kamera</button>
                <label class="check" title="Statt Überblenden: Umrisse aus dem Kamerabild auf dem Wärmebild"
                  ><input type="checkbox" bind:checked={camEdges} /> Kanten</label
                >
                <button class:active={camEdit} onclick={toggleCamEdit} title="Kamerabild nachträglich ausrichten (von Hand oder automatisch) und speichern"
                  >Ausrichten</button
                >
                {#if frame}
                  {@const p = camIndex.get(frame.seq)}
                  <span class="hint cam-info">
                    {#if !p}kein Kamerabild zu diesem Bild{:else}{p.width}×{p.height}{p.width * p.height < camFull ? ' (verkleinert)' : ''}{#if p.dt_ms}
                        · {Math.abs(p.dt_ms)} ms {p.dt_ms > 0 ? 'später' : 'früher'} aufgenommen{/if}{/if}
                  </span>
                {/if}
              {/if}
            </div>
            {#if phoneIndex && frame}
              {@const pp = phoneIndex.get(frame.seq)}
              <div class="camfade">
                <button onclick={openPhone} disabled={!pp || phoneBusy} title="Foto der Handykamera zu diesem Moment, in voller Auflösung (zusätzlich zum Bild der FLIR ONE)"
                  >📱 Handyfoto (HD)</button
                >
                <span class="hint cam-info">
                  {#if !pp}kein Handyfoto zu diesem Bild{:else}{pp.width}×{pp.height}{#if pp.dt_ms} · {Math.abs(pp.dt_ms)} ms {pp.dt_ms > 0 ? 'später' : 'früher'}{/if}{/if}
                </span>
              </div>
            {/if}
            {#if camShow && camEdit}
              <div class="camedit" aria-label="Kamerabild ausrichten">
                <span class="hint"><b>Kamerabild im Bild verschieben:</b> ziehen · Größe: Mausrad oder zwei Finger · Drehen: Umschalt + ziehen oder zwei Finger. Der weiße Rahmen ist das Wärmebild.</span>
                <div class="nudge">
                  <button onclick={() => camNudge({ x: -0.01 })} disabled={!camPic} title="Kamerabild nach links">←</button>
                  <button onclick={() => camNudge({ y: -0.01 })} disabled={!camPic} title="Kamerabild nach oben">↑</button>
                  <button onclick={() => camNudge({ y: 0.01 })} disabled={!camPic} title="Kamerabild nach unten">↓</button>
                  <button onclick={() => camNudge({ x: 0.01 })} disabled={!camPic} title="Kamerabild nach rechts">→</button>
                  <button onclick={() => camNudge({ k: 1.02 })} disabled={!camPic} title="Kamerabild größer">+</button>
                  <button onclick={() => camNudge({ k: 1 / 1.02 })} disabled={!camPic} title="Kamerabild kleiner">−</button>
                  <button onclick={() => camNudge({ rot: -0.5 })} disabled={!camPic} title="Kamerabild gegen den Uhrzeigersinn drehen">↺</button>
                  <button onclick={() => camNudge({ rot: 0.5 })} disabled={!camPic} title="Kamerabild im Uhrzeigersinn drehen">↻</button>
                  <button onclick={camAuto} disabled={!camPic || camBusy} title="Automatisch ausrichten an diesem Bild (Umrisse vergleichen)"
                    >{camBusy ? '…' : 'Automatisch'}</button
                  >
                </div>
                <div class="nudge">
                  <button class="primary" onclick={() => camSave('all')} disabled={!camDirty || camBusy}>Für alle Bilder speichern</button>
                  <button onclick={() => camSave('from')} disabled={!camDirty || camBusy} title="Nur dieses und die folgenden Bilder (z. B. nachdem die Kamera verrutscht ist)"
                    >Ab diesem Bild</button
                  >
                  <button class="ghost" onclick={() => (camFix = null)} disabled={!camDirty}>Verwerfen</button>
                  {#if camHasOrig}
                    <button class="ghost" onclick={camRestore} disabled={camBusy} title="Ausrichtung wie bei der Messung aufgenommen (camera.orig.jsonl)">Wie aufgenommen</button>
                  {/if}
                </div>
                {#if camMsg}<span class="hint">{camMsg}</span>{/if}
                {#if camDirty && !camMsg}<span class="hint">Geändert, noch nicht gespeichert.</span>{/if}
              </div>
            {/if}
          {/if}
          <div class="transport">
            <button onclick={() => (cur = Math.max(0, cur - 1))} title="Bild zurück (←, Umschalt: 1 s)">⏮︎</button>
            <button class="play" onclick={() => (playing = !playing)} title="Abspielen (Leertaste)">{playing ? '❚❚' : '▶'}</button>
            <button onclick={() => (cur = Math.min(last, cur + 1))} title="Bild vor (→)">⏭︎</button>
            <select bind:value={speed} title="Geschwindigkeit">
              {#each [0.25, 0.5, 1, 2, 5, 10, 30] as s (s)}<option value={s}>{s}×</option>{/each}
            </select>
            {#if tracks.length}
              <button class="sound" class:active={soundOn} onclick={() => (soundOn = !soundOn)}
                title={soundOn ? 'Ton aus (läuft bei 1× mit den Bildern)' : 'Ton an (läuft bei 1× mit den Bildern)'}
                >{soundOn ? '🔊' : '🔇'}</button
              >
            {/if}
            <input type="range" min="0" max={last} bind:value={cur} />
            <span class="pos">
              {fmtDuration(timeOf(cur) - meta.started_ms)} · {fmtTime(timeOf(cur))} · Bild {cur + 1}/{frames}
            </span>
          </div>
          {#if stats}
            <div class="readouts small">
              <div><span>Max</span><b class="hot">{toC(stats.max.raw).toFixed(1)} °C</b></div>
              <div><span>Mitte</span><b>{toC(stats.center.raw).toFixed(1)} °C</b></div>
              <div><span>Min</span><b class="cold">{toC(stats.min.raw).toFixed(1)} °C</b></div>
              <div><span>Mittel</span><b>{toC(stats.meanRaw).toFixed(1)} °C</b></div>
            </div>
          {/if}
        </section>

        <section class="card">
          <h3>Gesamtverlauf <small>Min / Mittel / Max des ganzen Bildes · klicken zum Springen</small></h3>
          {#if timeline}
            <TimeChart
              times={timeline.time_ms}
              series={overviewSeries}
              markers={chartMarkers}
              cursor={timeOf(cur)}
              range={[timeOf(from), timeOf(toIdx)]}
              height={120}
              onseek={seekTime}
            />
          {/if}
        </section>

        <section class="card">
          <h3>Messpunkte und -felder</h3>
          <div class="range-row">
            <span>Auswertung von <b>{fmtDuration(timeOf(from) - meta.started_ms)}</b> bis <b>{fmtDuration(timeOf(toIdx) - meta.started_ms)}</b></span>
            <button onclick={() => { from = cur; if (to != null && to < cur) to = null }}>Anfang = aktuelles Bild</button>
            <button onclick={() => (to = cur > from ? cur : null)}>Ende = aktuelles Bild</button>
            <button class="ghost" onclick={() => { from = 0; to = null }}>Ganze Messung</button>
            {#if store.excerpt}<button class="ghost" onclick={() => openExport(true)} title="Nur diesen Zeitraum als eigene Messung laden: wahlweise jedes n-te Bild, ohne Kamerabilder, Ton oder Sensoren, mit NumPy-Datei">⤓ Ausschnitt</button>{/if}
            <label class="check" title="Die mit der Messung aufgezeichnete Halo-Korrektur anwenden"><input type="checkbox" bind:checked={corrected} /> Halo-Korrektur</label>
          </div>
          {#if !regions.length}
            <p class="hint">
              Mit <b>⊙ Punkt</b> oder <b>▭ Feld</b> Stellen im Bild markieren. Punkte und Felder werden im Anfangsbild
              der Auswertung gesetzt. <b>Folgen</b> verfolgt ein Objekt, das sich im Bild bewegt (Kamera in der Hand,
              bewegtes Teil); feste Punkte bleiben an derselben Bildstelle.
            </p>
          {:else}
            <div class="table-wrap"><table class="regions">
              <thead>
                <tr><th></th><th>Name</th><th>Art</th><th>Folgen</th><th>jetzt</th><th>Min</th><th>Mittel</th><th>Max</th><th>Anfang → Ende</th><th>Trend</th><th></th></tr>
              </thead>
              <tbody>
                {#each regions as g, i (g.id)}
                  {@const st = !stale ? regionStats[i] : null}
                  {@const now = frame ? measure(frame, placedRegions[i]) : null}
                  <tr class:sel={selected === g.id} onclick={() => (selected = g.id)}>
                    <td><i class="swatch" style:background={g.color}></i></td>
                    <td><input class="name" bind:value={regions[i].label} /></td>
                    <td class="muted" title={describe(g)}>
                      {#if g.kind === 'spot'}
                        <select bind:value={regions[i].r}>
                          <option value={0}>Punkt 1 px</option>
                          <option value={1}>Punkt 3 px</option>
                          <option value={2}>Punkt 5 px</option>
                          <option value={4}>Punkt 9 px</option>
                        </select>
                      {:else}Feld {g.w}×{g.h}{/if}
                    </td>
                    <td><input type="checkbox" bind:checked={regions[i].follow} title="Objekt im Bild verfolgen" /></td>
                    <td class="num">{now ? now.mean.toFixed(1) : '–'}</td>
                    <td class="num">{st ? st.min.toFixed(1) : ''}</td>
                    <td class="num">{st ? st.mean.toFixed(1) : ''}</td>
                    <td class="num">{st ? st.max.toFixed(1) : ''}</td>
                    <td class="num">{st ? `${st.first.toFixed(1)} → ${st.last.toFixed(1)} (${st.last - st.first >= 0 ? '+' : ''}${(st.last - st.first).toFixed(1)} K)` : ''}</td>
                    <td class="num">{st ? `${st.slope >= 0 ? '+' : ''}${st.slope.toFixed(2)} K/min` : ''}</td>
                    <td><button class="ghost x" onclick={(e) => { e.stopPropagation(); removeRegion(g.id) }} title="Entfernen">✕</button></td>
                  </tr>
                {/each}
              </tbody>
            </table></div>
            <div class="row">
              <button class="primary narrow" onclick={runTrack} disabled={tracking}>
                {tracking ? 'Werte aus …' : result && !stale ? 'Neu auswerten' : 'Auswerten'}
              </button>
              {#if stale}<span class="hint">Geändert – neu auswerten.</span>{/if}
              <span class="grow"></span>
              {#if result}
                <select bind:value={valueKind}>
                  <option value="mean">Mittelwert</option>
                  <option value="max">Maximum</option>
                  <option value="min">Minimum</option>
                </select>
                <button onclick={downloadCsv}>⤓ CSV</button>
              {/if}
            </div>
            {#if trackError}<CopyError text={trackError} context="Auswertung" />{/if}
            {#if result && result.time_ms.length}
              <div class:dim={stale}>
                <TimeChart
                  times={result.time_ms}
                  series={resultSeries}
                  markers={chartMarkers}
                  cursor={timeOf(cur)}
                  height={220}
                  onseek={seekTime}
                />
              </div>
            {/if}
          {/if}
        </section>

        {#if timeline}
          {#key meta.id}
            <SensorPanel id={meta.id} time={timeOf(cur)} from={timeline.time_ms[0] ?? meta.started_ms} to={meta.ended_ms ?? timeline.time_ms.at(-1) ?? meta.started_ms + 1} markers={chartMarkers} onseek={seekTime} />
          {/key}
        {/if}

        <section class="card docs">
          <h3>Dokumentation <small>Ton in Text, Schrift in den Kamerabildern, alles als ein Paket</small></h3>
          <div class="doc-row">
            <div>
              <b>Gesprochenes transkribieren</b>
              {#if !audioTracks.length && !transcript}
                <p class="hint">Diese Messung hat keine Tonspur.</p>
              {:else}
                <div class="doc-controls">
                  <select bind:value={tx.model} onchange={saveTxSettings} disabled={tx.busy} title="Whisper-Modell: läuft auf diesem Gerät, wird einmalig heruntergeladen">
                    {#each MODELS as m (m.id)}<option value={m.id}>{m.label}</option>{/each}
                  </select>
                  <select bind:value={tx.language} onchange={saveTxSettings} disabled={tx.busy} title="Sprache">
                    <option value="german">Deutsch</option>
                    <option value="english">Englisch</option>
                    <option value={null}>Automatisch</option>
                  </select>
                  {#if !isClient()}
                  <label class="check" title="Nur Tonspuren, deren Transkription gespeichert wurde"
                    ><input type="checkbox" bind:checked={tx.deleteAudio} onchange={saveTxSettings} disabled={tx.busy} /> Tonspur danach löschen</label
                  >
                  {/if}
                  <button class="primary" onclick={runTranscribe} disabled={tx.busy || !untranscribed.length}>
                    {tx.busy ? 'Läuft …' : untranscribed.length ? `Transkribieren (${untranscribed.length})` : 'Alles transkribiert'}
                  </button>
                  {#if !isClient() && audioTracks.length}
                    <button class="danger" onclick={() => deleteSound(audioTracks)} disabled={tx.busy || soundBusy} title="Auch ohne Transkription möglich; Markierungen und Transkript bleiben"
                      >🗑 {audioTracks.length === 1 ? 'Tonspur löschen' : `Alle Tonspuren löschen (${audioTracks.length})`}</button
                    >
                  {/if}
                </div>
              {/if}
              {#if tx.status}<p class="hint">{tx.status}</p>{/if}
              {#if tx.busy && tx.progress !== null}<progress value={tx.progress}></progress>{/if}
              {#if tx.error}<CopyError text={tx.error} context="Transkription" />{/if}
              {#if soundError}<CopyError text={soundError} context="Tonspur" />{/if}
            </div>
            <div>
              <b>Text in den Kamerabildern erkennen</b>
              {#if !camIndex && !phoneIndex}
                <p class="hint">Diese Messung hat keine Kamerabilder.</p>
              {:else}
                <div class="doc-controls">
                  <button class="primary" onclick={runOcr} disabled={ocr.busy}>{ocr.busy ? 'Läuft …' : ocrResult ? 'Erneut erkennen' : 'Text erkennen'}</button>
                  {#if ocr.busy}<button class="ghost" onclick={() => (ocr.cancel = true)}>Abbrechen</button>{/if}
                </div>
                <p class="hint">Sichtet alle Bilder und liest je Szene die zwei schärfsten: Schilder, Typenschilder, Beschriftungen, auch schräg oder klein.{#if phoneIndex} Mit FLIR ONE: ihr Kamerabild und die Handyfotos (HD).{/if}</p>
              {/if}
              {#if ocr.status}<p class="hint">{ocr.status}</p>{/if}
              {#if ocr.busy && ocr.progress !== null}<progress value={ocr.progress}></progress>{/if}
              {#if ocr.error}<CopyError text={ocr.error} context="Texterkennung" />{/if}
            </div>
          </div>
          {#if transcript?.tracks.length}
            <details class="doc-list" open>
              <summary>Gesprochen ({transcript.tracks.reduce((n, t) => n + t.segments.length, 0)} Abschnitte)</summary>
              <ul>
                {#each transcript.tracks as t (t.audio)}
                  {#each t.segments as sg (sg.start_ms)}
                    <li><button class="link" onclick={() => seekTime(sg.start_ms)}><time>{fmtDuration(sg.start_ms - meta.started_ms)}</time> {sg.text}</button></li>
                  {/each}
                {/each}
              </ul>
            </details>
          {/if}
          {#if ocrResult?.texts.length}
            <details class="doc-list" open>
              <summary>Erkannte Texte ({ocrResult.texts.length})</summary>
              <ul>
                {#each ocrResult.texts as t (t.text + t.first_ms)}
                  <li>
                    <button class="link" onclick={() => seekTime(t.first_ms)}
                      ><time>{fmtDuration(t.first_ms - meta.started_ms)}</time> „{t.text}“ <em>· {t.seqs.length} Bild{t.seqs.length > 1 ? 'er' : ''} · {t.conf} %</em></button
                    >
                  </li>
                {/each}
              </ul>
            </details>
          {:else if ocrResult}
            <p class="hint">Kein Text erkannt ({ocrResult.read} von {ocrResult.pictures} Bildern gelesen).</p>
          {/if}
          <div class="doc-controls">
            <button class="primary" onclick={downloadReport} disabled={reportBusy}>{reportBusy ? 'Wird erstellt …' : '⤓ Dokumentation (.zip)'}</button>
            <span class="hint">{reportStatus || 'Bericht (HTML und Markdown) mit Ablauf, Bildern, Gesprochenem und erkannten Texten, dazu die Messdaten.'}</span>
          </div>
          {#if reportError}<CopyError text={reportError} context="Dokumentation" />{/if}
        </section>

        <section class="card">
          <h3>Notizen und Markierungen</h3>
          <textarea bind:value={notesDraft} onblur={saveMeta} rows="2" placeholder="Notizen zur Messung …"></textarea>
          {#if markers.length}
            <ul class="markers">
              {#each markers as m (m.time_ms)}
                <li>
                  {#if m.audio}
                    <button class="play-track" onclick={() => playTrack(m)} title="Mit den Bildern abspielen">▶</button>
                  {/if}
                  <button class="link" onclick={() => seekTime(m.time_ms)}>
                    <time>{fmtDuration(m.time_ms - meta.started_ms)}</time>
                    <span class="kind {m.kind}">{kindLabel[m.kind] ?? m.kind}</span>
                    {m.label}{#if m.duration_ms}<em> · {fmtDuration(m.duration_ms)}</em>{/if}{#if m.audio_deleted}<em> · Ton gelöscht{hasTranscript(m) ? ' (transkribiert)' : ''}</em>{/if}{#if m.note && m.kind !== 'location'}<em> · {m.note}</em>{/if}
                  </button>
                  {#if m.audio}
                    {#if !isClient()}<button class="ghost del-track" onclick={() => deleteSound([m])} disabled={tx.busy || soundBusy} title="Diese Tonspur löschen" aria-label="Diese Tonspur löschen">🗑</button>{/if}
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
          <p class="hint">
            Für Python/NumPy: <code>isotherm export {meta.id}</code> (auch mit den heruntergeladenen Rohdaten:
            <code>isotherm export pfad/zum/ordner</code>).
          </p>
          {#if loadError}<CopyError text={loadError} context="Messung laden" />{/if}
        </section>
      {/if}
    {/if}
  </div>
</div>

{#if phoneView}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="lightbox" onclick={closePhone}>
    <div class="lightbar" onclick={(e) => e.stopPropagation()}>
      <span>📱 Handyfoto {phoneView.p.width}×{phoneView.p.height}, Bild {phoneView.p.seq}</span>
      <a href={phoneView.url} target="_blank" rel="noopener">In voller Größe öffnen</a>
      <a href={phoneView.url} download="{meta?.id ?? 'messung'}-handyfoto-{phoneView.p.seq}.jpg">Speichern</a>
      <button onclick={closePhone}>✕ Schließen</button>
    </div>
    <img src={phoneView.url} alt="Handyfoto zu Bild {phoneView.p.seq}" />
    {#if phoneView.lines.length}
      <p class="lighttext">Gelesen: {phoneView.lines.join(' · ')}</p>
    {/if}
  </div>
{/if}

<style>
  .lightbox {
    position: fixed;
    inset: 0;
    z-index: 50;
    background: rgb(0 0 0 / 0.9);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 10px;
    overflow: auto;
  }
  .lightbox img {
    max-width: 100%;
    max-height: calc(100vh - 90px);
    object-fit: contain;
  }
  .lightbar {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    align-items: center;
    color: #fff;
  }
  .lightbar a {
    color: #9cf;
  }
  .lighttext {
    color: #fff;
    max-width: 90ch;
  }
  .analysis {
    flex: 1;
    display: grid;
    grid-template-columns: 290px 1fr;
    min-height: 0;
  }
  .list {
    border-right: 1px solid var(--line);
    background: var(--panel);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .list-head {
    display: flex;
    gap: 6px;
    padding: 10px;
  }
  .import {
    display: grid;
    gap: 6px;
    padding: 0 10px 10px;
  }
  .import .cloud {
    text-align: left;
    white-space: normal;
    overflow-wrap: anywhere;
  }
  .import .cloud.ok {
    color: #7bd88f;
  }
  .import .cloud.bad {
    color: #ff8f93;
  }
  .in-cloud {
    font-style: normal;
    color: #7bd88f;
  }
  .list .proj {
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .projects-row {
    margin-top: 0;
    align-items: center;
  }
  .chip {
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 0 8px;
  }
  .project-edit {
    max-width: 420px;
    font-size: 14px;
  }
  .list li.away button {
    opacity: 0.8;
  }
  .list li.away .get {
    color: var(--accent);
  }
  .import-progress {
    display: grid;
    gap: 4px;
    font-size: 12px;
    color: var(--muted);
  }
  .import-progress progress {
    width: 100%;
  }
  .list ul {
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    flex: 1;
  }
  .list li button {
    all: unset;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 1px;
    width: 100%;
    padding: 8px 12px;
    border-top: 1px solid var(--line);
    cursor: pointer;
  }
  .list li button:hover {
    background: rgb(255 255 255 / 0.03);
  }
  .list li.active button {
    background: rgb(240 138 36 / 0.1);
    box-shadow: inset 3px 0 var(--accent);
  }
  .list li span {
    font-size: 12px;
    color: var(--muted);
  }
  .list li.empty {
    padding: 12px;
    color: var(--muted);
    font-size: 13px;
  }
  .live-dot {
    display: inline-block;
    width: 8px;
    height: 8px;
    margin-left: 6px;
    border-radius: 50%;
    background: var(--red);
    animation: blink 1s infinite;
  }
  .list footer {
    padding: 10px 12px;
    font-size: 12px;
    color: var(--muted);
    border-top: 1px solid var(--line);
  }
  .detail {
    overflow-y: auto;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }
  .placeholder {
    margin: auto;
    color: var(--muted);
  }
  .head {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .head .back {
    display: none;
  }
  .title {
    flex: 1;
    font-size: 18px !important;
    font-weight: 600;
    background: transparent !important;
    border-color: transparent !important;
  }
  .title:hover,
  .title:focus {
    border-color: var(--line) !important;
  }
  .actions {
    display: flex;
    gap: 6px;
  }
  .actions .danger {
    flex: none;
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: 12px;
    color: var(--muted);
    margin-top: -6px;
  }
  .facts .warn {
    color: #ff8f93;
  }
  .player {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .player .image {
    height: min(58vh, 620px);
    min-height: 240px;
  }
  .player.fs {
    background: #000;
    padding: 10px;
  }
  .player.fs .image {
    height: auto;
    flex: 1;
  }
  .toolbar select {
    width: auto;
  }
  .transport {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .transport select {
    width: auto;
  }
  .transport input[type='range'] {
    flex: 1;
    padding: 0;
    accent-color: var(--accent);
  }
  .transport .play {
    min-width: 40px;
  }
  .pos {
    font: 12px var(--mono);
    color: var(--muted);
    white-space: nowrap;
  }
  .readouts.small b {
    font-size: 14px;
  }
  .card select {
    width: auto;
  }
  .table-wrap {
    overflow-x: auto;
  }
  .card {
    grid-template-columns: minmax(0, 1fr);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 10px 12px;
    display: grid;
    gap: 8px;
  }
  .card h3 {
    margin: 0;
    font-size: 13px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }
  .card h3 small {
    text-transform: none;
    letter-spacing: 0;
    font-weight: 400;
    color: var(--muted);
    margin-left: 6px;
  }
  .range-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
    font-size: 13px;
  }
  .range-row > span {
    margin-right: 6px;
  }
  table.regions {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }
  table.regions th {
    text-align: left;
    font-weight: 500;
    color: var(--muted);
    font-size: 11px;
    padding: 4px;
  }
  table.regions td {
    border-top: 1px solid var(--line);
    padding: 4px;
  }
  table.regions tr.sel td {
    background: rgb(255 255 255 / 0.03);
  }
  table.regions .num {
    font-family: var(--mono);
    white-space: nowrap;
  }
  table.regions select {
    width: auto;
    padding: 2px 4px;
    font-size: 12px;
  }
  .muted {
    color: var(--muted);
  }
  .swatch {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }
  .name {
    padding: 3px 6px !important;
    font-weight: 600;
    min-width: 60px;
  }
  .x {
    padding: 2px 7px;
  }
  button.narrow {
    width: auto;
  }
  .dim {
    opacity: 0.45;
  }
  .docs .doc-row {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    gap: 16px;
  }
  .doc-controls {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
    margin: 6px 0;
  }
  .docs progress {
    width: 100%;
  }
  .doc-list ul {
    list-style: none;
    margin: 4px 0;
    padding: 0;
    max-height: 260px;
    overflow-y: auto;
  }
  .doc-list li button {
    text-align: left;
  }
  .doc-list time {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    margin-right: 6px;
  }
  .camedit {
    display: grid;
    gap: 6px;
    padding: 6px 0;
  }
  .camedit .nudge {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .camedit .nudge button {
    width: auto;
    min-width: 38px;
  }
  .camfade {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin: 6px 0;
  }
  .camfade input[type='range'] {
    flex: 1;
    min-width: 120px;
  }
  .markers li:has(.play-track) {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .play-track {
    flex: none;
    min-width: 36px;
  }
  .del-track {
    flex: none;
    margin-left: auto;
  }
  .markers button.link {
    flex-direction: row;
    display: block;
    padding: 2px 0;
  }
  code {
    font: 12px var(--mono);
    color: var(--accent);
  }
  @media (max-width: 820px) {
    .analysis {
      grid-template-columns: 1fr;
    }
    .analysis.has-open .list {
      display: none;
    }
    .analysis:not(.has-open) .detail {
      display: none;
    }
    .head .back {
      display: inline-block;
    }
    /* Back and actions in one row, the (editable) name below in full width. */
    .head {
      flex-wrap: wrap;
    }
    .head .actions {
      margin-left: auto;
    }
    .head .actions button {
      flex: none;
    }
    .title {
      order: 3;
      flex: 1 1 100%;
    }
    table.regions th:nth-child(n + 9),
    table.regions td:nth-child(n + 9):not(:last-child) {
      display: none;
    }
    .pos {
      display: none;
    }
    .player .image {
      height: calc((100vw - 28px - 64px) * 0.75);
      min-height: 0;
    }
  }
</style>
