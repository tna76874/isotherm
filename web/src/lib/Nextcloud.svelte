<script lang="ts">
  // Nextcloud: accounts, the folders measurements go to ("Speicherorte"),
  // projects (each with one Speicherort), this device, and how the sync is doing.
  import { onMount } from 'svelte'
  import Qr from './Qr.svelte'
  import QrScan from './QrScan.svelte'
  import {
    cancelLogin,
    cloud,
    cloudText,
    endpointName,
    folders,
    hostName,
    link,
    loadCloud,
    login,
    newFolder,
    removeEndpoint,
    removeHost,
    removeProject,
    saveEndpoint,
    saveProject,
    serverName,
    setCloud,
    setDefault,
    syncNow,
    type Endpoint,
    type Folders,
  } from './nextcloud.svelte'
  import { device, loadDevice, setDevice } from './device.svelte'
  import { openExternal } from './save'

  const SUGGESTED = 'Isotherm'
  const s = $derived(cloud.state)

  /** What is shown: the overview, logging in to an account, or a Speicherort being set up. */
  let view = $state<'main' | 'login' | 'endpoint'>('main')
  let scanning = $state(false)
  let typed = $state(false)
  let server = $state('')

  onMount(() => {
    loadCloud()
    loadDevice()
    const t = setInterval(loadCloud, 1500)
    return () => clearInterval(t)
  })
  // First time: straight to logging in, then to choosing a folder.
  let hostsBefore = -1
  $effect(() => {
    if (!s) return
    const n = s.hosts.length
    if (hostsBefore === -1 && n === 0) view = 'login'
    if (hostsBefore !== -1 && n > hostsBefore && view === 'login') {
      // The new account: set up a Speicherort in it, if there is none yet.
      if (!s.endpoints.length) editEndpoint(null, s.hosts[s.hosts.length - 1].id)
      else view = 'main'
    }
    hostsBefore = n
  })

  // --- logging in -------------------------------------------------------------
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
  function addHost(prefill = '') {
    server = prefill
    typed = !!prefill
    scanning = false
    cloud.error = ''
    view = 'login'
  }

  // --- a Speicherort ------------------------------------------------------------
  let ep = $state<{ id: string; name: string; host: string }>({ id: '', name: '', host: '' })
  let here = $state<Folders | null>(null)
  let folderError = $state('')
  let newName = $state('')
  /** Until the next folder is shown, nothing may be created in or picked from the old one. */
  let loading = $state(false)
  function editEndpoint(e: Endpoint | null, host = '') {
    ep = { id: e?.id ?? '', name: e?.name ?? '', host: e?.host ?? (host || s?.hosts[0]?.id || '') }
    here = null
    view = 'endpoint'
    const start = e?.folder ?? ''
    go(start).then(() => {
      // The folder may be gone: then from the top.
      if (!here && start) go('')
    })
  }
  async function go(path: string) {
    folderError = ''
    loading = true
    try {
      here = await folders(ep.host, path)
    } catch (e) {
      folderError = (e as Error).message
    }
    loading = false
  }
  function otherHost(id: string) {
    ep.host = id
    here = null
    go('')
  }
  async function create() {
    const name = newName.trim().replaceAll('/', '-')
    if (!name || !here || loading) return
    folderError = ''
    loading = true
    try {
      here = await newFolder(ep.host, here.path ? `${here.path}/${name}` : name)
      newName = ''
    } catch (e) {
      folderError = (e as Error).message
    }
    loading = false
  }
  async function take(folder: string) {
    if ((await saveEndpoint({ id: ep.id, name: ep.name, host: ep.host, folder })) !== null) view = 'main'
  }
  const up = (p: string) => p.split('/').slice(0, -1).join('/')
  const label = (p: string) => p || 'Alle Dateien'

  // --- projects ---------------------------------------------------------------
  let projectName = $state('')
  let projectEndpoint = $state('')
  async function addProject() {
    const endpoint = projectEndpoint || s?.default || ''
    if ((await saveProject({ name: projectName, endpoint })) !== null) projectName = ''
  }

  // --- this device ------------------------------------------------------------
  let devName = $state('')
  let devOperator = $state('')
  let devLoaded = false
  $effect(() => {
    if (device.settings && !devLoaded) {
      devLoaded = true
      devName = device.settings.name
      devOperator = device.settings.operator
    }
  })
  function saveDevice() {
    if (!device.settings || (devName === device.settings.name && devOperator === device.settings.operator)) return
    setDevice({ name: devName, operator: devOperator })
  }

  const confirmRemoveHost = (id: string) => {
    const n = s?.endpoints.filter((e) => e.host === id).length ?? 0
    const text = `Dieses Konto entfernen?${n ? `\n\nSeine ${n === 1 ? 'Speicherort wird' : `${n} Speicherorte werden`} mit entfernt; Projekte dort gehen in den Standard-Speicherort.` : ''}\n\nDie Messungen bleiben auf dem Gerät und in der Nextcloud.`
    if (confirm(text)) removeHost(id)
  }
  const confirmRemoveEndpoint = (e: Endpoint) => {
    const n = s?.projects.filter((p) => p.endpoint === e.id).length ?? 0
    const text = `Speicherort „${e.name}“ entfernen?${n ? `\n\n${n === 1 ? 'Sein Projekt geht' : `Seine ${n} Projekte gehen`} in den Standard-Speicherort.` : ''}\n\nDie Messungen bleiben auf dem Gerät und in der Nextcloud.`
    if (confirm(text)) removeEndpoint(e.id)
  }
