<script lang="ts">
  // A group of options: folds in the side column (wide window), or is the
  // content of a tab (phone). Opened and closed by the user only.
  import type { Snippet } from 'svelte'
  import { untrack } from 'svelte'
  import { layout, rememberOpen, wasOpen } from './layout.svelte'

  interface Props {
    id: string
    title: string
    /** The tab it belongs to on phones, and the one shown. */
    tab: string
    current: string
    /** Open in the side column until the user decides otherwise. */
    open?: boolean
    children: Snippet
  }
  let { id, title, tab, current, open: byDefault = true, children }: Props = $props()

  let open = $state(untrack(() => wasOpen(id, byDefault)))
</script>

{#if layout.phone}
  {#if tab === current}
    <section>
      <h2>{title}</h2>
      {@render children()}
    </section>
  {/if}
{:else}
  <details
    bind:open
    ontoggle={(e) => {
      const now = e.currentTarget.open
      if (now !== wasOpen(id, byDefault)) rememberOpen(id, now)
    }}
  >
    <summary>{title}</summary>
    {@render children()}
  </details>
{/if}

<style>
  section {
    display: grid;
    gap: 12px;
    padding: 14px 0 18px;
  }
  section + :global(section) {
    border-top: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    font-size: 17px;
  }
</style>
