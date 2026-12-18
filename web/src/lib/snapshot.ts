// PNG of the current image with a caption line and the measuring regions.

import type { Renderer } from './renderer'
import { toC, type Frame, type Stats } from './protocol'
import type { RegionView } from './Viewer.svelte'
import { saveBlob } from './save'

const SCALE = 4

export function snapshotPng(
  renderer: Renderer,
  frame: Frame,
  stats: Stats,
  opts: { flip: boolean; rotate: boolean; regions?: RegionView[]; name?: string },
) {
  const out = document.createElement('canvas')
  out.width = frame.width * SCALE
  out.height = frame.height * SCALE
  const ctx = out.getContext('2d')!
  ctx.save()
  ctx.translate(out.width / 2, out.height / 2)
  if (opts.rotate) ctx.rotate(Math.PI)
  if (opts.flip) ctx.scale(-1, 1)
  ctx.drawImage(renderer.canvas, -out.width / 2, -out.height / 2, out.width, out.height)
  ctx.restore()

  // Regions in view coordinates (same mapping as the viewer).
  const mx = opts.flip !== opts.rotate
  const vx = (x: number) => (mx ? frame.width - 1 - x : x)
  const vy = (y: number) => (opts.rotate ? frame.height - 1 - y : y)
  ctx.lineWidth = 3
  ctx.font = '600 20px ui-monospace, monospace'
  for (const g of opts.regions ?? []) {
    ctx.strokeStyle = g.color
    let lx: number, ly: number
    if (g.kind === 'spot') {
      const cx = (vx(g.x) + 0.5) * SCALE, cy = (vy(g.y) + 0.5) * SCALE
      ctx.beginPath()
      ctx.arc(cx, cy, (g.r + 1.5) * SCALE, 0, Math.PI * 2)
      ctx.stroke()
      lx = cx + (g.r + 2.5) * SCALE
      ly = cy
    } else {
      const x0 = Math.min(vx(g.x), vx(g.x + g.w - 1)), y0 = Math.min(vy(g.y), vy(g.y + g.h - 1))
      ctx.strokeRect(x0 * SCALE, y0 * SCALE, g.w * SCALE, g.h * SCALE)
      lx = (x0 + g.w) * SCALE + 6
      ly = y0 * SCALE + 12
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
  ctx.fillStyle = 'rgba(0,0,0,.6)'
  ctx.fillRect(0, out.height - 36, out.width, 36)
  ctx.fillStyle = '#fff'
  const t = new Date(frame.timeMs)
  ctx.fillText(
    `${t.toLocaleString('de-DE')}   max ${toC(stats.max.raw).toFixed(1)} °C   min ${toC(stats.min.raw).toFixed(1)} °C   Mitte ${toC(stats.center.raw).toFixed(1)} °C`,
    12,
    out.height - 11,
  )
  const stamp = t.toISOString().replace(/[:T]/g, '-').slice(0, 19)
  out.toBlob((b) => b && saveBlob(opts.name ?? `isotherm-${stamp}.png`, b), 'image/png')
}
