// Server status, polled once a second by whichever view is open.

import { api, offline, type Status } from './api'

export const server = $state<{ status: Status | null; error: string }>({ status: null, error: '' })

export async function poll() {
  if (offline()) return // web viewer: no server
  try {
    server.status = await api.status()
    server.error = ''
  } catch (e) {
    server.error = String(e)
  }
}

let users = 0
let timer: ReturnType<typeof setInterval> | undefined
/** Starts polling; returns the function that stops it again. */
export function usePolling(): () => void {
  if (users++ === 0) {
    poll()
    timer = setInterval(poll, 1000)
  }
  return () => {
    if (--users === 0) clearInterval(timer)
  }
}
