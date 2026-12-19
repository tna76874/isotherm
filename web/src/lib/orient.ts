// How the sensor image is shown: mirrored first (flip), then turned clockwise
// by quarter turns (0–3). Shared by the renderer, the viewer, the photo and the
// camera alignment, so all of them agree on what is where.

export interface Orient {
  flip: boolean
  /** Clockwise quarter turns, 0–3. */
  turn: number
}

export const quarter = (n: number) => ((Math.round(n) % 4) + 4) % 4

/** Orientation from the stored settings (180° checkbox) plus extra quarter turns. */
export function orient(flip: boolean, rotate: boolean, extra = 0): Orient {
  return { flip, turn: quarter((rotate ? 2 : 0) + extra) }
}

/** Size of the shown image for a sensor of w×h. */
export function viewSize(w: number, h: number, o: Orient): [number, number] {
  return o.turn % 2 ? [h, w] : [w, h]
}

/** Sensor pixel → view pixel. */
export function toView(x: number, y: number, w: number, h: number, o: Orient): [number, number] {
  if (o.flip) x = w - 1 - x
  let cw = w, ch = h
  for (let i = 0; i < o.turn; i++) {
    // Clockwise: (x, y) in cw×ch → (ch−1−y, x) in ch×cw.
    ;[x, y] = [ch - 1 - y, x]
    ;[cw, ch] = [ch, cw]
  }
  return [x, y]
}

/** View pixel → sensor pixel. */
export function toSensor(vx: number, vy: number, w: number, h: number, o: Orient): [number, number] {
  let [cw, ch] = viewSize(w, h, o)
  let x = vx, y = vy
  for (let i = 0; i < o.turn; i++) {
    // Counter-clockwise: (x, y) in cw×ch → (y, cw−1−x) in ch×cw.
    ;[x, y] = [y, cw - 1 - x]
    ;[cw, ch] = [ch, cw]
  }
  if (o.flip) x = w - 1 - x
  return [x, y]
}

/** Box in view pixels of a sensor rectangle. */
export function viewRect(x: number, y: number, rw: number, rh: number, w: number, h: number, o: Orient) {
  const p = toView(x, y, w, h, o), q = toView(x + rw - 1, y + rh - 1, w, h, o)
  return {
    x: Math.min(p[0], q[0]),
    y: Math.min(p[1], q[1]),
    w: Math.abs(p[0] - q[0]) + 1,
    h: Math.abs(p[1] - q[1]) + 1,
  }
}

/**
 * Quarter turns that keep a camera fixed to the phone upright on screen.
 * screen.orientation.angle is how far the screen content is turned
 * counter-clockwise from the natural orientation (90: phone turned to the
 * left); the image of a sensor fixed to the phone then has to turn back.
 */
export function screenTurn(angle: number): number {
  return quarter(-angle / 90)
}

// --- texture coordinates ---------------------------------------------------------
// uv runs 0..1 over an image. Mirroring and quarter turns are affine in uv:
// view_uv = M·sensor_uv + m (M column-major, as for WebGL's mat2).

export interface Affine {
  M: number[]
  m: number[]
}

/** Sensor uv → view uv for an orientation. */
export function uvAffine(o: Orient): Affine {
  let M = [1, 0, 0, 1], m = [0, 0]
  if (o.flip) (M = [-1, 0, 0, 1]), (m = [1, 0])
  for (let i = 0; i < o.turn; i++) {
    // Clockwise: (u, v) → (1 − v, u).
    M = [-M[1], M[0], -M[3], M[2]]
    m = [1 - m[1], m[0]]
  }
  return { M, m }
}

/** a∘b: first b, then a. */
export function compose(a: Affine, b: Affine): Affine {
  const [a0, a1, a2, a3] = a.M, [b0, b1, b2, b3] = b.M
  return {
    M: [a0 * b0 + a2 * b1, a1 * b0 + a3 * b1, a0 * b2 + a2 * b3, a1 * b2 + a3 * b3],
    m: [a0 * b.m[0] + a2 * b.m[1] + a.m[0], a1 * b.m[0] + a3 * b.m[1] + a.m[1]],
  }
}

export function invert(a: Affine): Affine {
  const [p, q, r, s] = a.M
  const d = p * s - r * q
  const M = [s / d, -q / d, -r / d, p / d]
  return { M, m: [-(M[0] * a.m[0] + M[2] * a.m[1]), -(M[1] * a.m[0] + M[3] * a.m[1])] }
}

/**
 * Orientation in which thermal and camera image were shown, from the transform
 * sensor uv → camera uv: the camera image is upright in the live view, so the
 * transform holds exactly that turn, plus the small alignment.
 */
export function orientOf(t: Affine): Orient {
  const flip = t.M[0] * t.M[3] - t.M[1] * t.M[2] < 0
  let best: Orient = { flip, turn: 0 }, most = -Infinity
  for (let turn = 0; turn < 4; turn++) {
    const { M } = compose(t, invert(uvAffine({ flip, turn })))
    if (M[0] + M[3] > most) (most = M[0] + M[3]), (best = { flip, turn })
  }
  return best
}
