export interface AudioChunk {
  blob: Blob
  offsetSeconds: number
  mimeType: string
}

/** A public video that Gemini reads from its address. */
export interface VideoLink {
  url: string
  offsetSeconds: 0
}

export interface TranscribeOptions {
  mode?: 'smart' | 'verbatim'
  vocabulary?: string[]
  languageCodes?: string[]
  speakers?: string[]
  title?: string
  signal?: AbortSignal
}

export interface Word {
  text: string
  start_ms: number
  end_ms: number
}

export interface Turn {
  speaker: string
  text: string
  start?: string
  end?: string
}

export interface TranscribedChunk {
  model: string
  offsetSeconds: number
  turns: Turn[]
  words: Word[]
  names: Record<string, string>
  warning?: string
}

export interface PartSection {
  part_number: number
  time_range: string
  speaker_map: [string, string][]
  turns: Turn[]
}

export interface Transcript {
  title: string
  source: string
  model: string
  candidate_speakers: string[]
  parts: PartSection[]
  high_confidence: number
  medium_confidence: number
  unconfirmed: number
  captions?: Turn[]
}

export interface Lyrics {
  title: string
  bpm: string
  key: string
  mood: string
  sections: { label: string; lines: string[] }[]
  words: Word[]
  aligned?: TimedLine[]
}

export interface TimedLine extends Word {
  section: string
}

export interface SearchOptions {
  speaker?: string
  embeddings?: number[][]
  queryEmbedding?: number[]
  limit?: number
}

export interface SearchResult extends Turn {
  index: number
  score: number
  highlights: { text: string; match: boolean }[]
}
