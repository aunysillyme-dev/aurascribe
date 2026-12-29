import { afterEach, expect, it, vi } from 'vitest'
import {
  analyzeAudio, attributeSpeakers, embedTexts, transcribeAudioChunk, transcribeLyrics, transcribeVideo,
} from '../src/lib/gemini'
import { renderLrc } from '../src/lib/format'

const chunk = { offsetSeconds: 0, blob: new Blob(['abc']), mimeType: 'audio/mpeg' }
const key = 'offline-placeholder'
const origin = 'https://generativelanguage.googleapis.com/v1beta'
const response = (body: unknown, status = 200) => Response.json(body, { status })
const generated = (text: string) => response({
  candidates: [{ content: { parts: [{ thought: true, text: 'ignored' }, { text }] } }],
})
const words = [
  { text: 'One', start_offset: '1.125s', end_offset: '1.501s', speaker: 'spk:0' },
  { text: 'two', start_offset: '1.6s', end_offset: '2s', speaker: 'spk:0' },
  { text: 'Three', start_offset: '3s', end_offset: '3.5s', speaker: 'spk:1' },
]
const annotated = () => response({ steps: [
  { type: 'user_input', content: [{ text: 'ignored' }] },
  { content: [{ annotations: words, text: 'ignored duplicate' }] },
] })

function simulate(...responses: Response[]) {
  const fetch = vi.fn<typeof globalThis.fetch>(async () => {
    const next = responses.shift()
    if (!next) throw new Error('Unexpected extra request')
    return next
  })
  vi.stubGlobal('fetch', fetch)
  return fetch.mock.calls
}

afterEach(() => vi.unstubAllGlobals())

it.each(['audio/mp4', 'audio/x-m4a', 'audio/x-mp4', 'audio/m4a', 'Audio/MP4; codecs="mp4a.40.2"'])(
  'sends %s as audio/m4a across transcription, lyrics, analysis and fallbacks', async mimeType => {
    const audio = { ...chunk, mimeType }
    const song = { key: 'F', mood: 'Calm', bpm: 88, sections: [{ label: 'Intro', lines: ['One'] }] }
    const unavailable = () => response({}, 404)
    const calls = simulate(unavailable(), annotated(), unavailable(), generated(JSON.stringify(song)),
      annotated(), unavailable(), unavailable(), generated('Speech'))
    await transcribeAudioChunk(key, audio)
    await transcribeLyrics(key, audio)
    await analyzeAudio(key, audio, 'What?')
    expect(calls).toHaveLength(8)
    for (const [, init] of calls) {
      const body = JSON.parse(String(init?.body))
      const input = body.input?.[0] ?? body.contents[0].parts[1].inline_data
      expect(input).toMatchObject({ mime_type: 'audio/m4a', data: 'YWJj' })
    }
  },
)

it('keeps the other supported audio MIME types intact', async () => {
  const types = ['wav', 'mp3', 'aiff', 'aac', 'ogg', 'flac', 'mpeg', 'l16', 'opus', 'alaw', 'mulaw', 'webm']
    .map(type => `audio/${type}`)
  const calls = simulate(...types.map(() => generated('Speech')))
  for (const mimeType of types) await analyzeAudio(key, { ...chunk, mimeType }, 'What?')
  expect(calls.map(([, init]) => JSON.parse(String(init?.body)).contents[0].parts[1].inline_data.mime_type))
    .toEqual(types)
})

it('suggests the CLI for audio duration errors without reflecting the response', async () => {
  const calls = simulate(response({ error: { message: key } }, 400))
  await expect(transcribeAudioChunk(key, chunk)).rejects.toThrow(/^Gemini request failed \(HTTP 400\)\. Check the audio format and duration\..*15 minutes.*AuraScribe CLI\.$/)
  expect(calls).toHaveLength(1)
})

