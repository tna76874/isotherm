<script lang="ts">
  // "Flämmchen", the friendly flame that hosts the game.
  interface Props {
    mood?: 'happy' | 'wow' | 'sleepy'
    size?: string
  }
  let { mood = 'happy', size = '12vh' }: Props = $props()
</script>

<svg viewBox="0 0 100 120" style:height={size} class="mascot {mood}" aria-hidden="true">
  <defs>
    <linearGradient id="flame" x1="0" y1="1" x2="0" y2="0">
      <stop offset="0" stop-color="#ff4d2e" />
      <stop offset="0.55" stop-color="#ff9b2f" />
      <stop offset="1" stop-color="#ffd23a" />
    </linearGradient>
  </defs>
  <path
    d="M50 4 C62 26 88 40 88 74 C88 100 70 116 50 116 C30 116 12 100 12 74 C12 56 22 46 30 36 C32 48 38 54 44 56 C40 38 42 20 50 4 Z"
    fill="url(#flame)"
    stroke="#fff"
    stroke-width="3"
  />
  <ellipse cx="50" cy="86" rx="22" ry="20" fill="#ffe9a8" opacity="0.65" />
  {#if mood === 'sleepy'}
    <path d="M34 74 q6 5 12 0 M54 74 q6 5 12 0" stroke="#2a1300" stroke-width="3.5" fill="none" stroke-linecap="round" />
  {:else}
    <ellipse cx="40" cy="74" rx="5" ry={mood === 'wow' ? 7 : 6} fill="#2a1300" />
    <ellipse cx="60" cy="74" rx="5" ry={mood === 'wow' ? 7 : 6} fill="#2a1300" />
    <circle cx="42" cy="71.5" r="1.8" fill="#fff" />
    <circle cx="62" cy="71.5" r="1.8" fill="#fff" />
  {/if}
  <circle cx="30" cy="86" r="5" fill="#ff6b8a" opacity="0.6" />
  <circle cx="70" cy="86" r="5" fill="#ff6b8a" opacity="0.6" />
  {#if mood === 'wow'}
    <ellipse cx="50" cy="94" rx="6" ry="7" fill="#2a1300" />
  {:else}
    <path d="M40 89 q10 10 20 0" stroke="#2a1300" stroke-width="3.5" fill="none" stroke-linecap="round" />
  {/if}
</svg>

<style>
  .mascot {
    display: inline-block;
    filter: drop-shadow(0 6px 14px rgb(255 120 40 / 0.5));
    animation: bob 2.2s ease-in-out infinite;
    transform-origin: 50% 100%;
  }
  .mascot.wow {
    animation: jump 0.6s ease-in-out infinite;
  }
  @keyframes bob {
    50% {
      transform: translateY(-4%) scaleY(1.04) rotate(-2deg);
    }
  }
  @keyframes jump {
    50% {
      transform: translateY(-12%) scale(1.05);
    }
  }
</style>
