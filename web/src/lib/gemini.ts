import { provenSpeakers } from './names'
import { cleanSpeaker, distinctTerms, turnStamp, timestampSeconds } from './format'
import type { AudioChunk, Lyrics, TranscribedChunk, TranscribeOptions, Turn, VideoLink, Word } from './types'

const analysisModels = ['gemini-4-hydrogen', 'gemini-3.5-flash', 'gemini-2.5-flash']
const embeddingModel = 'gemini-embedding-001'
type JsonObject = Record<string, unknown>

function invalidOutput(): never {
  throw new Error('Gemini returned incomplete or invalid data.')
}

function object(value: unknown): JsonObject {
  if (!value || typeof value !== 'object' || Array.isArray(value)) invalidOutput()
  return value as JsonObject
}

function items(value: unknown): unknown[] {
  return Array.isArray(value) ? value : invalidOutput()
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text)
  } catch {
    invalidOutput()
  }
}

async function request(
  key: string, operation: 'interactions' | 'generateContent' | 'batchEmbedContents',
  models: string[], body: JsonObject, signal?: AbortSignal, video = false,
) {
  const apiKey = key.trim()
  if (!/^[!-~]+$/.test(apiKey)) throw new Error('Enter a valid Gemini API key.')
  for (const model of models) {
    const transcribing = operation === 'interactions'
    const path = transcribing ? operation : `models/${model}:${operation}`
    const deadline = AbortSignal.timeout(video ? 600_000 : 180_000)
    const combined = signal ? AbortSignal.any([signal, deadline]) : deadline
    let status: number
    let result: unknown
    try {
      combined.throwIfAborted()
      const response = await fetch(`https://generativelanguage.googleapis.com/v1beta/${path}`, {
        method: 'POST',
        headers: { 'x-goog-api-key': apiKey, 'Content-Type': 'application/json' },
        credentials: 'omit',
        redirect: 'error',
        cache: 'no-store',
        referrerPolicy: 'no-referrer',
        signal: combined,
        body: JSON.stringify(transcribing ? { ...body, model } : body),
      })
      status = response.status
      if (response.ok) result = await response.json()
    } catch {
      if (signal?.aborted) throw new DOMException('Request canceled.', 'AbortError')
      // A failed transport or truncated response might still have incurred a charge.
      throw new Error('Gemini did not return a complete response. Check your connection before retrying.')
    }
    if (status >= 200 && status < 300) {
      const data = object(result)
      if (data.error != null) invalidOutput()
      return { model, data }
    }
    if ([403, 404, 429, 500, 502, 503].includes(status) && model !== models.at(-1)) continue
    let hint = ''
    if (video && [400, 403, 404].includes(status)) {
      hint = ' Check that the video is public and not a live stream, and that your API key works. Private and unlisted videos cannot be read.'
    } else if (status === 429) hint = ' Check your quota or try again later.'
    else if (status === 413 || (status === 400 && transcribing)) {
      hint = ' Check the audio format and duration. For speaker labels, use clips up to 15 minutes or split the recording with the AuraScribe CLI.'
    } else if ([400, 401, 403].includes(status)) hint = ' Check the API key and model access.'
    throw new Error(`Gemini request failed (HTTP ${status}).${hint}`)
  }
  return invalidOutput()
}

async function audioData({ blob, mimeType }: AudioChunk) {
  if (!blob.size || blob.size > 12 * 1024 * 1024) {
    throw new Error('Use a nonempty audio chunk of at most 12 MiB or split the recording with the AuraScribe CLI.')
  }
  const bytes = new Uint8Array(await blob.arrayBuffer())
  // Multiples of three avoid padding between blocks and keep spread arguments bounded.
  const blocks = []
  for (let i = 0; i < bytes.length; i += 24576) {
    blocks.push(btoa(String.fromCharCode(...bytes.subarray(i, i + 24576))))
  }
  const type = mimeType.split(';', 1)[0].trim().toLowerCase()
  const m4a = ['audio/mp4', 'audio/x-m4a', 'audio/x-mp4'].includes(type)
  return { mime_type: m4a ? 'audio/m4a' : type, data: blocks.join('') }
}

