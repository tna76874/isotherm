<script lang="ts">
  import { onMount } from 'svelte'
  import { Renderer } from './renderer'
  import { lut, cssGradient } from './palettes'
  import { toC, type Frame, type Stats } from './protocol'

  interface Props {
    frame: Frame | null
    stats: Stats | null
    lo: number
    hi: number
    palette: string
    smooth: boolean
    flip: boolean
    rotate: boolean
    showSpots: boolean
    renderer?: Renderer | null
  }
  let {
    frame,
    stats,
    lo,
    hi,
    palette,
    smooth,
    flip,
    rotate,
    showSpots,
    renderer = $bindable(null),
  }: Props = $props()

  let canvas: HTMLCanvasElement
  let wrap: HTMLDivElement
  let error = $state('')
  let hover = $state<{ x: number; y: number } | null>(null)

  onMount(() => {
    try {
      renderer = new Renderer(canvas)
    } catch (e) {
      error = String(e)
    }
  })

  $effect(() => {
    renderer?.setPalette(lut(palette))
  })

  $effect(() => {
    if (renderer && frame) renderer.draw(frame.raw, frame.width, frame.height, lo, hi, smooth)
  })

  const w = $derived(frame?.width ?? 256)
  const h = $derived(frame?.height ?? 192)

  // Sensor -> screen coordinates (and back: the mapping is its own inverse).
  function view(x: number, y: number): [number, number] {
    const mx = flip !== rotate
    return [mx ? w - 1 - x : x, rotate ? h - 1 - y : y]
  }

  function onMove(e: PointerEvent) {
    const r = wrap.getBoundingClientRect()
    const vx = Math.floor(((e.clientX - r.left) / r.width) * w)
    const vy = Math.floor(((e.clientY - r.top) / r.height) * h)
    if (vx < 0 || vy < 0 || vx >= w || vy >= h) return (hover = null)
    const [x, y] = view(vx, vy)
    hover = { x, y }
  }

  const hoverC = $derived(hover && frame ? toC(frame.raw[hover.y * frame.width + hover.x]) : null)

  function ticks(lo: number, hi: number) {
    const a = toC(lo), b = toC(hi)
    return [0, 0.25, 0.5, 0.75, 1].map((t) => ({ t, c: a + (b - a) * t }))
  }

  // Fit the image into the available space, keeping the sensor aspect ratio.
  let boxW = $state(0)
  let boxH = $state(0)
  const fit = $derived.by(() => {
    const availW = Math.max(0, boxW - 64)
    const scale = Math.min(availW / w, boxH / h)
    return { width: Math.floor(w * scale), height: Math.floor(h * scale) }
  })

  const canvasTransform = $derived(
    [flip ? 'scaleX(-1)' : '', rotate ? 'rotate(180deg)' : ''].join(' ').trim() || 'none',
  )
</script>

