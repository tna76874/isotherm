// Encodes a camera picture as JPEG and sends it to the server, off the main
// thread (a full-size picture takes longer than a frame lasts).

self.onmessage = async (e: MessageEvent<{ id: number; bitmap: ImageBitmap; url: string }>) => {
  const { id, bitmap, url } = e.data
  try {
    const c = new OffscreenCanvas(bitmap.width, bitmap.height)
    c.getContext('2d')!.drawImage(bitmap, 0, 0)
    bitmap.close()
    const blob = await c.convertToBlob({ type: 'image/jpeg', quality: 0.85 })
    const r = await fetch(url, { method: 'POST', body: blob })
    const j = await r.json().catch(() => ({}))
    self.postMessage({ id, status: r.status, stored: !!j.stored, error: j.error ?? '' })
  } catch (err) {
    self.postMessage({ id, status: 0, stored: false, error: (err as Error).message })
  }
}
