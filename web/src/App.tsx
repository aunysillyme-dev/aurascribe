import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { download } from './Actions'
import type { Pose } from './braid'
import { Help } from './Help'
import { Home } from './Home'
import { Icon, Logo, type IconName } from './Icon'
import { Player } from './Player'
import { KeySettings, readKey } from './KeySettings'
import { LinkBox } from './LinkBox'
import { readLink } from './links'
import { fetchSpace } from './spaces'
import { LyricsResult } from './Lyrics'
import { Questions, type Answer } from './Questions'
import { Roster } from './Roster'
import { Search } from './Search'
import { SpeechResult, SpeechSettings } from './Speech'
import { StarToast, hasSeenStarPrompt, repoUrl } from './StarToast'
import { World } from './World'
import { processChunks, useJob } from './jobs'
import { exportAudioMp3, prepareAudio } from './lib/ffmpeg'
import { buildTranscript, cleanSpeaker, defaultAudioFilename, mergeLyrics, timestampSeconds } from './lib/format'
import { transcribeAudioChunk, transcribeLyrics, transcribeVideo } from './lib/gemini'
import type { Lyrics, TranscribedChunk, TranscribeOptions, VideoLink } from './lib/types'
import { createSampleSession, loadSampleAudio } from './sample'
import { speakerNames, speakerSpans, type Range } from './voice'
import { checkFile, extensions, type ProcessAudio } from './workspace'

const modes = ['Speech', 'Lyrics', 'Search', 'Ask'] as const
export type Mode = typeof modes[number]
const icons: Record<Mode, IconName> = { Speech: 'speech', Lyrics: 'lyrics', Search: 'search', Ask: 'ask' }

interface Speech {
  chunks: TranscribedChunk[]
  candidates: string[]
  renames: Record<string, string>
}

