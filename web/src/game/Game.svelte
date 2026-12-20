<script lang="ts">
  // Isotherm game mode: full screen, operated without touching anything.
  // Buttons on the screen edges are pressed by holding a warm hand into them.
  // One or two players stand in front of the camera; with two, each one
  // gets half of the image.

  import { onMount } from 'svelte'
  import { Renderer } from '../lib/renderer'
  import { linearScale } from '../lib/colorrange'
  import { lut } from '../lib/palettes'
  import { fromC } from '../lib/protocol'
  import { live, useLive, onFrame } from '../lib/live.svelte'
  import { Analyzer, type Turn, type Vision, type Zone } from './vision'
  import { Sound } from './sound'
  import { ALL_GAMES, type Ctx, type MiniGame, type Player } from './games'
  import Mascot from './Mascot.svelte'
  import '@fontsource-variable/nunito'
  import './emoji.css'

  // --- settings (operator keys, kept in localStorage) ----------------------------
  const saved = JSON.parse(localStorage.getItem('isotherm.game') ?? '{}')
  let delta = $state<number>(saved.delta ?? 2.0)
  let mirror = $state<boolean>(saved.mirror ?? true)
  // (Earlier versions only knew upside down.)
  let turn = $state<Turn>(saved.turn ?? (saved.rotate ? 2 : 0))
  let muted = $state<boolean>(saved.muted ?? false)
  let debug = $state(false)
  let help = $state(false)
  $effect(() => localStorage.setItem('isotherm.game', JSON.stringify({ delta, mirror, turn, muted })))

  const sound = new Sound()
  $effect(() => sound.setMuted(muted))

  const analyzer = new Analyzer()
  let vision = $state.raw<Vision | null>(null)

  // --- screen layout -------------------------------------------------------------
  let stage: HTMLDivElement
  let glCanvas: HTMLCanvasElement
  let overlay: HTMLCanvasElement
  let renderer: Renderer | null = null
  let sw = $state(1)
  let sh = $state(1)
  const GW = $derived(turn % 2 ? 48 : 64)
  const GH = $derived(turn % 2 ? 64 : 48)
  /** Image rectangle on screen (4:3, or 3:4 when on its side; letterboxed). */
  const img = $derived.by(() => {
    const k = Math.min(sw / GW, sh / GH)
    const w = GW * k, h = GH * k
    return { x: (sw - w) / 2, y: (sh - h) / 2, w, h, cell: k }
  })

  // --- players & zones -----------------------------------------------------------
  const COLORS = ['#ff9b2f', '#3fb8ff']
  const zonesFor = (n: number): Zone[] => (n === 2 ? [{ x0: 0, x1: GW / 2 }, { x0: GW / 2, x1: GW }] : [{ x0: 0, x1: GW }])
  const halves = $derived(zonesFor(2))
  let players = $state<Player[]>([])
  /** Who is standing in the left / right half right now (smoothed). */
  let presence = $state([0, 0])

  // --- hot buttons -------------------------------------------------------------------
  interface HotButton {
    id: string
    label: string
    icon?: string
    color?: string
    sub?: string
    /** Grid rectangle. */
    x0: number
    y0: number
    x1: number
    y1: number
    action: () => void
  }
  let buttons = $state.raw<HotButton[]>([])
  let charge = $state<Record<string, number>>({})
  let cooldown = 0
  const HOLD = 1.3

  /**
   * Buttons in a row along the top edge of the image, where a raised hand
   * reaches them and a body standing in the picture does not. Narrow images
   * (camera on its side) get several rows, still at the top.
   */
  function row(items: Omit<HotButton, 'x0' | 'y0' | 'x1' | 'y1'>[]): HotButton[] {
    const gap = 1.5, h = 8
    const perRow = Math.min(items.length, GW >= 60 ? 6 : 3)
    const w = Math.min(14, (GW - 1 - gap * (perRow - 1)) / perRow)
    const rows = Math.ceil(items.length / perRow)
    return items.map((b, i) => {
      const r = Math.floor(i / perRow)
      const inRow = r < rows - 1 ? perRow : items.length - r * perRow
      // Each row centred; few buttons (result, end) go to the corners instead.
      const spread = inRow <= 2 && perRow > 2
      const left = spread ? 0.5 : (GW - (inRow * w + (inRow - 1) * gap)) / 2
      const k = i - r * perRow
      // Spread: one button in the right corner, two in both corners.
      const x0 = spread ? (inRow === 2 && k === 0 ? 0.5 : GW - w - 0.5) : left + k * (w + gap)
      const y0 = 1 + r * (h + gap)
      return { ...b, x0, y0, x1: x0 + w, y1: y0 + h }
    })
  }

  /** Covered buttons right now; more than one: none of them counts. */
  let blocked = $state(false)

  function updateButtons(v: Vision, dt: number) {
    cooldown = Math.max(0, cooldown - dt)
    const covered = buttons.filter((b) => {
      let hit = 0, n = 0
      for (let y = Math.floor(b.y0); y < Math.ceil(b.y1); y++)
        for (let x = Math.floor(b.x0); x < Math.ceil(b.x1); x++) {
          n++
          hit += v.mask[y * v.gw + x] ?? 0
        }
      return hit / n > 0.18
    })
    // Two buttons at once (two hands, two children): wait until only one is
    // held, so that a game never starts by accident.
    blocked = covered.length > 1
    const active = covered.length === 1 && cooldown === 0 ? covered[0] : null
    const next: Record<string, number> = {}
    for (const b of buttons) {
      const c = (charge[b.id] ?? 0) + (b === active ? dt : -dt * 2)
      next[b.id] = Math.max(0, c)
      if (b === active && c >= HOLD) {
        cooldown = 1.5
        sound.bonus()
        charge = {}
        blocked = false
        b.action()
        return
      }
    }
    charge = next
  }

  // --- state machine ------------------------------------------------------------------
  type Phase = 'calibrate' | 'menu' | 'intro' | 'countdown' | 'play' | 'result' | 'final'
  let phase = $state<Phase>('calibrate')
  let phaseT = $state(0)
  let queue = $state<(() => MiniGame)[]>([])
  let game = $state.raw<MiniGame | null>(null)
  let gameNo = $state(0)
  let gameCount = $state(0)
  let banner = $state<{ text: string; until: number } | null>(null)
  let popups = $state.raw<{ text: string; x: number; y: number; color: string; t: number }[]>([])
  let calibrateNote = $state('')

  const ctx: Ctx = {
    get players() {
      return players
    },
    get gw() {
      return GW
    },
    get gh() {
      return GH
    },
    t: 0,
    sound,
    popup(text, x, y, color = '#fff') {
      popups = [...popups, { text, x, y, color, t: 0 }]
    },
    say(text, seconds = 1.5) {
      banner = { text, until: clock + seconds }
    },
  }
  let clock = 0

  function setPhase(p: Phase) {
    phase = p
    phaseT = 0
    buttons = []
    charge = {}
    if (p === 'menu') buttons = menuButtons()
    if (p === 'final') buttons = finalButtons()
    if (p === 'result') buttons = resultButtons()
  }

  function startCalibration() {
    setPhase('calibrate')
    calibrateNote = ''
  }

  function menuButtons(): HotButton[] {
    const g = ALL_GAMES.map((f) => f())
    return row([
      { id: 'show', icon: '🎉', label: 'Große Show', sub: 'alle 5 Spiele', color: '#ff2d6f', action: () => startShow(ALL_GAMES) },
      { id: g[0].id, icon: '❄️', label: 'Schnee\u00ADflocken', color: '#3fb8ff', action: () => startShow([ALL_GAMES[0]]) },
      { id: g[1].id, icon: '🤸', label: 'Figuren', color: '#8b5cf6', action: () => startShow([ALL_GAMES[1]]) },
      { id: g[2].id, icon: '💃', label: 'Stopptanz', color: '#22c55e', action: () => startShow([ALL_GAMES[2]]) },
      { id: g[3].id, icon: '🦒', label: 'Riesig & Winzig', color: '#f59e0b', action: () => startShow([ALL_GAMES[3]]) },
      { id: g[4].id, icon: '🔥', label: 'Heiße Hände', color: '#ff5a1f', action: () => startShow([ALL_GAMES[4]]) },
    ])
  }
  function resultButtons(): HotButton[] {
    return row([{ id: 'next', icon: '▶️', label: 'Weiter', color: '#22c55e', action: () => nextGame() }])
  }
  function finalButtons(): HotButton[] {
    return row([
      { id: 'again', icon: '🔁', label: 'Nochmal!', color: '#ff2d6f', action: () => startShow(lastShow) },
      { id: 'menu', icon: '🏠', label: 'Menü', color: '#3fb8ff', action: () => setPhase('menu') },
    ])
  }

  let lastShow: (() => MiniGame)[] = ALL_GAMES
  function startShow(list: (() => MiniGame)[]) {
    lastShow = list
    queue = [...list]
    gameCount = list.length
    gameNo = 0
    const two = presence[0] > 0.5 && presence[1] > 0.5
    const n = forcePlayers ?? (two ? 2 : 1)
    const zs = zonesFor(n)
    players = zs.map((z, i) => ({
      name: n === 1 ? 'Du' : i === 0 ? 'Links' : 'Rechts',
      color: n === 1 ? COLORS[0] : COLORS[i],
      score: 0,
      round: 0,
      zone: z,
      note: '',
    }))
    nextGame()
  }
  let forcePlayers = $state<1 | 2 | null>(null)

  function nextGame() {
    sound.stopMusic()
    const f = queue.shift()
    if (!f) return finish()
    game = f()
    gameNo++
    players.forEach((p) => {
      p.round = 0
      p.note = ''
    })
    setPhase('intro')
    sound.whoosh()
    sound.speak(`${game.title}. ${game.howto}`)
  }

  // --- highscores (single player) -------------------------------------------------
  type Score = { score: number; date: number; games: number }
  let highscores = $state<Score[]>(JSON.parse(localStorage.getItem('isotherm.highscores') ?? '[]'))
  let rank = $state<number | null>(null)

  function finish() {
    game = null
    rank = null
    if (players.length === 1 && gameCount === ALL_GAMES.length) {
      const entry = { score: players[0].score, date: Date.now(), games: gameCount }
      const list = [...highscores, entry].sort((a, b) => b.score - a.score).slice(0, 10)
      highscores = list
      localStorage.setItem('isotherm.highscores', JSON.stringify(list))
      const i = list.indexOf(entry)
      rank = i >= 0 ? i + 1 : null
    }
    setPhase('final')
    sound.fanfare()
    confetti = makeConfetti()
  }

  const finalText = $derived.by(() => {
    if (players.length === 2) {
      const [a, b] = players
      if (Math.abs(a.score - b.score) < 3) return 'Unentschieden! Ihr seid beide super! 🤝'
      const w = a.score > b.score ? a : b
      return `${w.name} gewinnt! 🏆 Toll gespielt, ihr zwei!`
    }
    const s = players[0]?.score ?? 0
    if (rank === 1) return 'NEUER REKORD! 🏆'
    return s > 300 ? 'Du bist ein echter Wärme-Profi! 🌟' : s > 180 ? 'Super gespielt! 🎉' : s > 80 ? 'Gut gemacht! 👍' : 'Schön, dass du mitgespielt hast! 😊'
  })

  // --- frame loop --------------------------------------------------------------------
  let lastFrameT = 0
  function onVision(v: Vision) {
    const now = performance.now() / 1000
    const dt = lastFrameT ? Math.min(0.2, now - lastFrameT) : 0.04
    lastFrameT = now
    const h = v.zones
    presence = [0, 1].map((i) => {
      const present = (h[i]?.area ?? 0) > 0.04 ? 1 : 0
      return presence[i] + (present - presence[i]) * Math.min(1, dt * 3)
    })

    if (phase === 'play' && game) {
      ctx.t = phaseT
      game.update(ctx, v, dt)
      players = [...players]
    }
    if (buttons.length) updateButtons(v, dt)
  }

  let raf = 0
  let prevT = 0
  function tick(ms: number) {
    const now = ms / 1000
    const dt = prevT ? Math.min(0.1, now - prevT) : 0
    prevT = now
    clock = now
    phaseT += dt
    popups = popups.map((p) => ({ ...p, t: p.t + dt })).filter((p) => p.t < 1.2)
    if (banner && banner.until < now) banner = null

    switch (phase) {
      case 'calibrate':
        if (phaseT > 5 && !analyzer.capturing && !calibrateNote) {
          calibrateNote = 'Messe …'
          analyzer.captureBackground(20, () => {
            calibrateNote = ''
            setPhase('menu')
          })
        }
        break
      case 'intro':
        if (phaseT > 7) {
          setPhase('countdown')
          sound.tick()
        }
        break
      case 'countdown': {
        const before = Math.ceil(3 - (phaseT - dt))
        const after = Math.ceil(3 - phaseT)
        if (after !== before && after > 0) sound.tick()
        if (phaseT >= 3) {
          sound.go()
          game?.start(ctx)
          setPhase('play')
        }
        break
      }
      case 'play':
        if (game && phaseT >= game.duration) {
          sound.stopMusic()
          setPhase('result')
          const best = Math.max(...players.map((p) => p.round))
          if (best <= 0) sound.sad()
          else sound.fanfare()
        }
        break
      case 'result':
        if (phaseT > 8) nextGame()
        break
      case 'final':
        if (phaseT > 25) setPhase('menu')
        break
    }
    draw()
    raf = requestAnimationFrame(tick)
  }

  // --- drawing --------------------------------------------------------------------------
  let confetti: { x: number; y: number; vx: number; vy: number; c: string; r: number }[] = []
  function makeConfetti() {
    return Array.from({ length: 160 }, () => ({
      x: Math.random() * GW,
      y: -Math.random() * GH,
      vx: (Math.random() - 0.5) * 6,
      vy: 6 + Math.random() * 10,
      c: `hsl(${Math.random() * 360},90%,60%)`,
      r: Math.random() * 6,
    }))
  }

  function draw() {
    const g = overlay?.getContext('2d')
    if (!g) return
    const dpr = window.devicePixelRatio || 1
    const W = Math.round(img.w * dpr), H = Math.round(img.h * dpr)
    if (overlay.width !== W || overlay.height !== H) {
      overlay.width = W
      overlay.height = H
    }
    g.setTransform(dpr, 0, 0, dpr, 0, 0)
    g.clearRect(0, 0, img.w, img.h)
    const cell = img.cell
    const v = vision

    if (v && debug) {
      g.fillStyle = 'rgba(0,255,120,0.35)'
      for (let i = 0; i < v.mask.length; i++) if (v.mask[i]) g.fillRect((i % v.gw) * cell, Math.floor(i / v.gw) * cell, cell, cell)
    }

    // Zone divider
    if (players.length === 2 && phase !== 'menu' && phase !== 'calibrate') {
      g.strokeStyle = 'rgba(255,255,255,0.5)'
      g.setLineDash([cell, cell])
      g.lineWidth = 2
      g.beginPath()
      g.moveTo((GW / 2) * cell, 0)
      g.lineTo((GW / 2) * cell, GH * cell)
      g.stroke()
      g.setLineDash([])
    }

    if (phase === 'play' && game && v) game.draw(g, ctx, v, cell)

    // Popups
    for (const p of popups) {
      g.globalAlpha = 1 - p.t / 1.2
      g.font = `900 ${cell * 2.4}px system-ui, 'Spiel-Emoji', sans-serif`
      g.textAlign = 'center'
      g.lineWidth = cell * 0.35
      g.strokeStyle = '#000'
      g.fillStyle = p.color
      const y = (p.y - p.t * 4) * cell
      g.strokeText(p.text, p.x * cell, y)
      g.fillText(p.text, p.x * cell, y)
      g.globalAlpha = 1
    }

    // Confetti
    if (phase === 'final') {
      for (const c of confetti) {
        c.x += c.vx * 0.016
        c.y += c.vy * 0.016
        c.r += 0.1
        if (c.y > GH) c.y -= GH + 5
        g.save()
        g.translate(c.x * cell, c.y * cell)
        g.rotate(c.r)
        g.fillStyle = c.c
        g.fillRect(-cell * 0.4, -cell * 0.2, cell * 0.8, cell * 0.4)
        g.restore()
      }
    }
  }

  // --- wiring ------------------------------------------------------------------------
  onMount(() => {
    renderer = new Renderer(glCanvas)
    renderer.setPalette(lut('iron'))
    const release = useLive()
    const off = onFrame((f) => {
      const zones = phase === 'play' || phase === 'result' || phase === 'countdown' || phase === 'intro' ? players.map((p) => p.zone) : halves
      const learn = phase === 'menu' && presence[0] < 0.2 && presence[1] < 0.2
      const v = analyzer.analyze(f, zones.length ? zones : halves, { delta, mirror, turn }, learn)
      vision = v
      // Hot range: room temperature dark, people glowing.
      const lo = Math.min(live.autoLo, fromC(30))
      const hi = Math.max(live.autoHi, fromC(34))
      renderer?.draw(v.frame.raw, v.frame.width, v.frame.height, linearScale(lo, hi), true)
      onVision(v)
    })
    raf = requestAnimationFrame(tick)
    const resize = () => {
      sw = stage.clientWidth
      sh = stage.clientHeight
    }
    resize()
    addEventListener('resize', resize)
    return () => {
      release()
      off()
      cancelAnimationFrame(raf)
      removeEventListener('resize', resize)
      sound.stopMusic()
    }
  })

  function fullscreen() {
    if (!document.fullscreenElement) document.documentElement.requestFullscreen?.().catch(() => {})
  }

  /** A quarter turn clockwise, as seen on the screen. A running game ends: its field changes. */
  function turnImage() {
    turn = ((turn + (mirror ? 3 : 1)) % 4) as Turn
    if (phase === 'calibrate') return
    sound.stopMusic()
    game = null
    setPhase('menu')
  }

  // The mouse pointer shows only while it is used.
  let pointer = $state(false)
  let pointerTimer = 0
  function onMove(e: PointerEvent) {
    if (e.pointerType !== 'mouse') return
    pointer = true
    clearTimeout(pointerTimer)
    pointerTimer = window.setTimeout(() => (pointer = false), 2500)
  }

  // Operator keys (not needed for playing).
  function onKey(e: KeyboardEvent) {
    sound.unlock()
    const k = e.key.toLowerCase()
    if (k === ' ' || k === 'enter') {
      if (phase === 'menu') startShow(ALL_GAMES)
      else if (phase === 'intro' || phase === 'result') phaseT = 99
      else if (phase === 'final') setPhase('menu')
    } else if (k === 'escape') {
      sound.stopMusic()
      game = null
      setPhase('menu')
    } else if (k === 'f') fullscreen()
    else if (k === 'm') muted = !muted
    else if (k === 'v') sound.voice = !sound.voice
    else if (k === 'd') debug = !debug
    else if (k === 'h' || k === '?') help = !help
    else if (k === 'b') startCalibration()
    else if (k === 's') mirror = !mirror
    else if (k === 'r') turnImage()
    else if (k === '+' || k === '=') delta = Math.min(8, +(delta + 0.5).toFixed(1))
    else if (k === '-') delta = Math.max(0.5, +(delta - 0.5).toFixed(1))
    else if (k === '1') forcePlayers = forcePlayers === 1 ? null : 1
    else if (k === '2') forcePlayers = forcePlayers === 2 ? null : 2
  }

  const btnStyle = (b: HotButton) =>
    `left:${img.x + b.x0 * img.cell}px;top:${img.y + b.y0 * img.cell}px;width:${(b.x1 - b.x0) * img.cell}px;height:${(b.y1 - b.y0) * img.cell}px`
  const detected = $derived((presence[0] > 0.5 ? 1 : 0) + (presence[1] > 0.5 ? 1 : 0))
  const countdownNum = $derived(Math.max(1, Math.ceil(3 - phaseT)))
  const sorted = $derived([...players].sort((a, b) => b.score - a.score))
