import {
  Color, Group, Mesh, OrthographicCamera, Scene, ShaderMaterial, TorusGeometry, WebGLRenderer,
} from 'three'

interface State {
  player: HTMLAudioElement | null
  busy: boolean
  mode: number
  expanded: boolean
  focused: boolean
  still: boolean
}

export type GlassScene = ReturnType<typeof createGlass>

export function createGlass(canvas: HTMLCanvasElement, context: WebGL2RenderingContext,
  rings: { x: number; y: number; radius: number }[]) {
  const renderer = new WebGLRenderer({ canvas, context, alpha: true, antialias: true })
  const camera = new OrthographicCamera(-3.6, 3.6, 2.35, -2.35, 0.01, 50)
  camera.position.z = 12
  const scene = new Scene()
  const group = new Group()
  scene.add(group)
  const material = new ShaderMaterial({
    uniforms: {
      ramp: { value: ['#151455', '#050917', '#355eff', '#345fa8', '#65e3fa', '#c9e45d', '#edf9fc'].map(hex => new Color(hex)) },
      cursor: { value: -1 },
    },
    vertexShader: `
      varying vec3 normalView, point;
      void main() {
        vec4 p = modelViewMatrix * vec4(position, 1.);
        point = p.xyz;
        normalView = normalize(normalMatrix * normal);
        gl_Position = projectionMatrix * p;
      }`,
    fragmentShader: `
      uniform vec3 ramp[7];
      uniform float cursor;
      varying vec3 normalView, point;
      void main() {
        vec3 n = normalize(normalView);
        vec3 r = reflect(vec3(0., 0., -1.), n);
        float x = point.x * .16 + .5;
        float edge = pow(1. - clamp(n.z, 0., 1.), 2.);
        float key = max(0., dot(n, normalize(vec3(-.6, .95, .66))));
        float fill = max(0., dot(n, normalize(vec3(.76, -.8, .7))));
        float wave = .5 + .5 * sin(4.1*r.x + 2.4*r.z + point.x*.8 + point.y*.6);
        float stripe = pow(abs(sin(4.8*r.y + r.x*2. + point.x*.6)), 18.);
        float spec = pow(max(0., dot(r, normalize(vec3(-.47, .61, .91)))), 12.);
        float shine = pow(max(0., dot(r, normalize(vec3(.7, .38, .81)))), 32.);
        float b = .5 + .5 * sin(6.9*x + point.y*.77 + r.x*.78 + r.z*.3);
        vec3 color = mix(ramp[0], ramp[1], .31+.68*wave);
        color = mix(color, ramp[2], .05+.52*fill+.28*wave);
        color = mix(color, ramp[3], key*.32);
        color = mix(color, ramp[4], .09*wave+.56*key*b+.23*edge);
        color = mix(color, ramp[5], smoothstep(.30,.96,1.-b)*(.21+.61*key+.14*stripe));
        color *= .27 + .75 * smoothstep(-.95, .85, point.z + 12.);
        color *= .36 + .59*wave + .37*key;
        color = mix(color, ramp[6], clamp(.88*spec+.83*shine+.25*stripe+.54*edge*edge,0.,1.));
        color += .42 * ramp[5] * (1. - smoothstep(0., .055, abs(x - cursor)));
        gl_FragColor = vec4(color, 1.);
        #include <colorspace_fragment>
      }`,
  })
  const meshes = rings.map(({ radius }) => {
    const mesh = new Mesh(new TorusGeometry(radius, 0.086, 16, 88).scale(0.64, 1, 0.88), material)
    mesh.rotation.order = 'ZYX'
    group.add(mesh)
    return mesh
  })

  let state: State = { player: null, busy: false, mode: 0, expanded: false, focused: false, still: true }
  let frame = 0, last = 0, elapsed = 0, mode = 0, spread = 0
  let targetX = 0, targetY = 0, tiltX = 0, tiltY = 0
  let visible = true, dirty = true

  function wake() {
    if (visible && !document.hidden && !frame) frame = requestAnimationFrame(draw)
  }

  function draw(now: number) {
    frame = 0
    if (!visible || document.hidden) return
    if (!dirty && now - last < 1000 / 30) return wake()
    const dt = Math.min(now - last, 80) / 1000
    last = now
    dirty = false
    const { player, still, busy } = state
    const running = player && !player.paused && !player.ended
    if (!still && (!player || busy || running)) elapsed += dt
    const ease = still ? 1 : 1 - Math.exp(-7 * dt)
    spread += (Number(state.expanded) - spread) * ease
    mode += (state.mode - mode) * ease
    const aimX = still ? 0 : state.focused ? 0.7 : targetX
    const aimY = still ? 0 : state.focused ? -0.5 : targetY
    tiltX += (aimX - tiltX) * ease
    tiltY += (aimY - tiltY) * ease
    const position = player && Number.isFinite(player.duration) && player.duration > 0
      ? player.currentTime / player.duration : -1
    material.uniforms.cursor.value = busy && !still ? (elapsed * 0.45) % 1 : position
    group.rotation.set(tiltY * 0.17, -0.22 + tiltX * 0.23, 0.195 + 0.025 * Math.sin(elapsed))
    group.scale.setScalar(1 - 0.1 * spread)
    meshes.forEach((mesh, i) => {
      const f = i / (rings.length - 1)
      const pulse = still ? 0 : Math.sin(elapsed * (busy ? 3 : 1.3) - f * 7)
      const strength = Math.exp(-(((f - position) * 10) ** 2))
      mesh.position.set(rings[i].x * (1 + 0.15 * spread),
        rings[i].y + 0.09 * pulse + 0.14 * Math.sin(f * 7 + mode) * mode / 3,
        0.14 * Math.sin(f * 7.2) + spread * Math.sin(f * 5))
      mesh.rotation.set(0.46 * Math.cos(6.4 * f + mode * 0.45) + 0.06 * pulse,
        1.1 + 0.28 * Math.cos(f * 9.6 + mode) + 0.33 * spread, 0.31 * Math.sin(7 * f + mode * 0.48))
      mesh.scale.setScalar(1 + 0.04 * pulse + (running && !still ? 0.11 * strength : 0))
    })
    renderer.render(scene, camera)
    const settling = Math.abs(mode - state.mode) + Math.abs(spread - Number(state.expanded))
      + Math.abs(tiltX - aimX) + Math.abs(tiltY - aimY) > 0.001
    if (!still && (settling || running || !player || busy)) wake()
  }

  function move(event: PointerEvent) {
    if (state.still || event.pointerType === 'touch') return
    const rect = canvas.getBoundingClientRect()
    targetX = (event.clientX - rect.left) / rect.width * 2 - 1
    targetY = (event.clientY - rect.top) / rect.height * 2 - 1
    wake()
  }

  function reset() {
    targetX = targetY = 0
    wake()
  }

  const resize = new ResizeObserver(() => {
    const { clientWidth: width, clientHeight: height } = canvas
    if (!width || !height) return
    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.5))
    renderer.setSize(width, height, false)
    const half = Math.max(2.35, 3.6 * height / width)
    camera.top = half
    camera.bottom = -half
    camera.right = half * width / height
    camera.left = -camera.right
    camera.updateProjectionMatrix()
    dirty = true
    wake()
  })
  const visibility = new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; wake() })
  resize.observe(canvas)
  visibility.observe(canvas)
  document.addEventListener('visibilitychange', wake)
  canvas.addEventListener('pointermove', move)
  canvas.addEventListener('pointerleave', reset)
  return {
    update(next: State) { state = next; dirty = true; wake() },
    dispose() {
      cancelAnimationFrame(frame)
      resize.disconnect()
      visibility.disconnect()
      document.removeEventListener('visibilitychange', wake)
      canvas.removeEventListener('pointermove', move)
      canvas.removeEventListener('pointerleave', reset)
      meshes.forEach(mesh => mesh.geometry.dispose())
      material.dispose()
      renderer.dispose()
    },
  }
}
