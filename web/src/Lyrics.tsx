import { useEffect, useMemo, useState, type RefObject } from 'react'
import { Exports } from './Actions'
import { defaultLyricsFilename, renderLrc, renderLyricsMarkdown, renderSrt, timedLines } from './lib/format'
import type { Lyrics, TimedLine } from './lib/types'

export function activeLine(lines: TimedLine[], seconds: number) {
  const ms = Math.round(seconds * 1000)
  return lines.findLastIndex(line => line.start_ms <= ms && ms < line.end_ms)
}

function Lines({ lines, audio }: { lines: TimedLine[]; audio: RefObject<HTMLAudioElement | null> }) {
  const [active, setActive] = useState(-1)
  useEffect(() => {
    const player = audio.current!
    const sync = () => setActive(activeLine(lines, player.currentTime))
    sync()
    const events = ['timeupdate', 'seeking', 'loadedmetadata', 'ended']
    events.forEach(name => player.addEventListener(name, sync))
    return () => events.forEach(name => player.removeEventListener(name, sync))
  }, [audio, lines])
  return <div className="lyrics">
    {lines.map((line, index) => <div key={index}>
      {line.section && line.section !== lines[index - 1]?.section && <h4>{line.section}</h4>}
      <button type="button" aria-current={index === active ? 'true' : undefined}
        onClick={() => { audio.current!.currentTime = line.start_ms / 1000 }}>
        {line.text}
      </button>
    </div>)}
  </div>
}

export function LyricsResult({ song, audio, mp3, busy }: {
  song: Lyrics
  audio: RefObject<HTMLAudioElement | null>
  mp3: () => void
  busy: boolean
}) {
  const lines = useMemo(() => timedLines(song), [song])
  const filename = (ext: string) => defaultLyricsFilename(song.title, ext)
  const about = [song.bpm && `${song.bpm} BPM`, song.key, song.mood].filter(Boolean).join(', ')
  return <section aria-labelledby="song-title" className="results">
    <h3 id="song-title" className="sr-only">{song.title} Lyrics</h3>
    <div className="tools">
      <Exports files={[
        [filename('md'), () => renderLyricsMarkdown(song)],
        [filename('lrc'), () => renderLrc(song)],
        [filename('srt'), () => renderSrt(song)],
      ]} busy={busy} mp3={mp3} timed={!!lines.length} />
    </div>
    {about && <p className="note">{about}</p>}
    {lines.length ? <Lines lines={lines} audio={audio} /> : <>
      <p>Gemini returned incomplete timing. Line seeking, LRC and SRT are unavailable.</p>
      {song.sections.map((section, index) => <div key={index}>
        <h4>{section.label}</h4>
        {section.lines.map((line, i) => <p key={i}>{line}</p>)}
      </div>)}
    </>}
  </section>
}
