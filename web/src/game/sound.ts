// All sounds are synthesised with WebAudio: no files to ship.

export class Sound {
  private ctx: AudioContext | null = null
  private master: GainNode | null = null
  muted = false
  private music: { stop: () => void } | null = null

  private ac(): AudioContext | null {
    if (this.muted) return null
    if (!this.ctx) {
      try {
        this.ctx = new AudioContext()
        this.master = this.ctx.createGain()
        this.master.gain.value = 0.5
        this.master.connect(this.ctx.destination)
      } catch {
        return null
      }
    }
    if (this.ctx.state === 'suspended') this.ctx.resume().catch(() => {})
    return this.ctx
  }

  /** Call from a user gesture so browsers allow audio. */
  unlock() {
    this.ac()
  }

  setMuted(m: boolean) {
    this.muted = m
    if (m) this.stopMusic()
    if (this.master) this.master.gain.value = m ? 0 : 0.5
  }

  tone(freq: number, dur = 0.12, type: OscillatorType = 'square', vol = 0.25, at = 0, slideTo?: number) {
    const ctx = this.ac()
    if (!ctx || !this.master) return
    const t = ctx.currentTime + at
    const o = ctx.createOscillator()
    const g = ctx.createGain()
    o.type = type
    o.frequency.setValueAtTime(freq, t)
    if (slideTo) o.frequency.exponentialRampToValueAtTime(slideTo, t + dur)
    g.gain.setValueAtTime(0, t)
    g.gain.linearRampToValueAtTime(vol, t + 0.01)
    g.gain.exponentialRampToValueAtTime(0.001, t + dur)
    o.connect(g).connect(this.master)
    o.start(t)
    o.stop(t + dur + 0.02)
  }

  noise(dur = 0.08, vol = 0.2, at = 0, highpass = 4000) {
    const ctx = this.ac()
    if (!ctx || !this.master) return
    const t = ctx.currentTime + at
    const buf = ctx.createBuffer(1, Math.ceil(ctx.sampleRate * dur), ctx.sampleRate)
    const d = buf.getChannelData(0)
    for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1
    const src = ctx.createBufferSource()
    src.buffer = buf
    const f = ctx.createBiquadFilter()
    f.type = 'highpass'
    f.frequency.value = highpass
    const g = ctx.createGain()
    g.gain.setValueAtTime(vol, t)
    g.gain.exponentialRampToValueAtTime(0.001, t + dur)
    src.connect(f).connect(g).connect(this.master)
    src.start(t)
  }

  // --- effects -----------------------------------------------------------------
  tick() {
    this.tone(880, 0.08, 'square', 0.15)
  }
  go() {
    this.tone(1320, 0.35, 'square', 0.2)
  }
  pop() {
    this.tone(700 + Math.random() * 500, 0.1, 'triangle', 0.3, 0, 1800)
  }
  bonus() {
    ;[0, 0.07, 0.14].forEach((d, i) => this.tone([1046, 1318, 1568][i], 0.12, 'triangle', 0.25, d))
  }
  fail() {
    this.tone(220, 0.35, 'sawtooth', 0.2, 0, 90)
  }
  whoosh() {
    this.noise(0.3, 0.15, 0, 1200)
  }
  fanfare() {
    const notes = [523, 659, 784, 1046, 784, 1046]
    notes.forEach((n, i) => this.tone(n, i === notes.length - 1 ? 0.6 : 0.14, 'square', 0.18, i * 0.13))
  }
  sad() {
    ;[392, 370, 349, 330].forEach((n, i) => this.tone(n, 0.3, 'triangle', 0.2, i * 0.3))
  }

  /** A simple four-on-the-floor loop for the freeze dance. */
  startMusic(bpm = 124) {
    const ctx = this.ac()
    if (!ctx || this.music) return
    const beat = 60 / bpm
    const bass = [55, 55, 65.4, 49]
    const lead = [440, 523, 587, 659, 587, 523, 440, 392]
    let step = 0
    let next = ctx.currentTime + 0.05
    const timer = setInterval(() => {
      while (next < ctx.currentTime + 0.2) {
        const at = next - ctx.currentTime
        const bar = Math.floor(step / 8) % bass.length
        if (step % 2 === 0) this.tone(bass[bar] * 2, beat * 0.9, 'sawtooth', 0.12, at)
        if (step % 2 === 0) this.tone(110, 0.12, 'sine', 0.5, at, 40) // kick
        else this.noise(0.05, 0.08, at) // hi-hat
        if (step % 4 === 2) this.noise(0.12, 0.12, at, 1500) // snare-ish
        if (step % 2 === 1) this.tone(lead[(step >> 1) % lead.length] * (bar === 3 ? 1.12 : 1), beat * 0.4, 'square', 0.06, at)
        next += beat / 2
        step++
      }
    }, 50)
    this.music = { stop: () => clearInterval(timer) }
  }

  stopMusic() {
    this.music?.stop()
    this.music = null
  }

  /** Spoken announcements (if the system has a German voice). */
  speak(text: string) {
    if (this.muted || !('speechSynthesis' in window) || !this.voice) return
    const u = new SpeechSynthesisUtterance(text)
    u.lang = 'de-DE'
    u.rate = 1.05
    speechSynthesis.cancel()
    speechSynthesis.speak(u)
  }
  voice = false
}