export default function App() {
  const dialog = useRef<HTMLDialogElement>(null)
  const input = useRef<HTMLInputElement>(null)
  const audio = useRef<HTMLAudioElement>(null)
  const autoplay = useRef(false)
  const [home, setHome] = useState(true)
  const [pose, setPose] = useState<Pose>('home')
  const [mode, setMode] = useState<Mode>('Speech')
  const [file, setFile] = useState<File>()
  const [link, setLink] = useState<VideoLink & { id: string }>()
  const [fetching, setFetching] = useState(false)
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
  const [only, setOnly] = useState('')
  const [matches, setMatches] = useState<number[]>([])
  const [answerTimes, setAnswerTimes] = useState<number[]>([])
  const [sampleAnswer, setSampleAnswer] = useState<Answer>()
  const [starOpen, setStarOpen] = useState(false)
  const { run, progress, error, status, cancel, reset } = useJob(dialog)
  const busy = !!progress
  const isSample = !!sampleAnswer
  const opened = !!file || !!link
  const title = link ? `YouTube ${link.id}` : file?.name.replace(/\.[^.]+$/, '') || 'Recording'
  const origin = link?.url ?? file?.name
  const transcript = useMemo(() => speech && origin !== undefined
    ? buildTranscript(title, origin, speech.chunks, speech.candidates, speech.renames) : undefined,
  [origin, title, speech])
  const turns = useMemo(() => transcript?.parts.flatMap(part => part.turns) ?? [], [transcript])
  const names = useMemo(() => speakerNames(turns), [turns])
  const words = useMemo(() => speech?.chunks.toSorted((a, b) => a.offsetSeconds - b.offsetSeconds)
    .flatMap(chunk => chunk.words), [speech])
  const previewSource = preview ?? file

  // The moments the strands keep bright: a speaker, search matches or an answer.
  const ranges = useMemo<Range[] | undefined>(() => {
    if (home) return
    const spans = speakerSpans(turns)
    const at = (index: number): Range[] => {
      const turn = turns[index]
      const [span] = turn ? speakerSpans([turn]) : []
      return span ? [[span.start, span.end]] : []
    }
    const chosen = mode === 'Speech' ? turns.flatMap((turn, i) => only && turn.speaker === only ? at(i) : [])
      : mode === 'Search' ? matches.flatMap(at)
        : mode === 'Ask' ? answerTimes.flatMap(time => spans.filter(s => time >= s.start - 1 && time < s.end)
          .map((s): Range => [s.start, s.end])) : []
    return chosen.length ? chosen : undefined
  }, [home, mode, turns, only, matches, answerTimes])

  useEffect(() => {
    if (!previewSource) return
    const url = URL.createObjectURL(previewSource)
    const player = audio.current!
    // Encoding leaves a blob address unchanged and keeps it plain text.
    player.src = encodeURI(url)
    setPlayerError(false)
    if (autoplay.current) player.play().then(() => { autoplay.current = false }, () => {})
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

  const seek = useCallback((seconds: number) => {
    if (link) window.open(`${link.url}&t=${Math.floor(seconds)}s`, '_blank', 'noopener')
    else if (audio.current) audio.current.currentTime = seconds
  }, [link])

  async function loadSample(next: Mode = 'Speech', play = false) {
    if (busy) return
    if (isSample) {
      openStudio(next)
      if (play) {
        seek(0)
        audio.current?.play().catch(() => {})
      }
      return
    }
    let sound: Blob
    try {
      sound = await loadSampleAudio()
    } catch {
      setFileError('The sample did not load. Check your connection and try again.')
      return
    }
    const sample = createSampleSession(sound)
    clearRecording()
    autoplay.current = play
    setFile(sample.file)
    setSpeech({ chunks: sample.chunks, candidates: sample.candidates, renames: {} })
    setSong(sample.song)
    setSampleAnswer(sample.answer)
    setRevision(n => n + 1)
    openStudio(next)
  }

  function clearRecording() {
    reset()
    autoplay.current = false
    setFileError('')
    setLink(undefined)
    setRecording(n => n + 1)
    setPreview(undefined)
    setSpeech(undefined)
    setSelected(null)
    setOnly('')
    setMatches([])
    setAnswerTimes([])
    setSong(undefined)
    setSampleAnswer(undefined)
  }

  function choose(next?: File) {
    if (busy) return
    const issue = next ? checkFile(next) : ''
    setFileError(issue)
    if (issue) return
    clearRecording()
    setFile(next)
    if (next) openStudio(mode === 'Lyrics' ? 'Lyrics' : 'Speech')
  }

  function chooseVideo({ id, url }: { id: string; url: string }) {
    if (busy) return
    clearRecording()
    setFile(undefined)
    setLink({ id, url, offsetSeconds: 0 })
    openStudio('Speech')
  }

  function addSpacesKey() {
    dialog.current?.showModal()
    document.getElementById('spaces-key')?.focus()
  }

  function chooseSpace(id: string) {
    if (busy) return
    const spacesKey = readKey('getxapi')
    if (!spacesKey) return addSpacesKey()
    clearRecording()
    setFile(undefined)
    openStudio('Speech')
    setFetching(true)
    run('Space download', async (_, signal, report) => {
      try {
        const audioFile = await fetchSpace(spacesKey, id, signal, report)
        signal.throwIfAborted()
        setFile(audioFile)
      } finally {
        setFetching(false)
      }
    }, true)
  }

  function changeMode(next: Mode) {
    if (busy) return
    reset()
    setMode(next)
    setSelected(null)
  }

  function openStudio(next: Mode, focus = 'h2') {
    if (busy) return
    changeMode(next)
    setHome(false)
    // Search jumps focus a specific turn instead of the mode heading.
    requestAnimationFrame(() => {
      window.scrollTo(0, 0)
      const page = document.querySelector('#app > section:not([hidden])')
      const target = page?.querySelector<HTMLElement>(focus) ?? page?.querySelector('h2')
      target?.focus({ preventScroll: true })
    })
  }

  function goHome() {
    setHome(true)
    setPose('home')
    window.scrollTo(0, 0)
  }

  const processAudio: ProcessAudio = (message, process, complete) => {
    if (link) {
      run(message, async (key, signal) => {
        const result = await process(key, link, signal)
        signal.throwIfAborted()
        complete([result])
      })
      return
    }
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
      'url' in chunk ? transcribeVideo(key, chunk, { ...options, signal })
        : transcribeAudioChunk(key, chunk, { ...options, title, signal }), chunks => {
      if (!chunks.some(chunk => chunk.turns.length)) throw new Error('No speech detected. Try another recording.')
      setSpeech({ chunks, candidates: options.speakers ?? [], renames: {} })
      setSelected(null)
      setOnly('')
      setRevision(n => n + 1)
      maybePromptStar()
    })
  }

  function rename(from: string, to: string) {
    if (!speech || !origin) return
    const name = cleanSpeaker(to)
    if (!name || name === from) return
    const originals = buildTranscript(title, origin, speech.chunks, speech.candidates)
    const renames = new Map(Object.entries(speech.renames))
    for (const part of originals.parts) {
      for (const { speaker } of part.turns) {
        if ((renames.get(speaker) ?? speaker) === from) renames.set(speaker, name)
      }
    }
    setSpeech({ ...speech, renames: Object.fromEntries(renames) })
    setSelected(null)
    if (only === from) setOnly(name)
    setRevision(n => n + 1)
  }

  function jump(index: number) {
    changeMode('Speech')
    setOnly('')
    setSelected(index)
    // Opening a video for every match would pull the visitor away from the transcript.
    if (turns[index].start && !link) seek(timestampSeconds(turns[index].start))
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

  // Keep the newest handlers reachable from one set of page listeners.
  const actions = useRef({ choose, chooseVideo, openStudio, setDragging })
  useEffect(() => { actions.current = { choose, chooseVideo, openStudio, setDragging } })

  useEffect(() => {
    let leaving = 0
    const accepts = (event: DragEvent) => ['Files', 'text/uri-list'].some(type => event.dataTransfer?.types.includes(type))
      && !(event.target instanceof Element && event.target.closest('input, textarea'))
    function over(event: DragEvent) {
      if (!accepts(event)) return
      event.preventDefault()
      clearTimeout(leaving)
      actions.current.setDragging(true)
    }
    function leave() {
      leaving = window.setTimeout(() => actions.current.setDragging(false), 80)
    }
    function drop(event: DragEvent) {
      if (!accepts(event)) return
      event.preventDefault()
      actions.current.setDragging(false)
      const files = event.dataTransfer!.files
      if (!files.length) {
        const video = readLink(event.dataTransfer!.getData('text/uri-list').split('\n').find(line => !line.startsWith('#')) ?? '')
        if (video.kind === 'video') actions.current.chooseVideo(video)
        else setFileError(video.kind === 'problem' ? video.message : 'Paste this link into the link box to continue.')
      } else if (files.length === 1) actions.current.choose(files[0])
      else setFileError('Drop one audio or video file at a time.')
    }
    function press(event: KeyboardEvent) {
      const target = event.target as HTMLElement
      if (event.metaKey || event.ctrlKey || event.altKey || event.isComposing || document.querySelector('dialog[open]') ||
        target.matches('input:not([type=range], [type=checkbox], [type=radio]), textarea, select')) return
      const player = audio.current!
      if (event.key === ' ') {
        if (!player.src || target.matches('button, summary, a, input')) return
        event.preventDefault()
        if (player.paused) player.play().catch(() => {})
        else player.pause()
      } else if (event.key === '[' || event.key === ']') {
        if (player.src) player.currentTime = Math.max(0, player.currentTime + (event.key === '[' ? -5 : 5))
      } else if (event.key === '/') {
        event.preventDefault()
        actions.current.openStudio('Search', '#query')
      } else if (/^[1-4]$/.test(event.key)) actions.current.openStudio(modes[Number(event.key) - 1])
    }
    window.addEventListener('dragover', over)
    window.addEventListener('dragleave', leave)
    window.addEventListener('drop', drop)
    window.addEventListener('keydown', press)
    return () => {
      clearTimeout(leaving)
      window.removeEventListener('dragover', over)
      window.removeEventListener('dragleave', leave)
      window.removeEventListener('drop', drop)
      window.removeEventListener('keydown', press)
    }
  }, [])

  const picker = (label: string, className = 'plain') => <label className={className} htmlFor="file">
    <Icon name="upload" />{label}</label>
  const start = <div className="cta">
    <button type="button" className="primary" onClick={() => loadSample(mode, true)}><Icon name="play" />Play the sample</button>
    {picker('Choose a file')}
    <LinkBox open={chooseVideo} openSpace={chooseSpace} addKey={addSpacesKey} busy={busy} />
  </div>

  const privacy = <p className="note privacy">{link ? 'Your browser sends this link, the names and your questions straight to Google Gemini, which opens the video itself. It must be public. Results last until you replace it or reload.' : 'Your file stays on this device until you run a task. Then your browser sends the audio, names and transcript it needs straight to Google Gemini. Results last until you replace the file or reload.'}</p>

  return <div className="app" data-view={home ? 'home' : 'studio'}>
    <World audio={audio} source={previewSource} linked={!!link} turns={turns} ranges={ranges}
      glide={mode === 'Search' || mode === 'Ask'} pose={home ? pose : 'studio'} />
    <input className="file sr-only" type="file" id="file" ref={input} disabled={busy} aria-label="Choose an audio or video file"
      aria-describedby="file-error" accept={['audio/*', 'video/*', ...extensions.map(ext => `.${ext}`)].join(',')}
      onChange={event => {
        const next = event.target.files?.[0]
        if (next) choose(next)
        event.target.value = ''
      }} />
    <header>
      <button type="button" className="brand" aria-label="AuraScribe home" onClick={goHome}><Logo />AuraScribe</button>
      <nav aria-label="Workspace">
        {modes.map(item => <button key={item} type="button" disabled={busy}
          aria-current={!home && mode === item ? 'page' : undefined} onClick={() => openStudio(item)}>
          <Icon name={icons[item]} />{item}</button>)}
      </nav>
      <a className="source" href={repoUrl} target="_blank" rel="noopener noreferrer" aria-label="Open source on GitHub"
        title="Open source on GitHub"><Icon name="github" /><span>GitHub</span></a>
      <div className="access">
        <KeySettings dialog={dialog} cancel={reset} />
        <a href="#cli" aria-label="Help: command line, setup and FAQ" title="Command line, setup and FAQ"><Icon name="help" /><span>Help</span></a>
      </div>
    </header>
    <p role="alert" id="file-error">{fileError}</p>
    {home && <Home start={start} setPose={setPose} open={next => loadSampleOrOpen(next)} own={opened && !isSample} />}
    {/* Answers and searches live in the studio, so an open recording keeps it mounted behind the home page. */}
    {(!home || opened) && <main className="studio" hidden={home}>
        <aside aria-label="Recording">
          <h1>{file ? isSample ? 'Harbor interview (sample)' : file.name
            : link ? <a href={link.url} target="_blank" rel="noopener noreferrer">{title}</a> : fetching ? 'X Space' : 'No recording yet'}</h1>
          {names.length > 0 && <Roster names={names} rename={rename} busy={busy} />}
          {opened && <div className="tools">
            {picker(isSample ? 'Use my own file' : 'Replace file')}
            <button type="button" className="plain" disabled={busy} onClick={() => choose()}><Icon name="close" />Remove</button>
          </div>}
        </aside>
        <div id="app" className="page">
          <div role="status">{progress?.message ?? status}</div>
          {progress && <div className="tools progress">
            <progress aria-label="Processing" max={progress.total || 1}
              value={progress.total ? progress.completed : undefined} />
            <button type="button" className="plain" onClick={cancel}>Cancel task</button>
          </div>}
          <p role="alert">{error}</p>
          <section hidden={mode !== 'Speech'} aria-labelledby="speech-title">
            <h2 id="speech-title" tabIndex={-1}>{transcript ? 'Transcript' : opened ? 'Who said what?' : fetching ? 'Getting the Space.' : 'Start with a recording.'}</h2>
            {speech?.chunks.map((chunk, index) => chunk.warning &&
              <p key={index} className="error">Part {index + 1}: {chunk.warning}</p>)}
            {!opened && (fetching ? <p>An hour of audio usually takes a few minutes. Keep this tab open.</p>
              : <><p>Drop in audio or video, or hear how it works first.</p>{start}</>)}
            {transcript && <SpeechResult key={revision} transcript={transcript} turns={turns} words={words} audio={audio}
              selected={selected} rename={rename} seek={seek} busy={busy} mp3={link ? undefined : () => mp3()}
              timestamps={timestamps} setTimestamps={setTimestamps} only={only} setOnly={setOnly} />}
            {opened && !isSample && (transcript
              ? <details className="again"><summary>Transcribe again</summary>
                <SpeechSettings key={recording} busy={busy} transcribe={transcribe} /></details>
              : <SpeechSettings key={recording} busy={busy} transcribe={transcribe} />)}
            {!isSample && !transcript && !fetching && privacy}
          </section>
          <section hidden={mode !== 'Lyrics'} aria-labelledby="lyrics-title">
            <h2 id="lyrics-title" tabIndex={-1}>{song ? 'Timed lines' : 'Lyrics, timed to the song.'}</h2>
            {link && <p>Lyrics need the audio file, so each line can be timed.</p>}
            {link && picker('Choose a file', 'primary')}
            {!song && !link && <p>Get every sung line with its time, plus tempo, key and mood.</p>}
            {!opened && start}
            {song && <LyricsResult song={song} audio={audio} mp3={() => mp3()} busy={busy} />}
            {isSample && <p className="note">The sample is speech, so these are its spoken lines. A song also gets sections, tempo, key and mood.</p>}
            {file && !isSample && <button type="button" className={song ? 'plain' : 'primary'} disabled={busy} onClick={() =>
              processAudio('Lyrics', async (key, chunk, signal) => {
                if ('url' in chunk) throw new Error('Lyrics need the audio file.')
                return transcribeLyrics(key, chunk, { title, signal })
              },
                chunks => { setSong(mergeLyrics(chunks)); maybePromptStar() })}>{song ? 'Generate again' : 'Generate lyrics'}</button>}
            {!isSample && !song && !link && privacy}
          </section>
          <section hidden={mode !== 'Search'} aria-labelledby="search-title">
            <h2 id="search-title" tabIndex={-1}>Find the moment.</h2>
            {transcript ? <Search key={revision} transcript={transcript} turns={turns} busy={busy} run={run} jump={jump}
              onMatches={setMatches} />
              : <>
                <p>Search needs a transcript first.</p>
                {opened ? <button type="button" className="primary" disabled={busy} onClick={() => openStudio('Speech')}>Transcribe it</button> : start}
              </>}
          </section>
          <section hidden={mode !== 'Ask'} aria-labelledby="ask-title">
            <h2 id="ask-title" tabIndex={-1}>Ask the recording.</h2>
            {opened ? <Questions key={recording} busy={busy} processAudio={processAudio} sample={sampleAnswer}
              seek={seek} onTimes={setAnswerTimes} /> : start}
          </section>
        </div>
      </main>}
    <Help />
    <div id="recording-player" hidden={!file} tabIndex={-1} className="transport" role="group" aria-label="Recording playback">
      <audio preload="auto" aria-label="Recording playback" ref={audio} onError={() => { if (file) setPlayerError(true) }} />
      {playerError
        ? <>
          <span>This browser cannot play the format.</span>
          {!preview && <button type="button" className="plain" onClick={() => mp3(true)} disabled={busy}>Make it playable</button>}
        </>
        : <Player audio={audio} key={recording} />}
    </div>
    <div className="drop" hidden={!dragging} aria-hidden="true"><strong>{busy ? 'Finish or cancel the current task first' : 'Drop it here'}</strong></div>
    <StarToast open={starOpen} onClose={() => setStarOpen(false)} />
  </div>

  function loadSampleOrOpen(next: Mode) {
    if (opened) openStudio(next)
    else void loadSample(next)
  }
}
