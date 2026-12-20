// WebGL2 renderer: raw u16 sensor values go to the GPU unchanged; the shader
// maps them through the colour range and palette. It draws in view orientation
// (mirrored/turned, see orient.ts) and can lay the phone camera image over the
// thermal image.

import type { Orient } from './orient'
import type { Scale } from './colorrange'

const VS = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x * 0.5 + 0.5, 0.5 - a_pos.y * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`

const FS = `#version 300 es
precision highp float;
precision highp usampler2D;
uniform usampler2D u_raw;
uniform sampler2D u_lut;
uniform sampler2D u_cam;
uniform vec2 u_size;
// Colour scale, see colorrange.ts: lo, hi, a, b and the parts outside a…b.
uniform vec4 u_range;
uniform vec4 u_tails; // below, above, wBelow, wAbove
uniform bool u_smooth;
uniform bool u_flip;
uniform int u_turn;
// Camera overlay: 0 off, 1 blend, 2 edges. cam_uv = u_camA * view_uv + u_camB.
uniform int u_camMode;
uniform float u_camStrength;
uniform mat2 u_camA;
uniform vec2 u_camB;
uniform vec2 u_camTexel;
// More than 1: the thermal image is smaller, with the camera picture around it (aligning).
uniform float u_stage;
in vec2 v_uv;
out vec4 o;

float px(ivec2 p) {
  p = clamp(p, ivec2(0), ivec2(u_size) - 1);
  return float(texelFetch(u_raw, p, 0).r);
}

float squeeze(float x, float w) {
  return w > 0.0 ? w * log(1.0 + x / w) : x;
}

// Place on the palette, 0..1 (scalePos in colorrange.ts).
float place(float v) {
  v = clamp(v, u_range.x, u_range.y);
  float span = u_range.w - u_range.z;
  float y = v - u_range.z;
  if (v < u_range.z) y = -squeeze(u_range.z - v, u_tails.z);
  else if (v > u_range.w) y = span + squeeze(v - u_range.w, u_tails.w);
  return (y + u_tails.x) / max(u_tails.x + span + u_tails.y, 1.0);
}

float luma(vec2 uv) {
  return dot(texture(u_cam, uv).rgb, vec3(0.299, 0.587, 0.114));
}

