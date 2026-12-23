import { useEffect, useRef, useState, type RefObject } from 'react'
import { Icon } from './Icon'
import type { GlassScene } from './glass'

const rings = Array.from({ length: 44 }, (_, i) => {
  const f = i / 43
  return {
    x: (f - 0.5) * 6.2,
    y: 0.18 * Math.sin(8.2 * f + 0.3),
    radius: 0.115 + Math.sin(f * Math.PI) ** 0.85 * (
      0.54 + 1.27 * Math.cos(f * 9.9 - 1.8) ** 4 + 0.22 * Math.sin(f * 13.8 + 0.2) ** 4
    ),
  }
})

function Still() {
  return <svg className="still" viewBox="-360 -235 720 470" aria-hidden="true">
    <defs>
      <linearGradient id="glass" x2="1" y2="1">
        <stop stopColor="#edf9fc" />
        <stop offset=".24" stopColor="#355eff" />
        <stop offset=".5" stopColor="#65e3fa" />
        <stop offset=".75" stopColor="#c9e45d" />
        <stop offset="1" stopColor="#355eff" />
      </linearGradient>
    </defs>
    <g transform="rotate(-11)" fill="none" stroke="url(#glass)" strokeWidth="6" opacity=".8">
      {rings.map(({ x, y, radius }, i) => <ellipse key={i} cx={x * 96} cy={-y * 100}
        rx={radius * 38} ry={radius * 92} transform={`rotate(${18 * Math.sin(i * 0.2)} ${x * 96} ${-y * 100})`} />)}
    </g>
  </svg>
}

export function Spectrum({ audio, source, mode, busy }: {
  audio: RefObject<HTMLAudioElement | null>
  source?: Blob
  mode: number
  busy: boolean
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const scene = useRef<GlassScene | null>(null)
  const [ready, setReady] = useState(false)
  const [paused, setPaused] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const [focused, setFocused] = useState(false)
  const [reduced, setReduced] = useState(() => matchMedia('(prefers-reduced-motion: reduce)').matches)

  useEffect(() => {
    const media = matchMedia('(prefers-reduced-motion: reduce)')
    const update = () => setReduced(media.matches)
    media.addEventListener('change', update)
    return () => media.removeEventListener('change', update)
  }, [])

  useEffect(() => {
    const element = canvas.current!
    let disposed = false
    let observer: PerformanceObserver | undefined
    let frame = 0
    async function start() {
      observer?.disconnect()
      if (disposed) return
      try {
        const context = element.getContext('webgl2', { alpha: true, antialias: true, powerPreference: 'low-power' })
        if (!context) return
        const { createGlass } = await import('./glass')
        if (disposed) return
        scene.current = createGlass(element, context, rings)
        setReady(true)
      } catch {
        setReady(false)
      }
    }
    function lost() {
      scene.current?.dispose()
      scene.current = null
      setReady(false)
    }
    element.addEventListener('webglcontextlost', lost)
    // Two animation frames can still run before a browser reports the first paint.
    if (window.PerformanceObserver?.supportedEntryTypes?.includes('paint')) {
      observer = new PerformanceObserver(entries => {
        if (entries.getEntriesByName('first-contentful-paint').length) void start()
      })
      observer.observe({ type: 'paint', buffered: true })
    } else {
      frame = requestAnimationFrame(() => { frame = requestAnimationFrame(start) })
    }
    return () => {
      disposed = true
      observer?.disconnect()
      cancelAnimationFrame(frame)
      element.removeEventListener('webglcontextlost', lost)
      scene.current?.dispose()
      scene.current = null
    }
  }, [])

  useEffect(() => {
    const player = audio.current
    const update = () => scene.current?.update({ player, busy, mode, expanded, focused, still: reduced || paused })
    const events = ['play', 'pause', 'ended', 'seeked', 'loadedmetadata']
    events.forEach(name => player?.addEventListener(name, update))
    update()
    return () => events.forEach(name => player?.removeEventListener(name, update))
  }, [ready, source, audio, busy, mode, expanded, focused, reduced, paused])

  return <div className="spectrum" data-ready={ready}>
    {!ready && <Still />}
    <canvas aria-hidden="true" ref={canvas} />
    {ready && <div className="scene-controls"
      onFocus={event => setFocused(event.target.matches(':focus-visible'))}
      onBlur={() => setFocused(false)}>
      <button type="button" aria-pressed={expanded} onClick={() => setExpanded(!expanded)}>
        {expanded ? 'Fold rings' : 'Spread rings'}
      </button>
      {!reduced && <button type="button" aria-label={paused ? 'Resume animation' : 'Pause animation'}
        title={paused ? 'Resume animation' : 'Pause animation'} onClick={() => setPaused(!paused)}>
        <Icon name={paused ? 'play' : 'pause'} />
      </button>}
    </div>}
  </div>
}
