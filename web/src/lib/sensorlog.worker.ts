import { SensorLog } from './sensorlog'

export type SensorReq =
  | { op: 'load'; url: string }
  | { op: 'curves'; from: number; to: number; n: number }
  | { op: 'at'; t: number }

const log = new SensorLog()

async function load(url: string) {
  const r = await fetch(url)
  if (r.status === 404) return []
  if (!r.ok || !r.body) throw new Error(`motion.csv: HTTP ${r.status}`)
  const reader = r.body.getReader()
  const dec = new TextDecoder()
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    log.push(dec.decode(value, { stream: true }))
  }
  log.end()
  return log.summary()
}

self.onmessage = async (e: MessageEvent<{ id: number; req: SensorReq }>) => {
  const { id, req } = e.data
  try {
    const result = req.op === 'load' ? await load(req.url) : req.op === 'curves' ? log.curves(req.from, req.to, req.n) : log.at(req.t)
    postMessage({ id, result })
  } catch (err) {
    postMessage({ id, error: (err as Error).message })
  }
}