it('sends only a header key, disables storage, and preserves offsets on fallback', async () => {
  const calls = simulate(response({}, 404), annotated(), generated('{"Speaker 1":{"name":"Ivy","quote":"I am Ivy"},"Speaker 2":null}'))
  const result = await transcribeAudioChunk(key, { ...chunk, offsetSeconds: 840 }, {
    vocabulary: ['ivy', ...Array.from({ length: 1000 }, (_, i) => String(i))],
    speakers: [' Ivy ', 'Ash'], languageCodes: ['en-US'],
  })
  expect(calls.map(([url]) => url)).toEqual([
    `${origin}/interactions`, `${origin}/interactions`, `${origin}/models/gemini-4-hydrogen:generateContent`,
  ])
  for (const [, init] of calls) {
    expect(init).toMatchObject({
      method: 'POST', headers: { 'x-goog-api-key': key }, redirect: 'error', credentials: 'omit',
      referrerPolicy: 'no-referrer', cache: 'no-store',
    })
    expect(init?.body).not.toContain(key)
  }
  const bodies = calls.map(([, init]) => JSON.parse(String(init?.body)))
  expect(bodies[0]).toMatchObject({
    store: false, stream: false, model: 'gemini-transcribe-1',
    input: [{ type: 'audio', mime_type: 'audio/mpeg', data: 'YWJj' }],
  })
  const config = bodies[0].generation_config.transcription_config
  expect(config.mode).toEqual({ type: 'verbatim', diarization_mode: 'speaker', timestamp_granularities: ['word'] })
  expect(config.custom_vocabulary).toHaveLength(1000)
  expect(config.custom_vocabulary.slice(0, 3)).toEqual(['Ivy', 'Ash', '0'])
  expect(config.language_codes).toEqual(['en-US'])
  expect(bodies[1].model).toBe('gemini-3.5-transcribe')
  expect(result.names).toEqual({ 'Speaker 1': 'Speaker 1 (unconfirmed)', 'Speaker 2': 'Speaker 2 (unconfirmed)' })
  expect(result.words[0]).toEqual({ text: 'One', start_ms: 841125, end_ms: 841501 })
  expect(result.turns).toEqual([
    { speaker: 'Speaker 1', text: 'One two', start: '14:01.125', end: '14:02' },
    { speaker: 'Speaker 2', text: 'Three', start: '14:03', end: '14:03.500' },
  ])
})

it('keeps smart mode free of speaker or timing parameters', async () => {
  const calls = simulate(response({ output_text: 'Plain text.' }))
  const result = await transcribeAudioChunk(key, chunk, { mode: 'smart' })
  expect(JSON.parse(String(calls[0][1]?.body)).generation_config.transcription_config)
    .toEqual({ mode: { type: 'smart' } })
  expect(result.turns).toEqual([{ speaker: 'Speaker 1', text: 'Plain text.' }])
})

it('prefers annotated outputs to the output_text summary when steps are absent', async () => {
  simulate(response({ output_text: 'One two Three', outputs: [{ annotations: words }] }))
  const result = await transcribeAudioChunk(key, chunk)
  expect(result.words).toHaveLength(3)
  expect(result.turns[1]).toMatchObject({ speaker: 'Speaker 2', text: 'Three', start: '00:03.000' })
})

it('isolates invalid annotations to one item and distinguishes silence from malformed data', async () => {
  simulate(response({ outputs: [
    { annotations: [...words, { text: 'bad', speaker: 'spk:-1' }], text: 'Complete fallback' },
    { annotations: words },
  ] }), response({ steps: [] }), response({}), response({ status: 'failed', steps: [] }))
  const parsed = await transcribeAudioChunk(key, chunk)
  expect(parsed.turns.map(t => t.text)).toEqual(['Complete fallback', 'One two', 'Three'])
  expect(parsed.words).toHaveLength(3)
  expect((await transcribeAudioChunk(key, chunk)).turns).toEqual([])
  await expect(transcribeAudioChunk(key, chunk)).rejects.toThrow('invalid data')
  await expect(transcribeAudioChunk(key, chunk)).rejects.toThrow('invalid data')
})

it('rejects incomplete attribution and preserves the original transcript on failed attribution', async () => {
  simulate(generated('{"Speaker 9":null}'), annotated(), generated('{"Speaker 1":null}'))
  await expect(attributeSpeakers(key, [{ speaker: 'Speaker 1', text: 'Hi' }], ['Ivy'])).rejects.toThrow('invalid')
  const part = await transcribeAudioChunk(key, chunk, { speakers: ['Ivy'] })
  expect(part.turns).toHaveLength(2)
  expect(part.warning).toContain('unconfirmed')
  expect(part.names).toEqual({})
})

it('never exposes transport, server, or parser details and never replays an uncertain upload', async () => {
  const calls = simulate(response({ message: key }, 504), response({ error: key }), generated(key))
  await expect(analyzeAudio(key, chunk, 'What?')).rejects.toThrow('504')
  await expect(analyzeAudio(key, chunk, 'What?')).rejects.not.toThrow(key)
  await expect(transcribeLyrics(key, chunk)).rejects.not.toThrow(key)
  expect(calls).toHaveLength(3)
  const fetch = vi.fn().mockRejectedValue(new Error(key))
  vi.stubGlobal('fetch', fetch)
  await expect(analyzeAudio(key, chunk, 'What?')).rejects.not.toThrow(key)
  await expect(analyzeAudio(key, chunk, 'What?', AbortSignal.abort(key))).rejects.toMatchObject({ name: 'AbortError' })
  await expect(analyzeAudio('bad\nkey', chunk, 'What?')).rejects.toThrow('valid Gemini API key')
  expect(fetch).toHaveBeenCalledTimes(1)
})

