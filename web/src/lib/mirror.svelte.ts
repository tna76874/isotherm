// What a client shows of the phone: the phone's live view packs its state, the
// client writes it into the same objects, so both use the same user interface.

import { camera, cameraSupported, resetAlign, setZoom, startCamera, switchOffCamera, turnMount, saveCameraSettings } from './camera.svelte'
import { camrec, saveCamrecSettings } from './camrec.svelte'
import { motion } from './motion.svelte'
import { sensors, setGps } from './sensors.svelte'
import { saveVoiceSettings, startVoice, stopVoice, voice, voiceSupported } from './voice.svelte'

/** Of the live view itself. */
export interface View {
  flip: boolean
  follow: boolean
  lastStopped: string | null
  error: string
}
const parts = () => ({
  camera: {
    on: camera.on,
    status: camera.status,
    error: camera.error,
    track: camera.track,
    busy: camera.busy,
    last: camera.last,
    aligns: camera.aligns,
    mount: camera.mount,
    mountSure: camera.mountSure,
    note: camera.note,
    zoom: camera.zoom,
    zoomOf: camera.zoomOf,
    own: camera.own,
  },
  camrec: { auto: camrec.auto, stored: camrec.stored, full: camrec.full, error: camrec.error },
  voice: { active: voice.active, busy: voice.busy, error: voice.error, auto: voice.auto },
  sensors: $state.snapshot(sensors),
  motion: { error: motion.error },
})
export type Live = ReturnType<typeof parts> & {
  view: View
  /** How long the sound has been running (the clocks of two devices differ). */
  voiceMs: number
  has: { camera: boolean; voice: boolean }
}

export const pack = (view: View): Live => ({
  ...parts(),
  view,
  voiceMs: voice.active ? Math.round((Date.now() - voice.localStart) / 1000) * 1000 : 0,
  has: { camera: cameraSupported(), voice: voiceSupported() },
})

/** On the client: takes over the phone's state. */
export function unpack(s: Live) {
  Object.assign(camera, s.camera)
  Object.assign(camrec, s.camrec)
  Object.assign(voice, s.voice, { has: s.has.voice })
  const start = Date.now() - s.voiceMs
  if (Math.abs(start - voice.localStart) > 1500) voice.localStart = start
  Object.assign(sensors, s.sensors)
  Object.assign(motion, s.motion)
  camera.has = s.has.camera
}

/** Commands that need nothing from the live view; false: not one of them. */
export function runCommon(name: string, args: unknown[], recordingId?: string): boolean {
  switch (name) {
    case 'turnMount':
      turnMount(Number(args[0]) || 1)
      return true
    case 'setZoom':
      setZoom(Number(args[0]) || 1)
      return true
    case 'camera':
      args[0] ? startCamera() : switchOffCamera()
      return true
    case 'resetAlign':
      resetAlign(sensors.screenAngle)
      return true
    case 'gps':
      setGps(!!args[0])
      return true
    case 'voice':
      if (!args[0]) stopVoice()
      else if (recordingId) startVoice(recordingId)
      return true
    case 'track':
      camera.track = !!args[0]
      saveCameraSettings()
      return true
    case 'camrec':
      camrec.auto = !!args[0]
      saveCamrecSettings()
      return true
    case 'voiceAuto':
      voice.auto = !!args[0]
      saveVoiceSettings()
      return true
  }
  return false
}
