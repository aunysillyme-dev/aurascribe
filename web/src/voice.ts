import { timestampSeconds } from './lib/format'
import type { Turn, Word } from './lib/types'

// The strands read two maps of the recording: pitch bands over time, and a
// track with one row per speaker plus a row for the moments to emphasize.
export const bands = 64
export const maxSpeakers = 6
export const trackRows = 8
export const emphasisRow = 6
export const speakerColors = ['#ff7f6b', '#9cdccf', '#c3b1ff', '#f0dc9a', '#8fc1ff', '#f3a6cf']

export interface Shape {
  bins: number
  duration: number
  spectrum: Uint8Array<ArrayBuffer>
  loudness: Float32Array
  /** Drawn from speaker turns, because the sound itself was not read. */
  plain?: boolean
}
export interface Span { speaker: number; start: number; end: number }
export type Range = [start: number, end: number]

const binCount = (duration: number) => Math.round(Math.min(4096, Math.max(1024, duration * 60)))

export function speakerNames(turns: Turn[]) {
  return [...new Set(turns.map(turn => turn.speaker))]
}

export function speakerColor(index: number) {
  return speakerColors[Math.min(index, maxSpeakers - 1)]
}

export function speakerSpans(turns: Turn[]): Span[] {
  const names = speakerNames(turns)
  return turns.flatMap((turn, i) => {
    if (!turn.start) return []
    const start = timestampSeconds(turn.start)
    const next = turns.slice(i + 1).find(t => t.start)?.start
    const end = turn.end ? timestampSeconds(turn.end) : next ? timestampSeconds(next) : start + 5
    return end > start ? [{ speaker: Math.min(names.indexOf(turn.speaker), maxSpeakers - 1), start, end }] : []
  })
}

const token = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '')

/** Splits each turn into words and attaches a time where Gemini returned one. */
export function timedWords(turns: Turn[], words: Word[]) {
  let next = 0
  return turns.map(turn => turn.text.split(/\s+/).filter(Boolean).map(text => {
    const wanted = token(text)
    if (!wanted) return { text }
    // A short look-ahead recovers from edited or missing words.
    for (let i = next; i < Math.min(words.length, next + 6); i++) {
      if (token(words[i].text) !== wanted) continue
      next = i + 1
      return { text, start: words[i].start_ms / 1000, end: words[i].end_ms / 1000 }
    }
    return { text }
  }))
}

function transform(re: Float32Array, im: Float32Array) {
  const n = re.length
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1
    for (; j & bit; bit >>= 1) j ^= bit
    j ^= bit
    if (i < j) {
      [re[i], re[j]] = [re[j], re[i]];
      [im[i], im[j]] = [im[j], im[i]]
    }
  }
  for (let size = 2; size <= n; size <<= 1) {
    const half = size >> 1
    for (let k = 0; k < half; k++) {
      const c = Math.cos(2 * Math.PI * k / size), s = -Math.sin(2 * Math.PI * k / size)
      for (let i = k; i < n; i += size) {
        const j = i + half
        const x = re[j] * c - im[j] * s, y = re[j] * s + im[j] * c
        re[j] = re[i] - x
        im[j] = im[i] - y
        re[i] += x
        im[i] += y
      }
    }
  }
}

export async function analyzeShape(samples: Float32Array, rate: number, signal?: AbortSignal): Promise<Shape> {
  const duration = samples.length / rate
  const bins = binCount(duration), size = 1024
  const raw = new Float32Array(bins * bands), level = new Float32Array(bins)
  const re = new Float32Array(size), im = new Float32Array(size)
  const edge = (band: number) => 70 * 100 ** (band / bands) * size / rate
  const step = samples.length / bins
  const windows = Math.min(3, Math.max(1, Math.floor(step / size)))
  for (let n = 0; n < bins; n++) {
    // Yield so a long recording cannot freeze playback or typing.
    if (n % 256 === 255) {
      await new Promise(resolve => setTimeout(resolve))
      signal?.throwIfAborted()
    }
    let energy = 0
    for (let w = 0; w < windows; w++) {
      const from = Math.floor((n + (w + 0.5) / windows) * step) - size / 2
      for (let i = 0; i < size; i++) {
        const value = samples[from + i] || 0
        energy += value * value
        re[i] = value * (0.5 - 0.5 * Math.cos(2 * Math.PI * i / size))
        im[i] = 0
      }
      transform(re, im)
      for (let band = 0; band < bands; band++) {
        const low = Math.floor(edge(band)), high = Math.max(low + 1, Math.ceil(edge(band + 1)))
        for (let k = low; k < high && k < size / 2; k++) {
          raw[band * bins + n] = Math.max(raw[band * bins + n], Math.hypot(re[k], im[k]))
        }
      }
    }
    level[n] = Math.sqrt(energy / size / windows)
  }
  let top = -9, peak = 1e-5
  for (let i = 0; i < raw.length; i++) top = Math.max(top, raw[i] = Math.log10(raw[i] + 1e-4))
  for (const value of level) peak = Math.max(peak, value)
  const spectrum = new Uint8Array(bins * bands)
  for (let band = 0; band < bands; band++) for (let n = 0; n < bins; n++) {
    let value = 0, weight = 0
    for (let dn = -2; dn <= 2; dn++) for (let df = -1; df <= 1; df++) {
      const x = n + dn, y = band + df
      if (x < 0 || x >= bins || y < 0 || y >= bands) continue
      const g = Math.exp(-(dn * dn) / 3 - df * df)
      value += g * Math.max(0, (raw[y * bins + x] - top + 2.5) / 2.5)
      weight += g
    }
    spectrum[band * bins + n] = 255 * value / weight
  }
  return { bins, duration, spectrum, loudness: level.map(value => Math.min(1, (value / peak) ** 0.7)) }
}

