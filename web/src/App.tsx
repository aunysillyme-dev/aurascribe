import { useEffect, useMemo, useRef, useState } from 'react'
import { download } from './Actions'
import { Help } from './Help'
import { Icon } from './Icon'
import { Player } from './Player'
import { Spectrum } from './Spectrum'
import { KeySettings } from './KeySettings'
import { LyricsResult } from './Lyrics'
import { Questions } from './Questions'
import { Search } from './Search'
import { SpeechResult, SpeechSettings } from './Speech'
import { StarToast, hasSeenStarPrompt } from './StarToast'
import { processChunks, useJob } from './jobs'
import { exportAudioMp3, prepareAudio } from './lib/ffmpeg'
import { buildTranscript, cleanSpeaker, defaultAudioFilename, mergeLyrics, timestampSeconds } from './lib/format'
import { transcribeAudioChunk, transcribeLyrics } from './lib/gemini'
import type { Lyrics, TranscribedChunk, TranscribeOptions } from './lib/types'
import { createSampleSession } from './sample'
import { checkFile, extensions, type ProcessAudio } from './workspace'

const modes = ['Speech', 'Lyrics', 'Search', 'Audio Q&A'] as const
type Mode = typeof modes[number]

interface Speech {
  chunks: TranscribedChunk[]
  candidates: string[]
  renames: Record<string, string>
}

