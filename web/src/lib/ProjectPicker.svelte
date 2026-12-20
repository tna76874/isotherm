<script lang="ts">
  // Which projects a measurement belongs to: one checkbox per project known
  // here, plus those the measurement names that this device does not know.
  import type { ProjectRef } from './api'
  import { cloud, cloudReady, endpointName, projectName, saveProject } from './nextcloud.svelte'

  let { value, onchange, disabled = false }: { value: ProjectRef[]; onchange: (p: ProjectRef[]) => void; disabled?: boolean } = $props()

  const s = $derived(cloud.state)
  const known = $derived(s?.projects ?? [])
  const unknown = $derived(value.filter((p) => !known.some((k) => k.id === p.id)))
  const has = (id: string) => value.some((p) => p.id === id)
  function toggle(p: ProjectRef, on: boolean) {
    onchange(on ? [...value.filter((v) => v.id !== p.id), { id: p.id, name: p.name }] : value.filter((v) => v.id !== p.id))
  }

  let newName = $state('')
  async function create() {
    const name = newName.trim()
    if (!name || !s?.default) return
    const id = await saveProject({ name, endpoint: s.default })
    if (id) {
      newName = ''
      toggle({ id, name }, true)
    }
  }
</script>

<div class="projects">
  {#each known as p (p.id)}
    <label class="check">
      <input type="checkbox" checked={has(p.id)} {disabled} onchange={(e) => toggle(p, e.currentTarget.checked)} />
      {p.name}
      {#if s && s.endpoints.length > 1}<small>→ {endpointName(s, p.endpoint)}</small>{/if}
    </label>
  {/each}
  {#each unknown as p (p.id)}
    <label class="check" title="Von einem anderen Gerät; hier nicht eingerichtet">
      <input type="checkbox" checked {disabled} onchange={(e) => toggle(p, e.currentTarget.checked)} />
      {projectName(p)} <small>(unbekannt)</small>
    </label>
  {/each}
  {#if cloudReady()}
    <form class="row" onsubmit={(e) => (e.preventDefault(), create())}>
      <input bind:value={newName} placeholder="Neues Projekt" {disabled} />
      <button type="submit" disabled={disabled || cloud.busy || !newName.trim()}>Anlegen</button>
    </form>
    {#if !value.length && s?.default}
      <p class="hint">Ohne Projekt: in den Standard-Speicherort „{endpointName(s, s.default)}“.</p>
    {/if}
  {:else if !known.length && !unknown.length}
    <p class="hint">Projekte gibt es, sobald unter ☁ Nextcloud ein Speicherort eingerichtet ist.</p>
  {/if}
</div>

<style>
  .projects {
    display: grid;
    gap: 6px;
  }
  small {
    color: var(--muted);
  }
  .row {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 8px;
  }
  .hint {
    margin: 0;
  }
</style>
