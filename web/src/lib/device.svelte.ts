// This device and the person measuring (device.rs): noted in every new
// measurement, together with the projects chosen for new measurements.

import { api, offline, type DeviceSettings, type ProjectRef } from './api'

export const device = $state<{ settings: DeviceSettings | null; error: string }>({ settings: null, error: '' })

export async function loadDevice() {
  if (offline()) return
  try {
    device.settings = await api.device()
  } catch {
    // older server, or away for a moment
  }
}

export async function setDevice(patch: { name?: string; operator?: string; projects?: ProjectRef[] }) {
  device.error = ''
  try {
    device.settings = await api.setDevice(patch)
  } catch (e) {
    device.error = (e as Error).message
  }
}
