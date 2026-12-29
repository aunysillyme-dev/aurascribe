import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  analyzeShape, bands, emphasisRow, expandShape, maxSpeakers, packShape, plainShape, speakerSpans, timedWords, trackData,
} from '../src/voice'

const tone = (seconds: number, hertz: number, rate = 16_000) =>
  Float32Array.from({ length: seconds * rate }, (_, i) => 0.5 * Math.sin(2 * Math.PI * hertz * i / rate))

describe('recording shape', () => {
  it('reads loudness and pitch from the sound', async () => {
    const samples = new Float32Array(64_000)
    samples.set(tone(2, 200), 0)
    const shape = await analyzeShape(samples, 16_000)
    expect(shape.duration).toBe(4)
    expect(shape.loudness[256]).toBeGreaterThan(0.9)
    expect(shape.loudness[768]).toBeLessThan(0.05)
    const at = (band: number) => shape.spectrum[band * shape.bins + 256]
    const loudest = Array.from({ length: bands }, (_, band) => at(band)).reduce((best, v, i, all) => v > all[best] ? i : best, 0)
    // 200 Hz sits near the low end of the 70 to 7,000 Hz range.
    expect(loudest).toBeGreaterThan(8)
    expect(loudest).toBeLessThan(22)
  })

  it('handles silence and an empty recording', async () => {
    for (const length of [0, 16_000]) {
      const shape = await analyzeShape(new Float32Array(length), 16_000)
      expect([...shape.loudness, ...shape.spectrum].every(Number.isFinite)).toBe(true)
    }
  })

  it('stops when the recording is replaced', async () => {
    await expect(analyzeShape(tone(1, 200), 16_000, AbortSignal.abort())).rejects.toThrow()
  })
})

describe('speaker track', () => {
  const turns = [
    { speaker: 'A', text: 'One', start: '00:00', end: '00:05' },
    { speaker: 'B', text: 'Two', start: '00:05', end: '00:10' },
  ]

  it('gives each speaker a strand and dims everything outside the focus', () => {
    const spans = speakerSpans(turns)
    const shape = plainShape(10, spans)
    const data = trackData(shape, spans, [[5, 10]])
    const row = (index: number, second: number) => data[index * shape.bins + Math.floor(second / 10 * shape.bins)]
    expect(row(0, 2)).toBeGreaterThan(100)
    expect(row(1, 2)).toBe(0)
    expect(row(1, 7)).toBeGreaterThan(100)
    expect(row(0, 7)).toBe(0)
    expect([row(emphasisRow, 2), row(emphasisRow, 7)]).toEqual([30, 255])
  })

  it('shares the sound between two strands before anyone is named', () => {
    const shape = plainShape(10, [])
    const data = trackData(shape, [])
    expect(data[100]).toBeGreaterThan(0)
    expect(data[shape.bins + 100]).toBe(data[100])
  })

  it('keeps extra speakers on the last strand and fills missing end times', () => {
    const many = Array.from({ length: 9 }, (_, i) => ({ speaker: `S${i}`, text: 'x', start: `00:0${i}` }))
    const spans = speakerSpans(many)
    expect(Math.max(...spans.map(span => span.speaker))).toBe(maxSpeakers - 1)
    expect(spans[0]).toEqual({ speaker: 0, start: 0, end: 1 })
    expect(spans[8].end).toBe(13)
  })
})

it('attaches word times, recovers from missing words and never guesses', () => {
  const words = ['well', 'the', 'storm', 'hit'].map((text, i) => ({ text, start_ms: i * 1000, end_ms: i * 1000 + 500 }))
  const [timed] = timedWords([{ speaker: 'A', text: 'The storm, finally, hit.' }], words)
  expect(timed.map(word => word.start)).toEqual([1, 2, undefined, 3])
})

describe('packed shapes', () => {
  it('keeps the outline of the sample page close to the measured one', async () => {
    const samples = Float32Array.from({ length: 160_000 }, (_, i) =>
      Math.sin(i * (0.05 + i / 2_000_000)) * (0.5 + 0.5 * Math.sin(i / 9000)))
    const shape = await analyzeShape(samples, 16_000)
    const copy = expandShape(packShape(shape))
    expect(copy.bins).toBe(shape.bins)
    expect(copy.duration).toBe(shape.duration)
    const gap = shape.spectrum.reduce((sum, value, i) => sum + Math.abs(value - copy.spectrum[i]), 0) / shape.spectrum.length
    expect(gap).toBeLessThan(6)
  })

  it('ships an outline for the sample', () => {
    const shape = expandShape(readFileSync(new URL('../public/sample-shape.bin', import.meta.url)))
    expect(shape.bins).toBe(1024)
    expect(shape.duration).toBeGreaterThan(10)
    expect(Math.max(...shape.loudness)).toBeGreaterThan(0.8)
  })
})
