import { useEffect, useRef, useState } from 'react'
import { Icon } from './Icon'

export function Copy({ label, text }: { label: string; text: string }) {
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
    <button type="button" onClick={copy}><Icon name="copy" />{label}</button>
    <span role="status">{message}</span>
  </span>
}

export function download(filename: string, blob: Blob) {
  const link = document.createElement('a')
  link.href = URL.createObjectURL(blob)
  link.download = filename
  document.body.append(link)
  link.click()
  link.remove()
  // Give the browser time to start reading the URL before releasing it.
  window.setTimeout(() => URL.revokeObjectURL(link.href), 30_000)
}

export function Exports({ files, mp3, busy, timed = true }: {
  files: [string, () => string][]
  mp3: () => void
  busy: boolean
  timed?: boolean
}) {
  return <div className="actions exports" role="group" aria-label="Export">
    <Copy label="Copy Markdown" text={files[0][1]()} />
    <span>Download</span>
    {files.map(([name, render]) => <button type="button" key={name} title={name}
      disabled={!timed && /\.(lrc|srt|vtt)$/i.test(name)}
      onClick={() => download(name, new Blob([render()], { type: 'text/plain;charset=utf-8' }))}>
      {name.slice(name.lastIndexOf('.'))}
    </button>)}
    <button type="button" disabled={busy} onClick={mp3}>.mp3</button>
  </div>
}