function isOutput(item: JsonObject) {
  return !['user_input', 'system_input', 'thought', 'thought_summary'].includes(String(item.type))
    && item.role !== 'user' && item.role !== 'system' && item.thought !== true
}

function generated(data: JsonObject) {
  const candidate = object(items(data.candidates)[0])
  const parts = items(object(candidate.content).parts).map(object)
  return parts.filter(isOutput).map(p => p.text)
    .filter((t): t is string => typeof t === 'string' && !!t.trim()).join('\n') || invalidOutput()
}

function milliseconds(raw: unknown, fallback: number) {
  if (raw === undefined) return fallback
  if (typeof raw !== 'string' || !/^(?:\d+\.?\d*|\.\d+)s?$/.test(raw)) invalidOutput()
  const ms = Math.round(Number(raw.replace(/s$/, '')) * 1000)
  return Number.isSafeInteger(ms) ? ms : invalidOutput()
}

function speakerLabel(raw: unknown = '') {
  if (typeof raw !== 'string' || /\p{Cc}/u.test(raw)) invalidOutput()
  const label = raw.trim()
  const match = /^spk:(\d+)$/.exec(label)
  if (match && Number.isSafeInteger(Number(match[1]) + 1)) return `Speaker ${Number(match[1]) + 1}`
  if (label.includes(':')) invalidOutput()
  return label || 'Speaker 1'
}

function annotated(annotations: unknown, offset: number) {
  const turns: Turn[] = []
  const words: Word[] = []
  let start = 0, end = 0, count = 0
  for (const value of items(annotations)) {
    const ann = object(value)
    if (typeof ann.text !== 'string') invalidOutput()
    const text = ann.text.trim()
    if (!text) continue
    const speaker = speakerLabel(ann.speaker)
    const from = milliseconds(ann.start_offset, end)
    const to = milliseconds(ann.end_offset, from)
    if (to < from) invalidOutput()
    if (ann.start_offset !== undefined && to > from && /[\p{L}\p{N}]/u.test(text)) {
      words.push({ text, start_ms: from + offset, end_ms: to + offset })
    }
    let turn = turns.at(-1)
    if (!turn || speaker !== turn.speaker || count >= 12 || from - end >= 1000 || from - start >= 6000) {
      start = from
      end = to
      count = 0
      turn = { speaker, text: '', start: turnStamp(start + offset, offset === 0) }
      turns.push(turn)
    }
    end = Math.max(end, to)
    turn.end = turnStamp(end + offset, offset === 0)
    turn.text += (count++ ? ' ' : '') + text
  }
  return { turns, words }
}

function parseTranscript(data: JsonObject, offset: number) {
  if (data.status !== undefined && !['completed', 'success', 'succeeded'].includes(String(data.status))) {
    invalidOutput()
  }
  const turns: Turn[] = []
  const words: Word[] = []
  let recognized = false
  function appendText(text: string) {
    for (const raw of text.split('\n')) {
      const line = raw.trim()
      if (!line) continue
      const match = /^\*{0,2}\[([^\]\-]+?)\s*-\s*([^\]]+?)\]\s*([^:]+?):\*{0,2}\s*(.*)$/.exec(line)
      const last = turns.at(-1)
      if (match) {
        const shift = (t: string) => offset ? turnStamp(Math.round(timestampSeconds(t) * 1000) + offset) : t.trim()
        turns.push({ start: shift(match[1]), end: shift(match[2]), speaker: match[3].trim(), text: match[4].trim() })
      } else if (!last) turns.push({ speaker: 'Speaker 1', text: line })
      else if (!line.startsWith('#') && !line.startsWith('---')) last.text += ` ${line}`
    }
  }
  function appendItems(outputs: unknown[]) {
    if (!outputs.length) recognized = true
    for (const item of outputs.map(object).filter(isOutput)) {
      recognized = true
      if (item.text !== undefined && typeof item.text !== 'string') invalidOutput()
      if (item.annotations !== undefined) {
        try {
          const spans = annotated(item.annotations, offset)
          if (spans.turns.length) {
            turns.push(...spans.turns)
            words.push(...spans.words)
            continue
          }
        } catch {
          if (!item.text?.trim()) invalidOutput()
        }
      } else if (item.text === undefined) invalidOutput()
      if (item.text) appendText(item.text)
    }
  }
  if (data.steps !== undefined) {
    const steps = items(data.steps)
    if (!steps.length) recognized = true
    for (const step of steps.map(object).filter(isOutput)) appendItems(items(step.content))
  }
  if (!turns.length && data.outputs !== undefined) appendItems(items(data.outputs))
  if (!turns.length && data.output_text !== undefined) {
    if (typeof data.output_text !== 'string') invalidOutput()
    recognized = true
    appendText(data.output_text)
  }
  if (!recognized) invalidOutput()
  return { turns, words }
}

