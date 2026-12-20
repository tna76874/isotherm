<script lang="ts">
  // The projects new measurements of this device belong to: one line, opened
  // to choose. Kept on the server (device.json), so a measurement started by
  // remote control gets them too.
  import { onMount } from 'svelte'
  import ProjectPicker from './ProjectPicker.svelte'
  import { device, loadDevice, setDevice } from './device.svelte'
  import { cloudAvailable, cloudReady, loadCloud, projectName } from './nextcloud.svelte'

  let choosing = $state(false)

  onMount(() => {
    loadDevice()
    loadCloud()
  })
  const chosen = $derived(device.settings?.projects ?? [])
</script>

{#if cloudAvailable() && device.settings && (cloudReady() || chosen.length)}
  <div class="newprojects">
    <button class="link-btn" onclick={() => (choosing = !choosing)} title="Zu welchen Projekten neue Messungen gehören">
      ▣ {chosen.length ? chosen.map(projectName).join(', ') : 'Kein Projekt'} · {choosing ? 'fertig' : 'ändern'}
    </button>
    {#if choosing}
      <ProjectPicker value={chosen} onchange={(projects) => setDevice({ projects })} />
    {/if}
    {#if device.error}<p class="warn-text">{device.error}</p>{/if}
  </div>
{/if}

<style>
  .newprojects {
    display: grid;
    gap: 8px;
    text-align: left;
  }
  .newprojects > button {
    justify-self: start;
    overflow-wrap: anywhere;
  }
  .warn-text {
    color: #ff8f93;
    margin: 0;
  }
</style>
