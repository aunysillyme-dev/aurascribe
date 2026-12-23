import type { SearchOptions, SearchResult, Transcript, Turn } from './types'

export function searchPassages(transcript: Transcript) {
  const passages: Turn[] = []
  for (const part of transcript.parts) {
    for (const turn of part.turns) {
      let passage = '', length = 0, count = 0
      function flush() {
        if (passage) passages.push({ ...turn, text: passage })
        passage = ''
        length = count = 0
      }
      for (const word of turn.text.match(/\S+/gu) ?? []) {
        const chars = Array.from(word)
        if (count === 200 || length + 1 + chars.length > 900) flush()
        let i = 0
        for (; i + 900 < chars.length; i += 900) {
          passages.push({ ...turn, text: chars.slice(i, i + 900).join('') })
        }
        length += (passage ? 1 : 0) + chars.length - i
        passage += (passage ? ' ' : '') + chars.slice(i).join('')
        count++
      }
      flush()
    }
  }
  return passages
}

function cosine(a: number[], b: number[]) {
  if (a.length !== b.length) throw new Error('Embedding dimensions differ.')
  let dot = 0, na = 0, nb = 0
  for (let i = 0; i < a.length; i++) {
    dot += a[i] * b[i]
    na += a[i] ** 2
    nb += b[i] ** 2
  }
  return na && nb ? dot / Math.sqrt(na * nb) : 0
}

function highlights(text: string, terms: Set<string>): SearchResult['highlights'] {
  const parts = text.split(/([\p{L}\p{M}\p{N}]+)/gu)
  const hit = parts.findIndex(part => terms.has(part.toLowerCase()))
  const from = Math.max(0, hit - 18)
  const until = Math.min(parts.length, from + 56)
  const snippet = parts.slice(from, until).filter(Boolean).map(part => ({
    text: part, match: terms.has(part.toLowerCase()),
  }))
  if (from) snippet.unshift({ text: '… ', match: false })
  if (until < parts.length) snippet.push({ text: ' …', match: false })
  return snippet
}

export function searchTranscript(turns: Turn[], query: string, options: SearchOptions = {}): SearchResult[] {
  const { speaker, embeddings, queryEmbedding, limit = 10 } = options
  const terms = new Set(query.toLowerCase().match(/[\p{L}\p{M}\p{N}]+/gu))
  if (!query.trim() || limit <= 0) return []
  const hybrid = embeddings && queryEmbedding
  if (hybrid && embeddings.length !== turns.length) throw new Error('Rebuild the search index for this transcript.')
  const ranked = []
  for (const [index, turn] of turns.entries()) {
    if (speaker && speaker !== turn.speaker) continue
    const words = turn.text.toLowerCase().match(/[\p{L}\p{M}\p{N}]+/gu) ?? []
    const found = words.filter(word => terms.has(word))
    const lexical = (found.length + new Set(found).size) / Math.sqrt(words.length || 1)
    const similarity = hybrid ? cosine(embeddings[index], queryEmbedding) : 0
    if (!found.length && similarity <= 0) continue
    const score = hybrid ? 0.7 * similarity + 0.3 * lexical / (1 + lexical) : lexical
    ranked.push({ ...turn, index, score })
  }
  return ranked.sort((a, b) => b.score - a.score).slice(0, limit)
    .map(hit => ({ ...hit, highlights: highlights(hit.text, terms) }))
}
