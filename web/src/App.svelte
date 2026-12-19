<script lang="ts">
  import { onMount } from 'svelte'
  import Live from './lib/Live.svelte'
  import Analysis from './lib/Analysis.svelte'
  import { live } from './lib/live.svelte'
  import { server, usePolling } from './lib/status.svelte'
  import { fmtDuration } from './lib/format'
  import { remote, switchRemote, urls } from './lib/remote.svelte'

  // Routes: #/ (live), #/auswertung, #/auswertung/<session id>
  function parse() {
    const m = location.hash.match(/^#\/auswertung(?:\/(.+))?$/)
    return m ? { tab: 'analysis' as const, id: m[1] ? decodeURIComponent(m[1]) : null } : { tab: 'live' as const, id: null }
  }
  let route = $state(parse())
  onMount(() => {
    const h = () => (route = parse())
    addEventListener('hashchange', h)
    return () => removeEventListener('hashchange', h)
  })
  function go(hash: string) {
    if (location.hash !== hash) location.hash = hash
  }

  onMount(() => usePolling())
  const status = $derived(server.status)
  const recording = $derived(status?.recording ?? null)

  let now = $state(Date.now())
  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(t)
  })
</script>

<div class="app">
  <header>
    <div class="brand">
      <img src="/favicon.svg" alt="" width="22" height="22" />
      <strong>Isotherm</strong>
    </div>
    <nav class="tabs">
      <a href="#/" class:active={route.tab === 'live'}>Live</a>
      <a href="#/auswertung" class:active={route.tab === 'analysis'}>Messungen</a>
    </nav>
    <div class="state">
      {#if recording}
        <a class="rec" href="#/" title="Messung läuft"><i></i> REC {fmtDuration(now - recording.started_ms)}</a>
      {/if}
      {#if status?.correction.enabled}
        <span class="pill ok" title="Flat-Field-Korrektur aktiv">Halo-Korrektur</span>
      {/if}
      {#if status && !status.camera.connected}
        <span class="pill warn" title={status.camera.error ?? ''}>Keine Kamera</span>
      {:else if route.tab === 'live' && live.ws !== 'open'}
        <span class="pill warn">Verbindung {live.ws === 'connecting' ? 'wird aufgebaut' : 'getrennt'}</span>
      {:else if status}
        <span class="pill">{status.camera.card ?? 'Kamera'}{route.tab === 'live' ? ` · ${live.fps.toFixed(0)} fps` : ''}</span>
      {/if}
    </div>
  </header>

  {#if remote.port}
    <div class="remotebar">
      <span>Fernsteuerung: <b>{urls()[0] ?? 'kein Netzwerk'}</b>{remote.viewers ? ` · ${remote.viewers} verbunden` : ''}</span>
      <button onclick={() => switchRemote(false)} disabled={remote.busy}>Aus</button>
    </div>
  {:else if remote.role === 'client'}
    <div class="remotebar" class:lost={!remote.linked}>
      <span>{remote.linked ? 'Fernsteuerung: Kamera, Ton und Sensoren laufen auf dem Handy' : 'Das Handy antwortet nicht. App dort öffnen und offen lassen.'}</span>
    </div>
  {/if}

  {#if route.tab === 'live'}
    <Live onopensession={(id) => go(`#/auswertung/${encodeURIComponent(id)}`)} />
  {:else}
    <Analysis sessionId={route.id} onselect={(id) => go(id ? `#/auswertung/${encodeURIComponent(id)}` : '#/auswertung')} />
  {/if}
</div>
