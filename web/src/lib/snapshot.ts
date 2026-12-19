// PNG of the current image with a caption line and the measuring regions.

import type { Renderer } from './renderer'
import { toC, type Frame, type Stats } from './protocol'
import type { RegionView } from './Viewer.svelte'
import { saveBlob } from './save'
import { orient, toView, viewRect, viewSize } from './orient'

const SCALE = 4

export function snapshotPng(
  renderer: Renderer,
  frame: Frame,
  stats: Stats,
  opts: {
    flip: boolean
    rotate: boolean
    /** Extra clockwise quarter turns, as in the viewer. */
    turn?: number
    regions?: RegionView[]
    name?: string
    /** Extra caption line, e.g. position and orientation. */
    info?: string
  },
) {
  const o = orient(opts.flip, opts.rotate, opts.turn ?? 0)
  const [vw, vh] = viewSize(frame.width, frame.height, o)
  const extra = opts.info ? 32 : 0
  const out = document.createElement('canvas')
  out.width = vw * SCALE
  out.height = vh * SCALE + extra
  const ctx = out.getContext('2d')!
  // The viewer canvas is already mirrored and turned (and has the camera overlay).
  ctx.drawImage(renderer.canvas, 0, 0, out.width, vh * SCALE)

  // Regions in view coordinates (same mapping as the viewer).
  ctx.lineWidth = 3
  ctx.font = '600 20px ui-monospace, monospace'
  for (const g of opts.regions ?? []) {
    ctx.strokeStyle = g.color
    let lx: number, ly: number
    if (g.kind === 'spot') {
      const [px, py] = toView(g.x, g.y, frame.width, frame.height, o)
      const cx = (px + 0.5) * SCALE, cy = (py + 0.5) * SCALE
      ctx.beginPath()
      ctx.arc(cx, cy, (g.r + 1.5) * SCALE, 0, Math.PI * 2)
      ctx.stroke()
      lx = cx + (g.r + 2.5) * SCALE
      ly = cy
    } else {
      const b = viewRect(g.x, g.y, g.w, g.h, frame.width, frame.height, o)
      ctx.strokeRect(b.x * SCALE, b.y * SCALE, b.w * SCALE, b.h * SCALE)
      lx = (b.x + b.w) * SCALE + 6
      ly = b.y * SCALE + 12
    }
    const text = `${g.label} ${g.value ?? ''}`.trim()
    const tw = ctx.measureText(text).width
    if (lx + tw + 12 > out.width) lx = out.width - tw - 12
    ctx.fillStyle = 'rgba(0,0,0,.6)'
    ctx.fillRect(lx - 4, ly - 14, tw + 8, 26)
    ctx.fillStyle = '#fff'
    ctx.fillText(text, lx, ly + 6)
  }

  ctx.font = '600 22px ui-monospace, monospace'
  if (opts.info) {
    ctx.fillStyle = '#000'
    ctx.fillRect(0, out.height - extra, out.width, extra)
    ctx.fillStyle = '#ccc'
    ctx.font = '500 18px ui-monospace, monospace'
    ctx.fillText(opts.info, 12, out.height - 9)
    ctx.font = '600 22px ui-monospace, monospace'
  }
  const base = out.height - extra
  ctx.fillStyle = 'rgba(0,0,0,.6)'
  ctx.fillRect(0, base - 36, out.width, 36)
  ctx.fillStyle = '#fff'
  const t = new Date(frame.timeMs)
  ctx.fillText(
    `${t.toLocaleString('de-DE')}   max ${toC(stats.max.raw).toFixed(1)} °C   min ${toC(stats.min.raw).toFixed(1)} °C   Mitte ${toC(stats.center.raw).toFixed(1)} °C`,
    12,
    base - 11,
  )
  const stamp = t.toISOString().replace(/[:T]/g, '-').slice(0, 19)
  out.toBlob((b) => b && saveBlob(opts.name ?? `isotherm-${stamp}.png`, b), 'image/png')
}