it('tries the analysis models in order and excludes model thoughts', async () => {
  const calls = simulate(response({}, 503), response({}, 403), generated('Speech'))
  expect(await analyzeAudio(key, chunk, 'What?')).toBe('Speech')
  expect(calls.map(([url]) => url)).toEqual(['gemini-4-hydrogen', 'gemini-3.5-flash', 'gemini-2.5-flash']
    .map(model => `${origin}/models/${model}:generateContent`))
  expect(JSON.parse(String(calls[0][1]?.body)).contents[0].parts)
    .toEqual([{ text: 'What?' }, { inline_data: { mime_type: 'audio/mpeg', data: 'YWJj' } }])
})

it('extracts metadata, backing vocals, and only real sung word timings', async () => {
  const song = { key: 'E', mood: 'Calm', bpm: 92, sections: [{ label: '[Chorus]', lines: ['One (two)\nThree'] }] }
  const calls = simulate(response({}, 404), generated(JSON.stringify(song)), annotated())
  const lyrics = await transcribeLyrics(key, { ...chunk, offsetSeconds: 840 }, { title: 'Counting' })
  expect(lyrics).toMatchObject({ title: 'Counting', bpm: '92', key: 'E', mood: 'Calm' })
  expect(renderLrc(lyrics)).toBe('[14:01.12] One (two)\n[14:03.00] Three\n')
  expect(calls[1][0]).toBe(`${origin}/models/gemini-3.5-flash:generateContent`)
  expect(JSON.parse(String(calls[2][1]?.body)).model).toBe('gemini-transcribe-1')
})

it('batches 768-dimensional embeddings and rejects incorrect sizes', async () => {
  const vector = { values: Array(768).fill(1) }
  const calls = simulate(response({ embeddings: Array(50).fill(vector) }), response({ embeddings: [vector] }),
    response({ embeddings: [{ values: [1] }] }))
  expect(await embedTexts(key, Array(51).fill('example'))).toHaveLength(51)
  expect(calls).toHaveLength(2)
  expect(calls[1][0]).toBe(`${origin}/models/gemini-embedding-001:batchEmbedContents`)
  expect(JSON.parse(String(calls[1][1]?.body)).requests).toEqual([{
    model: 'models/gemini-embedding-001', outputDimensionality: 768, content: { parts: [{ text: 'example' }] },
  }])
  await expect(embedTexts(key, ['example'])).rejects.toThrow('invalid')
})

const video = { url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ', offsetSeconds: 0 as const }

it('sends a video link instead of audio and keeps the key in the header', async () => {
  const calls = simulate(generated(JSON.stringify({ turns: [
    { speaker: 'Speaker 1', start: '00:05', end: '00:12', text: 'I’m Ana. We left at dawn. Bo, who steered?' },
    { speaker: 'Speaker 2', start: '00:12', end: '00:12', text: 'You did.' },
    { speaker: 'Speaker 1', start: '1:02:03', end: '1:02:09', text: 'I did.' },
    { speaker: 'Speaker 1', start: '1:02:10', end: '1:02:11', text: ' ' },
  ] })), generated(JSON.stringify({
    'Speaker 1': { name: 'Ana', quote: 'I\'m Ana' }, 'Speaker 2': { name: 'Bo', quote: 'Bo, who steered?' },
  })))
  const result = await transcribeVideo(key, video, { speakers: ['Ana', 'Bo'], vocabulary: ['keel'], languageCodes: ['en'] })
  expect(result).toMatchObject({ words: [], offsetSeconds: 0, names: { 'Speaker 1': 'Ana', 'Speaker 2': 'Likely Bo' } })
  expect(result.turns.map(t => [t.start, t.end])).toEqual([['00:05', '00:12'], ['00:12', '00:13'], ['1:02:03', '1:02:09']])
  const [url, init] = calls[0]
  expect(String(url)).toMatch(/generateContent$/)
  expect(String(url)).not.toContain(key)
  const body = JSON.parse(String(init?.body))
  expect(body.contents[0].parts[1]).toEqual({ file_data: { file_uri: video.url } })
  expect(body.contents[0].parts[0].text).toContain('keel')
})

it('asks questions about a video link', async () => {
  const calls = simulate(generated('Ana steered at 00:05.'))
  await expect(analyzeAudio(key, video, 'Who steered?')).resolves.toBe('Ana steered at 00:05.')
  expect(JSON.parse(String(calls[0][1]?.body)).contents[0].parts[1]).toEqual({ file_data: { file_uri: video.url } })
})

it('explains private, overlong and malformed videos', async () => {
  simulate(response({}, 400))
  await expect(transcribeVideo(key, video)).rejects.toThrow(/public/)
  simulate(response({ candidates: [{ finishReason: 'MAX_TOKENS', content: { parts: [{ text: '{"turns":[' }] } }] }))
  await expect(transcribeVideo(key, video)).rejects.toThrow(/too long/)
  simulate(generated('{"turns":[{"speaker":"Speaker 1","start":"soon","end":"later","text":"Hi"}]}'))
  await expect(transcribeVideo(key, video)).rejects.toThrow(/invalid data/)
})
