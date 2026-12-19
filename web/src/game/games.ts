// The mini-games. Each runs for a fixed time, reads the body masks from the
// vision step and awards points per player. Coordinates are grid cells
// (64x48 for the usual sensor); drawing gets the pixel size of a cell.

import { hottestIn, type Vision, type Zone } from './vision'
import type { Sound } from './sound'

export interface Player {
  name: string
  color: string
  score: number
  /** Points in the current game. */
  round: number
  zone: Zone
  /** Short verdict shown after the round. */
  note: string
}

export interface Ctx {
  players: Player[]
  gw: number
  gh: number
  /** Seconds since the game started. */
  t: number
  sound: Sound
  /** Floating text at a grid position. */
  popup(text: string, gx: number, gy: number, color?: string): void
  /** Big banner in the middle of the screen. */
  say(text: string, seconds?: number): void
}

export interface MiniGame {
  id: string
  title: string
  tagline: string
  howto: string
  duration: number
  /** Short live instruction shown at the top while playing. */
  status?(c: Ctx): string
  start(c: Ctx): void
  update(c: Ctx, v: Vision, dt: number): void
  draw(g: CanvasRenderingContext2D, c: Ctx, v: Vision, cell: number): void
}

const pick = <T>(a: T[]): T => a[Math.floor(Math.random() * a.length)]
const clamp = (v: number, a: number, b: number) => Math.max(a, Math.min(b, v))

function award(c: Ctx, p: Player, pts: number, gx: number, gy: number) {
  p.round += pts
  // Scores never drop below zero: losing points should sting a little, not hurt.
  p.score = Math.max(0, p.score + pts)
  c.popup(`${pts > 0 ? '+' : ''}${pts}`, gx, gy, pts > 0 ? p.color : '#ff5a5a')
}

// ---------------------------------------------------------------------------
// 1. Schneeflocken: melt flakes with body heat, spare the penguins.

type Flake = { x: number; y: number; vy: number; ph: number; kind: 'flake' | 'gold' | 'penguin'; zone: number; dead: number }

export function snowflakes(): MiniGame {
  let flakes: Flake[] = []
  let spawn = 0
  const zoneOf = (c: Ctx, x: number) => c.players.findIndex((p) => x >= p.zone.x0 && x < p.zone.x1)
  return {
    id: 'snow',
    title: 'Schneeflocken-Schmelze',
    tagline: 'Ihr seid die Heizung! ☀️',
    howto: 'Es schneit! Fangt die Schneeflocken mit eurem warmen Körper und lasst sie schmelzen. Goldene Sterne geben extra viele Punkte. Aber passt auf die Pinguine auf – die mögen es lieber kalt!',
    duration: 30,
    status: () => '❄️ fangen  ·  ⭐ extra Punkte  ·  🐧 ausweichen',
    start() {
      flakes = []
      spawn = 0
    },
    update(c, v, dt) {
      spawn -= dt
      if (spawn <= 0) {
        spawn = clamp(0.55 - c.t * 0.012, 0.18, 1) / Math.max(1, c.players.length * 0.8)
        const r = Math.random()
        flakes.push({
          x: 2 + Math.random() * (c.gw - 4),
          y: -2,
          vy: 5 + Math.random() * 4 + c.t * 0.15,
          ph: Math.random() * 6,
          kind: r < 0.12 ? 'gold' : r < 0.27 ? 'penguin' : 'flake',
          zone: -1,
          dead: 0,
        })
      }
      for (const f of flakes) {
        if (f.dead) {
          f.dead += dt
          continue
        }
        f.y += f.vy * dt
        f.ph += dt * 3
        const x = clamp(Math.round(f.x + Math.sin(f.ph) * 0.8), 0, c.gw - 1)
        const y = Math.floor(f.y)
        if (y < 0 || y >= c.gh) continue
        if (!v.mask[y * c.gw + x]) continue
        const zi = zoneOf(c, x)
        if (zi < 0) continue
        f.dead = 0.001
        f.zone = zi
        const p = c.players[zi]
        if (f.kind === 'penguin') {
          award(c, p, -6, x, y)
          c.sound.fail()
          if (Math.random() < 0.5) c.say(pick(['Huch, ein Pinguin! 🐧', 'Der Pinguin wollte nur spielen!', 'Pinguin-Alarm! 🐧', 'Vorsicht, Pinguine mögen es kalt!']), 1.2)
        } else {
          award(c, p, f.kind === 'gold' ? 6 : 2, x, y)
          f.kind === 'gold' ? c.sound.bonus() : c.sound.pop()
        }
      }
      flakes = flakes.filter((f) => (f.dead ? f.dead < 0.4 : f.y < c.gh + 3))
    },
    draw(g, _c, _v, cell) {
      for (const f of flakes) {
        const x = (f.x + Math.sin(f.ph) * 0.8 + 0.5) * cell
        const y = (f.y + 0.5) * cell
        const s = cell * 1.6
        g.save()
        g.translate(x, y)
        if (f.dead) {
          g.globalAlpha = 1 - f.dead / 0.4
          g.scale(1 + f.dead * 3, 1 + f.dead * 3)
        }
        if (f.kind === 'penguin') drawPenguin(g, s)
        else drawFlake(g, s, f.kind === 'gold' ? '#ffd23a' : '#e9f6ff', f.ph)
        g.restore()
      }
    },
  }
}

