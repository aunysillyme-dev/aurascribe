import { useEffect, useState } from 'react'
import { Copy } from './Actions'
import { timestampSeconds } from './lib/format'
import { analyzeAudio } from './lib/gemini'
import type { ProcessAudio } from './workspace'

const prompts = {
  Summary: 'What are the main points of this recording?',
  Tone: 'How does the tone change, and what can you hear that suggests this?',
  'Action items': 'What actions were agreed on, by whom and by when?',
}
const stamp = /\b((?:\d{1,2}:)?\d{1,2}:\d{2})\b/

export interface Answer { question: string; text: string; sample?: boolean; parts?: number }

/** Gemini answers in Markdown. Shows its bold text, headings and bullets, and leaves the rest as written. */
export function formatted(text: string) {
  return text.replace(/^[ \t]*#{1,6}[ \t]+(.+)$/gm, (_, title: string) => `**${title.replaceAll('**', '')}**`)
    .replace(/^([ \t]*)[*-][ \t]+/gm, '$1\u2022 ')
    .split(/\*\*(\S(?:.*?\S)?)\*\*/).map((piece, i) => ({ text: piece, bold: i % 2 === 1 })).filter(piece => piece.text)
}

export function answerTimes({ text, parts = 1 }: Answer) {
  // Gemini counts from the start of each part, so times in a split recording would point to the wrong place.
  return parts > 1 ? [] : text.split(stamp).filter((_, i) => i % 2).map(timestampSeconds)
}

export function Questions({ processAudio, busy, sample, seek, onTimes }: {
  processAudio: ProcessAudio
  busy: boolean
  sample?: Answer
  seek: (seconds: number) => void
  onTimes: (seconds: number[]) => void
}) {
  const [question, setQuestion] = useState(sample?.question ?? '')
  const [answer, setAnswer] = useState(sample)
  useEffect(() => { onTimes(answer ? answerTimes(answer) : []) }, [answer, onTimes])
  const linked = !!answer && answerTimes(answer).length > 0
  return <>
    <form aria-labelledby="ask-title" onSubmit={event => {
      event.preventDefault()
      const prompt = question.trim()
      if (!prompt) return
      processAudio('Audio analysis', (key, chunk, signal) => analyzeAudio(key, chunk, prompt, signal), parts => {
        const text = parts.length === 1 ? parts[0] : parts.map((part, i) => `Part ${i + 1}\n${part}`).join('\n\n')
        setAnswer({ question: prompt, text, parts: parts.length })
      })
    }}>
      <label className="sr-only" htmlFor="question">Ask about the recording</label>
      <textarea id="question" className="big" rows={2} value={question} required disabled={busy}
        placeholder="What do you want to know?" onChange={event => setQuestion(event.target.value)} />
      <div className="tools">
        <button className="primary" type="submit" disabled={!question.trim() || busy}>Ask Gemini</button>
        {Object.entries(prompts).map(([name, prompt]) => <button key={name} type="button" className="plain"
          disabled={busy} onClick={() => setQuestion(prompt)}>{name}</button>)}
      </div>
    </form>
    {answer && <section className="results" aria-label="Answer">
      <h3>{answer.question}</h3>
      <p className="answer">{formatted(answer.text).map(({ text, bold }, i) => {
        const pieces = text.split(stamp).map((piece, j) => j % 2 && linked
          ? <button type="button" className="stamp" key={j} aria-label={`Jump to ${piece}`}
            onClick={() => seek(timestampSeconds(piece))}>{piece}</button> : piece)
        return bold ? <strong key={i}>{pieces}</strong> : <span key={i}>{pieces}</span>
      })}</p>
      {answer.sample ? <p className="note">This answer was written for the sample. Yours come from Gemini.</p>
        : <Copy label="Copy answer" text={answer.text} />}
    </section>}
    <p className="note">Each question sends the recording to Gemini. Longer recordings get one answer per part.</p>
  </>
}