</script>

<div class="cloud">
  {#if !s}
    <p class="hint">Einen Moment …</p>
  {:else if view === 'login'}
    <!-- Logging in to an account ---------------------------------------------->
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
      {#if !s.hosts.length}
        <p>Deine Messungen liegen dann auf allen Geräten und in der Nextcloud, ohne dass du etwas tun musst.</p>
      {:else}
        <p><b>Weiteres Nextcloud-Konto</b> – auf einem anderen Server oder mit einem anderen Benutzer.</p>
      {/if}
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
      {#if s.hosts.length}<button onclick={() => (view = 'main')}>Zurück</button>{/if}
    {/if}
  {:else if view === 'endpoint'}
    <!-- A Speicherort: account and folder ------------------------------------->
    <p><b>{ep.id ? 'Speicherort ändern' : 'Neuer Speicherort'}</b></p>
    {#if s.hosts.length > 1}
      <label
        >Konto
        <select value={ep.host} onchange={(e) => otherHost(e.currentTarget.value)}>
          {#each s.hosts as h (h.id)}<option value={h.id}>{h.user} auf {serverName(h.server)}</option>{/each}
        </select>
      </label>
    {:else}
      <p class="hint">{hostName(s, ep.host)}</p>
    {/if}
    <label>Name <input bind:value={ep.name} placeholder="wie der Ordner" /></label>
    {#if !ep.id && !s.endpoints.length && here && !here.path}
      <button class="primary" onclick={() => take(SUGGESTED)} disabled={cloud.busy || loading}>Ordner „{SUGGESTED}“ verwenden</button>
      <p class="hint">Oder einen anderen Ordner wählen. Was dort schon liegt, kommt auch auf dieses Gerät.</p>
    {/if}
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
    <button onclick={() => (view = 'main')}>Zurück</button>
  {:else}
    <!-- Overview ------------------------------------------------------------->
    {@const t = cloudText(s)}
    <p class={t.kind === 'bad' ? 'warn-text' : t.kind === 'ok' ? 'ok' : ''}>{t.kind === 'ok' ? '✓ ' : ''}{t.text}</p>
    {#if s.current}
      <progress max={s.current.total || 1} value={s.current.done}></progress>
      <p class="hint">{s.current.file}</p>
    {/if}
    {#if s.endpoints.length}
      <label class="check"><input type="checkbox" checked={s.auto} onchange={(e) => setCloud({ auto: e.currentTarget.checked })} /> Automatisch abgleichen</label>
      <label class="check"
        ><input type="checkbox" checked={s.download} onchange={(e) => setCloud({ download: e.currentTarget.checked })} /> Messungen anderer Geräte auf dieses Gerät laden</label
      >
      {#if s.metered !== null}
        <label class="check"><input type="checkbox" checked={s.wifi_only} onchange={(e) => setCloud({ wifi_only: e.currentTarget.checked })} /> Nur im WLAN (empfohlen)</label>
        {#if !s.wifi_only}<p class="warn-text">Messungen sind oft mehrere GB groß und verbrauchen dann mobile Daten.</p>{/if}
      {/if}
      <button class="primary" onclick={() => syncNow()} disabled={cloud.busy || !!s.current || s.waiting_wifi}>Jetzt abgleichen</button>
    {/if}

    <section>
      <h4>Speicherorte</h4>
      <p class="hint">Ordner in einer Nextcloud. Messungen ohne Projekt kommen in den Standard-Speicherort (★).</p>
      {#each s.endpoints as e (e.id)}
        <div class="item" class:bad={!!e.error}>
          <div class="what">
            <b>{e.default ? '★ ' : ''}{e.name}</b>
            <span>{hostName(s, e.host)} · 📁 {e.folder}</span>
            {#if e.error}<span class="warn-text">{e.error}</span>{/if}
          </div>
          <div class="do">
            {#if !e.default}<button class="link-btn" onclick={() => setDefault(e.id)} disabled={cloud.busy} title="Für Messungen ohne Projekt">★ Standard</button>{/if}
            <button class="link-btn" onclick={() => editEndpoint(e)}>ändern</button>
            <button class="link-btn" onclick={() => confirmRemoveEndpoint(e)} disabled={cloud.busy}>entfernen</button>
          </div>
        </div>
      {:else}
        <p class="hint">Noch keiner.</p>
      {/each}
      {#if s.hosts.length}<button onclick={() => editEndpoint(null)}>+ Speicherort</button>{/if}
    </section>

    {#if s.endpoints.length}
      <section>
        <h4>Projekte</h4>
        <p class="hint">Eine Messung kann zu mehreren Projekten gehören; sie kommt in den Speicherort jedes ihrer Projekte.</p>
        {#each s.projects as p (p.id)}
          <div class="item">
            <div class="what"><b>{p.name}</b></div>
            <div class="do">
              <select value={p.endpoint} onchange={(e) => saveProject({ id: p.id, name: p.name, endpoint: e.currentTarget.value })} disabled={cloud.busy} title="Speicherort des Projekts">
                {#if !p.endpoint}<option value="">–</option>{/if}
                {#each s.endpoints as e (e.id)}<option value={e.id}>→ {e.name}</option>{/each}
              </select>
              <button
                class="link-btn"
                onclick={() => {
                  const n = prompt('Neuer Name des Projekts', p.name)
                  if (n?.trim()) saveProject({ id: p.id, name: n, endpoint: p.endpoint })
                }}>umbenennen</button
              >
              <button
                class="link-btn"
                onclick={() => confirm(`Projekt „${p.name}“ entfernen? Die Messungen bleiben, wo sie sind.`) && removeProject(p.id)}
                disabled={cloud.busy}>entfernen</button
              >
            </div>
          </div>
        {:else}
          <p class="hint">Noch keine.</p>
        {/each}
        <form class="row3" onsubmit={(e) => (e.preventDefault(), addProject())}>
          <input bind:value={projectName} placeholder="Neues Projekt" />
          <select bind:value={projectEndpoint} title="Speicherort des Projekts">
            <option value="">→ {s.default ? endpointName(s, s.default) : '–'} (Standard)</option>
            {#each s.endpoints.filter((e) => !e.default) as e (e.id)}<option value={e.id}>→ {e.name}</option>{/each}
          </select>
          <button type="submit" disabled={cloud.busy || !projectName.trim()}>Anlegen</button>
        </form>
      </section>
    {/if}

    <section>
      <h4>Nextcloud-Konten</h4>
      {#each s.hosts as h (h.id)}
        <div class="item" class:bad={h.locked}>
          <div class="what">
            <b>{serverName(h.server)}</b>
            <span>{h.user}</span>
            {#if h.locked}<span class="warn-text">Die Nextcloud lässt Isotherm nicht mehr hinein.</span>{/if}
          </div>
          <div class="do">
            {#if h.locked}<button class="link-btn" onclick={() => addHost(h.server)}>neu anmelden</button>{/if}
            <button class="link-btn" onclick={() => confirmRemoveHost(h.id)} disabled={cloud.busy}>entfernen</button>
          </div>
        </div>
      {/each}
      <button onclick={() => addHost()}>+ Konto</button>
    </section>

    <section>
      <h4>Dieses Gerät</h4>
      <p class="hint">Wird in jeder neuen Messung vermerkt, damit man später sieht, woher sie stammt.</p>
      {#if device.settings}
        <label>Gerätename <input bind:value={devName} placeholder={device.settings.default_name} onblur={saveDevice} maxlength="80" /></label>
        <label>Wer misst <input bind:value={devOperator} placeholder="Name (optional)" onblur={saveDevice} maxlength="80" autocomplete="name" /></label>
        <p class="hint small">
          {device.settings.info.model ? `${device.settings.info.model} · ` : ''}{device.settings.info.os} · Isotherm {device.settings.info.app} · Geräte-ID {device.settings.id}
        </p>
        {#if device.error}<p class="warn-text">{device.error}</p>{/if}
      {/if}
    </section>

    {#if s.endpoints.length}
      <details>
        <summary>Mehr</summary>
        <p class="hint">
          In der Nextcloud ist jede Messung ein Ordner mit einzelnen Dateien. Die großen Aufnahmen werden nur einmal übertragen, danach nur noch, was sich geändert hat.
          „Vom Gerät löschen“ bei einer Messung löscht sie nur hier; sie bleibt in der Nextcloud und lässt sich wieder laden.
        </p>
        <button onclick={() => syncNow(true)} disabled={cloud.busy}>Alles neu vergleichen</button>
      </details>
    {/if}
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
  form.row3 {
    grid-template-columns: minmax(0, 1fr) auto;
  }
  form.row3 input {
    grid-column: 1 / -1;
  }
  section {
    display: grid;
    gap: 8px;
    border-top: 1px solid var(--line);
    padding-top: 12px;
  }
  section > button {
    justify-self: start;
  }
  h4 {
    margin: 0;
    font-size: 14px;
  }
  .item {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    align-items: center;
    justify-content: space-between;
    padding: 6px 8px;
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  .item.bad {
    border-color: #ff8f93;
  }
  .what {
    display: grid;
    gap: 2px;
    min-width: 0;
  }
  .what span {
    color: var(--muted);
    font-size: 13px;
    overflow-wrap: anywhere;
  }
  .do {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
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
  .small {
    font-size: 12px;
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
