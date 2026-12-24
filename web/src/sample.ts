import type { Lyrics, TranscribedChunk } from './lib/types'

function buildSampleWav(durationSeconds = 14, sampleRate = 16000): Uint8Array<ArrayBuffer> {
  const count = durationSeconds * sampleRate
  const buffer = new ArrayBuffer(44 + count * 2)
  const view = new DataView(buffer)
  const write = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i++) view.setUint8(offset + i, text.charCodeAt(i))
  }
  write(0, 'RIFF')
  view.setUint32(4, 36 + count * 2, true)
  write(8, 'WAVEfmt ')
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true)
  view.setUint16(22, 1, true)
  view.setUint32(24, sampleRate, true)
  view.setUint32(28, sampleRate * 2, true)
  view.setUint16(32, 2, true)
  view.setUint16(34, 16, true)
  write(36, 'data')
  view.setUint32(40, count * 2, true)

  const chords = [
    [293.66, 369.99, 440.0],
    [246.94, 329.63, 440.0],
    [196.0, 293.66, 392.0],
    [220.0, 329.63, 440.0],
  ]
  for (let i = 0; i < count; i++) {
    const t = i / sampleRate
    const bar = Math.floor(t / 3.5) % chords.length
    const [f1, f2, f3] = chords[bar]
    const pulse = 0.55 + 0.45 * Math.sin(2 * Math.PI * 1.8 * t)
    const fadeIn = Math.min(1, t / 0.25)
    const fadeOut = Math.min(1, (durationSeconds - t) / 0.4)
    const env = fadeIn * fadeOut * pulse
    const sample =
      (Math.sin(2 * Math.PI * f1 * t) * 0.45 +
        Math.sin(2 * Math.PI * f2 * t) * 0.32 +
        Math.sin(2 * Math.PI * f3 * t) * 0.23) *
      env *
      0.24
    view.setInt16(44 + i * 2, Math.max(-1, Math.min(1, sample)) * 0x7fff, true)
  }
  return new Uint8Array(buffer)
}

export interface SampleSession {
  file: File
  chunks: TranscribedChunk[]
  candidates: string[]
  song: Lyrics
}

export function createSampleSession(): SampleSession {
  const file = new File([buildSampleWav()], 'Launch-Space-Sample.wav', { type: 'audio/wav' })
  const candidates = ['Maya', 'Sam']
  const chunks: TranscribedChunk[] = [
    {
      model: 'sample-preview',
      offsetSeconds: 0,
      names: { 'Speaker 1': 'Maya', 'Speaker 2': 'Sam' },
      words: [],
      turns: [
        {
          speaker: 'Speaker 1',
          start: '00:00',
          end: '00:03',
          text: 'Welcome to the AuraScribe sample Space. Try clicking any speaker name to rename them across the whole transcript.',
        },
        {
          speaker: 'Speaker 2',
          start: '00:03',
          end: '00:06',
          text: 'Every turn keeps exact timestamps for SRT and WebVTT captions, plus clean Markdown ready to paste into docs.',
        },
        {
          speaker: 'Speaker 1',
          start: '00:06',
          end: '00:09',
          text: 'Open the Search tab and look up SQLite or captions, or filter to Maya to jump straight to that moment in the player.',
        },
        {
          speaker: 'Speaker 2',
          start: '00:09',
          end: '00:12',
          text: 'In the CLI, AuraScribe indexes hours of recordings into a local SQLite database and exposes them to coding agents over MCP.',
        },
        {
          speaker: 'Speaker 1',
          start: '00:12',
          end: '00:14',
          text: 'Switch to the Lyrics tab too to test click-to-seek synced LRC and SRT export with no API key required.',
        },
      ],
    },
  ]

  const song: Lyrics = {
    title: 'Lantern (Sample)',
    bpm: '108',
    key: 'D major',
    mood: 'Warm acoustic',
    sections: [
      {
        label: 'Verse 1',
        lines: [
          'One lantern by the window keeps the midnight clear',
          'Static fades to melody as quiet voices near',
        ],
      },
      {
        label: 'Chorus',
        lines: [
          'Every word lands right on time across the glowing line',
          'Press a lyric, hear the chord, the whole track stays aligned',
        ],
      },
    ],
    words: [],
    aligned: [
      { section: 'Verse 1', start_ms: 0, end_ms: 3500, text: 'One lantern by the window keeps the midnight clear' },
      { section: 'Verse 1', start_ms: 3500, end_ms: 7000, text: 'Static fades to melody as quiet voices near' },
      { section: 'Chorus', start_ms: 7000, end_ms: 10500, text: 'Every word lands right on time across the glowing line' },
      { section: 'Chorus', start_ms: 10500, end_ms: 14000, text: 'Press a lyric, hear the chord, the whole track stays aligned' },
    ],
  }

  return { file, chunks, candidates, song }
}