export async function attributeSpeakers(
  apiKey: string, turns: Turn[], speakers: string[], title = '', signal?: AbortSignal,
): Promise<Record<string, string>> {
  const detected = [...new Set(turns.map(t => t.speaker))].sort()
  const names = distinctTerms(speakers.map(cleanSpeaker))
  if (!names.length || !detected.length) return {}
  const excerpt = turns.map(t => `${t.speaker}: ${t.text}`).join('\n')
  const prompt = `Find proof of who is speaking in this transcript. Each label is one voice.
Context: ${title}
Candidate names (some may not speak at all): ${JSON.stringify(names)}
Labels: ${JSON.stringify(detected)}

Proof is one of these:
1. The voice says its own name, such as "I'm Lee".
2. Another voice calls it by name, and it answers in the next turn.
A topic, a style of speech, a guess or a name mentioned in passing is not proof.

Transcript:
${new TextDecoder().decode(new TextEncoder().encode(excerpt).subarray(0, 30000), { stream: true })}

Return ONLY a JSON object with every label. Its value is {"name": "<exact candidate name>", "quote": "<the words that prove it, copied exactly, including the name>"}, or null without proof.`
  const { data } = await request(apiKey, 'generateContent',
    ['gemini-4-hydrogen', 'gemini-3.5-flash-lite', 'gemini-2.5-flash'], {
      contents: [{ parts: [{ text: prompt }] }],
      generationConfig: { temperature: 0, responseMimeType: 'application/json' },
    }, signal)
  const parsed = parseJson(generated(data))
  const claims = object(Array.isArray(parsed) && parsed.length === 1 ? parsed[0] : parsed)
  if (Object.keys(claims).length !== detected.length || detected.some(label => !Object.hasOwn(claims, label))) {
    invalidOutput()
  }
  return provenSpeakers(turns, names, claims)
}

async function transcribe(
  apiKey: string, chunk: AudioChunk, audio: Awaited<ReturnType<typeof audioData>>, options: TranscribeOptions,
  models = ['gemini-transcribe-1', 'gemini-3.5-transcribe'],
): Promise<TranscribedChunk> {
  const speakers = distinctTerms((options.speakers ?? []).map(cleanSpeaker))
  const vocabulary = distinctTerms([...speakers, ...(options.vocabulary ?? [])])
  const languages = distinctTerms(options.languageCodes ?? [])
  const mode = options.mode === 'smart' ? { type: 'smart' } :
    { type: 'verbatim', diarization_mode: 'speaker', timestamp_granularities: ['word'] }
  const { data, model } = await request(apiKey, 'interactions', models, {
    store: false, stream: false,
    generation_config: {
      transcription_config: {
        mode,
        ...(vocabulary.length && { custom_vocabulary: vocabulary.slice(0, 1000) }),
        ...(languages.length && { language_codes: languages }),
      },
    },
    input: [{ type: 'audio', ...audio }],
  }, options.signal)
  const output = parseTranscript(data, Math.round(chunk.offsetSeconds * 1000))
  const result: TranscribedChunk = { ...output, model, offsetSeconds: chunk.offsetSeconds, names: {} }
  const warnings = []
  if (vocabulary.length > 1000) warnings.push('Only the first 1,000 unique vocabulary terms were used.')
  try {
    result.names = await attributeSpeakers(apiKey, output.turns, speakers, options.title, options.signal)
  } catch (error) {
    if (options.signal?.aborted) throw error
    warnings.push('Speaker attribution failed. Review unconfirmed speakers.')
  }
  if (warnings.length) result.warning = warnings.join(' ')
  return result
}

