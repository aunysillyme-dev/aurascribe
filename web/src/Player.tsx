import { useEffect, useState, type CSSProperties, type RefObject } from 'react'
import { Icon } from './Icon'

function clock(seconds: number) {
  const pad = (value: number) => String(Math.floor(value)).padStart(2, '0')
  return `${seconds >= 3600 ? `${Math.floor(seconds / 3600)}:` : ''}${pad(seconds / 60 % 60)}:${pad(seconds % 60)}`
}

export function Player({ audio }: { audio: RefObject<HTMLAudioElement | null> }) {
  const [playing, setPlaying] = useState(false)
  const [muted, setMuted] = useState(false)
  const [duration, setDuration] = useState(0)
  const [position, setPosition] = useState(0)
  const [speed, setSpeed] = useState(1)
  const [error, setError] = useState('')

  useEffect(() => {
    const el = audio.current!
    function sync() {
      setDuration(Number.isFinite(el.duration) ? el.duration : 0)
      setPosition(el.currentTime)
      setPlaying(!el.paused && !el.ended)
      setMuted(el.muted)
      setSpeed(el.playbackRate)
    }
    const events = ['loadedmetadata', 'durationchange', 'timeupdate', 'play', 'pause', 'ended', 'seeking', 'volumechange', 'ratechange']
    events.forEach(event => el.addEventListener(event, sync))
    sync()
    return () => events.forEach(event => el.removeEventListener(event, sync))
  }, [audio])

  async function toggle() {
    const el = audio.current!
    setError('')
    if (!el.paused) return el.pause()
    try {
      await el.play()
    } catch (reason) {
      if (!(reason instanceof DOMException && reason.name === 'AbortError')) {
        setError('Could not start playback. Try again or replace the file.')
      }
    }
  }

  return <>
    <button type="button" className="primary play" aria-label={playing ? 'Pause' : 'Play'} onClick={toggle}>
      <Icon name={playing ? 'pause' : 'play'} />
    </button>
    <span>{clock(position)}</span>
    <input aria-label="Seek recording" className="seek" type="range" min={0} max={duration || 1}
      step="any" disabled={!duration} value={position}
      style={{ '--at': `${duration ? position / duration * 100 : 0}%` } as CSSProperties} aria-valuetext={clock(position)}
      onChange={event => { audio.current!.currentTime = event.currentTarget.valueAsNumber }} />
    <span>{duration ? clock(duration) : '--:--'}</span>
    <select className="speed" aria-label="Playback speed" value={speed}
      onChange={event => { audio.current!.playbackRate = Number(event.target.value) }}>
      {[0.5, 0.75, 1, 1.25, 1.5, 2].map(rate => <option key={rate} value={rate}>{rate}×</option>)}
    </select>
    <button type="button" className="plain" aria-label={muted ? 'Unmute' : 'Mute'}
      onClick={() => { audio.current!.muted = !muted }}>
      <Icon name={muted ? 'mute' : 'volume'} />
    </button>
    {error && <p role="alert">{error}</p>}
  </>
}
