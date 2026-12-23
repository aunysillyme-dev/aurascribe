import { useMemo, useState } from 'react'
import type { Run } from './jobs'
import { readKey, useKeyLabel } from './KeySettings'
import { embedTexts } from './lib/gemini'
import { searchPassages, searchTranscript } from './lib/search'
import type { Transcript, Turn } from './lib/types'

export function passagesWithOrigins(transcript: Transcript) {
  let index = 0
  return transcript.parts.flatMap(part => part.turns.flatMap(turn => {
    const origin = index++
    const passages = searchPassages({ ...transcript, parts: [{ ...part, turns: [turn] }] })
    return passages.map(passage => ({ ...passage, origin }))
  }))
}

export function canSearchHybrid(embeddings?: number[][]) {
  return !!embeddings && !!readKey()
}

export function Search({ transcript, turns, busy, run, jump }: {
  transcript: Transcript
  turns: Turn[]
  busy: boolean
  run: Run
  jump: (index: number) => void
}) {
  const passages = useMemo(() => passagesWithOrigins(transcript), [transcript])
  const [embeddings, setEmbeddings] = useState<number[][]>()
  const hybrid = !!useKeyLabel() && !!embeddings
  const [query, setQuery] = useState('')
  const [speaker, setSpeaker] = useState('')
  const [submitted, setSubmitted] = useState<{ query: string; vector?: number[] }>()
  const results = useMemo(() => submitted && searchTranscript(passages, submitted.query, {
    speaker: speaker || undefined, embeddings, queryEmbedding: hybrid ? submitted.vector : undefined,
  }), [submitted, passages, embeddings, speaker, hybrid])

  function build() {
    run('Search index', async (key, signal) => {
      const vectors = await embedTexts(key, passages.map(p => `${p.speaker}: ${p.text}`), signal)
      signal.throwIfAborted()
      setEmbeddings(vectors)
      setSubmitted(undefined)
    })
  }

  function search() {
    const term = query.trim()
    if (!term) return
    if (!canSearchHybrid(embeddings)) {
      setSubmitted({ query: term })
      return
    }
    run('Hybrid search', async (key, signal) => {
      const [vector] = await embedTexts(key, [term], signal)
      signal.throwIfAborted()
      setSubmitted({ query: term, vector })
    })
  }

  return <>
    {hybrid
      ? <p>Hybrid search is ready. Each query goes to Gemini. Renaming a speaker clears the index.</p>
      : <>
        <p>Search keywords locally, or build a hybrid index to match meaning too. Gemini receives transcript passages and creates 768-dimensional embeddings that stay in this tab.</p>
        <button type="button" disabled={busy} onClick={build}>Build hybrid index</button>
      </>}
    <form aria-labelledby="search-title" onSubmit={e => { e.preventDefault(); search() }}>
      <label htmlFor="query">Phrase or topic</label>
      <input type="search" id="query" required value={query} disabled={busy}
        onChange={e => { setQuery(e.target.value); setSubmitted(undefined) }} />
      <label htmlFor="filter">Speaker</label>
      <select id="filter" value={speaker} disabled={busy} onChange={e => setSpeaker(e.target.value)}>
        <option value="">All speakers</option>
        {[...new Set(turns.map(turn => turn.speaker))].map(name => <option key={name}>{name}</option>)}
      </select>
      <button className="primary" type="submit" disabled={busy || !query.trim()}>
        {hybrid ? 'Search by keyword and meaning' : 'Search keywords'}
      </button>
    </form>
    <p role="status">{results && (results.length ? `Top matches: ${results.length}. Choose a result to jump to the turn.` : 'No matches. Try another phrase or speaker.')}</p>
    {results && <ol className="matches">
      {results.map(result => <li key={result.index}>
        <button type="button" disabled={busy} onClick={() => jump(passages[result.index].origin)}>
          <strong>{result.speaker}</strong> {result.start}
          <span>{result.highlights.map(({ text, match }, i) => match ? <mark key={i}>{text}</mark> : text)}</span>
        </button>
      </li>)}
    </ol>}
  </>
}
