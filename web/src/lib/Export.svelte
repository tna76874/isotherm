<script lang="ts">
  // "Rohdaten": the whole measurement as one .tar, or in parts of a size the
  // user chooses (USB sticks with FAT32 take at most 4 GB per file). Or only
  // a part of it ("Ausschnitt"): a time range, every n-th frame, with or
  // without camera pictures, sound and sensors – a measurement of its own
  // that the app imports like any other.
  //
  // Where the app or the server saves (Android app, desktop window), it
  // reports how far it is; in a browser its download bar does.
  import { store, type ExcerptOptions, type SessionMeta } from './api'
  import { fmtBytes, fmtDuration } from './format'
  import { cancelSave, saveProgress, type SaveProgress } from './save'

  let {
    meta,
    range = null,
    part = false,
  }: {
    meta: SessionMeta
    /** Range of the analysis (ms since the epoch); null: the whole measurement. */
    range?: { from_ms: number; to_ms: number } | null
    /** Open with "Ausschnitt" chosen. */
    part?: boolean
  } = $props()

  const MB = 1_000_000
  const SIZES = [
    [0, 'Eine Datei'],
    [4000, '4 GB (für USB-Sticks)'],
    [2000, '2 GB'],
    [1000, '1 GB'],
    [500, '500 MB'],
    [100, '100 MB'],
  ] as const
  const saved = Number(localStorage.getItem('isotherm.partsize')) || 0
  let choice = $state(SIZES.some(([n]) => n === saved) ? saved : -1)
  let own = $state(saved || 250)
  /** MB per part; 0: one file. */
  const mb = $derived(choice < 0 ? Math.max(0.1, Number(own) || 0.1) : choice)
  const size = $derived(mb ? Math.round(mb * MB) : null)

  // --- Ausschnitt ---------------------------------------------------------------
  const canPart = !!store.excerpt
  // svelte-ignore state_referenced_locally
  let scope = $state<'all' | 'part'>(part && canPart ? 'part' : 'all')
  const opts = $state<ExcerptOptions>({ every: 1, pictures: true, sound: true, sensors: true, counts: true, numpy: false, ...JSON.parse(localStorage.getItem('isotherm.excerpt') ?? '{}') })
  const flir = $derived(!!meta.camera?.radiometry)
  const EVERY = [1, 2, 5, 10, 25, 50, 100]
  // svelte-ignore state_referenced_locally
  let useRange = $state(!!range)
  /** Excerpt made for these options (key), or null. */
  let made = $state<{ key: string; session: SessionMeta; for: string } | null>(null)
  let making = $state(false)
  const want = $derived(JSON.stringify({ ...opts, from_ms: useRange ? range?.from_ms : undefined, to_ms: useRange ? range?.to_ms : undefined }))
  const excerpt = $derived(scope === 'part' && made && made.for === want ? made.key : undefined)
  $effect(() => localStorage.setItem('isotherm.excerpt', JSON.stringify({ ...opts, from_ms: undefined, to_ms: undefined })))

  async function makeExcerpt() {
    making = true
    error = ''
    const key = want
    try {
      const r = await store.excerpt!(meta.id, JSON.parse(key))
      made = { ...r, for: key }
    } catch (e) {
      error = (e as Error).message
    } finally {
      making = false
    }
  }

  // --- size of what is downloaded ---------------------------------------------------
  let info = $state<{ bytes: number; parts: number; tag: string } | null>(null)
  let error = $state('')
  let busy = $state(false)
  let started = $state(false)
  const ready = $derived(scope === 'all' || !!excerpt)
  $effect(() => {
    const n = size
    const key = excerpt
    localStorage.setItem('isotherm.partsize', String(mb))
    info = null
    started = false
    if (scope === 'part' && !key) return
    error = ''
    let over = false
    const t = setTimeout(() => {
      store.archive(meta.id, n, key).then(
        (i) => over || (info = i),
        (e) => over || (error = (e as Error).message),
      )
    }, 250)
    return () => {
      over = true
      clearTimeout(t)
    }
  })

  // --- saving -----------------------------------------------------------------------
  let progress = $state<SaveProgress | null>(null)
  let inBrowser = $state(false)
  let poll: ReturnType<typeof setTimeout> | undefined
  async function watch() {
    clearTimeout(poll)
    const p = await saveProgress().catch(() => null)
    progress = p
    if (p?.active) poll = setTimeout(watch, 400)
  }
  $effect(() => {
    // Saving that still runs (dialog closed and opened again).
    watch()
    return () => clearTimeout(poll)
  })

  async function load(parts: number[]) {
    if (!info) return
    busy = true
    error = ''
    inBrowser = false
    try {
      const way = await store.download(meta.id, size, parts, info.tag, excerpt)
      started = true
      if (way === 'tracked') await watch()
      else inBrowser = true
    } catch (e) {
      error = (e as Error).message
    } finally {
      busy = false
    }
  }
  const all = $derived(info ? Array.from({ length: info.parts }, (_, i) => i + 1) : [])
  const active = $derived(!!progress?.active)
  const rel = (t: number) => fmtDuration(Math.max(0, t - meta.started_ms))