// A packed shape: its length in milliseconds, then loudness and pitch bands at half detail.
const packedHead = 4

export function packShape({ bins, duration, spectrum, loudness }: Shape) {
  const half = bins / 2, rows = bands / 2
  const packed = new Uint8Array(packedHead + half * (1 + rows))
  new DataView(packed.buffer).setUint32(0, Math.round(duration * 1000))
  for (let n = 0; n < half; n++) {
    packed[packedHead + n] = 127.5 * (loudness[n * 2] + loudness[n * 2 + 1])
    for (let row = 0; row < rows; row++) {
      const at = row * 2 * bins + n * 2
      packed[packedHead + half * (1 + row) + n] = (spectrum[at] + spectrum[at + 1] + spectrum[at + bins] + spectrum[at + bins + 1]) / 4
    }
  }
  return packed
}

export function expandShape(packed: Uint8Array): Shape {
  const rows = bands / 2, half = (packed.length - packedHead) / (1 + rows), bins = half * 2
  const read = (row: number, n: number) => packed[packedHead + half * row + Math.max(0, Math.min(half - 1, n))]
  // Each new point sits a quarter step from the packed one, so blend three parts to one.
  const across = (row: number, n: number) => 0.75 * read(row, n >> 1) + 0.25 * read(row, (n >> 1) + (n % 2 ? 1 : -1))
  const spectrum = new Uint8Array(bins * bands), loudness = new Float32Array(bins)
  for (let n = 0; n < bins; n++) {
    loudness[n] = across(0, n) / 255
    for (let band = 0; band < bands; band++) {
      const row = band >> 1, next = Math.max(0, Math.min(rows - 1, row + (band % 2 ? 1 : -1)))
      spectrum[band * bins + n] = 0.75 * across(1 + row, n) + 0.25 * across(1 + next, n)
    }
  }
  return { bins, duration: new DataView(packed.buffer, packed.byteOffset).getUint32(0) / 1000, spectrum, loudness }
}

/** Used when a recording is too long or cannot be decoded: only who spoke, and when. */
export function plainShape(duration: number, spans: Span[]): Shape {
  const length = Math.max(duration, spans.at(-1)?.end ?? 0, 10)
  const bins = binCount(length)
  const loudness = new Float32Array(bins).fill(spans.length ? 0.04 : 0.3)
  for (const { start, end } of spans) loudness.fill(0.6, Math.floor(start / length * bins), Math.ceil(end / length * bins))
  return { bins, duration: length, spectrum: new Uint8Array(bins * bands).fill(110), loudness, plain: true }
}

export function trackData({ bins, duration, loudness }: Shape, spans: Span[], ranges?: Range[]) {
  const data = new Uint8Array(bins * trackRows)
  const ordered = spans.toSorted((a, b) => a.start - b.start)
  let current = 0
  const soft = new Float32Array(bins)
  for (let n = 0; n < bins; n++) {
    let sum = 0, count = 0
    for (let i = Math.max(0, n - 4); i <= Math.min(bins - 1, n + 4); i++, count++) sum += loudness[i]
    soft[n] = sum / count
  }
  for (let n = 0; n < bins; n++) {
    const time = (n + 0.5) / bins * duration
    while (current + 1 < ordered.length && time >= ordered[current + 1].start - 0.15) current++
    // Before a transcript exists nobody is named, so both strands carry the sound.
    if (!ordered.length) data[n] = data[bins + n] = 190 * soft[n]
    else data[ordered[current].speaker * bins + n] = 255 * soft[n]
    const lit = !ranges || ranges.some(([a, b]) => time > a - 0.12 && time < b + 0.12)
    data[emphasisRow * bins + n] = lit ? 255 : 30
  }
  return data
}

export async function decodeSamples(blob: Blob) {
  const rate = 16_000
  const context = new OfflineAudioContext(1, 1, rate)
  const buffer = await context.decodeAudioData(await blob.arrayBuffer())
  return { samples: buffer.getChannelData(0), rate }
}
