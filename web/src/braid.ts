import {
  Color, DataTexture, DoubleSide, Group, LinearFilter, LinearSRGBColorSpace, Mesh, PerspectiveCamera, Plane,
  PlaneGeometry, Raycaster, RedFormat, Scene, ShaderMaterial, Vector2, Vector3, WebGLRenderer,
} from 'three'
import { bands, maxSpeakers, speakerColors, trackData, trackRows, type Range, type Shape, type Span } from './voice'

export type Pose = 'home' | 'who' | 'search' | 'ask' | 'lyrics' | 'end' | 'studio'
export interface BraidState {
  shape: Shape
  spans: Span[]
  speakers: number
  ranges?: Range[]
  pose: Pose
  /** Where the strands rest while nothing plays. */
  time: () => number
  level: () => number
  playing: boolean
  lit: boolean
  still: boolean
}
export type Braid = ReturnType<typeof createBraid>

const color = (hex: string) => new Color().setStyle(hex, LinearSRGBColorSpace)
const background = color('#0b0c0d')
const span = 20

// Camera position and target, relative to the moment being shown.
const poses: Record<Pose, number[]> = {
  home: [-1.6, 1.4, 5, 0, -1.1, 0],
  who: [1.8, 0.2, 4.4, 0, -0.2, 0],
  search: [-1.2, 0.5, 3, 0, -0.1, 0],
  ask: [1.4, -0.6, 3, 0, 0, 0],
  lyrics: [-2.6, 3, 3.4, 0, -0.8, 0],
  end: [0, 2, 8, 0, 0, 0],
  studio: [0.4, 0.3, 5.2, 0, -0.5, 0],
}

const shared = `
  uniform sampler2D spectrum, track;
  uniform float head, lit, live, len, base, reach, me, count, named;
  uniform vec3 bg, tone;
  float band(float u, float f) { return texture2D(spectrum, vec2(u, clamp(f, .01, .99))).r; }
  float row(float u, float r) { return texture2D(track, vec2(u, (r + .5) / ${trackRows}.)).r; }`

const vertexShader = `${shared}
  varying float at, height;
  varying vec3 world, bump;
  varying vec2 cell;
  float along(float x) { return (base + x * ${span}.) / len; }
  float swell(float u, float around) {
    float f = .5 + .5 * cos(around * 6.28318);
    float now = exp(-pow((u - head) * len * 1.6, 2.)) * live * .5;
    return row(u, me) * (.16 + .95 * pow(band(u, f * .8 + .02), 1.5) * (1. + now)) * mix(.3, 1., row(u, 6.));
  }
  vec3 place(vec2 p) {
    float u = clamp(along(p.x), 0., 1.), y = u * len;
    float a = y * .62 + me * 6.28318 / count, v = p.y * 6.28318;
    float ends = smoothstep(0., .26, y) * smoothstep(0., .26, len - y);
    float r = (.085 + swell(u, p.y)) * ends, wide = .4 + .07 * (count - 2.);
    return vec3(cos(a) * wide + cos(v) * r, -y, sin(a) * wide + sin(v) * r);
  }
  void main() {
    vec2 p = position.xy + .5;
    p.x -= .5;
    at = along(p.x);
    height = swell(clamp(at, 0., 1.), p.y);
    world = place(p);
    vec3 a = place(p + vec2(.0007, 0.)) - place(p - vec2(.0007, 0.));
    vec3 b = place(p + vec2(0., .012)) - place(p - vec2(0., .012));
    bump = normalize(cross(a, b) + vec3(1e-6));
    cell = vec2(at * len * 70., p.y * 160.);
    gl_Position = projectionMatrix * viewMatrix * vec4(world, 1.);
  }`

