import { useEffect, useMemo, useState } from 'react'
import type { Run } from './jobs'
import { readKey, useKeyLabel } from './KeySettings'
import { embedTexts } from './lib/gemini'
import { searchPassages, searchTranscript } from './lib/search'
import type { Transcript, Turn } from './lib/types'
import { speakerColor, speakerNames } from './voice'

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

export function Search({ transcript, turns, busy, run, jump, onMatches }: {
  transcript: Transcript
  turns: Turn[]
  busy: boolean
  run: Run
  jump: (index: number) => void
  onMatches: (turns: number[]) => void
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

  const names = useMemo(() => speakerNames(turns), [turns])
  useEffect(() => {
    onMatches(results?.map(result => passages[result.index].origin) ?? [])
  }, [results, passages, onMatches])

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
    <form aria-labelledby="search-title" onSubmit={e => { e.preventDefault(); search() }}>
      <label className="sr-only" htmlFor="query">Phrase or topic</label>
      <input type="search" id="query" className="big" required value={query} disabled={busy} placeholder="Phrase or topic"
        onChange={e => { setQuery(e.target.value); setSubmitted(undefined) }} />
      <div className="tools">
        <button className="primary" type="submit" disabled={busy || !query.trim()}>Search</button>
        <label className="sr-only" htmlFor="filter">Speaker</label>
        <select id="filter" value={speaker} disabled={busy} onChange={e => setSpeaker(e.target.value)}>
          <option value="">All speakers</option>
          {names.map(name => <option key={name}>{name}</option>)}
        </select>
        {!hybrid && <button type="button" className="plain" disabled={busy} onClick={build}>Search by meaning too</button>}
      </div>
    </form>
    <p role="status">{results && (results.length ? `${results.length} ${results.length === 1 ? 'match' : 'matches'}` : 'No matches. Try another phrase or speaker.')}</p>
    {results && <ol className="matches">
      {results.map(result => <li key={result.index}>
        <button type="button" disabled={busy} onClick={() => jump(passages[result.index].origin)}>
          <strong style={{ color: speakerColor(names.indexOf(result.speaker)) }}>{result.speaker}</strong>
          <small>{result.start?.replace(/[.,]\d+$/, '')}</small>
          <span>{result.highlights.map(({ text, match }, i) => match ? <mark key={i}>{text}</mark> : text)}</span>
        </button>
      </li>)}
    </ol>}
    <p className="note">{hybrid
      ? 'Matching words and meaning. Each search goes to Gemini. Renaming a speaker clears the index.'
      : 'Word search stays in your browser. Search by meaning sends the transcript to Gemini once and keeps the index in this tab.'}</p>
  </>
}
