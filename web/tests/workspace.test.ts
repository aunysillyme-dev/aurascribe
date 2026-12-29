import { afterEach, describe, expect, it, vi } from 'vitest'
import { createElement } from 'react'
import { readFileSync } from 'node:fs'
import { renderToStaticMarkup } from 'react-dom/server'
import { readKey, saveKey } from '../src/KeySettings'
import { activeLine } from '../src/Lyrics'
import { canSearchHybrid, passagesWithOrigins } from '../src/Search'
import { SpeechResult, parseLanguageHints, terms } from '../src/Speech'
import { hasSeenStarPrompt, markStarPromptSeen } from '../src/StarToast'
import { processChunks } from '../src/jobs'
import { buildTranscript, timedLines } from '../src/lib/format'
import { searchTranscript } from '../src/lib/search'
import { answerTimes } from '../src/Questions'
import { createSampleSession } from '../src/sample'
import { speakerNames, speakerSpans, timedWords } from '../src/voice'
import { checkFile } from '../src/workspace'

afterEach(() => vi.unstubAllGlobals())

describe('key storage', () => {
  function store() {
    const values = new Map<string, string>()
    return {
      getItem: (key: string) => values.get(key) ?? null,
      removeItem: (key: string) => values.delete(key),
      setItem: (key: string, value: string) => values.set(key, value),
      values,
    }
  }

  it('defaults to this tab, moves only with consent, and clears both stores', () => {
    vi.stubGlobal('window', new EventTarget())
    const tab = store()
    const browser = store()
    vi.stubGlobal('sessionStorage', tab)
    vi.stubGlobal('localStorage', browser)
    saveKey(' example ')
    expect(readKey()).toBe('example')
    expect(tab.values.size).toBe(1)
    expect(browser.values.size).toBe(0)
    saveKey('replacement', true)
    expect(readKey()).toBe('replacement')
    expect(tab.values.size).toBe(0)
    expect(browser.values.size).toBe(1)
    saveKey('new')
    expect(browser.values.size).toBe(0)
    saveKey('')
    expect(readKey()).toBe('')
    expect(tab.values.size + browser.values.size).toBe(0)
  })

  it('uses local keyword search after clearing the key, even with a built index', () => {
    vi.stubGlobal('window', new EventTarget())
    vi.stubGlobal('sessionStorage', store())
    vi.stubGlobal('localStorage', store())
    const index = [Array(768).fill(1)]
    saveKey('example')
    expect(canSearchHybrid(index)).toBe(true)
    saveKey('')
    expect(canSearchHybrid(index)).toBe(false)
  })

  it('handles blocked storage without loading a key', () => {
    vi.stubGlobal('sessionStorage', { getItem() { throw new Error('Blocked') } })
    expect(readKey()).toBe('')
  })
})

async function* chunks(count: number) {
  for (let i = 0; i < count; i++) {
    yield { offsetSeconds: i * 840, blob: new Blob(['test']), mimeType: 'audio/wav' }
  }
}

describe('chunk scheduling', () => {
  it('limits concurrent work, preserves part order and reports totals', async () => {
    const report = vi.fn()
    let active = 0, peak = 0
    const results = await processChunks(chunks(6), new AbortController().signal, report,
      async ({ offsetSeconds }) => {
        peak = Math.max(++active, peak)
        await new Promise(resolve => setTimeout(resolve, offsetSeconds ? 1 : 10))
        active--
        return offsetSeconds
      })
    expect(peak).toBe(3)
    expect(results).toEqual([0, 840, 1680, 2520, 3360, 4200])
    expect(report).toHaveBeenLastCalledWith(expect.objectContaining({ completed: 6, total: 6 }))
  })

  it('aborts other requests on failure without returning a partial transcript', async () => {
    const aborted = vi.fn()
    await expect(processChunks(chunks(5), new AbortController().signal, vi.fn(), async (chunk, signal) => {
      if (chunk.offsetSeconds) throw new Error('No response')
      await new Promise(resolve => signal.addEventListener('abort', () => { aborted(); resolve(null) }))
    })).rejects.toThrow(/No response.*No partial result/)
    expect(aborted).toHaveBeenCalledOnce()
  })

  it('does not submit work after cancellation', async () => {
    const stop = new AbortController()
    const process = vi.fn(async () => stop.abort())
    await expect(processChunks(chunks(10), stop.signal, vi.fn(), process)).rejects.toMatchObject({ name: 'AbortError' })
    expect(process).toHaveBeenCalledOnce()
  })
})

it('accepts video without a MIME type and rejects empty or unrelated files', () => {
  expect(checkFile(new File(['test'], 'recording.MKV'))).toBe('')
  expect(checkFile(new File([], 'recording.wav'))).toMatch(/empty/)
  expect(checkFile(new File(['test'], 'notes.txt'))).toMatch(/audio or video/)
})