const fragmentShader = `${shared}
  varying float at, height;
  varying vec3 world, bump;
  varying vec2 cell;
  float grain(vec2 p) { return fract(sin(dot(floor(p), vec2(12.9898, 78.233))) * 43758.5453); }
  void main() {
    if (at < 0. || at > 1.) discard;
    vec3 view = cameraPosition - world;
    float distance = length(view);
    view /= distance;
    vec3 n = normalize(bump);
    if (dot(n, view) < 0.) n = -n;
    vec3 ink = mix(vec3(.72, .71, .69), tone, named), key = normalize(vec3(-.55, .62, .5));
    float d = max(dot(n, key), 0.), rim = pow(1. - max(dot(n, view), 0.), 2.5);
    float shine = pow(max(dot(reflect(-key, n), view), 0.), 22.);
    float played = max(lit, 1. - smoothstep(-.035, .035, (at - head) * len));
    float near = exp(-pow((at - head) * len * 1.1, 2.));
    float strata = at * len * 7., emphasis = row(at, 6.);
    float line = 1. - smoothstep(0., 1.3, abs(fract(strata) - .5) / fwidth(strata));
    float body = smoothstep(.02, .75, .22 + height * 1.1);
    vec3 c = vec3(.115, .117, .122) * (.45 + 1.25 * d) * (1. + .35 * (1. - played));
    c += ink * body * (.16 + 1.02 * d) * mix(.05, 1., played) * emphasis;
    c += ink * line * .24 * (.3 + body) * mix(.35, 1., emphasis);
    c += (shine * .35 + rim * .16) * mix(ink, vec3(1.), .5) * mix(.25, 1., emphasis);
    c += ink * near * (.12 + .38 * live) * (.42 + height * 1.1);
    c /= 1. + max(max(c.r, max(c.g, c.b)) - 1., 0.) * .8;
    c *= .93 + .14 * grain(cell);
    gl_FragColor = vec4(mix(c, bg, smoothstep(reach + 1., reach + 7.5, distance)), 1.);
  }`

function texture(data: Uint8Array<ArrayBuffer>, width: number, height: number) {
  const map = new DataTexture(data, width, height, RedFormat)
  map.minFilter = map.magFilter = LinearFilter
  map.unpackAlignment = 1
  map.needsUpdate = true
  return map
}

