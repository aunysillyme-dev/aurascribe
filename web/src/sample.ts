import type { Pose } from './braid'
import { turnStamp } from './lib/format'
import type { Lyrics, TranscribedChunk, Turn, Word } from './lib/types'
import type { Answer } from './Questions'
import { sampleWords } from './sampleWords'
import { expandShape, type Range } from './voice'

const people = ['Maya', 'Sam']
const lines = sampleWords.map((words, i) => ({
  speaker: people[i % 2],
  text: words.map(([text]) => text).join(' '),
  start_ms: words[0][1],
  end_ms: words.at(-1)![2],
}))

export const sampleTurns: Turn[] = lines.map(({ speaker, text, start_ms, end_ms }) =>
  ({ speaker, text, start: turnStamp(start_ms, true), end: turnStamp(end_ms, true) }))

const range = (index: number): Range => [lines[index].start_ms / 1000, lines[index].end_ms / 1000]
const [, lightStart, lightEnd] = sampleWords[3].find(([text]) => text.startsWith('light'))!

/** Where the landing page points the camera as each feature scrolls past. */
export const sampleBeats: Partial<Record<Pose, { time: number; ranges?: Range[] }>> = {
  home: { time: 0 },
  who: { time: range(1)[0] },
  search: { time: lightStart / 1000, ranges: [[lightStart / 1000, lightEnd / 1000]] },
  ask: { time: range(3)[0] + 0.9, ranges: [range(3)] },
  lyrics: { time: range(2)[0] },
  end: { time: 5 },
  studio: { time: 0 },
}

let sound: Promise<Blob> | undefined

export function loadSampleAudio() {
  sound ??= fetch('/sample.mp3').then(response => {
    if (!response.ok) throw new Error('Sample unavailable')
    return response.blob()
  }).catch(error => {
    sound = undefined
    throw error
  })
  return sound
}

/** The sample's outline, measured ahead of time so the landing page needs no audio. */
export async function loadSampleShape() {
  const response = await fetch('/sample-shape.bin')
  if (!response.ok) throw new Error('Sample outline unavailable')
  return expandShape(new Uint8Array(await response.arrayBuffer()))
}

export interface SampleSession {
  file: File
  chunks: TranscribedChunk[]
  candidates: string[]
  song: Lyrics
  answer: Answer
}

export function createSampleSession(audio: Blob): SampleSession {
  const speakers = ['Speaker 1', 'Speaker 2']
  const words: Word[] = sampleWords.flat().map(([text, start_ms, end_ms]) => ({ text, start_ms, end_ms }))
  return {
    file: new File([audio], 'Harbor interview.mp3', { type: 'audio/mpeg' }),
    candidates: people,
    chunks: [{
      model: 'sample-preview', offsetSeconds: 0, words,
      names: { 'Speaker 1': people[0], 'Speaker 2': people[1] },
      turns: sampleTurns.map((turn, i) => ({ ...turn, speaker: speakers[i % 2] })),
    }],
    song: {
      title: 'Harbor interview', bpm: '', key: '', mood: '', words: [],
      sections: [{ label: '', lines: lines.map(line => line.text) }],
      aligned: lines.map(({ text, start_ms, end_ms }) => ({ section: '', text, start_ms, end_ms })),
    },
    answer: {
      sample: true,
      question: 'When did Sam know he’d be okay?',
      text: `When he saw the harbor light, at ${turnStamp(Math.floor(lines[3].start_ms / 1000) * 1000)}. He says he just started laughing.`,
    },
  }
}