it('parses vocabulary without counting blank or repeated terms', () => {
  expect(terms('Alex, team name\n alex,\r\nTesting')).toEqual(['Alex', 'team name', 'Testing'])
})

it('parses and validates BCP-47 language hints', () => {
  expect(parseLanguageHints('en, es, zh-CN, EN')).toEqual({ codes: ['en', 'es', 'zh-CN'], invalid: [] })
  expect(parseLanguageHints('en, 123, fr_CA')).toEqual({ codes: ['en'], invalid: ['123', 'fr_CA'] })
})

it('disables SRT and WebVTT when even one ungrouped cue lacks a usable range', () => {
  const timed = { speaker: 'A', text: 'First', start: '00:00', end: '00:01' }
  for (const next of [{}, { start: '00:01' }, { start: '00:01', end: '00:01' }, { start: '00:01', end: '00:02' }]) {
    const transcript = buildTranscript('Example', 'file.wav', [{
      model: 'test', offsetSeconds: 0, names: {}, words: [],
      turns: [timed, { ...next, speaker: 'A', text: 'Second' }],
    }])
    const html = renderToStaticMarkup(createElement(SpeechResult, {
      transcript, turns: transcript.parts[0].turns, rename: vi.fn(), seek: vi.fn(), mp3: vi.fn(),
      busy: false, selected: null, timestamps: false,
    }))
    expect(/disabled=""[^>]*>\.srt/.test(html)).toBe(next.end !== '00:02')
    expect(/disabled=""[^>]*>\.vtt/.test(html)).toBe(next.end !== '00:02')
    expect(html.includes('SRT and WebVTT need timing')).toBe(next.end !== '00:02')
    expect(html).not.toMatch(/disabled=""[^>]*>\.(md|json|txt|mp3)/)
  }
})

it('keeps search targets aligned after a long passage and a rename', () => {
  const transcript = buildTranscript('Example', 'file.wav', [{
    model: 'test', offsetSeconds: 0, names: {}, words: [],
    turns: [{ speaker: 'A', text: 'word '.repeat(550) }, { speaker: 'B', text: 'Schedule' }],
  }], [], { B: 'Host' })
  const passages = passagesWithOrigins(transcript)
  expect(passages.length).toBeGreaterThan(2)
  const [hit] = searchTranscript(passages, 'schedule', { speaker: 'Host' })
  expect(passages[hit.index].origin).toBe(1)
})

it('syncs lyrics during playback, backward seeks and gaps', () => {
  const lines = [
    { start_ms: 120, end_ms: 900, text: 'First', section: 'Verse' },
    { start_ms: 1000, end_ms: 2200, text: 'Second', section: 'Verse' },
  ]
  expect([0, 0.12, 0.9, 1.1, 0.4, 2.2].map(time => activeLine(lines, time))).toEqual([-1, 0, -1, 1, 0, -1])
})

it('ships a playable sample whose words, turns and answer line up with the recording', () => {
  const bytes = readFileSync(new URL('../public/sample.mp3', import.meta.url))
  // MPEG audio frame sync, or an ID3 tag in front of one.
  expect(bytes.subarray(0, 3).toString() === 'ID3' || (bytes[0] === 0xff && bytes[1] >= 0xe0)).toBe(true)
  const sample = createSampleSession(new Blob([bytes]))
  expect(checkFile(sample.file)).toBe('')
  const transcript = buildTranscript('Harbor interview', sample.file.name, sample.chunks, sample.candidates)
  const turns = transcript.parts[0].turns
  expect(speakerNames(turns)).toEqual(['Maya', 'Sam'])
  expect(timedWords(turns, sample.chunks[0].words).flat().every(word => word.start !== undefined)).toBe(true)
  const hits = searchTranscript(passagesWithOrigins(transcript), 'harbor', { speaker: 'Sam' })
  expect(hits.length).toBe(1)
  expect(timedLines(sample.song).length).toBe(4)
  const [time] = answerTimes(sample.answer)
  const spans = speakerSpans(turns)
  expect(time).toBeGreaterThan(spans[2].end - 1)
  expect(time).toBeLessThan(spans[3].end)
})

it('links answer times only when they match the whole recording', () => {
  const text = 'It turns at 1:05, then again at 01:02:03.'
  expect(answerTimes({ question: '', text })).toEqual([65, 3723])
  expect(answerTimes({ question: '', text, parts: 2 })).toEqual([])
})

it('shows the GitHub star prompt only once and handles blocked storage', () => {
  const values = new Map<string, string>()
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
  })
  expect(hasSeenStarPrompt()).toBe(false)
  markStarPromptSeen()
  expect(hasSeenStarPrompt()).toBe(true)

  vi.stubGlobal('localStorage', { getItem() { throw new Error('Blocked') } })
  expect(hasSeenStarPrompt()).toBe(true)
})