function drawFlake(g: CanvasRenderingContext2D, s: number, color: string, rot: number) {
  g.rotate(rot * 0.3)
  g.strokeStyle = color
  g.lineWidth = Math.max(2, s * 0.12)
  g.lineCap = 'round'
  g.shadowColor = color
  g.shadowBlur = s * 0.6
  for (let k = 0; k < 6; k++) {
    g.rotate(Math.PI / 3)
    g.beginPath()
    g.moveTo(0, 0)
    g.lineTo(0, -s)
    g.moveTo(0, -s * 0.55)
    g.lineTo(s * 0.25, -s * 0.8)
    g.moveTo(0, -s * 0.55)
    g.lineTo(-s * 0.25, -s * 0.8)
    g.stroke()
  }
}

function drawPenguin(g: CanvasRenderingContext2D, s: number) {
  g.fillStyle = '#111'
  g.strokeStyle = '#fff'
  g.lineWidth = 2
  g.beginPath()
  g.ellipse(0, 0, s * 0.7, s, 0, 0, Math.PI * 2)
  g.fill()
  g.stroke()
  g.fillStyle = '#fff'
  g.beginPath()
  g.ellipse(0, s * 0.2, s * 0.45, s * 0.7, 0, 0, Math.PI * 2)
  g.fill()
  g.fillStyle = '#ff9d1c'
  g.beginPath()
  g.moveTo(-s * 0.18, -s * 0.35)
  g.lineTo(s * 0.18, -s * 0.35)
  g.lineTo(0, -s * 0.12)
  g.fill()
  g.fillStyle = '#fff'
  for (const dx of [-0.22, 0.22]) {
    g.beginPath()
    g.arc(dx * s, -s * 0.55, s * 0.12, 0, Math.PI * 2)
    g.fill()
  }
  g.fillStyle = '#000'
  for (const dx of [-0.22, 0.22]) {
    g.beginPath()
    g.arc(dx * s, -s * 0.55, s * 0.06, 0, Math.PI * 2)
    g.fill()
  }
}

// ---------------------------------------------------------------------------
// 2. Figuren: fill a silhouette with your body (hole-in-the-wall).

