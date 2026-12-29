import { useEffect, useMemo, useRef, useState, type RefObject } from 'react'
import type { Braid, BraidState, Pose } from './braid'
import type { Turn } from './lib/types'
import { createMeter } from './meter'
import { loadSampleShape, sampleBeats, sampleTurns } from './sample'
import {
  analyzeShape, decodeSamples, plainShape, speakerColors, speakerNames, speakerSpans, type Range, type Shape,
} from './voice'

const meters = new WeakMap<HTMLAudioElement, ReturnType<typeof createMeter>>()
const none: Turn[] = []

function strand(phase: number) {
  const points = Array.from({ length: 41 }, (_, i) => {
    const y = i * 25 - 60
    return `${i ? 'L' : 'M'}${(200 + 92 * Math.sin(y * 0.0105 + phase)).toFixed(1)} ${y}`
  })
  return points.join('')
}

/** Shown before the 3D loads, and whenever WebGL is unavailable. */
function Still({ named }: { named: boolean }) {
  const colors = named ? speakerColors : ['#b9b7b2', '#908f8b']
  return <svg className="still" viewBox="0 0 400 900" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
    <path d={strand(0)} stroke={colors[0]} />
    <path d={strand(Math.PI)} stroke={colors[1]} />
  </svg>
}

function useReducedMotion() {
  const [reduced, setReduced] = useState(() => !!globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches)
  useEffect(() => {
    const media = matchMedia('(prefers-reduced-motion: reduce)')
    const update = () => setReduced(media.matches)
    media.addEventListener('change', update)
    return () => media.removeEventListener('change', update)
  }, [])
  return reduced
}

/** Visitors saving data, or on a slow connection, keep the still picture until they open a recording. */
function savesData() {
  const connection = (globalThis.navigator as { connection?: { saveData?: boolean; effectiveType?: string } } | undefined)?.connection
  return !!connection?.saveData || /2g|3g/.test(connection?.effectiveType ?? '')
}

async function duration(player: HTMLAudioElement, signal: AbortSignal) {
  if (player.readyState < 1) {
    await new Promise<void>(resolve => {
      const done = () => resolve()
      for (const name of ['loadedmetadata', 'error']) player.addEventListener(name, done, { once: true, signal })
      signal.addEventListener('abort', done, { once: true })
      setTimeout(done, 8000)
    })
  }
  signal.throwIfAborted()
  return Number.isFinite(player.duration) ? player.duration : 0
}

