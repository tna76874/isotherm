<script lang="ts">
  import { onMount } from 'svelte'
  import { Renderer, type CameraOverlay } from './renderer'
  import { orient, toSensor, toView, viewSize, viewRect as orientRect } from './orient'
  import { lut, cssGradient } from './palettes'
  import { toC, type Frame, type Stats } from './protocol'
  import { scaleTicks, squeezed, type Scale } from './colorrange'
  import type { Region } from './regions'
  import type { Gesture } from './realign'
  import type { Snippet } from 'svelte'

  export interface RegionView extends Region {
    /** Text next to the region, e.g. the current temperature. */
    value?: string
  }

  interface Props {
    frame: Frame | null
    stats: Stats | null
    colors: Scale
    palette: string
    smooth: boolean
    flip: boolean
    rotate: boolean
    /** Extra clockwise quarter turns (from the phone's orientation). */
    turn?: number
    /** Phone camera laid over the thermal image. */
    camera?: CameraOverlay | null
    showSpots: boolean
    renderer?: Renderer | null
    regions?: RegionView[]
    selected?: string | null
    /** Drawing tool: click places a spot, drag draws an area. */
    tool?: 'spot' | 'rect' | null
    oncreate?: (shape: { kind: 'spot' | 'rect'; x: number; y: number; w: number; h: number }) => void
    onselect?: (id: string | null) => void
    /** Hide the colour scale (e.g. in the game). */
    scale?: boolean
    /** More than 1: zoomed out, the camera picture also shows around the thermal image. */
    stage?: number
    /** Set while aligning: the camera picture is dragged, zoomed (wheel, two fingers) and turned. */
    ongesture?: ((g: Gesture) => void) | null
    /** Two fingers move, zoom and turn the camera picture at any time. */
    onpinch?: ((g: Gesture) => void) | null
    /** Swiping up/down in the right half fades: called with the change, −1..1. */
    onfade?: ((by: number) => void) | null
    children?: Snippet
  }
  let {
    frame,
    stats,
    colors,
    palette,
    smooth,
    flip,
    rotate,
    turn = 0,
    camera = null,
    showSpots,
    renderer = $bindable(null),
    regions = [],
    selected = null,
    tool = null,
    oncreate,
    onselect,
    scale = true,
    stage = 1,
    ongesture = null,
    onpinch = null,
    onfade = null,
    children,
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

  const o = $derived(orient(flip, rotate, turn))

  $effect(() => {
    if (renderer && frame) renderer.draw(frame.raw, frame.width, frame.height, colors, smooth, o, camera, stage)
  })

  // Sensor size, and size of the image as shown (swapped when turned by 90°).
  const sw = $derived(frame?.width ?? 256)
  const sh = $derived(frame?.height ?? 192)
  const w = $derived(viewSize(sw, sh, o)[0])
  const h = $derived(viewSize(sw, sh, o)[1])

  /** Sensor -> view coordinates. */
  function view(x: number, y: number): [number, number] {
    return toView(x, y, sw, sh, o)
  }

  /** Sensor pixel under the pointer, or null outside the image. */
  function sensorAt(e: PointerEvent): { x: number; y: number } | null {
    const r = wrap.getBoundingClientRect()
    const vx = Math.floor(((e.clientX - r.left) / r.width) * w)
    const vy = Math.floor(((e.clientY - r.top) / r.height) * h)
    if (vx < 0 || vy < 0 || vx >= w || vy >= h) return null
    const [x, y] = toSensor(vx, vy, sw, sh, o)
    return { x, y }
  }

  let drag = $state<{ a: { x: number; y: number }; b: { x: number; y: number } } | null>(null)

  // Aligning: one finger or the mouse moves, two fingers also zoom and turn,
  // Shift + drag turns, the wheel zooms.
  const fingers = new Map<number, [number, number]>()
  /** Pointer in pixels of the thermal image on screen. */
  function stagePoint(e: MouseEvent): { at: [number, number]; w: number; h: number } {
    const r = wrap.getBoundingClientRect()
    const gw = r.width / stage, gh = r.height / stage
    return { at: [e.clientX - r.left - (r.width - gw) / 2, e.clientY - r.top - (r.height - gh) / 2], w: gw, h: gh }
  }
  function gestureMove(e: PointerEvent) {
    const was = fingers.get(e.pointerId)
    if (!was) return
    const { at, w: gw, h: gh } = stagePoint(e)
    fingers.set(e.pointerId, at)
    const other = [...fingers].find(([id]) => id !== e.pointerId)?.[1]
    if (other) {
      // The resting finger is the pivot: what is under both fingers stays there.
      const a = [was[0] - other[0], was[1] - other[1]], b = [at[0] - other[0], at[1] - other[1]]
      const la = Math.hypot(a[0], a[1]), lb = Math.hypot(b[0], b[1])
      if (la < 10 || lb < 10) return
      ;(ongesture ?? onpinch)?.({ w: gw, h: gh, at: other, k: lb / la, rot: Math.atan2(a[0] * b[1] - a[1] * b[0], a[0] * b[0] + a[1] * b[1]) })
    } else if (e.shiftKey) {
      const c: [number, number] = [gw / 2, gh / 2]
      const a = [was[0] - c[0], was[1] - c[1]], b = [at[0] - c[0], at[1] - c[1]]
      ongesture?.({ w: gw, h: gh, at: c, rot: Math.atan2(a[0] * b[1] - a[1] * b[0], a[0] * b[0] + a[1] * b[1]) })
    } else ongesture?.({ w: gw, h: gh, at, by: [at[0] - was[0], at[1] - was[1]] })
  }
  function onWheel(e: WheelEvent) {
    if (!ongesture) return
    e.preventDefault()
    const px = e.deltaY * (e.deltaMode === 1 ? 16 : 1)
    ongesture({ ...stagePoint(e), k: Math.exp(-Math.max(-200, Math.min(200, px)) * 0.0008) })
  }

  // Outside aligning: one finger (or the mouse) in the right half, up or down,
  // fades; a second finger makes it an alignment until all are lifted.
  let swipe: { id: number; y: number; x: number; on: boolean } | null = null
  let fading = $state(false)
  function liveDown(e: PointerEvent): boolean {
    if (!onpinch && !onfade) return false
    if (e.button !== 0 || fingers.size >= 2) return true
    fingers.set(e.pointerId, stagePoint(e).at)
    if (fingers.size === 2) {
      swipe = null
      fading = false
      if (onpinch) for (const id of fingers.keys()) wrap.setPointerCapture(id)
      return true
    }
    const r = wrap.getBoundingClientRect()
    if (onfade && e.clientX > r.left + r.width / 2) swipe = { id: e.pointerId, x: e.clientX, y: e.clientY, on: false }
    return false
  }
  function liveMove(e: PointerEvent): boolean {
    if (fingers.size === 2) {
      if (onpinch) gestureMove(e)
      return true
    }
    if (!swipe || swipe.id !== e.pointerId) return false
    const dy = e.clientY - swipe.y
    if (!swipe.on) {
      if (Math.abs(dy) < 8 || Math.abs(dy) < Math.abs(e.clientX - swipe.x)) return false
      swipe.on = true
      fading = true
      wrap.setPointerCapture(e.pointerId)
    }
    onfade?.(-dy / (wrap.clientHeight * 0.7))
    swipe.y = e.clientY
    return true
  }

  function onMove(e: PointerEvent) {
    if (ongesture) {
      hover = null
      gestureMove(e)
      return
    }
    if (!tool && liveMove(e)) {
      hover = null
      return
    }
    hover = sensorAt(e)
    if (drag && hover) drag = { a: drag.a, b: hover }
  }

  function onDown(e: PointerEvent) {
    if (ongesture) {
      if (e.button !== 0 || fingers.size >= 2) return
      wrap.setPointerCapture(e.pointerId)
      fingers.set(e.pointerId, stagePoint(e).at)
      return
    }
    if (!tool && liveDown(e)) return
    const p = sensorAt(e)
    if (!p) return
    if (tool) {
      wrap.setPointerCapture(e.pointerId)
      drag = { a: p, b: p }
      return
    }
    // Select the region under the pointer, if any.
    const hit = [...regions].reverse().find((g) =>
      g.kind === 'spot'
        ? (p.x - g.x) ** 2 + (p.y - g.y) ** 2 <= (g.r + 3) ** 2
        : p.x >= g.x - 1 && p.x <= g.x + g.w && p.y >= g.y - 1 && p.y <= g.y + g.h,
    )
    onselect?.(hit?.id ?? null)
  }

  function release(e: PointerEvent) {
    fingers.delete(e.pointerId)
    if (swipe?.id === e.pointerId) swipe = null
    fading = false
  }
  function onUp(e: PointerEvent) {
    release(e)
    if (!drag || !tool) return
    const { a, b } = drag
    drag = null
    const x = Math.min(a.x, b.x), y = Math.min(a.y, b.y)
    const dw = Math.abs(a.x - b.x) + 1, dh = Math.abs(a.y - b.y) + 1
    if (tool === 'rect' && dw >= 3 && dh >= 3) oncreate?.({ kind: 'rect', x, y, w: dw, h: dh })
    else if (tool === 'spot' || (dw < 3 && dh < 3)) oncreate?.({ kind: 'spot', x: a.x, y: a.y, w: 1, h: 1 })
  }

  /** Screen-space box (in view pixels) of a sensor-space rectangle. */
  function viewRect(x: number, y: number, rw: number, rh: number) {
    return orientRect(x, y, rw, rh, sw, sh, o)
  }

  const hoverC = $derived(hover && frame ? toC(frame.raw[hover.y * frame.width + hover.x]) : null)

  // Fit the image into the available space, keeping the sensor aspect ratio.
  let boxW = $state(0)
  let boxH = $state(0)
  const fit = $derived.by(() => {
    const availW = Math.max(0, boxW - (scale ? 64 : 0))
    const k = Math.min(availW / w, boxH / h)
    return { width: Math.floor(w * k), height: Math.floor(h * k) }
  })

</script>

<div class="viewer" bind:clientWidth={boxW} bind:clientHeight={boxH}>
  <div
    class="frame"
    bind:this={wrap}
    style:width="{fit.width}px"
    style:height="{fit.height}px"
    onpointermove={onMove}
    onpointerdown={onDown}
    onpointerup={onUp}
    onpointercancel={(e) => {
      drag = null
      release(e)
    }}
    onwheel={onWheel}
    onpointerleave={(e) => {
      hover = null
      if (!wrap.hasPointerCapture(e.pointerId)) release(e)
    }}
    class:drawing={!!tool}
    class:aligning={!!ongesture}
    role="img"
    aria-label="Wärmebild"
  >
    <canvas bind:this={canvas}></canvas>
    {#if error}
      <div class="overlay-msg">{error}</div>
    {:else if !frame}
      <div class="overlay-msg">Warte auf Bilddaten …</div>
    {/if}
    {#if fading && camera}
      <div class="fader"><span>Kamera</span><div><i style:height="{camera.strength * 100}%"></i></div><span>Wärme</span></div>
    {/if}
    {#if stage > 1}
      <div class="thermal-edge" style:inset="{(1 - 1 / stage) * 50}%"></div>
    {:else}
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
      {#each regions as g (g.id)}
        {#if g.kind === 'spot'}
          {@const p = view(g.x, g.y)}
          <circle class="region" class:sel={g.id === selected} style:stroke={g.color} cx={p[0] + 0.5} cy={p[1] + 0.5} r={g.r + 1.5} />
          <circle class="dot" style:fill={g.color} cx={p[0] + 0.5} cy={p[1] + 0.5} r="0.8" />
        {:else}
          {@const b = viewRect(g.x, g.y, g.w, g.h)}
          <rect class="region" class:sel={g.id === selected} style:stroke={g.color} x={b.x} y={b.y} width={b.w} height={b.h} />
        {/if}
      {/each}
      {#if drag}
        {@const b = viewRect(Math.min(drag.a.x, drag.b.x), Math.min(drag.a.y, drag.b.y), Math.abs(drag.a.x - drag.b.x) + 1, Math.abs(drag.a.y - drag.b.y) + 1)}
        <rect class="draft" x={b.x} y={b.y} width={b.w} height={b.h} />
      {/if}
      {#if hover}
        {@const p = view(hover.x, hover.y)}
        <rect class="hover" x={p[0]} y={p[1]} width="1" height="1" />
      {/if}
    </svg>
    {#each regions as g (g.id)}
      {@const p = g.kind === 'spot' ? view(g.x, g.y) : (() => { const b = viewRect(g.x, g.y, g.w, g.h); return [b.x + b.w, b.y] })()}
      <span
        class="tag region-tag"
        class:left={p[0] > w * 0.8}
        style:left="{((p[0] + (g.kind === 'spot' ? g.r + 2 : 0)) / w) * 100}%"
        style:top="{(p[1] / h) * 100}%"
        style:border-color={g.color}
        >{g.label}{#if g.value}&nbsp;<b>{g.value}</b>{/if}</span
      >
    {/each}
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
    {/if}
  </div>
  {@render children?.()}
  {#if scale}
  <div
    class="scale"
    style:height="{fit.height}px"
    title={squeezed(colors)
      ? `Üblicher Bereich ${toC(colors.a).toFixed(1)} bis ${toC(colors.b).toFixed(1)} °C gleichmäßig, Heißeres und Kälteres gestaucht`
      : undefined}
  >
    <div class="bar" style:background={cssGradient(palette)}></div>
    <div class="labels">
      {#each scaleTicks(colors) as tk, i (i)}
        <span class:knee={tk.knee} style:bottom="{tk.t * 100}%">{toC(tk.v).toFixed(toC(tk.v) >= 100 ? 0 : 1)}</span>
      {/each}
    </div>
  </div>
  {/if}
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
  .frame.aligning {
    cursor: move;
  }
  .fader {
    position: absolute;
    z-index: 2;
    right: 12px;
    top: 15%;
    height: 70%;
    display: grid;
    grid-template-rows: auto 1fr auto;
    justify-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 600;
    text-shadow: 0 0 4px #000, 0 0 4px #000;
    pointer-events: none;
  }
  .fader div {
    position: relative;
    width: 10px;
    border-radius: 5px;
    background: rgb(0 0 0 / 0.5);
    outline: 1px solid rgb(255 255 255 / 0.6);
    overflow: hidden;
  }
  .fader i {
    position: absolute;
    inset: auto 0 0;
    background: #fff;
  }
  .thermal-edge {
    position: absolute;
    outline: 2px solid #fff;
    pointer-events: none;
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
  .region {
    fill: none;
    stroke-width: 2;
    vector-effect: non-scaling-stroke;
    filter: drop-shadow(0 0 1px #000);
  }
  .region.sel {
    stroke-width: 3.5;
  }
  .dot {
    stroke: none;
  }
  .draft {
    fill: rgb(255 255 255 / 0.1);
    stroke: #fff;
    stroke-dasharray: 4 3;
    stroke-width: 1.5;
    vector-effect: non-scaling-stroke;
  }
  .frame.drawing {
    cursor: cell;
  }
  .region-tag {
    border-left: 3px solid;
    transform: translate(6px, -50%);
    font-weight: 500;
  }
  .region-tag.left {
    transform: translate(calc(-100% - 6px), -50%);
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
  /* The squeezed parts begin here: a line across the bar. */
  .labels .knee::before {
    content: '';
    position: absolute;
    right: calc(100% + 4px);
    top: 50%;
    width: 16px;
    border-top: 2px solid #fff;
    box-shadow: 0 0 2px #000;
  }
  .labels span {
    position: absolute;
    left: 0;
    transform: translateY(50%);
  }
</style>
