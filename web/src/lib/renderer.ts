// WebGL2 renderer: raw u16 sensor values go to the GPU unchanged; the shader
// maps them through the colour range and palette.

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
uniform vec2 u_size;
uniform float u_lo;
uniform float u_hi;
uniform bool u_smooth;
in vec2 v_uv;
out vec4 o;

float px(ivec2 p) {
  p = clamp(p, ivec2(0), ivec2(u_size) - 1);
  return float(texelFetch(u_raw, p, 0).r);
}

void main() {
  float v;
  if (u_smooth) {
    vec2 q = v_uv * u_size - 0.5;
    ivec2 i = ivec2(floor(q));
    vec2 f = fract(q);
    v = mix(mix(px(i), px(i + ivec2(1, 0)), f.x),
            mix(px(i + ivec2(0, 1)), px(i + ivec2(1, 1)), f.x), f.y);
  } else {
    v = px(ivec2(floor(v_uv * u_size)));
  }
  float t = clamp((v - u_lo) / max(u_hi - u_lo, 1.0), 0.0, 1.0);
  o = texture(u_lut, vec2(t * (255.0 / 256.0) + 0.5 / 256.0, 0.5));
}`

function compile(gl: WebGL2RenderingContext, type: number, src: string) {
  const s = gl.createShader(type)!
  gl.shaderSource(s, src)
  gl.compileShader(s)
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader')
  return s
}

export class Renderer {
  private gl: WebGL2RenderingContext
  private raw: WebGLTexture
  private lutTex: WebGLTexture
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
    for (const n of ['u_raw', 'u_lut', 'u_size', 'u_lo', 'u_hi', 'u_smooth']) this.u[n] = gl.getUniformLocation(prog, n)

    const buf = gl.createBuffer()
    gl.bindBuffer(gl.ARRAY_BUFFER, buf)
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
    const loc = gl.getAttribLocation(prog, 'a_pos')
    gl.enableVertexAttribArray(loc)
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0)

    this.raw = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, this.raw)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    gl.uniform1i(this.u.u_raw, 0)

    this.lutTex = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, this.lutTex)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    gl.uniform1i(this.u.u_lut, 1)
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1)
  }

  setPalette(rgba: Uint8Array) {
    const gl = this.gl
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, this.lutTex)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba)
  }

  draw(raw: Uint16Array, w: number, h: number, lo: number, hi: number, smooth: boolean) {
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
    gl.uniform1f(this.u.u_lo, lo)
    gl.uniform1f(this.u.u_hi, hi)
    gl.uniform1i(this.u.u_smooth, smooth ? 1 : 0)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }
}