</script>

<svelte:window onkeydown={onKey} onpointermove={onMove} onpointerdown={() => (sound.unlock(), fullscreen())} />

<div class="stage" class:pointer bind:this={stage} style:--cell="{img.cell}px">
  <canvas class="thermal" bind:this={glCanvas} style="left:{img.x}px;top:{img.y}px;width:{img.w}px;height:{img.h}px"></canvas>
  <canvas class="overlay" bind:this={overlay} style="left:{img.x}px;top:{img.y}px;width:{img.w}px;height:{img.h}px"></canvas>

  {#each buttons as b (b.id)}
    {@const c = Math.min(1, (charge[b.id] ?? 0) / HOLD)}
    <div class="hot" class:charging={c > 0} style="{btnStyle(b)};--bc:{b.color ?? '#ffffff'}">
      <div class="fill" style:height="{c * 100}%"></div>
      <span>{#if b.icon}<i class="icon">{b.icon}</i>{/if}{b.label}{#if b.sub}<small>{b.sub}</small>{/if}</span>
    </div>
  {/each}

  {#if blocked}
    <div class="onlyone" style="left:{img.x + img.w / 2}px;top:{img.y + (Math.max(0, ...buttons.map((b) => b.y1)) + 1.5) * img.cell}px">Nur <b>einen</b> Knopf halten ✋</div>
  {/if}

  <!-- Score bar -->
  {#if phase === 'intro' || phase === 'countdown' || phase === 'play' || phase === 'result'}
    <div class="scores">
      {#each players as p (p.name)}
        <div class="score" style:--c={p.color}>
          <span>{p.name}</span><b>{p.score}</b>
        </div>
      {/each}
    </div>
    {#if phase === 'play' && game}
      <div class="status">
        <span>{game.status?.(ctx) ?? game.title}</span>
        <div class="timebar"><i style:width="{Math.max(0, 1 - phaseT / game.duration) * 100}%"></i></div>
      </div>
    {/if}
  {/if}

  {#if phase === 'calibrate'}
    <div class="card center">
      <Mascot mood="sleepy" />
      <h1>Kurz Platz machen!</h1>
      <p>Bitte <b>alle kurz aus dem Bild gehen</b> – ich schaue mir den leeren Raum an.</p>
      <div class="big">{calibrateNote || Math.max(1, Math.ceil(5 - phaseT))}</div>
    </div>
  {:else if phase === 'menu'}
    <div class="title">
      <Mascot size="14vh" mood={detected ? 'wow' : 'happy'} />
      <h1>WÄRME<span>SPIEL</span></h1>
      <p>Halte deine <b>Hand in einen bunten Knopf</b>, bis er voll ist! ✋</p>
      <p class="who">
        {#if detected === 0}Hallo! Stell dich vor die Kamera! 👋{:else if detected === 1}Hallo du! 👋 Zu zweit? Stellt euch links und rechts hin!{:else}Hallo ihr zwei! 👋👋 Das wird ein Duell!{/if}
      </p>
    </div>
  {:else if phase === 'intro' && game}
    <div class="card center">
      <Mascot size="10vh" />
      <small>Spiel {gameNo} von {gameCount}</small>
      <h1>{game.title}</h1>
      <h2>{game.tagline}</h2>
      <p>{game.howto}</p>
      <div class="dots"><i style:animation-duration="7s"></i></div>
    </div>
  {:else if phase === 'countdown'}
    {#key countdownNum}<div class="count">{countdownNum}</div>{/key}
  {:else if phase === 'result' && game}
    <div class="card center">
      <Mascot size="9vh" mood="wow" />
      <h1>{game.title}</h1>
      <div class="results">
        {#each players as p (p.name)}
          <div style:--c={p.color}>
            <span>{p.name}</span>
            <b>{p.round > 0 ? '+' : ''}{p.round}</b>
            {#if p.note}<em>{p.note}</em>{/if}
          </div>
        {/each}
      </div>
      <p class="muted">{queue.length ? 'Gleich geht’s weiter … oder Hand auf „Weiter“!' : 'Gleich kommt die Siegerehrung … 🏆'}</p>
    </div>
  {:else if phase === 'final'}
    <div class="card center final">
      <Mascot size="12vh" mood="wow" />
      <h1>{finalText}</h1>
      <div class="podium">
        {#each sorted as p, i (p.name)}
          <div style:--c={p.color} class:first={i === 0}>
            <span>{p.name}</span><b>{p.score}</b><small>Punkte</small>
          </div>
        {/each}
      </div>
      {#if players.length === 1 && highscores.length && gameCount === ALL_GAMES.length}
        <ol class="hs">
          {#each highscores.slice(0, 5) as h, i (h.date)}
            <li class:me={rank === i + 1}>
              <b>{h.score}</b> · {new Date(h.date).toLocaleString('de-DE', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' })}
            </li>
          {/each}
        </ol>
      {/if}
    </div>
  {/if}

  {#if banner}
    {#key banner.text + banner.until}<div class="banner">{banner.text}</div>{/key}
  {/if}

  {#if live.ws !== 'open' || !live.frame}
    <div class="offline">Warte auf die Kamera …</div>
  {/if}

  {#if help}
    <div class="help">
      <b>Betreiber-Tasten</b>
      <div>Leertaste: Start / Weiter · Esc: Menü · F: Vollbild · Alt+F4: Beenden</div>
      <div>B: Hintergrund neu lernen · D: Körpererkennung zeigen</div>
      <div>+/−: Empfindlichkeit ({delta.toFixed(1)} K) · S: Spiegeln ({mirror ? 'an' : 'aus'}) · R: Bild um 90° drehen ({(mirror ? (4 - turn) % 4 : turn) * 90}°)</div>
      <div>1/2: Spielerzahl erzwingen ({forcePlayers ?? 'auto'}) · M: Ton ({muted ? 'aus' : 'an'}) · V: Sprachansage ({sound.voice ? 'an' : 'aus'})</div>
      <div>Hintergrund: {analyzer.hasBackground ? 'gelernt' : 'nicht gelernt (Szenenmittel)'}</div>
    </div>
  {:else}
    <div class="hint-keys">H: Hilfe</div>
  {/if}
  {#if phase === 'menu' || phase === 'calibrate'}
    <button class="turn" tabindex="-1" onpointerdown={(e) => (e.stopPropagation(), sound.unlock())} onclick={(e) => (turnImage(), e.currentTarget.blur())} title="Bild um 90° drehen (Taste R)">↻ 90°</button>
  {/if}
</div>

<style>
  :global(html, body, #app) {
    margin: 0;
    height: 100%;
    background: #000;
    overflow: hidden;
    cursor: none;
  }
  .stage {
    position: fixed;
    inset: 0;
    background: #000;
    color: #fff;
    font-family: 'Nunito Variable', 'Nunito', 'Segoe UI Emoji', 'Apple Color Emoji', 'Noto Color Emoji', 'Spiel-Emoji', system-ui, sans-serif;
    user-select: none;
  }
  .stage.pointer {
    cursor: default;
  }
  .turn {
    position: absolute;
    right: 1vw;
    bottom: calc(1vh + 34px);
    z-index: 5;
    min-height: 44px;
    padding: 0 14px;
    border: 1px solid rgba(255, 255, 255, 0.25);
    border-radius: 12px;
    background: rgba(0, 0, 0, 0.45);
    color: rgba(255, 255, 255, 0.75);
    font: inherit;
    font-size: 16px;
    cursor: pointer;
  }
  canvas {
    position: absolute;
  }
  .hot {
    position: absolute;
    border: 4px solid var(--bc);
    border-radius: 26px;
    background: color-mix(in srgb, var(--bc) 35%, rgb(0 0 0 / 0.55));
    box-shadow: 0 0 22px color-mix(in srgb, var(--bc) 60%, transparent);
    backdrop-filter: blur(2px);
    overflow: hidden;
    display: grid;
    place-items: center;
    text-align: center;
    transition: transform 0.15s;
  }
  .hot.charging {
    transform: scale(1.08);
    border-color: #fff;
  }
  .onlyone {
    position: absolute;
    transform: translateX(-50%);
    padding: 0.4em 1em;
    border-radius: 999px;
    background: rgb(0 0 0 / 0.7);
    color: #fff;
    font-weight: 800;
    font-size: clamp(16px, calc(var(--cell) * 1.3), 34px);
    white-space: nowrap;
    pointer-events: none;
  }
  .hot .icon {
    display: block;
    font-style: normal;
    font-size: 1.5em;
    line-height: 1.1;
  }
  .hot .fill {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    background: linear-gradient(to top, #ff5a1f, #ffd23a);
    opacity: 0.85;
  }
  .hot span {
    position: relative;
    font-weight: 900;
    font-size: clamp(10px, calc(var(--cell) * 1.45), 30px);
    line-height: 1.1;
    padding: 4px;
    color: #fff;
    text-shadow: 0 2px 6px #000;
  }
  .hot small {
    display: block;
    font-weight: 500;
    font-size: 0.6em;
    opacity: 0.85;
  }
  .title {
    position: absolute;
    left: 50%;
    bottom: 4vh;
    transform: translateX(-50%);
    text-align: center;
    text-shadow: 0 3px 12px #000;
    width: 60vw;
  }
  .title h1 {
    margin: 0;
    font-size: clamp(40px, 7vw, 120px);
    font-weight: 900;
    letter-spacing: 0.04em;
    background: linear-gradient(90deg, #ffd23a, #ff5a1f, #ff2d6f);
    -webkit-background-clip: text;
    background-clip: text;
    color: transparent;
  }
  .title h1 span {
    color: #fff;
    -webkit-text-fill-color: #fff;
  }
  .title :global(.mascot) {
    display: block;
    margin: 0 auto -1vh;
  }
  .title p {
    margin: 4px 0;
    font-size: clamp(16px, 1.8vw, 30px);
  }
  .title .who {
    color: #ffd23a;
    font-weight: 700;
  }
  .card {
    position: absolute;
    background: linear-gradient(160deg, rgb(40 20 70 / 0.9), rgb(15 25 60 / 0.9));
    border: 4px solid rgb(255 210 58 / 0.6);
    border-radius: 36px;
    box-shadow: 0 10px 50px rgb(0 0 0 / 0.6);
    padding: 3vh 4vw;
    text-align: center;
    backdrop-filter: blur(6px);
    max-width: 70vw;
  }
  .card.center {
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    animation: pop 0.35s ease-out;
  }
  .card h1 {
    margin: 0.1em 0;
    font-size: clamp(32px, 5vw, 90px);
    font-weight: 900;
    color: #ffd23a;
  }
  .card h2 {
    margin: 0 0 0.6em;
    font-size: clamp(18px, 2.2vw, 40px);
    font-weight: 600;
    color: #ff9b2f;
  }
  .card p {
    font-size: clamp(16px, 2vw, 34px);
    line-height: 1.35;
    margin: 0.4em 0;
  }
  .card :global(.mascot) {
    display: block;
    margin: 0 auto;
  }
  .card small {
    font-size: clamp(14px, 1.4vw, 24px);
    opacity: 0.7;
  }
  .card .big {
    font-size: clamp(60px, 10vw, 180px);
    font-weight: 900;
  }
  .muted {
    opacity: 0.6;
  }
  .dots {
    height: 8px;
    background: rgb(255 255 255 / 0.15);
    border-radius: 4px;
    overflow: hidden;
    margin-top: 2vh;
  }
  .dots i {
    display: block;
    height: 100%;
    background: #ffd23a;
    animation: grow linear forwards;
  }
  .count {
    position: absolute;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    font-size: 40vh;
    font-weight: 900;
    color: #fff;
    text-shadow: 0 0 40px #ff5a1f, 0 6px 20px #000;
    animation: zoom 1s ease-out;
  }
  .banner {
    position: absolute;
    left: 50%;
    top: 30%;
    transform: translate(-50%, -50%);
    font-size: clamp(32px, 5.5vw, 100px);
    font-weight: 900;
    text-align: center;
    width: 90vw;
    line-height: 1.1;
    color: #fff;
    -webkit-text-stroke: 3px #000;
    text-shadow: 0 6px 24px rgb(0 0 0 / 0.8);
    animation: pop 0.3s ease-out;
    pointer-events: none;
  }
  .scores {
    position: absolute;
    top: 2vh;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    gap: 2vw;
  }
  .score {
    display: flex;
    align-items: baseline;
    gap: 12px;
    padding: 6px 22px;
    border-radius: 99px;
    background: rgb(0 0 0 / 0.65);
    border: 3px solid var(--c);
    font-size: clamp(18px, 2vw, 34px);
  }
  .score b {
    font-size: 1.5em;
    color: var(--c);
    font-variant-numeric: tabular-nums;
  }
  .status {
    position: absolute;
    bottom: 2vh;
    left: 50%;
    transform: translateX(-50%);
    text-align: center;
    font-size: clamp(18px, 2.2vw, 40px);
    font-weight: 800;
    text-shadow: 0 2px 8px #000;
    width: 50vw;
  }
  .timebar {
    margin-top: 8px;
    height: 10px;
    border-radius: 5px;
    background: rgb(255 255 255 / 0.2);
    overflow: hidden;
  }
  .timebar i {
    display: block;
    height: 100%;
    background: linear-gradient(90deg, #ff2d6f, #ffd23a);
  }
  .results,
  .podium {
    display: flex;
    gap: 3vw;
    justify-content: center;
    margin: 2vh 0;
  }
  .results div,
  .podium div {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-width: 14vw;
    padding: 2vh 2vw;
    border-radius: 18px;
    border: 3px solid var(--c);
  }
  .results span,
  .podium span {
    font-size: clamp(18px, 2vw, 34px);
  }
  .results b,
  .podium b {
    font-size: clamp(48px, 7vw, 120px);
    color: var(--c);
    line-height: 1;
  }
  .results em {
    font-style: normal;
    margin-top: 6px;
    font-size: clamp(14px, 1.5vw, 26px);
  }
  .podium .first {
    transform: scale(1.12);
    box-shadow: 0 0 40px var(--c);
  }
  .hs {
    text-align: left;
    display: inline-block;
    font-size: clamp(14px, 1.5vw, 24px);
    margin: 0;
  }
  .hs .me {
    color: #ffd23a;
    font-weight: 800;
  }
  .offline {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    font-size: 3vw;
    color: #888;
    pointer-events: none;
  }
  .help {
    position: absolute;
    left: 1vw;
    bottom: 1vh;
    background: rgb(0 0 0 / 0.85);
    padding: 10px 14px;
    border-radius: 10px;
    font-size: 14px;
    line-height: 1.6;
  }
  .hint-keys {
    position: absolute;
    right: 8px;
    bottom: 4px;
    font-size: 11px;
    color: rgb(255 255 255 / 0.25);
  }
  @keyframes pop {
    from {
      opacity: 0;
      scale: 0.8;
    }
  }
  @keyframes zoom {
    from {
      opacity: 0.2;
      scale: 2;
    }
  }
  @keyframes grow {
    from {
      width: 0;
    }
    to {
      width: 100%;
    }
  }
</style>
