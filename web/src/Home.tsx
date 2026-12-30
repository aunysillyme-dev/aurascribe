import { useEffect, useRef, type ReactNode } from 'react'
import type { Mode } from './App'
import type { Pose } from './braid'

const beats: { pose: Pose; mode: Mode; title: string; text: string; action: string }[] = [
  { pose: 'who', mode: 'Speech', title: 'Every voice gets a name.', text: 'Rename a speaker once. Every line and every export follows.', action: 'Open the transcript' },
  { pose: 'search', mode: 'Search', title: 'Search the whole recording.', text: 'By word, by speaker or by meaning.', action: 'Try a search' },
  { pose: 'ask', mode: 'Ask', title: 'Ask it a question.', text: '“When did Sam know he’d be okay?” The answer points at the moment.', action: 'Ask the sample' },
  { pose: 'lyrics', mode: 'Lyrics', title: 'Songs work too.', text: 'Timed lyrics with tempo, key and mood. Export LRC or SRT.', action: 'See timed lines' },
]

export function Home({ start, setPose, open, own }: {
  start: ReactNode
  setPose: (pose: Pose) => void
  open: (mode: Mode) => void
  /** The visitor already has their own recording open. */
  own: boolean
}) {
  const root = useRef<HTMLElement>(null)
  useEffect(() => {
    const sections = [...root.current!.querySelectorAll<HTMLElement>('[data-pose]')]
    // Whichever section crosses the middle of the screen directs the camera.
    const observer = new IntersectionObserver(entries => {
      const entry = entries.find(e => e.isIntersecting)
      if (entry) setPose((entry.target as HTMLElement).dataset.pose as Pose)
    }, { rootMargin: '-50% 0px -50% 0px' })
    sections.forEach(section => observer.observe(section))
    return () => observer.disconnect()
  }, [setPose])
  return <main className="home" ref={root}>
    <section className="hero" data-pose="home">
      <h1>Know who said what.</h1>
      <p>Drop in audio or video, such as a call, podcast or recorded X Space, or paste a YouTube link. Get a named transcript you can search, question and export.</p>
      {start}
      <small>Runs in your browser with your own Gemini key. The sample needs no key.</small>
    </section>
    {beats.map(({ pose, mode, title, text, action }) => <section className="beat" data-pose={pose} key={pose}>
      <h2>{title}</h2>
      <p>{text}</p>
      <button type="button" onClick={() => open(mode)}>{own ? `Open ${mode}` : action}</button>
    </section>)}
  </main>
}