/** Capsules [x1, y1, x2, y2, radius] in a box of width 0.75 × height; y from head (0) to feet (1). */
type Pose = { name: string; parts: number[][] }
const R = 0.06
const HEAD = [0.5, 0.11, 0.5, 0.11, 0.085]
const TORSO = [0.5, 0.2, 0.5, 0.55, 0.1]
const LEGS = [
  [0.5, 0.55, 0.4, 0.97, R],
  [0.5, 0.55, 0.6, 0.97, R],
]
const POSES: Pose[] = [
  { name: 'Der Stern', parts: [HEAD, TORSO, [0.5, 0.28, 0.08, 0.1, R], [0.5, 0.28, 0.92, 0.1, R], [0.5, 0.55, 0.18, 0.97, R], [0.5, 0.55, 0.82, 0.97, R]] },
  { name: 'Hurra!', parts: [HEAD, TORSO, [0.5, 0.26, 0.3, 0.0, R], [0.5, 0.26, 0.7, 0.0, R], ...LEGS] },
  { name: 'Der Flamingo', parts: [HEAD, TORSO, [0.5, 0.28, 0.05, 0.28, R], [0.5, 0.28, 0.95, 0.28, R], [0.5, 0.55, 0.5, 0.97, R], [0.5, 0.55, 0.72, 0.68, R], [0.72, 0.68, 0.55, 0.78, R]] },
  { name: 'Die Teekanne', parts: [HEAD, TORSO, [0.5, 0.27, 0.26, 0.42, R], [0.26, 0.42, 0.42, 0.52, R], [0.5, 0.27, 0.8, 0.27, R], [0.8, 0.27, 0.92, 0.12, R], ...LEGS] },
  { name: 'Disco-Fieber', parts: [HEAD, TORSO, [0.5, 0.27, 0.85, 0.0, R], [0.5, 0.27, 0.22, 0.55, R], [0.5, 0.55, 0.32, 0.97, R], [0.5, 0.55, 0.62, 0.97, R]] },
  { name: 'Der Roboter', parts: [HEAD, TORSO, [0.5, 0.27, 0.15, 0.27, R], [0.15, 0.27, 0.15, 0.08, R], [0.5, 0.27, 0.85, 0.27, R], [0.85, 0.27, 0.85, 0.48, R], ...LEGS] },
  { name: 'Die Hocke', parts: [[0.5, 0.5, 0.5, 0.5, 0.09], [0.5, 0.6, 0.5, 0.82, 0.13], [0.5, 0.75, 0.3, 0.97, R], [0.5, 0.75, 0.7, 0.97, R]] },
]

function segDist(px: number, py: number, s: number[]) {
  const [x1, y1, x2, y2] = s
  const dx = x2 - x1, dy = y2 - y1
  const l = dx * dx + dy * dy
  const t = l ? clamp(((px - x1) * dx + (py - y1) * dy) / l, 0, 1) : 0
  return Math.hypot(px - (x1 + t * dx), py - (y1 + t * dy))
}

function poseMask(pose: Pose, z: Zone, gw: number, gh: number): Uint8Array {
  const m = new Uint8Array(gw * gh)
  const boxW = Math.min(z.x1 - z.x0, gh * 0.75)
  const bx = (z.x0 + z.x1) / 2 - boxW / 2
  for (let y = 0; y < gh; y++)
    for (let x = z.x0; x < z.x1; x++) {
      // Normalised coordinates; radius in units of height.
      const nx = (x + 0.5 - bx) / boxW, ny = (y + 0.5) / gh
      const inside = pose.parts.some((s) => segDist(nx * (boxW / gh), ny, [s[0] * (boxW / gh), s[1], s[2] * (boxW / gh), s[3]]) <= s[4])
      if (inside) m[y * gw + x] = 1
    }
  return m
}

