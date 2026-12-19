<script lang="ts" module>
  export interface ChartSeries {
    label: string
    color: string
    values: (number | null)[]
    /** Optional min/max band drawn behind the line. */
    lo?: (number | null)[]
    hi?: (number | null)[]
  }
  export interface ChartMarker {
    t: number
    label: string
  }
</script>

<script lang="ts">
  // Values over time on one axis (°C unless `unit` says otherwise): lines with optional bands, markers,
  // a cursor for the current frame, hover crosshair with tooltip, click to seek.

  interface Props {
    times: number[]
    series: ChartSeries[]
    markers?: ChartMarker[]
    cursor?: number | null
    /** Highlighted time range (e.g. the analysed part). */
    range?: [number, number] | null
    height?: number
    /** Time axis as clock time instead of elapsed time. */
    clock?: boolean
    onseek?: (t: number) => void
    legend?: boolean
    unit?: string
    /** Elapsed time counts from here (default: the first sample). */
    origin?: number | null
    /** Time axis from/to (default: first to last sample). */
    domain?: [number, number] | null
  }
  let {
    times,
    series,
    markers = [],
    cursor = null,
    range = null,
    height = 180,
    clock = false,
    onseek,
    legend = true,
    unit = '°C',
    origin = null,
    domain = null,
  }: Props = $props()

  let canvas: HTMLCanvasElement
  let width = $state(0)
  let hoverX = $state<number | null>(null)

  const PAD = { l: 44, r: 10, t: 8, b: 22 }

  const bounds = $derived.by(() => {
    let lo = Infinity, hi = -Infinity
    for (const s of series) {
      for (const arr of [s.values, s.lo ?? [], s.hi ?? []])
        for (const v of arr) {
          if (v == null || !isFinite(v)) continue
          if (v < lo) lo = v
          if (v > hi) hi = v
        }
    }
    if (!isFinite(lo)) return { lo: 0, hi: 1 }
    const least = unit === '°C' ? 1 : Math.max(Math.abs(hi + lo) / 2000, 0.02)
    if (hi - lo < least) {
      const m = (hi + lo) / 2
      lo = m - least / 2
      hi = m + least / 2
    }
    const pad = (hi - lo) * 0.06
    return { lo: lo - pad, hi: hi + pad }
  })

  const t0 = $derived(domain?.[0] ?? times[0] ?? 0)
  const t1 = $derived(Math.max(domain?.[1] ?? times[times.length - 1] ?? 1, t0 + 1))
  const zero = $derived(origin ?? t0)
  /** Short sign for the axis; the full unit is in the tooltip. */
  const sign = $derived(unit.startsWith('°') ? '°' : '')
  const places = (v: number) => (unit === '°C' ? 2 : Math.abs(v) >= 100 ? 1 : Math.abs(v) >= 1 ? 2 : 3)

  const xOf = (t: number) => PAD.l + ((t - t0) / (t1 - t0)) * (width - PAD.l - PAD.r)
  const yOf = (v: number) => PAD.t + (1 - (v - bounds.lo) / (bounds.hi - bounds.lo)) * (height - PAD.t - PAD.b)
  const tOf = (x: number) => t0 + ((x - PAD.l) / Math.max(1, width - PAD.l - PAD.r)) * (t1 - t0)

  function niceStep(span: number, target: number) {
    const raw = span / target
    const p = Math.pow(10, Math.floor(Math.log10(raw)))
    const m = raw / p
    return (m < 1.5 ? 1 : m < 3.5 ? 2 : m < 7.5 ? 5 : 10) * p
  }

  function fmtT(t: number, step: number) {
    if (clock) return new Date(t).toLocaleTimeString('de-DE', step < 60000 ? {} : { hour: '2-digit', minute: '2-digit' })
    const s = Math.max(0, t - zero) / 1000
    const m = Math.floor(s / 60)
    const sec = s - m * 60
    return step < 1000 ? `${m}:${sec.toFixed(1).padStart(4, '0')}` : `${m}:${String(Math.round(sec)).padStart(2, '0')}`
  }

  function css(name: string) {
    return getComputedStyle(canvas).getPropertyValue(name).trim()
  }

  $effect(() => {
    if (!canvas || width <= 0) return
    // Track dependencies explicitly for redraws.
    void [times, series, markers, cursor, range, height, bounds, hoverX, t0, t1, zero]
    const dpr = window.devicePixelRatio || 1
    canvas.width = Math.round(width * dpr)
    canvas.height = Math.round(height * dpr)
    const ctx = canvas.getContext('2d')!
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, width, height)
    const muted = css('--muted') || '#8b929c'
    const grid = css('--line') || '#262a31'
    const text = css('--text') || '#e6e8eb'
    ctx.font = '11px ui-monospace, monospace'

    // Range highlight
    if (range) {
      ctx.fillStyle = 'rgba(255,255,255,0.04)'
      const a = Math.max(PAD.l, xOf(range[0])), b = Math.min(width - PAD.r, xOf(range[1]))
      ctx.fillRect(a, PAD.t, Math.max(1, b - a), height - PAD.t - PAD.b)
    }

    // Y grid and labels
    const ys = niceStep(bounds.hi - bounds.lo, Math.max(2, Math.floor((height - PAD.t - PAD.b) / 36)))
    ctx.strokeStyle = grid
    ctx.lineWidth = 1
    ctx.fillStyle = muted
    ctx.textAlign = 'right'
    ctx.textBaseline = 'middle'
    for (let v = Math.ceil(bounds.lo / ys) * ys; v <= bounds.hi; v += ys) {
      const y = Math.round(yOf(v)) + 0.5
      ctx.beginPath()
      ctx.moveTo(PAD.l, y)
      ctx.lineTo(width - PAD.r, y)
      ctx.stroke()
      ctx.fillText(`${+v.toFixed(ys < 0.02 ? 4 : 2)}${sign}`, PAD.l - 6, y)
    }

    // X labels
    if (times.length > 1) {
      const span = t1 - t0
      const steps = [...(clock ? [] : [100, 200, 500]), 1e3, 2e3, 5e3, 1e4, 15e3, 3e4, 6e4, 12e4, 3e5, 6e5, 9e5, 18e5, 36e5, 72e5]
      const target = Math.max(2, Math.floor((width - PAD.l - PAD.r) / 80))
      const xs = steps.find((s) => span / s <= target) ?? 36e5
      ctx.textAlign = 'center'
      ctx.textBaseline = 'top'
      const base = clock ? Math.ceil(t0 / xs) * xs : zero + Math.ceil((t0 - zero) / xs) * xs
      for (let t = base; t <= t1; t += xs) ctx.fillText(fmtT(t, xs), xOf(t), height - PAD.b + 6)
    }

    // Markers
    for (const m of markers) {
      if (m.t < t0 || m.t > t1) continue
      const x = Math.round(xOf(m.t)) + 0.5
      ctx.strokeStyle = 'rgba(240,138,36,0.55)'
      ctx.setLineDash([3, 3])
      ctx.beginPath()
      ctx.moveTo(x, PAD.t)
      ctx.lineTo(x, height - PAD.b)
      ctx.stroke()
      ctx.setLineDash([])
    }

    ctx.save()
    ctx.beginPath()
    ctx.rect(PAD.l, PAD.t, width - PAD.l - PAD.r, height - PAD.t - PAD.b)
    ctx.clip()
    for (const s of series) {
      // Band, one polygon per run without gaps
      if (s.lo && s.hi) {
        ctx.fillStyle = s.color + '2e'
        let seg: number[] = []
        const flush = () => {
          if (seg.length > 1) {
            ctx.beginPath()
            seg.forEach((i, k) => (k ? ctx.lineTo(xOf(times[i]), yOf(s.hi![i]!)) : ctx.moveTo(xOf(times[i]), yOf(s.hi![i]!))))
            for (let k = seg.length - 1; k >= 0; k--) ctx.lineTo(xOf(times[seg[k]]), yOf(s.lo![seg[k]]!))
            ctx.fill()
          }
          seg = []
        }
        for (let i = 0; i < times.length; i++) {
          if (s.lo[i] == null || s.hi[i] == null) flush()
          else seg.push(i)
        }
        flush()
      }
      // Line, broken at gaps
      ctx.strokeStyle = s.color
      ctx.lineWidth = 2
      ctx.lineJoin = 'round'
      ctx.beginPath()
      let pen = false
      for (let i = 0; i < times.length; i++) {
        const v = s.values[i]
        if (v == null) {
          pen = false
          continue
        }
        const x = xOf(times[i]), y = yOf(v)
        if (pen) ctx.lineTo(x, y)
        else ctx.moveTo(x, y)
        pen = true
      }
      ctx.stroke()
    }
    ctx.restore()

    // Cursor (current frame)
    if (cursor != null && cursor >= t0 && cursor <= t1) {
      const x = Math.round(xOf(cursor)) + 0.5
      ctx.strokeStyle = text
      ctx.lineWidth = 1.5
      ctx.beginPath()
      ctx.moveTo(x, PAD.t)
      ctx.lineTo(x, height - PAD.b)
      ctx.stroke()
    }
    // Hover crosshair
    if (hoverX != null) {
      ctx.strokeStyle = muted
      ctx.lineWidth = 1
      ctx.beginPath()
      ctx.moveTo(hoverX + 0.5, PAD.t)
      ctx.lineTo(hoverX + 0.5, height - PAD.b)
      ctx.stroke()
    }
  })

  /** Index of the sample nearest to time t (times are sorted). */
  function nearest(t: number) {
    let a = 0, b = times.length - 1
    while (b - a > 1) {
      const m = (a + b) >> 1
      if (times[m] < t) a = m
      else b = m
    }
    return Math.abs(times[a] - t) <= Math.abs(times[b] - t) ? a : b
  }

  const hover = $derived.by(() => {
    if (hoverX == null || times.length === 0) return null
    const i = nearest(tOf(hoverX))
    return {
      i,
      x: xOf(times[i]),
      t: times[i],
      rows: series.map((s) => ({ label: s.label, color: s.color, v: s.values[i] })),
      marker: markers.find((m) => Math.abs(xOf(m.t) - hoverX!) < 4),
    }
  })

  function move(e: PointerEvent) {
    const r = canvas.getBoundingClientRect()
    const x = e.clientX - r.left
    hoverX = x >= PAD.l && x <= width - PAD.r ? x : null
    if (e.buttons === 1 && hoverX != null) onseek?.(tOf(hoverX))
  }
  function down(e: PointerEvent) {
    const r = canvas.getBoundingClientRect()
    const x = e.clientX - r.left
    if (x >= PAD.l && x <= width - PAD.r) onseek?.(tOf(x))
  }