</script>

<div class="export">
  {#if canPart}
    <div class="scope" role="radiogroup" aria-label="Umfang">
      <label class="check"><input type="radio" bind:group={scope} value="all" /> Ganze Messung</label>
      <label class="check"><input type="radio" bind:group={scope} value="part" /> Ausschnitt</label>
    </div>
  {/if}

  {#if scope === 'part'}
    <fieldset class="part">
      <div class="line">
        <span>Zeitraum</span>
        {#if range}
          <label class="check"><input type="radio" bind:group={useRange} value={true} /> Auswertungsbereich {rel(range.from_ms)} – {rel(range.to_ms)}</label>
          <label class="check"><input type="radio" bind:group={useRange} value={false} /> ganze Dauer</label>
        {:else}
          <span class="hint">ganze Dauer. Für einen Teil davon in der Auswertung „Anfang/Ende = aktuelles Bild“ setzen.</span>
        {/if}
      </div>
      <label class="check line"
        >Bilder
        <select bind:value={opts.every}>
          {#each EVERY as n (n)}<option value={n}>{n === 1 ? 'alle' : `jedes ${n}.`}</option>{/each}
        </select>
        {#if meta.record_every > 1}<span class="hint">(aufgenommen wurde schon jedes {meta.record_every}.)</span>{/if}
      </label>
      <div class="line wrap">
        <label class="check"><input type="checkbox" bind:checked={opts.pictures} /> Kamerabilder</label>
        <label class="check" title="Sprachnotizen und Tonspur; ohne sie bleibt die Abschrift als Text"><input type="checkbox" bind:checked={opts.sound} /> Ton</label>
        <label class="check" title="Lage, GPS, Beschleunigung, Luftdruck …"><input type="checkbox" bind:checked={opts.sensors} /> Sensordaten</label>
        {#if flir}<label class="check" title="Die 14-Bit-Werte der FLIR ONE, wie sie geliefert wurden (flirone.isr)"><input type="checkbox" bind:checked={opts.counts} /> FLIR-Rohwerte</label>{/if}
        <label class="check" title="frames.npy: alle Bilder des Ausschnitts in °C (float32, Halo-Korrektur angewandt) und markers.csv, wie „isotherm export --celsius“"
          ><input type="checkbox" bind:checked={opts.numpy} /> zusätzlich NumPy (°C)</label
        >
      </div>
      {#if !excerpt}
        <button onclick={makeExcerpt} disabled={making}>{making ? 'Wird erstellt …' : 'Ausschnitt erstellen'}</button>
      {:else if made}
        <p class="hint">
          {made.session.name}: {made.session.frames.toLocaleString('de-DE')} Bilder, {fmtDuration((made.session.ended_ms ?? made.session.started_ms) - made.session.started_ms)}{made.session.markers
            ? `, ${made.session.markers} Markierungen`
            : ''}. Lässt sich wie jede Messung importieren.
        </p>
      {/if}
    </fieldset>
  {/if}

  {#if ready}
    <label
      >Aufteilen
      <select bind:value={choice}>
        {#each SIZES as [n, text] (n)}<option value={n}>{text}</option>{/each}
        <option value={-1}>Andere Größe …</option>
      </select>
    </label>
    {#if choice < 0}
      <label>MB je Teil <input type="number" min="0.1" step="any" bind:value={own} /></label>
    {/if}
    {#if info}
      <p>{fmtBytes(info.bytes)}{info.parts > 1 ? ` in ${info.parts} Teilen` : ' in einer Datei'}</p>
    {:else if !error}
      <p class="hint">Wird berechnet …</p>
    {/if}
    <button class="primary" onclick={() => load(all)} disabled={!info || busy || active}
      >{busy ? 'Wird gestartet …' : active ? 'Wird gespeichert …' : info && info.parts > 1 ? '⤓ Alle Teile laden' : '⤓ Laden'}</button
    >
  {/if}

  {#if progress && (progress.active || progress.files.length || progress.error)}
    <div class="progress" aria-live="polite">
      {#if progress.active}
        <span>Speichere {progress.current} … {fmtBytes(progress.done)} von {fmtBytes(progress.total)}</span>
        <progress max={progress.total || 1} value={progress.done}></progress>
        <button class="ghost" onclick={() => cancelSave().then(watch)}>Abbrechen</button>
      {:else if progress.error}
        <p class="warn-text">Speichern fehlgeschlagen: {progress.error}</p>
      {:else}
        <p class="ok">✓ Gespeichert in {progress.dir}: {progress.files.length > 1 ? `${progress.files.length} Dateien (${progress.files[0]} …)` : progress.files[0]}</p>
      {/if}
    </div>
  {:else if inBrowser}
    <p class="hint">Der Download läuft im Browser: wie weit er ist, zeigt dessen Download-Liste. Große Messungen brauchen eine Weile.</p>
  {/if}

  {#if ready && info && info.parts > 1}
    <p class="hint">Zum Importieren später alle Teile zusammen auswählen. Fragt der Browser, ob mehrere Dateien geladen werden dürfen: erlauben.</p>
    {#if started}
      <details>
        <summary>Einen Teil noch einmal laden</summary>
        <div class="parts">{#each all as n (n)}<button onclick={() => load([n])} disabled={busy || active}>{n}</button>{/each}</div>
      </details>
    {/if}
  {/if}
  {#if !canPart}<p class="hint">Ausschnitte (Zeitraum, jedes n-te Bild, ohne Ton …) gehen in der Isotherm-App.</p>{/if}
  {#if error}<p class="warn-text">{error}</p>{/if}
</div>

<style>
  .export {
    display: grid;
    gap: 12px;
  }
  p {
    margin: 0;
  }
  button.primary {
    min-height: 44px;
  }
  .scope,
  .line {
    display: flex;
    gap: 6px 16px;
    align-items: center;
  }
  .wrap {
    flex-wrap: wrap;
  }
  .line > span:first-child {
    min-width: 5em;
  }
  fieldset.part {
    display: grid;
    gap: 10px;
    margin: 0;
    padding: 10px 12px;
    border: 1px solid var(--border, #444);
    border-radius: 8px;
  }
  .check {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    white-space: nowrap;
  }
  .check input[type='radio'],
  .check input[type='checkbox'] {
    width: auto;
    margin: 0;
  }
  .check select {
    width: auto;
  }
  .progress {
    display: grid;
    gap: 6px;
  }
  .progress progress {
    width: 100%;
  }
  .parts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    padding-top: 8px;
    max-height: 30vh;
    overflow-y: auto;
  }
  .warn-text {
    color: #ff8f93;
  }
  .ok {
    color: #8fd19e;
    overflow-wrap: anywhere;
  }
</style>