<div class="viewer" bind:clientWidth={boxW} bind:clientHeight={boxH}>
  <div
    class="frame"
    bind:this={wrap}
    style:width="{fit.width}px"
    style:height="{fit.height}px"
    onpointermove={onMove}
    onpointerleave={() => (hover = null)}
    role="img"
    aria-label="Wärmebild"
  >
    <canvas bind:this={canvas} style:transform={canvasTransform}></canvas>
    {#if error}
      <div class="overlay-msg">{error}</div>
    {:else if !frame}
      <div class="overlay-msg">Warte auf Bilddaten …</div>
    {/if}
    <svg viewBox="0 0 {w} {h}" preserveAspectRatio="none">
      {#if stats && showSpots}
        {@const c = view(stats.center.x, stats.center.y)}
        <g class="cross">
          <line x1={c[0] - 6} y1={c[1]} x2={c[0] + 6} y2={c[1]} />
          <line x1={c[0]} y1={c[1] - 6} x2={c[0]} y2={c[1] + 6} />
        </g>
        {#each [{ s: stats.max, cls: 'hot' }, { s: stats.min, cls: 'cold' }] as m (m.cls)}
          {@const p = view(m.s.x, m.s.y)}
          <circle class={m.cls} cx={p[0] + 0.5} cy={p[1] + 0.5} r="4" />
        {/each}
      {/if}
      {#if hover}
        {@const p = view(hover.x, hover.y)}
        <rect class="hover" x={p[0]} y={p[1]} width="1" height="1" />
      {/if}
    </svg>
    {#if stats && showSpots}
      {@const pmax = view(stats.max.x, stats.max.y)}
      {@const pmin = view(stats.min.x, stats.min.y)}
      <span class="tag hot" class:left={pmax[0] > w * 0.8} class:down={pmax[1] < h * 0.08} class:up={pmax[1] > h * 0.92} style:left="{(pmax[0] / w) * 100}%" style:top="{(pmax[1] / h) * 100}%"
        >{toC(stats.max.raw).toFixed(1)}°</span
      >
      <span class="tag cold" class:left={pmin[0] > w * 0.8} class:down={pmin[1] < h * 0.08} class:up={pmin[1] > h * 0.92} style:left="{(pmin[0] / w) * 100}%" style:top="{(pmin[1] / h) * 100}%"
        >{toC(stats.min.raw).toFixed(1)}°</span
      >
    {/if}
    {#if hover && hoverC !== null}
      {@const p = view(hover.x, hover.y)}
      <span class="tag probe" class:left={p[0] > w * 0.8} class:down={p[1] < h * 0.12} style:left="{(p[0] / w) * 100}%" style:top="{(p[1] / h) * 100}%"
        >{hoverC.toFixed(1)} °C</span
      >
    {/if}
  </div>
  <div class="scale" style:height="{fit.height}px">
    <div class="bar" style:background={cssGradient(palette)}></div>
    <div class="labels">
      {#each ticks(lo, hi) as tk (tk.t)}
        <span style:bottom="{tk.t * 100}%">{tk.c.toFixed(1)}</span>
      {/each}
    </div>
  </div>
</div>

<style>
  .viewer {
    display: flex;
    gap: 10px;
    align-items: center;
    width: 100%;
    height: 100%;
    min-height: 0;
    justify-content: center;
  }
  .frame {
    position: relative;
    flex: none;
    background: #000;
    border-radius: 6px;
    overflow: hidden;
    touch-action: none;
    cursor: crosshair;
  }
  canvas,
  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
  }
  svg {
    pointer-events: none;
  }
  .cross line {
    stroke: #fff;
    stroke-width: 0.8;
    vector-effect: non-scaling-stroke;
  }
  circle {
    fill: none;
    stroke-width: 1.5;
    vector-effect: non-scaling-stroke;
  }
  circle.hot {
    stroke: #fff;
  }
  circle.cold {
    stroke: #7fd4ff;
  }
  rect.hover {
    fill: none;
    stroke: #fff;
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
  }
  .tag {
    position: absolute;
    transform: translate(8px, -50%);
    font: 600 12px/1 var(--mono);
    padding: 3px 5px;
    border-radius: 4px;
    background: rgb(0 0 0 / 0.6);
    color: #fff;
    pointer-events: none;
    white-space: nowrap;
  }
  .tag.left {
    transform: translate(calc(-100% - 8px), -50%);
  }
  .tag.down {
    transform: translate(8px, 6px);
  }
  .tag.up {
    transform: translate(8px, calc(-100% - 6px));
  }
  .tag.left.down {
    transform: translate(calc(-100% - 8px), 6px);
  }
  .tag.left.up {
    transform: translate(calc(-100% - 8px), calc(-100% - 6px));
  }
  .tag.cold {
    color: #9fdcff;
  }
  .tag.probe {
    transform: translate(10px, -130%);
  }
  .tag.probe.left {
    transform: translate(calc(-100% - 10px), -130%);
  }
  .tag.probe.down {
    transform: translate(10px, 40%);
  }
  .tag.probe.left.down {
    transform: translate(calc(-100% - 10px), 40%);
  }
  .tag.probe {
    background: rgb(255 255 255 / 0.9);
    color: #111;
  }
  .overlay-msg {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: var(--muted);
    font-size: 14px;
  }
  .scale {
    display: flex;
    gap: 6px;
    width: 54px;
    flex: none;
  }
  .bar {
    width: 12px;
    border-radius: 3px;
  }
  .labels {
    position: relative;
    flex: 1;
    font: 11px/1 var(--mono);
    color: var(--muted);
  }
  .labels span {
    position: absolute;
    left: 0;
    transform: translateY(50%);
  }
</style>
