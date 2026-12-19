<script lang="ts">
  // Connecting to a Nextcloud, choosing the folder, and how the sync is doing.
  import { onMount } from 'svelte'
  import Qr from './Qr.svelte'
  import QrScan from './QrScan.svelte'
  import { cancelLogin, cloud, cloudText, disconnect, folders, link, loadCloud, login, newFolder, setCloud, syncNow, type Folders } from './nextcloud.svelte'
  import { openExternal } from './save'

  const SUGGESTED = 'Isotherm'
  const s = $derived(cloud.state)

  let scanning = $state(false)
  let typed = $state(false)
  let server = $state('')
  let choosing = $state(false)
  let here = $state<Folders | null>(null)
  let folderError = $state('')
  let newName = $state('')

  onMount(() => {
    loadCloud()
    const t = setInterval(loadCloud, 1500)
    return () => clearInterval(t)
  })
  // The login page is a new page of the Nextcloud: opened on a click, otherwise browsers block it.
  async function start() {
    const url = await login(server)
    if (url) openExternal(url)
  }
  function code(text: string): boolean {
    if (!/^nc:\/\/(onetime-)?login\//.test(text.trim())) return false
    scanning = false
    link(text)
    return true
  }
  /** Until the next folder is shown, nothing may be created in or picked from the old one. */
  let loading = $state(false)
  async function go(path: string) {
    folderError = ''
    loading = true
    try {
      here = await folders(path)
    } catch (e) {
      folderError = (e as Error).message
    }
    loading = false
  }
  function choose() {
    choosing = true
    here = null
    go('')
  }
  async function create() {
    const name = newName.trim().replaceAll('/', '-')
    if (!name || !here || loading) return
    folderError = ''
    loading = true
    try {
      here = await newFolder(here.path ? `${here.path}/${name}` : name)
      newName = ''
    } catch (e) {
      folderError = (e as Error).message
    }
    loading = false
  }
  async function take(folder: string) {
    if (await setCloud({ folder })) choosing = false
  }
  const up = (p: string) => p.split('/').slice(0, -1).join('/')
  const label = (p: string) => p || 'Alle Dateien'
</script>

<div class="cloud">
  {#if !s}
    <p class="hint">Einen Moment …</p>
  {:else if !s.account || s.locked_out}
    {#if s.locked_out}<p class="warn-text">{s.error}</p>{/if}
    {#if s.login}
      <p><b>Im Browser erlauben</b></p>
      <p>Auf der geöffneten Seite anmelden und <b>„Zugriff gewähren“</b> wählen. Danach geht es hier von selbst weiter.</p>
      <button class="primary" onclick={() => openExternal(s.login!.url)}>Seite noch einmal öffnen</button>
      <details>
        <summary>Auf einem anderen Gerät anmelden</summary>
        <div class="qr"><Qr text={s.login.url} /></div>
      </details>
      <button onclick={cancelLogin}>Abbrechen</button>
    {:else if scanning}
      <QrScan onfound={code} />
      <button onclick={() => (scanning = false)}>Zurück</button>
    {:else}
      <p>Deine Messungen liegen dann auf allen Geräten und in der Nextcloud, ohne dass du etwas tun musst.</p>
      <button class="primary" onclick={() => ((scanning = true), (cloud.error = ''))} disabled={cloud.busy}>▦ QR-Code scannen</button>
      <p class="hint">
        In der Nextcloud: <b>Einstellungen → Sicherheit</b>, ganz unten <b>Neues App-Passwort erstellen</b>, dann
        <b>QR-Code für mobile Apps anzeigen</b>.
      </p>
      {#if !typed}
        <button onclick={() => (typed = true)}>Stattdessen im Browser anmelden</button>
      {:else}
        <form onsubmit={(e) => (e.preventDefault(), start())}>
          <label>Adresse der Nextcloud <input bind:value={server} placeholder="cloud.example.org" inputmode="url" autocapitalize="off" autocomplete="url" spellcheck="false" /></label>
          <button type="submit" disabled={cloud.busy || !server.trim()}>{cloud.busy ? 'Verbinde …' : 'Im Browser anmelden'}</button>
        </form>
      {/if}
      {#if s.login_error}<p class="warn-text">{s.login_error}</p>{/if}
    {/if}
  {:else if s.folder === null && !choosing}
    <p class="ok">✓ Verbunden mit {s.account.server.replace('https://', '')}</p>
    <p>In welchen Ordner sollen die Messungen? Was dort schon liegt, kommt auch auf dieses Gerät.</p>
    <button class="primary" onclick={() => take(SUGGESTED)} disabled={cloud.busy}>Ordner „{SUGGESTED}“ verwenden</button>
    <button onclick={choose} disabled={cloud.busy}>Anderen Ordner wählen …</button>
    <button class="link-btn" onclick={disconnect}>Abbrechen</button>
  {:else if choosing}
    <p><b>📁 {label(here?.path ?? '')}</b></p>
    {#if here}
      <ul>
        {#if here.path}<li><button onclick={() => go(up(here!.path))} disabled={loading}>↰ {label(up(here.path))}</button></li>{/if}
        {#each here.folders as f (f)}
          <li><button onclick={() => go(here!.path ? `${here!.path}/${f}` : f)} disabled={loading}>📁 {f}</button></li>
        {:else}
          <li class="hint">Keine weiteren Ordner.</li>
        {/each}
      </ul>
      <form class="row" onsubmit={(e) => (e.preventDefault(), create())}>
        <input bind:value={newName} placeholder="Neuer Ordner" />
        <button type="submit" disabled={loading || !newName.trim()}>Anlegen</button>
      </form>
      <button class="primary" onclick={() => take(here!.path)} disabled={loading || cloud.busy || !here.path}>
        {here.path ? `„${here.path.split('/').pop()}“ verwenden` : 'Bitte einen Ordner öffnen oder anlegen'}
      </button>
    {:else if !folderError}
      <p class="hint">Ordner werden geladen …</p>
    {/if}
    {#if folderError}<p class="warn-text">{folderError}</p>{/if}
    <button onclick={() => (choosing = false)}>Zurück</button>
  {:else}
    {@const t = cloudText(s)}
    <p class={t.kind === 'bad' ? 'warn-text' : t.kind === 'ok' ? 'ok' : ''}>{t.kind === 'ok' ? '✓ ' : ''}{t.text}</p>
    {#if s.current}
      <progress max={s.current.total || 1} value={s.current.done}></progress>
      <p class="hint">{s.current.file}</p>
    {/if}
    <p class="where">
      <span>{s.account.user} auf {s.account.server.replace('https://', '')}</span>
      <span>Ordner: <b>{s.folder}</b> <button class="link-btn" onclick={choose}>ändern</button></span>
    </p>
    <label class="check"><input type="checkbox" checked={s.auto} onchange={(e) => setCloud({ auto: e.currentTarget.checked })} /> Automatisch abgleichen</label>
    <label class="check"
      ><input type="checkbox" checked={s.download} onchange={(e) => setCloud({ download: e.currentTarget.checked })} /> Messungen anderer Geräte auf dieses Gerät laden</label
    >
    {#if s.metered !== null}
      <label class="check"><input type="checkbox" checked={s.wifi_only} onchange={(e) => setCloud({ wifi_only: e.currentTarget.checked })} /> Nur im WLAN (empfohlen)</label>
      {#if !s.wifi_only}<p class="warn-text">Messungen sind oft mehrere GB groß und verbrauchen dann mobile Daten.</p>{/if}
    {/if}
    <button class="primary" onclick={() => syncNow()} disabled={cloud.busy || !!s.current || s.waiting_wifi}>Jetzt abgleichen</button>
    <details>
      <summary>Mehr</summary>
      <p class="hint">
        In der Nextcloud ist jede Messung ein Ordner mit einzelnen Dateien. Die großen Aufnahmen werden nur einmal übertragen, danach nur noch, was sich geändert hat.
        „Vom Gerät löschen“ bei einer Messung löscht sie nur hier; sie bleibt in der Nextcloud und lässt sich wieder laden.
      </p>
      <button onclick={() => syncNow(true)} disabled={cloud.busy}>Alles neu vergleichen</button>
      <button onclick={() => confirm('Verbindung trennen? Die Messungen bleiben auf dem Gerät und in der Nextcloud.') && disconnect()} disabled={cloud.busy}>Verbindung trennen</button>
    </details>
  {/if}
  {#if cloud.error}<p class="warn-text">{cloud.error}</p>{/if}
</div>

<style>
  .cloud {
    display: grid;
    gap: 12px;
    grid-template-columns: minmax(0, 1fr);
    text-align: left;
    font-size: 14px;
  }
  p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .cloud > button,
  form > button {
    min-height: 44px;
  }
  form {
    display: grid;
    gap: 8px;
  }
  form.row {
    grid-template-columns: 1fr auto;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 40vh;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  li button {
    width: 100%;
    min-height: 44px;
    text-align: left;
    background: none;
    border: none;
  }
  li.hint {
    padding: 10px;
    margin: 0;
  }
  details {
    display: grid;
    gap: 8px;
  }
  details button {
    margin: 8px 8px 0 0;
  }
  summary {
    cursor: pointer;
    color: var(--muted);
  }
  .qr {
    display: grid;
    justify-items: center;
    padding: 12px 0;
  }
  .where {
    display: grid;
    gap: 2px;
    color: var(--muted);
    font-size: 13px;
  }
  progress {
    width: 100%;
  }
  .ok {
    color: #7bd88f;
  }
  .warn-text {
    color: #ff8f93;
  }
</style>