export function poses(): MiniGame {
  const PER = 7
  let order: Pose[] = []
  let idx = -1
  let masks: Uint8Array[] = []
  let iou: number[] = []
  let best: number[] = []
  return {
    id: 'pose',
    title: 'Mach die Figur!',
    tagline: 'Passt ihr in die Form? 🤸',
    howto: 'Gleich erscheint eine lustige Figur. Stellt euch genau so hin, dass ihr sie mit eurem Körper ausfüllt!',
    duration: PER * 3,
    status: () => (idx >= 0 ? `Figur ${idx + 1}/3: ${order[idx].name}` : ''),
    start(c) {
      order = [...POSES].sort(() => Math.random() - 0.5).slice(0, 3)
      idx = -1
      iou = c.players.map(() => 0)
      best = c.players.map(() => 0)
    },
    update(c, v) {
      const i = Math.min(2, Math.floor(c.t / PER))
      if (i !== idx) {
        if (idx >= 0) finish(c)
        idx = i
        masks = c.players.map((p) => poseMask(order[idx], p.zone, c.gw, c.gh))
        best = c.players.map(() => 0)
        c.sound.whoosh()
        c.say(order[idx].name, 1.5)
      }
      c.players.forEach((p, k) => {
        let inter = 0, uni = 0
        const m = masks[k]
        for (let y = 0; y < c.gh; y++)
          for (let x = p.zone.x0; x < p.zone.x1; x++) {
            const j = y * c.gw + x
            if (m[j] && v.mask[j]) inter++
            if (m[j] || v.mask[j]) uni++
          }
        const now = uni ? inter / uni : 0
        iou[k] += (now - iou[k]) * 0.15
        // Score counts only after a short settle time per pose.
        if (c.t - idx * PER > 1.5) best[k] = Math.max(best[k], iou[k])
      })
      if (c.t >= PER * 3 - 0.05 && idx === 2) {
        finish(c)
        idx = 3
      }
    },
    draw(g, c, v, cell) {
      if (idx < 0 || idx > 2) return
      c.players.forEach((p, k) => {
        const m = masks[k]
        for (let y = 0; y < c.gh; y++)
          for (let x = p.zone.x0; x < p.zone.x1; x++) {
            const j = y * c.gw + x
            if (m[j]) {
              g.fillStyle = v.mask[j] ? p.color + 'b0' : 'rgba(255,255,255,0.28)'
              g.fillRect(x * cell, y * cell, cell, cell)
            } else if (v.mask[j]) {
              g.fillStyle = 'rgba(255,60,60,0.25)'
              g.fillRect(x * cell, y * cell, cell, cell)
            }
          }
        // Match meter
        const pct = Math.round(iou[k] * 100)
        const x = ((p.zone.x0 + p.zone.x1) / 2) * cell
        g.font = `800 ${cell * 3}px system-ui, 'Spiel-Emoji', sans-serif`
        g.textAlign = 'center'
        g.fillStyle = '#fff'
        g.strokeStyle = '#000'
        g.lineWidth = cell * 0.4
        g.strokeText(`${pct}%`, x, c.gh * cell - cell * 1.5)
        g.fillText(`${pct}%`, x, c.gh * cell - cell * 1.5)
      })
    },
  }

  function finish(c: Ctx) {
    c.players.forEach((p, k) => {
      const pts = Math.round(best[k] * 50)
      const cx = (p.zone.x0 + p.zone.x1) / 2
      award(c, p, pts, cx, c.gh * 0.4)
      if (best[k] > 0.55) c.sound.bonus()
    })
    const top = Math.max(...best)
    c.say(top > 0.6 ? pick(['Super! 🌟', 'Wie gegossen!', 'Wow, perfekt!']) : top > 0.35 ? pick(['Gut gemacht!', 'Fast geschafft!', 'Schon richtig gut!']) : pick(['Lustige Figur! 😄', 'Kreativ!', 'Beim nächsten Mal klappt’s!']), 1.4)
  }
}

// ---------------------------------------------------------------------------
// 3. Stopptanz: dance while the music plays, freeze when it stops.

