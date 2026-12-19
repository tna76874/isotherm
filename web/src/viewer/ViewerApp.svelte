<script lang="ts">
  // Web viewer: the analysis of the app, with measurements from the
  // browser's storage instead of the server (see local.svelte.ts).
  import { onMount } from 'svelte'
  import Analysis from '../lib/Analysis.svelte'
  import { fmtBytes } from '../lib/format'
  import { engineState, storageInfo } from './local.svelte'

  const supported = !!navigator.storage?.getDirectory && typeof Worker !== 'undefined' && typeof WebAssembly !== 'undefined'

  // Routes: #/ (list), #/<session id>
  const parse = () => {
    const m = location.hash.match(/^#\/(.+)$/)
    return m ? decodeURIComponent(m[1]) : null
  }
  let id = $state(parse())
  onMount(() => {
    const h = () => (id = parse())
    addEventListener('hashchange', h)
    return () => removeEventListener('hashchange', h)
  })

  let storage = $state<{ usage: number; quota: number; persisted: boolean } | null>(null)
  const refresh = async () => (storage = await storageInfo())
  onMount(() => {
    refresh()
    const t = setInterval(refresh, 5000)
    return () => clearInterval(t)
  })
  async function persist() {
    await navigator.storage.persist?.()
    refresh()
  }
</script>

<div class="app">
  <header>
    <div class="brand">
      <img src="./favicon.svg" alt="" width="22" height="22" />
      <strong>Isotherm</strong>
      <span class="sub">Messungen ansehen</span>
    </div>
    <div class="state">
      {#if storage}
        <span class="pill usage" title="Speicher dieses Browsers für Isotherm">{fmtBytes(storage.usage)} von {fmtBytes(storage.quota)}</span>
        {#if !storage.persisted}
          <button class="pill-btn" onclick={persist} title="Den Browser bitten, die Messungen nicht von selbst zu löschen, wenn der Platz knapp wird">
            Dauerhaft<span class="hide-phone">&nbsp;speichern</span>
          </button>
        {/if}
      {/if}
      <a class="pill" href="https://github.com/tna76874/isotherm" target="_blank" rel="noopener">GitHub</a>
    </div>
  </header>

  {#if !supported}
    <div class="notice warn">
      Dieser Browser kann den Viewer nicht ausführen (es fehlt Browserspeicher, Worker oder WebAssembly). Bitte einen aktuellen
      Chrome, Edge, Firefox oder Safari verwenden.
    </div>
  {:else}
    <div class="notice" class:hide-phone={!!id}>
      Messungen (<b>.tar</b> aus „⤓ Rohdaten“ der Isotherm-App) oder Messungsordner aus der
      Nextcloud mit <b>⤒ Messung importieren</b> laden. Sie bleiben nur in diesem
      Browser auf diesem Gerät, es wird nichts hochgeladen.
    </div>
    <Analysis sessionId={id} onselect={(s) => (location.hash = s ? `#/${encodeURIComponent(s)}` : '#/')} />
  {/if}

  {#if engineState.indexing !== null}
    <div class="indexing" role="status">
      Messung wird zum ersten Mal eingelesen … {Math.round(engineState.indexing * 100)} %
      <progress max="1" value={engineState.indexing}></progress>
    </div>
  {/if}
</div>

<style>
  .sub {
    color: var(--muted);
    font-size: 13px;
    margin-left: 4px;
  }
  .notice {
    margin: 8px 12px 0;
    padding: 8px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    color: var(--muted);
    font-size: 13px;
  }
  .notice.warn {
    color: var(--text);
    border-color: var(--red);
  }
  .pill-btn {
    font-size: 12px;
    padding: 2px 10px;
    border-radius: 999px;
  }
  a.pill {
    text-decoration: none;
  }
  @media (max-width: 820px) {
    .sub,
    .usage,
    .hide-phone {
      display: none;
    }
    .notice {
      margin: 6px 8px 0;
    }
  }
  .indexing {
    position: fixed;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
    background: var(--panel, #1c2027);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 16px;
    display: flex;
    gap: 12px;
    align-items: center;
    box-shadow: 0 6px 24px rgb(0 0 0 / 0.4);
    z-index: 20;
  }
</style>