export default function App() {
  const dialog = useRef<HTMLDialogElement>(null)
  const input = useRef<HTMLInputElement>(null)
  const audio = useRef<HTMLAudioElement>(null)
  const [mode, setMode] = useState<Mode>('Speech')
  const [file, setFile] = useState<File>()
  const [fileError, setFileError] = useState('')
  const [dragging, setDragging] = useState(false)
  const [preview, setPreview] = useState<Blob>()
  const [playerError, setPlayerError] = useState(false)
  const [speech, setSpeech] = useState<Speech>()
  const [revision, setRevision] = useState(0)
  const [recording, setRecording] = useState(0)
  const [timestamps, setTimestamps] = useState(false)
  const [song, setSong] = useState<Lyrics>()
  const [selected, setSelected] = useState<number | null>(null)
  const [sampleNote, setSampleNote] = useState('')
  const [starOpen, setStarOpen] = useState(false)
  const { run, progress, error, status, cancel, reset } = useJob(dialog)
  const busy = !!progress
  const title = file?.name.replace(/\.[^.]+$/, '') || 'Recording'
  const transcript = useMemo(() => speech && file &&
    buildTranscript(title, file.name, speech.chunks, speech.candidates, speech.renames),
  [file, title, speech])
  const turns = useMemo(() => transcript?.parts.flatMap(part => part.turns) ?? [], [transcript])
  const previewSource = preview ?? file

  useEffect(() => {
    if (!previewSource) return
    const url = URL.createObjectURL(previewSource)
    const player = audio.current!
    player.src = url
    setPlayerError(false)
    return () => {
      player.pause()
      player.removeAttribute('src')
      player.load()
      URL.revokeObjectURL(url)
    }
  }, [previewSource])

  function maybePromptStar() {
    if (!hasSeenStarPrompt()) setStarOpen(true)
  }

  function loadSample() {
    if (busy) return
    reset()
    setFileError('')
    const sample = createSampleSession()
    if (file) setRecording(n => n + 1)
    setFile(sample.file)
    setPreview(undefined)
    setSpeech({ chunks: sample.chunks, candidates: sample.candidates, renames: {} })
    setSong(sample.song)
    setSelected(null)
    setRevision(n => n + 1)
    setSampleNote('Sample loaded (no API key needed). Rename speakers, try Search, or open Synced lyrics.')
  }

  function choose(next?: File) {
    if (busy) return
    const issue = next ? checkFile(next) : ''
    setFileError(issue)
    if (issue) return
    reset()
    setSampleNote('')
    if (file) setRecording(n => n + 1)
    setFile(next)
    setPreview(undefined)
    setSpeech(undefined)
    setSelected(null)
    setSong(undefined)
  }

  function changeMode(next: Mode) {
    if (busy) return
    reset()
    setMode(next)
    setSelected(null)
  }

  function selectMode(next: Mode) {
    if (busy) return
    changeMode(next)
    // Search jumps focus a specific turn instead of the mode heading.
    requestAnimationFrame(() => {
      const heading = document.querySelector<HTMLElement>('#app > section:not([hidden]) > h2')
      heading?.focus({ preventScroll: true })
      heading?.scrollIntoView({ block: 'nearest' })
    })
  }

  const processAudio: ProcessAudio = (message, process, complete) => {
    if (!file) {
      setFileError('Choose a recording first.')
      input.current?.focus()
      return
    }
    run(message, async (key, signal, report) => {
      const result = await processChunks(prepareAudio(file, signal), signal, report,
        (chunk, taskSignal) => process(key, chunk, taskSignal))
      signal.throwIfAborted()
      complete(result)
    })
  }

  function transcribe(options: TranscribeOptions) {
    processAudio('Transcription', (key, chunk, signal) =>
      transcribeAudioChunk(key, chunk, { ...options, title, signal }), chunks => {
      if (!chunks.some(chunk => chunk.turns.length)) throw new Error('No speech detected. Try another recording.')
      setSampleNote('')
      setSpeech({ chunks, candidates: options.speakers ?? [], renames: {} })
      setSelected(null)
      setRevision(n => n + 1)
      maybePromptStar()
    })
  }

  function rename(from: string, to: string) {
    if (!speech || !file) return
    const name = cleanSpeaker(to)
    if (!name || name === from) return
    const originals = buildTranscript(title, file.name, speech.chunks, speech.candidates)
    const renames = new Map(Object.entries(speech.renames))
    for (const part of originals.parts) {
      for (const { speaker } of part.turns) {
        if ((renames.get(speaker) ?? speaker) === from) renames.set(speaker, name)
      }
    }
    setSpeech({ ...speech, renames: Object.fromEntries(renames) })
    setSelected(null)
    setRevision(n => n + 1)
  }

  function jump(index: number) {
    changeMode('Speech')
    setSelected(index)
    if (audio.current && turns[index].start) audio.current.currentTime = timestampSeconds(turns[index].start)
    requestAnimationFrame(() => {
      const turn = document.getElementById(`turn-${index}`)
      turn?.focus({ preventScroll: true })
      turn?.scrollIntoView({ block: 'center' })
    })
  }

  function mp3(playback = false) {
    if (!file) return
    run('MP3 conversion', async (_, signal) => {
      const blob = preview ?? await exportAudioMp3(file, signal)
      signal.throwIfAborted()
      if (playback) setPreview(blob)
      else download(defaultAudioFilename(title), blob)
    }, true)
  }

  const skipPlayer = file && <a className="skip-player" href="#recording-player">Skip to player</a>

  return <>
    <header>
      <div className="mast">
        <h1><Icon name="wave" />AuraScribe</h1>
        <div role="group" aria-label="Mode" className="modes">
          {modes.map(item => <button key={item} type="button" disabled={busy}
            aria-pressed={mode === item} onClick={() => selectMode(item)}>{item}</button>)}
        </div>
        <div className="access">
          <KeySettings dialog={dialog} cancel={reset} />
          <a href="#cli" aria-label="Using a link? CLI, setup and FAQ" title="CLI, setup and FAQ"><Icon name="help" /></a>
        </div>
      </div>
    </header>
    <main id="app">
      <div className="source">
        <Spectrum audio={audio} source={previewSource} mode={modes.indexOf(mode)} busy={busy} />
        <div className="dropzone" data-dragging={dragging}
          onDragOver={event => { event.preventDefault(); setDragging(!busy) }}
          onDragLeave={() => setDragging(false)}
          onDrop={event => {
            event.preventDefault()
            setDragging(false)
            const files = event.dataTransfer.files
            if (files.length === 1) choose(files[0])
            else setFileError('Drop one local audio or video file at a time.')
          }}>
          {file && <strong>{file.name}</strong>}
          <div className="file-actions">
            <label className={file ? 'replace' : 'primary'} htmlFor="file">
              <Icon name="upload" />{file ? 'Replace recording' : 'Choose file'}
              <input type="file" id="file" ref={input} disabled={busy} aria-describedby="file-error"
                accept={['audio/*', 'video/*', ...extensions.map(ext => `.${ext}`)].join(',')}
                onChange={event => {
                  const next = event.target.files?.[0]
                  if (next) choose(next)
                  event.target.value = ''
                }} />
            </label>
            {file
              ? <button type="button" disabled={busy} onClick={() => choose()}>Remove file</button>
              : <>
                <button type="button" disabled={busy} onClick={loadSample}>Try sample</button>
                <span>or drop audio or video</span>
              </>}
          </div>
          <p role="alert" id="file-error">{fileError}</p>
        </div>
        <p className="privacy">Your file stays local until you run a task. Your browser sends audio, names, prompts and transcript data directly to Google Gemini as needed. Results stay in this tab until you replace the file or reload.</p>
      </div>
      <div role="status">{progress?.message ?? (status || sampleNote)}</div>
      {progress && <div className="actions progress">
        <progress aria-label="Processing" max={progress.total || 1}
          value={progress.total ? progress.completed : undefined} />
        <button type="button" onClick={cancel}>Cancel task</button>
      </div>}
      <p role="alert">{error}</p>
      <section hidden={mode !== 'Speech'} aria-labelledby="speech-title">
        <h2 id="speech-title" tabIndex={-1}>Named <em>transcript</em></h2>
        {skipPlayer}
        {speech?.chunks.map((chunk, index) => chunk.warning &&
          <p key={index} className="error">Part {index + 1}: {chunk.warning}</p>)}
        {transcript && <SpeechResult key={revision} transcript={transcript} turns={turns} selected={selected}
          rename={rename} seek={stamp => { if (audio.current) audio.current.currentTime = timestampSeconds(stamp) }}
          busy={busy} timestamps={timestamps} mp3={() => mp3()} />}
        <SpeechSettings key={recording} busy={busy} transcribe={transcribe}
          timestamps={timestamps} setTimestamps={setTimestamps} />
      </section>
      <section hidden={mode !== 'Lyrics'} aria-labelledby="lyrics-title">
        <h2 id="lyrics-title" tabIndex={-1}>Synced <em>lyrics</em></h2>
        {skipPlayer}
        {!song && <p>Generate timed lyrics, then select a line to hear it in the recording.</p>}
        {song && <LyricsResult song={song} audio={audio} mp3={() => mp3()} busy={busy} />}
        <button type="button" className="primary" disabled={busy} onClick={() =>
          processAudio('Lyrics', (key, chunk, signal) => transcribeLyrics(key, chunk, { title, signal }),
            chunks => { setSampleNote(''); setSong(mergeLyrics(chunks)); maybePromptStar() })}>Generate lyrics</button>
      </section>
      <section hidden={mode !== 'Search'} aria-labelledby="search-title">
        <h2 id="search-title" tabIndex={-1}>Search <em>transcript</em></h2>
        {skipPlayer}
        {transcript ? <Search key={revision} transcript={transcript} turns={turns} busy={busy} run={run} jump={jump} />
          : <>
            <p>Start with a transcript to search by topic or speaker.</p>
            <button type="button" className="primary" onClick={() => selectMode('Speech')}>Go to Speech</button>
          </>}
      </section>
      <section hidden={mode !== 'Audio Q&A'} aria-labelledby="ask-title">
        <h2 id="ask-title" tabIndex={-1}>Audio <em>Q&amp;A</em></h2>
        {skipPlayer}
        <Questions key={recording} busy={busy} processAudio={processAudio} />
      </section>
    </main>
    <div className="dock">
      {file
        ? <div id="recording-player" tabIndex={-1} className="transport" role="group" aria-label="Recording playback">
          <audio preload="metadata" aria-label="Recording playback" ref={audio} onError={() => setPlayerError(true)} />
          {playerError
            ? <div className="actions">
              <span>Playback unavailable for this format.</span>
              {!preview && <button type="button" onClick={() => mp3(true)} disabled={busy}>Prepare MP3 player</button>}
            </div>
            : <Player audio={audio} key={recording} />}
        </div>
        : <div className="dock-links">
          <a href="#cli"><Icon name="terminal" />Using a link?</a>
          <a href="#setup">Setup</a>
          <a href="#questions-title">FAQ</a>
        </div>}
    </div>
    <StarToast open={starOpen} onClose={() => setStarOpen(false)} />
    <Help />
  </>
}
