<script lang="ts">
  // Switch for the remote control, with the address to open on the other device.
  import { remote, switchRemote, urls } from './remote.svelte'
</script>

<div class="remote">
  {#if !remote.port}
    <button class="primary" onclick={() => switchRemote(true)} disabled={remote.busy}>Fernsteuerung einschalten</button>
    <p class="hint">
      Zeigt diese Ansicht im Browser eines anderen Geräts (PC, Tablet, Handy) im selben WLAN. Von dort lässt sich die
      Messung starten, steuern und beenden; Kamera, Ton und Sensoren bleiben hier.
      <b>Ohne Passwort:</b> Jeder in diesem Netz kann dann mitsehen, steuern und gespeicherte Messungen öffnen.
    </p>
  {:else}
    {#if urls().length}
      <p>Auf dem anderen Gerät im Browser öffnen:</p>
      {#each urls() as u (u)}<b class="url">{u}</b>{/each}
    {:else}
      <p class="warn-text">Kein Netzwerk: dieses Gerät mit dem WLAN verbinden oder seinen Hotspot einschalten.</p>
    {/if}
    <p class="hint">
      {remote.viewers === 0 ? 'Noch niemand verbunden.' : remote.viewers === 1 ? '1 Gerät verbunden.' : `${remote.viewers} Geräte verbunden.`}
      Beide Geräte müssen im selben WLAN sein. Die App hier offen lassen.
    </p>
    <button onclick={() => switchRemote(false)} disabled={remote.busy}>Fernsteuerung ausschalten</button>
  {/if}
  {#if remote.error}<p class="warn-text">{remote.error}</p>{/if}
</div>

<style>
  .remote {
    display: grid;
    gap: 10px;
    justify-items: start;
    text-align: left;
  }
  p {
    margin: 0;
  }
  .url {
    font: 600 18px var(--mono);
    color: var(--accent);
    user-select: all;
    overflow-wrap: anywhere;
  }
  .warn-text {
    color: #ff8f93;
  }
</style>
