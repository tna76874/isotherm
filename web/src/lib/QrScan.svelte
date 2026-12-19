<script lang="ts">
  // Reads a QR code with the camera, or from a picture of it.
  import { onMount } from 'svelte'
  import decodeQR from 'qr/decode.js'

  interface Props {
    /** Returns true when the code is the right one: then the camera goes off. */
    onfound: (text: string) => boolean
  }
  let { onfound }: Props = $props()

  let video = $state<HTMLVideoElement>()
  let error = $state('')
  let running = $state(false)
  let hint = $state('')

  function read(src: CanvasImageSource, w: number, h: number, long: number): string | null {
    const s = Math.min(1, long / Math.max(w, h))
    const c = document.createElement('canvas')
    c.width = Math.round(w * s)
    c.height = Math.round(h * s)
    const g = c.getContext('2d', { willReadFrequently: true })!
    g.drawImage(src, 0, 0, c.width, c.height)
    try {
      return decodeQR(g.getImageData(0, 0, c.width, c.height))
    } catch {
      return null // none in the picture
    }
  }

  function found(text: string | null) {
    if (!text) return false
    if (onfound(text)) return true
    hint = 'Das ist ein anderer QR-Code. Gebraucht wird der aus der Nextcloud („QR-Code für mobile Apps“).'
    return false
  }

  onMount(() => {
    let stream: MediaStream | null = null
    let timer: ReturnType<typeof setTimeout> | undefined
    let over = false
    const stop = () => {
      over = true
      clearTimeout(timer)
      stream?.getTracks().forEach((t) => t.stop())
      running = false
    }
    async function start() {
      if (!navigator.mediaDevices?.getUserMedia) {
        error = 'Hier ist keine Kamera verfügbar. Ein Bild des QR-Codes geht auch.'
        return
      }
      try {
        stream = await navigator.mediaDevices.getUserMedia({ audio: false, video: { facingMode: 'environment', width: { ideal: 1280 }, height: { ideal: 720 } } })
      } catch (e) {
        error = `Kamera nicht verfügbar (${(e as Error).message}). Ein Bild des QR-Codes geht auch.`
        return
      }
      if (over || !video) return stop()
      video.srcObject = stream
      await video.play().catch(() => {})
      running = true
      let n = 0
      const look = () => {
        if (over || !video) return
        // Small pictures are quick, large ones find small codes: in turns.
        if (video.videoWidth && found(read(video, video.videoWidth, video.videoHeight, n++ % 3 ? 640 : 1280))) return stop()
        timer = setTimeout(look, 120)
      }
      look()
    }
    start()
    return stop
  })

  async function picture(file: File | undefined) {
    if (!file) return
    hint = ''
    try {
      const b = await createImageBitmap(file)
      const text = [1280, 640, 2400].map((l) => read(b, b.width, b.height, l)).find((t) => t)
      if (!text) hint = 'In diesem Bild ist kein QR-Code zu erkennen.'
      else found(text)
    } catch {
      hint = 'Das ist kein Bild.'
    }
  }
</script>

<div class="scan">
  {#if !error}
    <!-- svelte-ignore a11y_media_has_caption -->
    <video bind:this={video} playsinline muted class:running></video>
    <p class="hint">{running ? 'QR-Code ins Bild halten …' : 'Kamera wird eingeschaltet …'}</p>
  {:else}
    <p class="hint">{error}</p>
  {/if}
  {#if hint}<p class="warn-text">{hint}</p>{/if}
  <label class="file">Bild des QR-Codes wählen<input type="file" accept="image/*" onchange={(e) => picture(e.currentTarget.files?.[0])} /></label>
</div>

<style>
  .scan {
    display: grid;
    gap: 10px;
    justify-items: center;
  }
  video {
    width: min(100%, 420px);
    aspect-ratio: 1;
    object-fit: cover;
    border-radius: 12px;
    background: #000;
  }
  p {
    margin: 0;
    text-align: center;
  }
  .warn-text {
    color: #ff8f93;
    font-size: 13px;
  }
  .file {
    color: var(--accent);
    font-size: 14px;
    cursor: pointer;
    padding: 8px;
  }
  .file input {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
  }
</style>
