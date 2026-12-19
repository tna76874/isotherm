// Encodes a camera picture as JPEG and sends it to the server, off the main
// thread. One worker per lane, see camrec.svelte.ts.

self.onmessage = async (e: MessageEvent<{ bitmap: ImageBitmap; url: string; quality: number }>) => {
  const { bitmap, url, quality } = e.data
  try {
    const c = new OffscreenCanvas(bitmap.width, bitmap.height)
    c.getContext('2d')!.drawImage(bitmap, 0, 0)
    bitmap.close()
    const blob = await c.convertToBlob({ type: 'image/jpeg', quality })
    const r = await fetch(url, { method: 'POST', body: blob })
    const j = await r.json().catch(() => ({}))
    self.postMessage({ status: r.status, stored: !!j.stored, error: j.error ?? '' })
  } catch (err) {
    self.postMessage({ status: 0, stored: false, error: (err as Error).message })
  }
}