export function World({ audio, source, linked = false, turns, ranges, glide = false, pose }: {
  audio: RefObject<HTMLAudioElement | null>
  source?: Blob
  /** The recording is a link, so its strands come from the transcript alone. */
  linked?: boolean
  turns: Turn[]
  ranges?: Range[]
  /** Show the first highlighted moment until the visitor plays or seeks. */
  glide?: boolean
  pose: Pose
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const braid = useRef<Braid | null>(null)
  const latest = useRef<BraidState | null>(null)
  const [seen, setPainted] = useState(false)
  const [ready, setReady] = useState(false)
  const [playing, setPlaying] = useState(false)
  const [started, setStarted] = useState(false)
  const [moved, setMoved] = useState<Range[]>()
  const [loaded, setLoaded] = useState<{ source?: Blob; shape: Shape }>()
  const reduced = useReducedMotion()
  // Visitors with no recording see the strands of the sample.
  const demo = !source && !linked
  const painted = seen && !(demo && savesData())
  const cast = demo ? sampleTurns : turns
  const spans = useMemo(() => speakerSpans(cast), [cast])
  const known = !linked && loaded && loaded.source === source
  const plain = useMemo(() => plainShape(0, spans), [spans])

  useEffect(() => {
    let frame = 0
    if (!window.PerformanceObserver?.supportedEntryTypes?.includes('paint')) {
      frame = requestAnimationFrame(() => { frame = requestAnimationFrame(() => setPainted(true)) })
      return () => cancelAnimationFrame(frame)
    }
    const observer = new PerformanceObserver(entries => {
      if (entries.getEntriesByName('first-contentful-paint').length) setPainted(true)
    })
    observer.observe({ type: 'paint', buffered: true })
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    if (!painted || linked) return
    const controller = new AbortController()
    const { signal } = controller
    async function read() {
      if (!source) {
        const shape = await loadSampleShape()
        if (!signal.aborted) setLoaded({ shape })
        return
      }
      const blob = source
      const seconds = await duration(audio.current!, signal)
      try {
        // Decoding holds the whole recording in memory. Longer files use speaker turns alone.
        if (blob.size > 120_000_000 || seconds > 1800) throw new Error('Too long to decode')
        const { samples, rate } = await decodeSamples(blob)
        signal.throwIfAborted()
        setLoaded({ source, shape: await analyzeShape(samples, rate, signal) })
      } catch {
        if (!signal.aborted) setLoaded({ source, shape: plainShape(seconds, []) })
      }
    }
    read().catch(() => {})
    return () => controller.abort()
  }, [painted, source, linked, audio])

  // A plain shape gains its outline from the transcript once there is one.
  const shape = useMemo(() => {
    if (!known) return plain
    return loaded.shape.plain && spans.length ? plainShape(loaded.shape.duration, spans) : loaded.shape
  }, [known, loaded, plain, spans])

  useEffect(() => {
    const player = audio.current!
    if (!meters.has(player)) meters.set(player, createMeter(player))
    const sync = () => {
      setPlaying(!player.paused && !player.ended)
      setStarted(player.currentTime > 0.05)
      braid.current?.wake()
    }
    const start = () => { meters.get(player)!.start(); sync() }
    const events = ['pause', 'ended', 'seeking', 'seeked', 'loadedmetadata', 'emptied']
    player.addEventListener('play', start)
    events.forEach(name => player.addEventListener(name, sync))
    return () => {
      player.removeEventListener('play', start)
      events.forEach(name => player.removeEventListener(name, sync))
    }
  }, [audio])

  // Seeking or playing hands the view back to the player until the highlights change.
  useEffect(() => {
    const player = audio.current!
    const take = () => setMoved(ranges)
    const events = ['play', 'seeking']
    events.forEach(name => player.addEventListener(name, take))
    return () => events.forEach(name => player.removeEventListener(name, take))
  }, [audio, ranges])

  const preview = glide && ranges && moved !== ranges && !playing
    ? (ranges[0][0] + Math.min(ranges[0][1], ranges[0][0] + 3)) / 2 : undefined
  const beat = demo ? sampleBeats[pose] : undefined
  const state = useMemo<BraidState>(() => ({
    shape, spans, pose, playing, still: reduced,
    speakers: speakerNames(cast).length,
    ranges: beat?.ranges ?? ranges,
    lit: !playing && (!!ranges || !started),
    time: () => beat ? beat.time : preview ?? audio.current?.currentTime ?? 0,
    level: () => {
      const player = audio.current
      if (!player) return 0
      const bin = Math.min(shape.bins - 1, Math.floor(player.currentTime / shape.duration * shape.bins))
      return meters.get(player)?.read(shape.loudness[bin] ?? 0) ?? 0
    },
  }), [shape, spans, pose, playing, reduced, cast, beat, preview, ranges, started, audio])

  useEffect(() => {
    latest.current = state
    braid.current?.update(state)
  }, [state])

  useEffect(() => {
    if (!painted) return
    const element = canvas.current!
    let disposed = false
    async function start() {
      try {
        const context = element.getContext('webgl2', { antialias: true, powerPreference: 'high-performance' })
        if (!context) return
        const { createBraid } = await import('./braid')
        if (disposed) return
        braid.current = createBraid(element, context, latest.current!)
        setReady(true)
      } catch {
        setReady(false)
      }
    }
    function stop() {
      braid.current?.dispose()
      braid.current = null
      setReady(false)
    }
    const lost = (event: Event) => { event.preventDefault(); stop() }
    element.addEventListener('webglcontextlost', lost)
    element.addEventListener('webglcontextrestored', start)
    void start()
    return () => {
      disposed = true
      element.removeEventListener('webglcontextlost', lost)
      element.removeEventListener('webglcontextrestored', start)
      stop()
    }
  }, [painted])

  // The strands are a control: select a point to seek, drag to scrub.
  useEffect(() => {
    let drag: { x: number; time: number; moved: boolean } | undefined
    const open = (target: EventTarget | null) =>
      target instanceof Element && target.matches('html, body, #root, main, .beat, .studio, .strands')
    const down = (event: PointerEvent) => {
      if (!demo && event.button === 0 && event.pointerType !== 'touch' && open(event.target)) {
        drag = { x: event.clientX, time: audio.current!.currentTime, moved: false }
      }
    }
    const move = (event: PointerEvent) => {
      if (event.pointerType === 'mouse') {
        braid.current?.aim(event.clientX / innerWidth * 2 - 1, event.clientY / innerHeight * 2 - 1)
      }
      const player = audio.current
      if (!drag || !player?.duration) return
      const distance = event.clientX - drag.x
      if (!drag.moved && Math.abs(distance) < 8) return
      drag.moved = true
      player.currentTime = Math.max(0, Math.min(player.duration - 0.05,
        drag.time + distance / innerWidth * Math.min(player.duration, 120)))
    }
    const up = (event: PointerEvent) => {
      if (drag && !drag.moved) {
        const time = braid.current?.pick(event.clientX, event.clientY)
        if (time !== undefined && audio.current) audio.current.currentTime = time
      }
      drag = undefined
    }
    const cancel = () => { drag = undefined }
    window.addEventListener('pointerdown', down)
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', cancel)
    return () => {
      window.removeEventListener('pointerdown', down)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', cancel)
    }
  }, [demo, audio])

  return <div className="world" data-ready={ready} aria-hidden="true">
    {!ready && <Still named={cast !== none && cast.length > 0} />}
    <canvas ref={canvas} />
    <div className="grain" />
  </div>
}
