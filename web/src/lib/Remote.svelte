<script lang="ts">
  // Switch for the remote control, with the addresses to open on the other
  // device; a tap on one shows its QR code.
  import Qr from './Qr.svelte'
  import { linkOf, remote, setProtect, switchRemote, urlOf } from './remote.svelte'

  let picked = $state<string | null>(null)
  /** The QR code shown; gone with its address when the phone changes networks. */
  const shown = $derived(remote.addresses.find((a) => a.ip === picked) ?? null)
</script>

<div class="remote">
  {#if !remote.port}
    <button class="primary" onclick={() => switchRemote(true)} disabled={remote.busy}>Fernsteuerung einschalten</button>
    <p class="hint">
      Zeigt diese Ansicht im Browser eines anderen Geräts (PC, Tablet, Handy) im selben Netz. Von dort lässt sich die
      Messung starten, steuern und beenden; Kamera, Ton und Sensoren bleiben hier.
    </p>
  {:else}
    {#if remote.addresses.length}
      <p>Adresse antippen und QR-Code scannen, oder im Browser des anderen Geräts eingeben:</p>
      <ul>
        {#each remote.addresses as a (a.ip)}
          <li>
            <button class="address" class:active={shown === a} aria-expanded={shown === a} onclick={() => (picked = shown === a ? null : a.ip)}>
              <b>{urlOf(a)}</b><span>{a.net}</span>
            </button>
            {#if shown === a}
              <div class="qr"><Qr text={linkOf(a)} /></div>
            {/if}
          </li>
        {/each}
      </ul>
      {#if remote.code}
        <p>Code beim Eintippen: <b class="code">{remote.code.slice(0, 3)} {remote.code.slice(3)}</b></p>
      {/if}
    {:else}
      <p class="warn-text">Kein Netzwerk: dieses Gerät mit dem WLAN verbinden oder seinen Hotspot einschalten.</p>
    {/if}
    <p class="hint">
      {remote.viewers === 0 ? 'Noch niemand verbunden.' : remote.viewers === 1 ? '1 Gerät verbunden.' : `${remote.viewers} Geräte verbunden.`}
      Das andere Gerät muss im selben WLAN oder VPN sein. Die App hier offen lassen.
    </p>
  {/if}
  <label class="check"
    ><input type="checkbox" checked={remote.protect} onchange={(e) => setProtect(e.currentTarget.checked)} disabled={remote.busy} /> Nur mit Code verbinden (empfohlen)</label
  >
  {#if !remote.protect}
    <p class="warn-text">Jeder im selben Netz kann mitsehen, steuern und gespeicherte Messungen samt Ton öffnen.</p>
  {/if}
  {#if remote.port}
    <button onclick={() => switchRemote(false)} disabled={remote.busy}>Fernsteuerung ausschalten</button>
  {/if}
  {#if remote.error}<p class="warn-text">{remote.error}</p>{/if}
</div>

<style>
  .remote {
    display: grid;
    gap: 12px;
    justify-items: start;
    text-align: left;
    grid-template-columns: minmax(0, 1fr);
  }
  p {
    margin: 0;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 8px;
    width: 100%;
  }
  .address {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 2px 12px;
    width: 100%;
    min-height: 48px;
    text-align: left;
  }
  .address b {
    font: 600 16px var(--mono);
    color: var(--accent);
    overflow-wrap: anywhere;
  }
  .address span {
    font-size: 13px;
    color: var(--muted);
  }
  .qr {
    display: grid;
    justify-items: center;
    padding: 12px 0 4px;
  }
  .code {
    font: 700 20px var(--mono);
    color: var(--accent);
    white-space: nowrap;
  }
  .warn-text {
    color: #ff8f93;
  }
</style>