</script>

<div class="chart">
  {#if legend && series.length > 1}
    <div class="legend">
      {#each series as s (s.label)}
        <span><i style:background={s.color}></i>{s.label}</span>
      {/each}
    </div>
  {/if}
  <div class="plot" bind:clientWidth={width} style:height="{height}px">
    <canvas
      bind:this={canvas}
      style:width="{width}px"
      style:height="{height}px"
      onpointermove={move}
      onpointerdown={down}
      onpointerleave={() => (hoverX = null)}
      class:seekable={!!onseek}
    ></canvas>
    {#if hover}
      <div class="tip" class:left={hover.x > width * 0.65} style:left="{hover.x}px">
        <time>{clock ? new Date(hover.t).toLocaleTimeString('de-DE') : fmtT(hover.t, 100)}</time>
        {#each hover.rows as r (r.label)}
          <div><i style:background={r.color}></i>{r.label}<b>{r.v == null ? '–' : `${r.v.toFixed(places(r.v))} ${unit}`}</b></div>
        {/each}
        {#if hover.marker}<div class="mk">◆ {hover.marker.label}</div>{/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .chart {
    display: grid;
    gap: 4px;
    min-width: 0;
  }
  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: 12px;
    color: var(--text);
  }
  .legend i,
  .tip i {
    display: inline-block;
    width: 10px;
    height: 3px;
    border-radius: 2px;
    margin-right: 5px;
    vertical-align: middle;
  }
  .plot {
    position: relative;
    min-width: 0;
  }
  canvas {
    display: block;
    touch-action: none;
  }
  canvas.seekable {
    cursor: pointer;
  }
  .tip {
    position: absolute;
    top: 6px;
    transform: translateX(10px);
    pointer-events: none;
    background: rgb(15 17 20 / 0.94);
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 5px 8px;
    font-size: 12px;
    white-space: nowrap;
    z-index: 2;
  }
  .tip.left {
    transform: translateX(calc(-100% - 10px));
  }
  .tip time {
    color: var(--muted);
    font: 11px var(--mono);
  }
  .tip b {
    font: 500 12px var(--mono);
    margin-left: 10px;
    float: right;
  }
  .tip .mk {
    color: var(--accent);
  }
</style>
