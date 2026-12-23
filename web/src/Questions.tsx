import { useState } from 'react'
import { Copy } from './Actions'
import { analyzeAudio } from './lib/gemini'
import type { ProcessAudio } from './workspace'

const prompts = {
  Summary: 'What are the main points of this recording?',
  Tone: 'How does the tone change, and what can you hear that suggests this?',
  'Action items': 'What actions were agreed on, by whom and by when?',
}

export function Questions({ processAudio, busy }: { processAudio: ProcessAudio; busy: boolean }) {
  const [question, setQuestion] = useState('')
  const [answer, setAnswer] = useState<{ question: string; text: string }>()
  return <>
    <form aria-labelledby="ask-title" onSubmit={event => {
      event.preventDefault()
      const prompt = question.trim()
      if (!prompt) return
      processAudio('Audio analysis', (key, chunk, signal) => analyzeAudio(key, chunk, prompt, signal), parts => {
        const text = parts.length === 1 ? parts[0] : parts.map((part, i) => `Part ${i + 1}\n${part}`).join('\n\n')
        setAnswer({ question: prompt, text })
      })
    }}>
      <label htmlFor="question">Ask about the recording</label>
      <textarea id="question" rows={3} value={question} required disabled={busy}
        onChange={event => setQuestion(event.target.value)} />
      <div className="actions">
        {Object.entries(prompts).map(([name, prompt]) => <button key={name} type="button"
          disabled={busy} onClick={() => setQuestion(prompt)}>{name}</button>)}
      </div>
      <p>Each question sends the audio to Gemini. Longer recordings get one answer per part.</p>
      <button className="primary" type="submit" disabled={!question.trim() || busy}>Ask Gemini</button>
    </form>
    {answer && <section className="results">
      <h3>{answer.question}</h3>
      <p className="answer">{answer.text}</p>
      <Copy label="Copy answer" text={answer.text} />
    </section>}
  </>
}