function videoPart({ url }: VideoLink) {
  return { file_data: { file_uri: url } }
}

/** Gemini opens the video itself, so times are to the second and there are no word timings. */
export async function transcribeVideo(
  apiKey: string, video: VideoLink, options: TranscribeOptions = {},
): Promise<TranscribedChunk> {
  const speakers = distinctTerms((options.speakers ?? []).map(cleanSpeaker))
  const vocabulary = distinctTerms([...speakers, ...(options.vocabulary ?? [])]).slice(0, 1000)
  const languages = distinctTerms(options.languageCodes ?? [])
  const prompt = `Transcribe all speech in this video, in the original language, from the first word to the last.
${options.mode === 'smart' ? 'Remove filler words and false starts.' : 'Keep every word as spoken.'}
Return ONLY JSON: {"turns":[{"speaker":"Speaker 1","start":"00:05","end":"00:12","text":"Words spoken"}]}.
Start a new turn when the speaker changes, and at least every 30 seconds. Label each distinct voice Speaker 1, Speaker 2 and so on, and keep its label throughout. Use MM:SS times, or H:MM:SS after one hour.
Do not invent speech. Return an empty turns array if nobody speaks.${languages.length ? `
Expected languages: ${JSON.stringify(languages)}` : ''}${vocabulary.length ? `
Likely names and terms: ${JSON.stringify(vocabulary)}` : ''}`
  const { data, model } = await request(apiKey, 'generateContent', analysisModels, {
    contents: [{ parts: [{ text: prompt }, videoPart(video)] }],
    generationConfig: { responseMimeType: 'application/json', mediaResolution: 'MEDIA_RESOLUTION_LOW' },
  }, options.signal, true)
  if (object(items(data.candidates)[0]).finishReason === 'MAX_TOKENS') {
    throw new Error('This video is too long to transcribe here in one go. Use the AuraScribe CLI.')
  }
  const time = (value: unknown) => {
    if (typeof value !== 'string' || !/^(?:\d+:)?\d+:\d\d$/.test(value.trim())) return invalidOutput()
    return Math.round(timestampSeconds(value) * 1000)
  }
  const turns = items(object(parseJson(generated(data))).turns).map(object).flatMap((turn): Turn[] => {
    if (typeof turn.text !== 'string') return invalidOutput()
    const text = turn.text.replaceAll('\u2014', ' - ').trim()
    const start = time(turn.start)
    // Short turns can start and end within the same second.
    return text ? [{ speaker: speakerLabel(turn.speaker), text,
      start: turnStamp(start), end: turnStamp(Math.max(time(turn.end), start + 1000)) }] : []
  })
  const result: TranscribedChunk = { model, offsetSeconds: 0, turns, words: [], names: {} }
  try {
    result.names = await attributeSpeakers(apiKey, turns, speakers, options.title, options.signal)
  } catch (error) {
    if (options.signal?.aborted) throw error
    result.warning = 'Speaker attribution failed. Review unconfirmed speakers.'
  }
  return result
}

export async function transcribeAudioChunk(apiKey: string, chunk: AudioChunk, options: TranscribeOptions = {}) {
  return transcribe(apiKey, chunk, await audioData(chunk), options)
}

