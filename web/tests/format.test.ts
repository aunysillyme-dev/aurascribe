import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import {
  buildTranscript, defaultAudioFilename, defaultLyricsFilename, defaultTranscriptFilename,
  mergeLyrics, renderJson, renderLrc, renderLyricsMarkdown, renderNamedTranscript, renderSrt,
  renderText, renderVtt, timedLines, timestampSeconds,
} from '../src/lib/format'
import type { Lyrics, Transcript, TranscribedChunk } from '../src/lib/types'

type LyricsFixture = Lyrics & { expected: Record<string, string> }

const { transcript, lyrics, lyricsCases } = JSON.parse(readFileSync(
  new URL('../../fixtures/formatters.json', import.meta.url), 'utf8',
)) as {
  transcript: Transcript & { include_timestamps: boolean; expected: Record<string, string> }
  lyrics: LyricsFixture
  lyricsCases: LyricsFixture[]
}

it('matches all five Rust transcript formats byte for byte', () => {
  const { expected, include_timestamps } = transcript
  expect(renderNamedTranscript(transcript, include_timestamps)).toBe(expected.md)
  expect(renderText(transcript, include_timestamps)).toBe(expected.txt)
  expect(renderSrt(transcript)).toBe(expected.srt)
  expect(renderVtt(transcript)).toBe(expected.vtt)
  expect(renderJson(transcript)).toBe(expected.json)
  expect(renderNamedTranscript(transcript)).not.toContain('00:00.125')
  expect(renderText(transcript)).not.toContain('00:00.125')
})

it('matches all three Rust lyric formats including repeats, pauses and backing vocals', () => {
  expect(renderLyricsMarkdown(lyrics)).toBe(lyrics.expected.md)
  expect(renderLrc(lyrics)).toBe(lyrics.expected.lrc)
  expect(renderSrt(lyrics)).toBe(lyrics.expected.srt)
})

it('uses absolute offsets and scopes uncertain identities to their part until renamed', () => {
  const part: TranscribedChunk = {
    offsetSeconds: 0, model: 'gemini-transcribe-1', names: { A: 'Lee', B: 'Likely Ray' }, words: [],
    turns: [
      { speaker: 'A', text: 'One', start: '00:00', end: '00:01' },
      { speaker: 'A', text: 'two', start: '00:02', end: '00:03' },
      { speaker: 'B', text: 'Three\u2014four' },
      { speaker: 'C', text: 'Five' },
    ],
  }
  const next = { ...part, offsetSeconds: 840, turns: [
    { speaker: 'B', text: 'More', start: '14:01', end: '14:02.100' },
    { speaker: 'C', text: 'Last' },
  ] }
  const report = (renames = {}) => buildTranscript('Test\u2014name', 'clip.wav', [next, part], ['Lee', 'Ray'], renames)
  const result = report()
  expect(result).toMatchObject({ high_confidence: 1, medium_confidence: 2, unconfirmed: 2 })
  const md = renderNamedTranscript(result)
  expect(md).not.toContain('\u2014')
  expect(md).toContain('## Part 1 (00:00:00 - 00:14:00)')
  expect(md).toContain('## Part 2 (00:14:00 - 00:14:03)')
  expect(md).toContain('> **Speakers in Part 2:** B -> Likely Ray (Part 2) | C -> C (unconfirmed) (Part 2)')
  expect(md).toContain('**Lee:** One two')
  expect(renderSrt(result)).toContain('00:00:02,000 --> 00:00:03,000\nLee: two')
  const edited = report({ 'Likely Ray (Part 2)': 'Pat' })
  for (const output of [renderSrt(edited), renderNamedTranscript(edited), renderJson(edited)]) {
    expect(output).toContain('Likely Ray (Part 1)')
    expect(output).not.toContain('Likely Ray (Part 2)')
    expect(output).toContain('Pat')
  }
  expect(next.turns[0].speaker).toBe('B')
})

it('never borrows timestamps from the next part for missing lyrics', () => {
  const missing = { ...lyrics, words: [] }
  const song = mergeLyrics([missing, lyrics])
  expect(renderLyricsMarkdown(song)).toContain('Glow (glow!)')
  expect(timedLines(song)).toEqual([])
  expect(() => renderLrc(song)).toThrow('timings')
  expect(() => renderSrt(song)).toThrow('timings')
  expect(() => mergeLyrics([{ ...lyrics, sections: [] }])).toThrow('No sung lyrics')
})

it('uses ordered alignment rather than taking an early match in a later line', () => {
  const song = { ...lyrics, sections: [{ label: 'Verse 1', lines: ['One shadows', 'Two shadows'] }] }
  expect(timedLines(song).map(line => [line.start_ms, line.end_ms])).toEqual([[1205, 1620], [2960, 4200]])
})

it.each(lyricsCases)('matches Rust with missing echoes or unspaced CJK lyrics: $title', song => {
  expect(renderLyricsMarkdown(song)).toBe(song.expected.md)
  expect(renderLrc(song)).toBe(song.expected.lrc)
  expect(renderSrt(song)).toBe(song.expected.srt)
})

it('keeps long captions readable without losing words or fractional times', () => {
  const text = Array.from({ length: 16 }, (_, i) => `w${i}`).join(' ')
  const captions = [{ speaker: 'A', text, start: '1:02:03.250', end: '1:02:14,250' }]
  expect(renderSrt({ ...transcript, captions })).toBe(
    '1\n01:02:03,250 --> 01:02:08,750\nA: w0 w1 w2 w3 w4 w5 w6 w7\n\n' +
    '2\n01:02:08,750 --> 01:02:14,250\nA: w8 w9 w10 w11 w12 w13 w14 w15\n\n',
  )
  expect(timestampSeconds('62:03.250')).toBe(3723.25)
  expect(timestampSeconds()).toBe(0)
})

it('sanitizes filenames and truncates by UTF-8 byte boundaries', () => {
  expect(defaultTranscriptFilename('../Guest\\clip.')).toBe('-Guest-clip Transcript.md')
  expect(defaultLyricsFilename('Dawn')).toBe('Dawn Lyrics.md')
  expect(defaultLyricsFilename('Dawn', 'srt')).toBe('Dawn Lyrics.srt')
  expect(defaultLyricsFilename('Dawn', 'lrc')).toBe('Dawn.lrc')
  expect(defaultAudioFilename('...')).toBe('Recording Audio.mp3')
  expect(defaultAudioFilename('曲'.repeat(100))).toBe('曲'.repeat(67) + ' Audio.mp3')
})