void main() {
  // View -> sensor: undo the clockwise quarter turns, then the mirroring.
  vec2 uv = (v_uv - 0.5) * u_stage + 0.5;
  if (any(lessThan(uv, vec2(0.0))) || any(greaterThan(uv, vec2(1.0)))) {
    vec2 c = u_camA * uv + u_camB;
    bool in_cam = u_camMode != 0 && all(greaterThanEqual(c, vec2(0.0))) && all(lessThanEqual(c, vec2(1.0)));
    o = vec4(in_cam ? texture(u_cam, c).rgb * 0.6 : vec3(0.07), 1.0);
    return;
  }
  vec2 s = uv;
  for (int i = 0; i < 3; i++) {
    if (i < u_turn) s = vec2(s.y, 1.0 - s.x);
  }
  if (u_flip) s.x = 1.0 - s.x;

  float v;
  if (u_smooth) {
    vec2 q = s * u_size - 0.5;
    ivec2 i = ivec2(floor(q));
    vec2 f = fract(q);
    v = mix(mix(px(i), px(i + ivec2(1, 0)), f.x),
            mix(px(i + ivec2(0, 1)), px(i + ivec2(1, 1)), f.x), f.y);
  } else {
    v = px(ivec2(floor(s * u_size)));
  }
  float t = clamp(place(v), 0.0, 1.0);
  vec3 heat = texture(u_lut, vec2(t * (255.0 / 256.0) + 0.5 / 256.0, 0.5)).rgb;

  if (u_camMode != 0) {
    vec2 c = u_camA * uv + u_camB;
    if (all(greaterThanEqual(c, vec2(0.0))) && all(lessThanEqual(c, vec2(1.0)))) {
      if (u_camMode == 1) {
        heat = mix(heat, texture(u_cam, c).rgb, u_camStrength);
      } else {
        // Outlines from the camera (high-pass of the brightness) on the thermal colours.
        vec2 d = u_camTexel * 1.5;
        float l = luma(c);
        float blur = (luma(c + vec2(d.x, 0.0)) + luma(c - vec2(d.x, 0.0)) +
                      luma(c + vec2(0.0, d.y)) + luma(c - vec2(0.0, d.y))) * 0.25;
        heat = clamp(heat + vec3((l - blur) * 6.0 * u_camStrength), 0.0, 1.0);
      }
    }
  }
  o = vec4(heat, 1.0);
}`

function compile(gl: WebGL2RenderingContext, type: number, src: string) {
  const s = gl.createShader(type)!
  gl.shaderSource(s, src)
  gl.compileShader(s)
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader')
  return s
}

export interface CameraOverlay {
  /** Live camera, or a stored picture (analysis). */
  video: HTMLVideoElement | ImageBitmap | HTMLCanvasElement
  mode: 'blend' | 'edges'
  /** 0..1 */
  strength: number
  /** cam_uv = A·view_uv + b, A column-major (see align.ts uvMatrix). */
  A: number[]
  b: number[]
}

export class Renderer {
  private gl: WebGL2RenderingContext
  private raw: WebGLTexture
  private lutTex: WebGLTexture
  private camTex: WebGLTexture
  private u: Record<string, WebGLUniformLocation | null> = {}
  private size: [number, number] = [0, 0]

  constructor(readonly canvas: HTMLCanvasElement) {
    const gl = canvas.getContext('webgl2', { preserveDrawingBuffer: true, antialias: false })
    if (!gl) throw new Error('WebGL2 wird von diesem Browser nicht unterstützt')
    this.gl = gl
    const prog = gl.createProgram()!
    gl.attachShader(prog, compile(gl, gl.VERTEX_SHADER, VS))
    gl.attachShader(prog, compile(gl, gl.FRAGMENT_SHADER, FS))
    gl.linkProgram(prog)
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog) ?? 'link')
    gl.useProgram(prog)
    for (const n of [
      'u_raw', 'u_lut', 'u_cam', 'u_size', 'u_range', 'u_tails', 'u_smooth', 'u_flip', 'u_turn',
      'u_camMode', 'u_camStrength', 'u_camA', 'u_camB', 'u_camTexel', 'u_stage',
    ])
      this.u[n] = gl.getUniformLocation(prog, n)

    const buf = gl.createBuffer()
    gl.bindBuffer(gl.ARRAY_BUFFER, buf)
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
    const loc = gl.getAttribLocation(prog, 'a_pos')
    gl.enableVertexAttribArray(loc)
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0)

    const texture = (unit: number, filter: number) => {
      const t = gl.createTexture()!
      gl.activeTexture(gl.TEXTURE0 + unit)
      gl.bindTexture(gl.TEXTURE_2D, t)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
      return t
    }
    this.raw = texture(0, gl.NEAREST)
    gl.uniform1i(this.u.u_raw, 0)
    this.lutTex = texture(1, gl.LINEAR)
    gl.uniform1i(this.u.u_lut, 1)
    this.camTex = texture(2, gl.LINEAR)
    gl.uniform1i(this.u.u_cam, 2)
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1)
  }

  setPalette(rgba: Uint8Array) {
    const gl = this.gl
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, this.lutTex)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba)
  }

  draw(
    raw: Uint16Array,
    w: number,
    h: number,
    s: Scale,
    smooth: boolean,
    o: Orient = { flip: false, turn: 0 },
    cam: CameraOverlay | null = null,
    stage = 1,
  ) {
    const gl = this.gl
    const c = this.canvas
    const dpr = window.devicePixelRatio || 1
    const cw = Math.max(1, Math.round(c.clientWidth * dpr))
    const ch = Math.max(1, Math.round(c.clientHeight * dpr))
    if (c.width !== cw || c.height !== ch) {
      c.width = cw
      c.height = ch
    }
    gl.viewport(0, 0, cw, ch)
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, this.raw)
    if (this.size[0] !== w || this.size[1] !== h) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.R16UI, w, h, 0, gl.RED_INTEGER, gl.UNSIGNED_SHORT, raw)
      this.size = [w, h]
    } else {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, w, h, gl.RED_INTEGER, gl.UNSIGNED_SHORT, raw)
    }
    gl.uniform2f(this.u.u_size, w, h)
    gl.uniform4f(this.u.u_range, s.lo, s.hi, s.a, s.b)
    gl.uniform4f(this.u.u_tails, s.below, s.above, s.wBelow, s.wAbove)
    gl.uniform1i(this.u.u_smooth, smooth ? 1 : 0)
    gl.uniform1i(this.u.u_flip, o.flip ? 1 : 0)
    gl.uniform1i(this.u.u_turn, o.turn)
    gl.uniform1f(this.u.u_stage, stage)

    let mode = 0
    const [camW, camH] = cam
      ? cam.video instanceof HTMLVideoElement
        ? cam.video.readyState >= 2 ? [cam.video.videoWidth, cam.video.videoHeight] : [0, 0]
        : [cam.video.width, cam.video.height]
      : [0, 0]
    if (cam && cam.strength > 0 && camW > 0) {
      gl.activeTexture(gl.TEXTURE2)
      gl.bindTexture(gl.TEXTURE_2D, this.camTex)
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, cam.video)
      gl.uniformMatrix2fv(this.u.u_camA, false, cam.A)
      gl.uniform2f(this.u.u_camB, cam.b[0], cam.b[1])
      gl.uniform2f(this.u.u_camTexel, 1 / camW, 1 / camH)
      gl.uniform1f(this.u.u_camStrength, cam.strength)
      mode = cam.mode === 'blend' ? 1 : 2
    }
    gl.uniform1i(this.u.u_camMode, mode)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }
}
