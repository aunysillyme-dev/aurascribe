import { useRef, useState } from 'react'
import { Exports } from './Actions'
import { Icon } from './Icon'
import {
  defaultTranscriptFilename, distinctTerms, renderJson, renderNamedTranscript, renderSrt, renderText, renderVtt, timestampSeconds,
} from './lib/format'
import type { Transcript, TranscribeOptions, Turn } from './lib/types'

export function terms(input: string) {
  return distinctTerms(input.split(/[,\n]/).map(value => value.trim()).filter(Boolean))
}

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

export function SpeechSettings({ busy, transcribe, timestamps, setTimestamps }: {
  busy: boolean
  transcribe: (settings: TranscribeOptions) => void
  timestamps: boolean
  setTimestamps: (value: boolean) => void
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

  return <form aria-label="Speech settings" onSubmit={event => {
    event.preventDefault()
    addNames()
    if (count <= 1000 && !badLanguages) transcribe({
      speakers: names, vocabulary,
      languageCodes: parsedLanguages.codes,
      mode: event.currentTarget.styleMode.value,
    })
  }}>
    <button type="submit" className="primary" disabled={busy || count > 1000 || badLanguages}>Transcribe speech</button>
    <fieldset className="style-picker" disabled={busy}>
      <legend>Speech style</legend>
      <div className="actions">
        <div className="check">
          <input type="radio" id="verbatim" name="styleMode" value="verbatim" defaultChecked />
          <label htmlFor="verbatim">Verbatim</label>
        </div>
        <div className="check">
          <input type="radio" id="smart" name="styleMode" value="smart" />
          <label htmlFor="smart">Smart</label>
        </div>
      </div>
      <p>Verbatim keeps speakers and timing. Smart cleans up speech and may omit both.</p>
    </fieldset>
    <div className="check timing">
      <input type="checkbox" id="timestamps" checked={timestamps} onChange={e => setTimestamps(e.target.checked)} />
      <label htmlFor="timestamps">Show line timestamps in text and Markdown</label>
    </div>
    <fieldset className="names" disabled={busy}>
      <legend>Speaker names (optional)</legend>
      <div className="actions">
        {speakers.map(name => <button className="chip" key={name} type="button"
          aria-label={`Remove ${name}`} onClick={() => setSpeakers(speakers.filter(n => n !== name))}>
          {name} <span aria-hidden="true">×</span>
        </button>)}
      </div>
      <label className="sr-only" htmlFor="speaker">Add one name or separate names with commas</label>
      <div className="inline-field">
        <input id="speaker" placeholder="Separate names with commas" value={draft} onChange={e => setDraft(e.target.value)}
          onKeyDown={e => {
            if (e.key !== 'Enter' && e.key !== ',') return
            if (e.nativeEvent.isComposing || e.keyCode === 229) return
            e.preventDefault()
            addNames()
          }} />
        <button type="button" disabled={!draft.trim()} onClick={addNames}>Add</button>
      </div>
    </fieldset>
    <label htmlFor="languages">Language hints (optional)</label>
    <input id="languages" disabled={busy} value={languages} placeholder="e.g. en, es, zh-CN"
      aria-describedby="language-hint" aria-invalid={badLanguages}
      onChange={e => setLanguages(e.target.value)} />
    <p id="language-hint" className={badLanguages ? 'error' : ''}>
      {badLanguages
        ? `Enter valid BCP-47 language codes such as en or fr-CA (invalid: ${parsedLanguages.invalid.join(', ')}).`
        : 'Optional BCP-47 codes for multilingual recordings, separated by commas.'}
    </p>
    <label htmlFor="vocab">Custom vocabulary (optional)</label>
    <textarea id="vocab" rows={2} disabled={busy} value={vocab} onChange={e => setVocab(e.target.value)}
      aria-describedby="vocab-count" aria-invalid={count > 1000} />
    <p id="vocab-count" className={count > 1000 ? 'error' : ''}>
      Separate terms with commas or new lines. {count.toLocaleString('en')} / 1,000 including names.
      {count > 1000 && ' Remove terms to continue.'}
    </p>
  </form>
}

function Speaker({ name, rename, busy }: {
  name: string; rename: (from: string, to: string) => void; busy: boolean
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
    <button type="submit" disabled={busy}>Save</button>
    <button type="button" onClick={() => setEditing(false)}>Cancel</button>
  </form> : <button type="button" className="speaker" disabled={busy}
    aria-label={`Rename ${name}`} onClick={() => setEditing(true)}>{name}<Icon name="pen" /></button>
}

export function SpeechResult({ transcript, turns, rename, seek, busy, mp3, timestamps, selected }: {
  transcript: Transcript
  turns: Turn[]
  rename: (from: string, to: string) => void
  seek?: (stamp: string) => void
  busy: boolean
  mp3: () => void
  timestamps: boolean
  selected: number | null
}) {
  const filename = (ext: string) => defaultTranscriptFilename(transcript.title, ext)
  const spans = transcript.captions ?? turns
  const timed = spans.length > 0 && spans.every(({ start, end }) =>
    start && end && (timestampSeconds(start) > 0 || /^(?:0+:)?0+:0+(?:[.,]0+)?$/.test(start.trim()))
      && timestampSeconds(end) > timestampSeconds(start))
  return <section aria-labelledby="transcript-title" className="results">
    <h3 id="transcript-title">{transcript.title} Transcript</h3>
    <Exports files={[
      [filename('md'), () => renderNamedTranscript(transcript, timestamps)],
      [filename('srt'), () => renderSrt(transcript)],
      [filename('vtt'), () => renderVtt(transcript)],
      [filename('json'), () => renderJson(transcript)],
      [filename('txt'), () => renderText(transcript, timestamps)],
    ]} busy={busy} mp3={mp3} timed={timed} />
    {!timed && <p>SRT and WebVTT need timing for every turn. Try transcribing in Verbatim mode.</p>}
    <p>Choose a speaker label to rename it throughout the transcript and exports, or select a timestamp to jump in the player.</p>
    <ol className="turns">
      {turns.map((turn, index) => <li key={index} id={`turn-${index}`} tabIndex={-1}
        aria-current={selected === index ? 'true' : undefined}>
        <div className="turn-head">
          <Speaker name={turn.speaker} rename={rename} busy={busy} />
          {turn.start && (seek
            ? <button type="button" className="time-seek" aria-label={`Jump to ${turn.start}`}
              onClick={() => seek(turn.start!)}>{turn.start}{timestamps && turn.end ? ` - ${turn.end}` : ''}</button>
            : timestamps && <span className="time">{turn.start}{turn.end && ` - ${turn.end}`}</span>)}
        </div>
        <p>{turn.text}</p>
      </li>)}
    </ol>
  </section>
}
