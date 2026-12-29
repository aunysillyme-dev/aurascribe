import { useEffect, useMemo, useRef, useState, type RefObject } from 'react'
import { Exports } from './Actions'
import { Icon } from './Icon'
import {
  defaultTranscriptFilename, distinctTerms, renderJson, renderNamedTranscript, renderSrt, renderText, renderVtt, timestampSeconds,
} from './lib/format'
import type { Transcript, TranscribeOptions, Turn, Word } from './lib/types'
import { speakerColor, speakerNames, timedWords } from './voice'

export function terms(input: string) {
  return distinctTerms(input.split(/[,\n]/).map(value => value.trim()).filter(Boolean))
}

const shortStamp = (stamp: string) => stamp.replace(/[.,]\d+$/, '')
const bcp47 = /^[A-Za-z]{2,8}(?:-[A-Za-z0-9]{1,8})*$/

export function parseLanguageHints(input: string): { codes: string[]; invalid: string[] } {
  const raw = distinctTerms(input.split(/[,\s]+/).map(value => value.trim()).filter(Boolean))
  const codes: string[] = []
  const invalid: string[] = []
  for (const item of raw) {
    if (bcp47.test(item)) codes.push(item)
    else invalid.push(item)
  }
  return { codes, invalid }
}

export function SpeechSettings({ busy, transcribe }: {
  busy: boolean
  transcribe: (settings: TranscribeOptions) => void
}) {
  const [speakers, setSpeakers] = useState<string[]>([])
  const [draft, setDraft] = useState('')
  const [languages, setLanguages] = useState('')
  const [vocab, setVocab] = useState('')
  const names = distinctTerms([...speakers, ...terms(draft)])
  const vocabulary = terms(vocab)
  const count = distinctTerms([...names, ...vocabulary]).length
  const parsedLanguages = parseLanguageHints(languages)
  const badLanguages = parsedLanguages.invalid.length > 0
  const addNames = () => { setSpeakers(names); setDraft('') }

  return <form aria-label="Speech settings" className="settings" onSubmit={event => {
    event.preventDefault()
    addNames()
    if (count <= 1000 && !badLanguages) transcribe({
      speakers: names, vocabulary,
      languageCodes: parsedLanguages.codes,
      mode: event.currentTarget.styleMode.value,
    })
  }}>
    <fieldset disabled={busy}>
      <legend>Who is speaking? (optional)</legend>
      {speakers.length > 0 && <div className="tools">
        {speakers.map(name => <button className="plain" key={name} type="button"
          aria-label={`Remove ${name}`} onClick={() => setSpeakers(speakers.filter(n => n !== name))}>
          {name}<Icon name="close" />
        </button>)}
      </div>}
      <label className="sr-only" htmlFor="speaker">Add one name or separate names with commas</label>
      <div className="inline-field">
        <input id="speaker" placeholder="Names, separated by commas" value={draft} onChange={e => setDraft(e.target.value)}
          onKeyDown={e => {
            if (e.key !== 'Enter' && e.key !== ',') return
            if (e.nativeEvent.isComposing || e.keyCode === 229) return
            e.preventDefault()
            addNames()
          }} />
        <button type="button" className="plain" disabled={!draft.trim()} onClick={addNames}>Add</button>
      </div>
    </fieldset>
    <fieldset disabled={busy}>
      <legend>Style</legend>
      <div className="choices">
        <div className="check">
          <input type="radio" id="verbatim" name="styleMode" value="verbatim" defaultChecked />
          <label htmlFor="verbatim">Verbatim<small>Every word, with speakers and timing</small></label>
        </div>
        <div className="check">
          <input type="radio" id="smart" name="styleMode" value="smart" />
          <label htmlFor="smart">Smart<small>Cleaned up. May drop speakers and timing</small></label>
        </div>
      </div>
    </fieldset>
    <details>
      <summary>Languages and special words</summary>
      <label htmlFor="languages">Languages</label>
      <input id="languages" disabled={busy} value={languages} placeholder="en, es, zh-CN"
        aria-describedby="language-hint" aria-invalid={badLanguages}
        onChange={e => setLanguages(e.target.value)} />
      <p id="language-hint" className={badLanguages ? 'error' : 'note'}>
        {badLanguages
          ? `Enter valid BCP-47 language codes such as en or fr-CA (invalid: ${parsedLanguages.invalid.join(', ')}).`
          : 'Language codes, separated by commas.'}
      </p>
      <label htmlFor="vocab">Special words</label>
      <textarea id="vocab" rows={2} disabled={busy} value={vocab} onChange={e => setVocab(e.target.value)}
        placeholder="Product names, places, jargon" aria-describedby="vocab-count" aria-invalid={count > 1000} />
      <p id="vocab-count" className={count > 1000 ? 'error' : 'note'}>
        Separate with commas or new lines. {count.toLocaleString('en')} / 1,000 including names.
        {count > 1000 && ' Remove terms to continue.'}
      </p>
    </details>
    {(badLanguages || count > 1000) && <p className="error">Check the languages and special words above to continue.</p>}
    <button type="submit" className="primary" disabled={busy || count > 1000 || badLanguages}>Transcribe</button>
  </form>
}

function Speaker({ name, color, rename, busy }: {
  name: string; color: string; rename: (from: string, to: string) => void; busy: boolean
}) {
  const id = useRef<HTMLInputElement>(null)
  const [editing, setEditing] = useState(false)
  return editing ? <form className="inline-field" aria-label={`Rename ${name}`} onSubmit={e => {
    e.preventDefault()
    const next = id.current!.value.trim()
    if (!next) return
    setEditing(false)
    rename(name, next)
  }}>
    <input aria-label={`New name for ${name}`} ref={id} defaultValue={name} required pattern=".*\S.*"
      autoFocus onFocus={event => event.currentTarget.select()}
      onKeyDown={event => { if (event.key === 'Escape') setEditing(false) }} />
    <button type="submit" className="plain" disabled={busy}>Save</button>
    <button type="button" className="plain" onClick={() => setEditing(false)}>Cancel</button>
  </form> : <button type="button" className="speaker" disabled={busy} style={{ color }}
    aria-label={`Rename ${name}`} onClick={() => setEditing(true)}>{name}<Icon name="pen" /></button>
}

