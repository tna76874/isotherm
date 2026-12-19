<script lang="ts">
  // "Rohdaten": the whole measurement as one .tar, or in parts of a size the
  // user chooses (USB sticks with FAT32 take at most 4 GB per file).
  import { store } from './api'
  import { fmtBytes } from './format'

  let { id }: { id: string } = $props()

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

  let info = $state<{ bytes: number; parts: number; tag: string } | null>(null)
  let error = $state('')
  let busy = $state(false)
  let started = $state(false)
  $effect(() => {
    const n = size
    localStorage.setItem('isotherm.partsize', String(mb))
    info = null
    error = ''
    started = false
    let over = false
    const t = setTimeout(() => {
      store.archive(id, n).then(
        (i) => over || (info = i),
        (e) => over || (error = (e as Error).message),
      )
    }, 250)
    return () => {
      over = true
      clearTimeout(t)
    }
  })

  async function load(parts: number[]) {
    if (!info) return
    busy = true
    error = ''
    try {
      await store.download(id, size, parts, info.tag)
      started = true
    } catch (e) {
      error = (e as Error).message
    } finally {
      busy = false
    }
  }
  const all = $derived(info ? Array.from({ length: info.parts }, (_, i) => i + 1) : [])
</script>

<div class="export">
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
  <button class="primary" onclick={() => load(all)} disabled={!info || busy}>{busy ? 'Wird gestartet …' : info && info.parts > 1 ? '⤓ Alle Teile laden' : '⤓ Laden'}</button>
  {#if info && info.parts > 1}
    <p class="hint">
      Zum Importieren später alle Teile zusammen auswählen. Fragt der Browser, ob mehrere Dateien geladen werden dürfen: erlauben.
    </p>
    {#if started}
      <details>
        <summary>Einen Teil noch einmal laden</summary>
        <div class="parts">{#each all as n (n)}<button onclick={() => load([n])} disabled={busy}>{n}</button>{/each}</div>
      </details>
    {/if}
  {/if}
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
</style>
