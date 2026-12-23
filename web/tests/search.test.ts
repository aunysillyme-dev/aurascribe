import { expect, it } from 'vitest'
import { buildTranscript } from '../src/lib/format'
import { searchPassages, searchTranscript } from '../src/lib/search'

const turns = [
  { speaker: 'A', text: 'The new light shines.' },
  { speaker: 'B', text: 'Light, light! <tag>' },
  { speaker: 'A', text: 'A lamp glows.' },
]

it('ranks keywords, filters speakers and returns highlight data without inserting HTML', () => {
  const hits = searchTranscript(turns, 'LIGHT.*')
  expect(hits.map(hit => hit.index)).toEqual([1, 0])
  expect(hits[0].highlights.filter(part => part.match).map(part => part.text)).toEqual(['Light', 'light'])
  expect(hits[0].highlights.map(part => part.text).join('')).toBe(turns[1].text)
  expect(searchTranscript(turns, 'light', { speaker: 'A' }).map(hit => hit.index)).toEqual([0])
  expect(searchTranscript(turns, '  ')).toEqual([])
  expect(searchTranscript(turns, 'missing')).toEqual([])
})

it('uses cosine plus lexical evidence, with stable indices under speaker filtering', () => {
  const options = { embeddings: [[0, 1], [0, 0], [20, 0]], queryEmbedding: [1, 0] }
  const hits = searchTranscript(turns, 'light', { ...options, speaker: 'A' })
  expect(hits.map(hit => hit.index)).toEqual([2, 0])
  expect(hits[0].score).toBeCloseTo(0.7)
  expect(hits[1].score).toBeGreaterThan(0)
  expect(searchTranscript(turns, 'light', { ...options, limit: 1 })).toHaveLength(1)
  expect(() => searchTranscript(turns, 'light', { ...options, embeddings: [] })).toThrow('index')
})

it('bounds passages for both spaced and unspaced text and centers snippets on late hits', () => {
  const text = 'a '.repeat(199) + 'Éclat marker ' + '語'.repeat(901)
  const transcript = buildTranscript('Title', 'source', [{
    model: 'model', offsetSeconds: 0, turns: [{ speaker: 'A', text, start: '00:01.100' }], names: {}, words: [],
  }])
  const passages = searchPassages(transcript)
  expect(passages.map(p => p.text.split(' ').length)).toEqual([200, 1, 1, 1])
  expect(passages.every(p => [...p.text].length <= 900 && p.start === '00:01.100')).toBe(true)
  const [hit] = searchTranscript(passages, 'éclat')
  expect(hit.highlights[0].text).toContain('…')
  expect(hit.highlights.some(part => part.match && part.text === 'Éclat')).toBe(true)
})