export function freezeDance(): MiniGame {
  let phases: { until: number; dance: boolean }[] = []
  let current = -1
  let caught: number[] = []
  let still: boolean[] = []
  let flash: number[] = []
  let acc: number[] = []
  return {
    id: 'freeze',
    title: 'Stopptanz',
    tagline: 'Tanzen – und … EINFRIEREN! 🧊',
    howto: 'Wenn die Musik spielt, tanzt so wild ihr könnt! Wenn die Musik stoppt, werdet ihr ganz schnell zur Statue. Nicht wackeln!',
    duration: 32,
    status: () => (phases[current]?.dance ? '🎵 TANZEN! 🎵' : '🧊 STOPP! Ganz still!'),
    start(c) {
      phases = []
      let t = 0
      let dance = true
      while (t < 32) {
        t += dance ? 4 + Math.random() * 3.5 : 2.5 + Math.random() * 1.5
        phases.push({ until: Math.min(32, t), dance })
        dance = !dance
      }
      current = -1
      caught = c.players.map(() => 0)
      still = c.players.map(() => true)
      flash = c.players.map(() => 0)
      acc = c.players.map(() => 0)
    },
    update(c, v, dt) {
      const i = phases.findIndex((p) => c.t < p.until)
      if (i !== current && i >= 0) {
        // End of a freeze: bonus for everyone who held still.
        if (current >= 0 && !phases[current].dance)
          c.players.forEach((p, k) => {
            if (still[k]) award(c, p, 8, (p.zone.x0 + p.zone.x1) / 2, c.gh * 0.3)
          })
        current = i
        if (phases[i].dance) {
          c.sound.startMusic()
          c.say(pick(['Tanzen! 💃', 'Musik! 🎵', 'Los, bewegt euch!', 'Party! 🎉']), 1)
        } else {
          c.sound.stopMusic()
          c.sound.tick()
          c.say(pick(['STOPP! ✋', 'EINFRIEREN! 🧊', 'Statue!', 'Ganz still!']), 1)
          still = c.players.map(() => true)
          caught = c.players.map(() => -0.6) // a moment to come to a halt
        }
      }
      const dancing = phases[current]?.dance ?? true
      c.players.forEach((p, k) => {
        const z = v.zones[k]
        flash[k] = Math.max(0, flash[k] - dt)
        if (!z || z.cells < 15) return
        if (dancing) {
          acc[k] += clamp(z.wiggle / 0.25, 0, 1) * dt * 4
          if (acc[k] >= 2) {
            award(c, p, 2, z.cx ?? (p.zone.x0 + p.zone.x1) / 2, (z.top ?? 10) - 2)
            acc[k] -= 2
          }
        } else {
          caught[k] += dt
          if (caught[k] > 0 && z.wiggle > 0.12) {
            still[k] = false
            award(c, p, -3, z.cx ?? (p.zone.x0 + p.zone.x1) / 2, (z.top ?? 10) - 2)
            c.sound.fail()
            flash[k] = 0.4
            caught[k] = -0.5
            c.say(pick(['Hoppla, gewackelt!', 'Ich hab dich gesehen! 👀', 'Wackelpudding! 🍮', 'Psst … ganz still!']), 0.9)
          }
        }
      })
      if (c.t >= 31.9) c.sound.stopMusic()
    },
    draw(g, c, _v, cell) {
      const dancing = phases[current]?.dance ?? true
      c.players.forEach((p, k) => {
        const x0 = p.zone.x0 * cell, w = (p.zone.x1 - p.zone.x0) * cell, h = c.gh * cell
        if (!dancing) {
          g.strokeStyle = 'rgba(127,212,255,0.8)'
          g.lineWidth = cell * 0.6
          g.strokeRect(x0 + cell * 0.3, cell * 0.3, w - cell * 0.6, h - cell * 0.6)
        }
        if (flash[k] > 0) {
          g.fillStyle = `rgba(255,40,40,${flash[k]})`
          g.fillRect(x0, 0, w, h)
        }
      })
      if (dancing) {
        // Disco lights
        const t = performance.now() / 1000
        for (let i = 0; i < 6; i++) {
          g.fillStyle = `hsla(${(t * 90 + i * 60) % 360}, 90%, 60%, 0.12)`
          g.beginPath()
          g.arc(((Math.sin(t * 1.3 + i) + 1) / 2) * c.gw * cell, ((Math.cos(t * 0.9 + i * 2) + 1) / 2) * c.gh * cell, cell * 8, 0, Math.PI * 2)
          g.fill()
        }
      }
    },
  }
}

// ---------------------------------------------------------------------------
// 4. Riesig & Winzig: take up as much or as little room as possible.

