import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Icon } from './Icon'

export function Copy({ label, text, spoken }: { label: string; text: string; spoken?: string }) {
  const [message, setMessage] = useState('')
  const timer = useRef<number>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  async function copy() {
    try {
      await navigator.clipboard.writeText(text)
      setMessage('Copied')
    } catch {
      setMessage('Copy failed. Check clipboard permissions.')
    }
    clearTimeout(timer.current)
    timer.current = window.setTimeout(() => setMessage(''), 3500)
  }
  return <span className="copy">
    <button type="button" className="plain" aria-label={spoken} onClick={copy}><Icon name="copy" />{label}</button>
    <span role="status">{message}</span>
  </span>
}

export function download(filename: string, blob: Blob) {
  const link = document.createElement('a')
  // Encoding leaves a blob address unchanged and keeps it plain text.
  link.href = encodeURI(URL.createObjectURL(blob))
  link.download = filename
  document.body.append(link)
  link.click()
  link.remove()
  // Give the browser time to start reading the URL before releasing it.
  window.setTimeout(() => URL.revokeObjectURL(link.href), 30_000)
}

const isCaption = (name: string) => /\.(lrc|srt|vtt)$/i.test(name)

export function Exports({ files, mp3, busy, timed = true, children }: {
  files: [string, () => string][]
  /** Absent when there is no audio file to convert. */
  mp3?: () => void
  busy: boolean
  timed?: boolean
  children?: ReactNode
}) {
  const buttons = (group: typeof files) => group.map(([name, render]) => <button type="button" className="plain"
    key={name} title={name} disabled={!timed && isCaption(name)}
    onClick={() => download(name, new Blob([render()], { type: 'text/plain;charset=utf-8' }))}>
    {name.slice(name.lastIndexOf('.'))}
  </button>)
  return <>
    <Copy label="Copy Markdown" text={files[0][1]()} />
    <details className="exports">
      <summary><Icon name="download" />Export</summary>
      <div role="group" aria-label="Export">
        <div><span>Document</span>{buttons(files.filter(([name]) => !isCaption(name)))}</div>
        <div><span>Captions</span>{buttons(files.filter(([name]) => isCaption(name)))}</div>
        {mp3 && <div><span>Audio</span><button type="button" className="plain" disabled={busy} onClick={mp3}>.mp3</button></div>}
        {children}
      </div>
    </details>
  </>
}