export function createBraid(canvas: HTMLCanvasElement, context: WebGL2RenderingContext, first: BraidState) {
  const renderer = new WebGLRenderer({ canvas, context, antialias: true })
  renderer.setClearColor(background)
  renderer.outputColorSpace = LinearSRGBColorSpace
  const scene = new Scene(), group = new Group(), camera = new PerspectiveCamera(38, 1, 0.1, 60)
  scene.add(group)
  const uniforms = {
    spectrum: { value: null as DataTexture | null }, track: { value: null as DataTexture | null },
    head: { value: 0 }, lit: { value: 1 }, live: { value: 0 }, len: { value: 1 }, base: { value: 0 },
    reach: { value: 8 }, count: { value: 2 }, named: { value: 0 }, bg: { value: background },
  }
  const small = () => window.innerWidth <= 820
  const geometry = new PlaneGeometry(1, 1, small() ? 800 : 1400, small() ? 36 : 64)
  const materials = Array.from({ length: maxSpeakers }, (_, me) => new ShaderMaterial({
    vertexShader, fragmentShader, side: DoubleSide,
    uniforms: { ...uniforms, me: { value: me }, tone: { value: color(speakerColors[me]) } },
  }))
  const strands = materials.map(material => {
    const mesh = new Mesh(geometry, material)
    mesh.frustumCulled = false
    group.add(mesh)
    return mesh
  })
  let state = first
  let goal: Uint8Array | undefined
  let frame = 0, last = 0, width = 1, height = 1, fresh = true, disposed = false
  const view = new Array<number>(6).fill(0), shift = [0, 0], pointer = [0, 0], tilt = [0, 0]

  function wake() {
    if (!frame && !disposed && (!document.hidden || fresh)) frame = requestAnimationFrame(draw)
  }

  function settle(k: number) {
    const map = uniforms.track.value
    if (!goal || !map) return false
    const data = map.image.data as Uint8Array
    let moving = false
    for (let i = 0; i < data.length; i++) {
      const d = goal[i] - data[i]
      if (Math.abs(d) > 2 && k < 1) {
        data[i] += Math.trunc(d * k) || Math.sign(d)
        moving = true
      } else data[i] = goal[i]
    }
    map.needsUpdate = true
    if (!moving) goal = undefined
    return moving
  }

  function draw(now: number) {
    frame = 0
    const dt = Math.min(0.05, (now - last) / 1000 || 0.016)
    last = now
    const snap = fresh || state.still
    const k = snap ? 1 : 1 - Math.exp(-4.2 * dt)
    const { duration } = state.shape, len = uniforms.len.value
    const time = Math.min(duration, state.time()), at = -time / duration * len
    const live = state.still ? 0 : state.level()
    let left = 0
    const ease = (from: number, to: number) => {
      left = Math.max(left, Math.abs(to - from))
      return from + (to - from) * k
    }
    const target = poses[state.pose].map((value, i) => i % 3 === 1 ? value + at : value)
    const back = small() ? 1.75 : 1
    for (let i = 0; i < 3; i++) target[i] = target[i + 3] + (target[i] - target[i + 3]) * back
    // A long jump would fly past the whole recording, so land near it and glide in.
    const leap = target[4] - view[4]
    if (Math.abs(leap) > 7) {
      const skip = leap - Math.sign(leap) * 3
      view[1] += skip
      view[4] += skip
    }
    for (let i = 0; i < 6; i++) view[i] = ease(view[i], target[i])
    const studio = state.pose === 'studio'
    const offset = studio ? (small() ? [0.22, -0.2] : [0.37, 0]) : small() ? [0.27, 0.22] : [0.24, 0]
    for (let i = 0; i < 2; i++) {
      shift[i] = ease(shift[i], offset[i])
      tilt[i] = ease(tilt[i], state.still ? 0 : pointer[i])
    }
    uniforms.lit.value = ease(uniforms.lit.value, state.lit ? 1 : 0)
    uniforms.named.value = ease(uniforms.named.value, state.speakers ? 1 : 0)
    uniforms.count.value = ease(uniforms.count.value, Math.max(2, Math.min(maxSpeakers, state.speakers)))
    uniforms.head.value = time / duration
    uniforms.live.value = live
    uniforms.reach.value = Math.hypot(view[0] - view[3], view[1] - view[4], view[2] - view[5])
    // Snap the window to whole steps so the surface does not shimmer as it moves.
    const step = span / geometry.parameters.widthSegments
    uniforms.base.value = Math.round(-view[4] / step) * step
    camera.position.set(view[0] + tilt[0] * 0.5, view[1] - tilt[1] * 0.3, view[2])
    camera.lookAt(view[3], view[4], view[5])
    camera.setViewOffset(width, height, -shift[0] * width, -shift[1] * height, width, height)
    const moving = settle(snap ? 1 : 1 - Math.exp(-7 * dt))
    fresh = false
    renderer.render(scene, camera)
    if (state.playing || moving || left > 0.002 || live > 0.01) wake()
  }

  function load({ shape, spans, ranges, speakers }: BraidState, reset: boolean) {
    const data = trackData(shape, spans, ranges)
    if (reset) {
      uniforms.spectrum.value?.dispose()
      uniforms.track.value?.dispose()
      uniforms.spectrum.value = texture(shape.spectrum, shape.bins, bands)
      uniforms.track.value = texture(data, shape.bins, trackRows)
      uniforms.len.value = Math.max(6, Math.min(shape.duration * 1.25, shape.bins / 20))
      goal = undefined
    } else goal = data
    const count = Math.max(2, Math.min(maxSpeakers, speakers))
    strands.forEach((strand, i) => { strand.visible = i < count })
  }

  const resize = new ResizeObserver(() => {
    const { clientWidth, clientHeight } = canvas
    if (!clientWidth || !clientHeight) return
    width = clientWidth
    height = clientHeight
    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.5))
    renderer.setSize(width, height, false)
    camera.aspect = width / height
    camera.fov = small() ? 50 : 38
    camera.updateProjectionMatrix()
    fresh = true
    wake()
  })
  load(first, true)
  resize.observe(canvas)
  document.addEventListener('visibilitychange', wake)

  return {
    wake,
    update(next: BraidState) {
      const before = state
      state = next
      if (next.shape !== before.shape) load(next, true)
      else if (next.spans !== before.spans || next.ranges !== before.ranges) load(next, false)
      wake()
    },
    aim(x: number, y: number) {
      pointer[0] = x
      pointer[1] = y
      if (!state.still) wake()
    },
    /** Seconds under a point on screen, or undefined when it misses the strands. */
    pick(x: number, y: number) {
      const box = canvas.getBoundingClientRect(), ray = new Raycaster()
      ray.setFromCamera(new Vector2((x - box.left) / box.width * 2 - 1, 1 - (y - box.top) / box.height * 2), camera)
      const hit = ray.ray.intersectPlane(new Plane(new Vector3(0, 0, 1), 0), new Vector3())
      const time = hit && Math.abs(hit.x) < 1.3 ? -hit.y / uniforms.len.value * state.shape.duration : -1
      return time >= 0 && time <= state.shape.duration ? time : undefined
    },
    dispose() {
      disposed = true
      cancelAnimationFrame(frame)
      resize.disconnect()
      document.removeEventListener('visibilitychange', wake)
      geometry.dispose()
      materials.forEach(material => material.dispose())
      uniforms.spectrum.value?.dispose()
      uniforms.track.value?.dispose()
      renderer.dispose()
    },
  }
}