export function bigSmall(): MiniGame {
  const CALIB = 2.5
  const STEP = 5
  const cmds = ['big', 'small', 'big', 'small'] as const
  let ref: number[] = []
  let samples: number[][] = []
  let cmd = -1
  const status = (c: Ctx) => (c.t < CALIB ? 'Ganz normal hinstellen …' : cmds[cmd] === 'big' ? '🦒 RIESIG machen!' : '🐭 WINZIG machen!')
  return {
    id: 'bigsmall',
    title: 'Riesig & Winzig',
    tagline: 'Groß wie eine Giraffe, klein wie eine Maus 🦒🐭',
    howto: 'Stellt euch erst ganz normal hin. Bei RIESIG macht ihr euch so groß und breit wie eine Giraffe. Bei WINZIG so klein wie eine Maus. Aber im Bild bleiben!',
    duration: CALIB + STEP * cmds.length,
    status,
    start(c) {
      ref = c.players.map(() => 0)
      samples = c.players.map(() => [])
      cmd = -1
    },
    update(c, v) {
      if (c.t < CALIB) {
        c.players.forEach((_, k) => (ref[k] = Math.max(ref[k] * 0.9 + (v.zones[k]?.cells ?? 0) * 0.1, 1)))
        return
      }
      const i = Math.min(cmds.length - 1, Math.floor((c.t - CALIB) / STEP))
      if (i !== cmd) {
        if (cmd >= 0) score(c, cmd)
        cmd = i
        samples = c.players.map(() => [])
        c.sound.whoosh()
        c.say(cmds[i] === 'big' ? 'RIESIG! 🦒' : 'WINZIG! 🐭', 1.2)
      }
      const within = c.t - CALIB - cmd * STEP
      if (within > STEP - 2.5) c.players.forEach((_, k) => samples[k].push(v.zones[k]?.cells ?? 0))
      if (c.t >= CALIB + STEP * cmds.length - 0.05 && cmd === cmds.length - 1) {
        score(c, cmd)
        cmd = cmds.length
      }
    },
    draw(g, c, v, cell) {
      if (c.t < CALIB || cmd >= cmds.length) return
      c.players.forEach((p, k) => {
        const ratio = (v.zones[k]?.cells ?? 0) / Math.max(1, ref[k])
        const x = ((p.zone.x0 + p.zone.x1) / 2) * cell
        g.font = `800 ${cell * 3}px system-ui, 'Spiel-Emoji', sans-serif`
        g.textAlign = 'center'
        g.lineWidth = cell * 0.4
        g.strokeStyle = '#000'
        g.fillStyle = '#fff'
        const txt = `${Math.round(ratio * 100)}%`
        g.strokeText(txt, x, c.gh * cell - cell * 1.5)
        g.fillText(txt, x, c.gh * cell - cell * 1.5)
      })
    },
  }

  function score(c: Ctx, i: number) {
    c.players.forEach((p, k) => {
      const s = samples[k]
      if (!s.length) return
      const avg = s.reduce((a, b) => a + b, 0) / s.length
      const ratio = avg / Math.max(1, ref[k])
      let pts: number
      if (cmds[i] === 'big') pts = Math.round(clamp((ratio - 1) * 50, 0, 25))
      else if (ratio < 0.08) {
        pts = 0
        c.say(pick(['Huhu, wo bist du? 👻', 'Im Bild bleiben!', 'Versteckt gilt nicht!']), 1.4)
      } else pts = Math.round(clamp((1 - ratio) * 45, 0, 25))
      award(c, p, pts, (p.zone.x0 + p.zone.x1) / 2, c.gh * 0.35)
    })
  }
}

// ---------------------------------------------------------------------------
// 5. Heiße Hände: rub hands, then show who has the hottest palms.