export async function analyzeAudio(apiKey: string, chunk: AudioChunk | VideoLink, question: string, signal?: AbortSignal) {
  const video = 'url' in chunk
  const { data } = await request(apiKey, 'generateContent', analysisModels, {
    contents: [{ parts: [{ text: question }, video ? videoPart(chunk) : { inline_data: await audioData(chunk) }] }],
    ...(video && { generationConfig: { mediaResolution: 'MEDIA_RESOLUTION_LOW' } }),
  }, signal, video)
  return generated(data)
}

export async function transcribeLyrics(apiKey: string, chunk: AudioChunk, options: TranscribeOptions = {}): Promise<Lyrics> {
  const audio = await audioData(chunk)
  const prompt = `Transcribe only the words sung in this recording, in the original language.
Return JSON: {"bpm":"108","key":"D minor","mood":"Hopeful","sections":[{"label":"Verse 1","lines":["One line","Another line (echo)"]}]}.
Estimate BPM, musical key and mood as strings, using "Unknown" if uncertain.
Use only Intro, Verse 1, Verse 2 (continue numbering), Pre-Chorus, Chorus, Bridge and Outro as labels, without brackets. Include sections in performance order. Repeat every sung line in full, including repeated choruses. Write backing vocals in parentheses beside the lead. One sung line per string, without timestamps or commentary.
Do not invent missing lyrics. Return an empty sections array for instrumental audio.`
  const { data } = await request(apiKey, 'generateContent', analysisModels.slice(0, 2), {
    contents: [{ parts: [{ text: prompt }, { inline_data: audio }] }],
    generationConfig: { responseMimeType: 'application/json' },
  }, options.signal)
  const song = object(parseJson(generated(data)))
  const clean = (value: string) => value.replaceAll('\u2014', ' - ').trim().replace(/\s+/g, ' ')
  const field = (value: unknown) => typeof value === 'string' && clean(value) || invalidOutput()
  const bpm = field(typeof song.bpm === 'number' ? String(song.bpm) : song.bpm)
  const key = field(song.key)
  const mood = field(song.mood)
  const sections = items(song.sections).map(object).map(section => {
    const label = field(section.label).replace(/^\[+|\]+$/g, '')
    if (!/^(Intro|Pre-Chorus|Chorus|Bridge|Outro|Verse [1-9]\d*)$/.test(label)) invalidOutput()
    const lines = items(section.lines).flatMap(line => typeof line === 'string' ? line.split('\n') : invalidOutput())
    return { label, lines: lines.map(clean).filter(Boolean) }
  })
  const lyrics: Lyrics = { title: options.title || 'Recording', sections, words: [], bpm, key, mood }
  if (sections.some(section => section.lines.length)) {
    try {
      const { words } = await transcribe(apiKey, chunk, audio, { signal: options.signal }, ['gemini-transcribe-1'])
      lyrics.words = words.sort((a, b) => a.start_ms - b.start_ms)
    } catch (error) {
      if (options.signal?.aborted) throw error
      // Lyrics remain usable as Markdown even if the timing pass fails.
    }
  }
  return lyrics
}

export async function embedTexts(apiKey: string, texts: string[], signal?: AbortSignal) {
  const vectors: number[][] = []
  for (let i = 0; i < texts.length; i += 50) {
    const requests = texts.slice(i, i + 50).map(text => ({
      model: `models/${embeddingModel}`, content: { parts: [{ text }] }, outputDimensionality: 768,
    }))
    const { data } = await request(apiKey, 'batchEmbedContents', [embeddingModel], { requests }, signal)
    const batch = items(data.embeddings)
    if (batch.length !== requests.length) invalidOutput()
    for (const embedding of batch) {
      const values = items(object(embedding).values)
      if (values.length !== 768 || !values.every((v): v is number => typeof v === 'number' && Number.isFinite(Math.fround(v)))) {
        invalidOutput()
      }
      vectors.push(values)
    }
  }
  return vectors
}