/** Marks the word being spoken without rendering the transcript again. */
function useFollow(
  list: RefObject<HTMLOListElement | null>, audio: RefObject<HTMLAudioElement | null> | undefined, version: unknown,
) {
  useEffect(() => {
    const player = audio?.current
    if (!player || !list.current) return
    const words = [...list.current.querySelectorAll<HTMLElement>('[data-start]')]
    const starts = words.map(word => Number(word.dataset.start))
    let current: HTMLElement | undefined
    let frame = 0
    function mark() {
      frame = 0
      const time = player!.currentTime + 0.02
      let low = 0, high = starts.length
      while (low < high) {
        const middle = (low + high) >> 1
        if (starts[middle] <= time) low = middle + 1
        else high = middle
      }
      const word = words[low - 1]
      const next = word && player!.currentTime > 0 && time < Number(word.dataset.end) + 0.25 ? word : undefined
      if (next !== current) {
        current?.classList.remove('now')
        next?.classList.add('now')
        current = next
      }
      if (!player!.paused) wake()
    }
    function wake() {
      if (!frame) frame = requestAnimationFrame(mark)
    }
    const events = ['play', 'pause', 'seeked', 'ended']
    events.forEach(name => player.addEventListener(name, wake))
    wake()
    return () => {
      cancelAnimationFrame(frame)
      current?.classList.remove('now')
      events.forEach(name => player.removeEventListener(name, wake))
    }
  }, [list, audio, version])
}

export function SpeechResult({
  transcript, turns, words, audio, rename, seek, busy, mp3, timestamps, setTimestamps, selected, only = '', setOnly,
}: {
  transcript: Transcript
  turns: Turn[]
  words?: Word[]
  audio?: RefObject<HTMLAudioElement | null>
  rename: (from: string, to: string) => void
  seek?: (seconds: number) => void
  busy: boolean
  mp3?: () => void
  timestamps: boolean
  setTimestamps?: (value: boolean) => void
  selected: number | null
  only?: string
  setOnly?: (name: string) => void
}) {
  const list = useRef<HTMLOListElement>(null)
  const filename = (ext: string) => defaultTranscriptFilename(transcript.title, ext)
  const spans = transcript.captions ?? turns
  const timed = spans.length > 0 && spans.every(({ start, end }) =>
    start && end && (timestampSeconds(start) > 0 || /^(?:0+:)?0+:0+(?:[.,]0+)?$/.test(start.trim()))
      && timestampSeconds(end) > timestampSeconds(start))
  const names = useMemo(() => speakerNames(turns), [turns])
  const spoken = useMemo(() => timedWords(turns, words ?? []), [turns, words])
  useFollow(list, audio, spoken)
  return <section aria-labelledby="transcript-title" className="results">
    <h3 id="transcript-title" className="sr-only">{transcript.title} Transcript</h3>
    <div className="tools">
      {names.length > 1 && setOnly && <div className="filters" role="group" aria-label="Show turns by">
        {['', ...names].map(name => <button type="button" className="plain" key={name} aria-pressed={only === name}
          onClick={() => setOnly(name)}>{name || 'Everyone'}</button>)}
      </div>}
      <Exports files={[
        [filename('md'), () => renderNamedTranscript(transcript, timestamps)],
        [filename('srt'), () => renderSrt(transcript)],
        [filename('vtt'), () => renderVtt(transcript)],
        [filename('json'), () => renderJson(transcript)],
        [filename('txt'), () => renderText(transcript, timestamps)],
      ]} busy={busy} mp3={mp3} timed={timed}>
        {setTimestamps && <div className="check">
          <input type="checkbox" id="timestamps" checked={timestamps} onChange={e => setTimestamps(e.target.checked)} />
          <label htmlFor="timestamps">Line timestamps in text and Markdown</label>
        </div>}
      </Exports>
    </div>
    {!timed && <p className="note">SRT and WebVTT need timing for every turn. Try transcribing in Verbatim mode.</p>}
    <ol className="turns" ref={list} onClick={event => {
      const { start } = (event.target as HTMLElement).dataset
      // Dragging across words selects text, so only a plain click seeks.
      if (start && seek && getSelection()?.isCollapsed !== false) seek(Number(start))
    }}>
      {turns.map((turn, index) => <li key={index} id={`turn-${index}`} tabIndex={-1}
        hidden={!!only && turn.speaker !== only} aria-current={selected === index ? 'true' : undefined}>
        <div className="turn-head">
          <Speaker name={turn.speaker} color={speakerColor(names.indexOf(turn.speaker))} rename={rename} busy={busy} />
          {turn.start && (seek
            ? <button type="button" className="time" aria-label={`Jump to ${shortStamp(turn.start)}`}
              onClick={() => seek(timestampSeconds(turn.start))}>
              {shortStamp(turn.start)}{timestamps && turn.end ? ` - ${shortStamp(turn.end)}` : ''}</button>
            : timestamps && <span className="time">{turn.start}{turn.end && ` - ${turn.end}`}</span>)}
        </div>
        <p>{spoken[index].map((word, i) => word.start === undefined ? `${word.text} `
          : <span key={i} data-start={word.start} data-end={word.end}>{word.text} </span>)}</p>
      </li>)}
    </ol>
  </section>
}