export function hotHands(): MiniGame {
  const RUB = 10
  const SHOW = 6
  let best: number[] = []
  let done = false
  /** Measuring box per player: at shoulder height, towards the outside of the zone. */
  const box = (c: Ctx, k: number) => {
    const z = c.players[k].zone
    const w = 12, h = 12
    const outer = c.players.length === 1 ? z.x1 - w - 2 : k === 0 ? z.x0 + 2 : z.x1 - w - 2
    return { x0: outer, y0: Math.round(c.gh * 0.22), x1: outer + w, y1: Math.round(c.gh * 0.22) + h }
  }
  return {
    id: 'hands',
    title: 'Heiße Hände',
    tagline: 'Wer hat die wärmsten Hände? 🙌',
    howto: 'Reibt eure Hände ganz schnell aneinander, als ob ihr friert! Danach haltet eine Hand in den Kasten. Die wärmste Hand bekommt die meisten Punkte.',
    duration: RUB + SHOW,
    status: (c) => (c.t < RUB ? `🙌 Hände reiben! Noch ${Math.ceil(RUB - c.t)}` : '✋ Hand in den Kasten!'),
    start(c) {
      best = c.players.map(() => -Infinity)
      done = false
    },
    update(c, v) {
      if (c.t < RUB) {
        if (Math.floor(c.t * 4) !== Math.floor((c.t - 0.03) * 4)) c.sound.noise(0.04, 0.05, 0, 2500)
        return
      }
      if (Math.abs(c.t - RUB) < 0.04) {
        c.sound.go()
        c.say('Hand in den Kasten! ✋', 1.2)
      }
      if (c.t > RUB + 0.8)
        c.players.forEach((_, k) => {
          const b = box(c, k)
          best[k] = Math.max(best[k], hottestIn(v, b.x0, b.y0, b.x1, b.y1))
        })
      if (!done && c.t >= RUB + SHOW - 0.05) {
        done = true
        c.players.forEach((p, k) => {
          const t = best[k]
          const pts = isFinite(t) ? Math.round(clamp((t - 29) * 14, 0, 100)) : 0
          p.note = !isFinite(t) || t < 26 ? 'Keine Hand gesehen 🤷' : t < 31 ? `${t.toFixed(1)} °C – kühle Pinguin-Hände 🐧` : t < 33 ? `${t.toFixed(1)} °C – schön warm wie ein Kakao ☕` : t < 35 ? `${t.toFixed(1)} °C – richtig heiß! 🌞` : `${t.toFixed(1)} °C – Feuerhände! 🔥`
          const b = box(c, k)
          award(c, p, pts, (b.x0 + b.x1) / 2, b.y1 + 2)
        })
        c.sound.fanfare()
      }
    },
    draw(g, c, v, cell) {
      if (c.t < RUB) {
        // Rubbing meter: how much the players move
        c.players.forEach((p, k) => {
          const z = v.zones[k]
          const lvl = clamp((z?.wiggle ?? 0) / 0.2, 0, 1)
          const x = (p.zone.x0 + 1) * cell, y = c.gh * cell - cell * 2
          g.fillStyle = 'rgba(0,0,0,0.5)'
          g.fillRect(x, y - cell, (p.zone.x1 - p.zone.x0 - 2) * cell, cell)
          g.fillStyle = `hsl(${30 - lvl * 30}, 100%, 55%)`
          g.fillRect(x, y - cell, (p.zone.x1 - p.zone.x0 - 2) * cell * lvl, cell)
        })
        return
      }
      c.players.forEach((p, k) => {
        const b = box(c, k)
        const t = isFinite(best[k]) ? best[k] : null
        g.strokeStyle = p.color
        g.lineWidth = cell * 0.5
        g.setLineDash([cell, cell * 0.6])
        g.strokeRect(b.x0 * cell, b.y0 * cell, (b.x1 - b.x0) * cell, (b.y1 - b.y0) * cell)
        g.setLineDash([])
        g.font = `800 ${cell * 2.6}px system-ui, 'Spiel-Emoji', sans-serif`
        g.textAlign = 'center'
        g.lineWidth = cell * 0.4
        g.strokeStyle = '#000'
        g.fillStyle = '#fff'
        const txt = t != null && t > 20 ? `${t.toFixed(1)} °C` : '✋'
        g.strokeText(txt, ((b.x0 + b.x1) / 2) * cell, b.y0 * cell - cell)
        g.fillText(txt, ((b.x0 + b.x1) / 2) * cell, b.y0 * cell - cell)
      })
    },
  }
}

export const ALL_GAMES = [snowflakes, poses, freezeDance, bigSmall, hotHands]
