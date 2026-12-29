import { useId, useState } from 'react'
import { Copy } from './Actions'
import { useKeyLabel } from './KeySettings'
import { readLink, type Link } from './links'

/** Takes a pasted link. YouTube and X Spaces run here; other sites get the command that does. */
export function LinkBox({ open, openSpace, addKey, busy }: {
  open: (video: Extract<Link, { kind: 'video' }>) => void
  openSpace: (id: string) => void
  addKey: () => void
  busy: boolean
}) {
  const id = useId()
  const hasKey = !!useKeyLabel('getxapi')
  const [text, setText] = useState('')
  const [link, setLink] = useState<Link>()
  function read(value: string) {
    const next = readLink(value)
    if (next.kind === 'video') open(next)
    else setLink(next)
  }
  return <form className="link-box" aria-label="Transcribe from a link" noValidate onSubmit={event => {
    event.preventDefault()
    read(text)
  }}>
    <label className="sr-only" htmlFor={id}>YouTube or X Space link</label>
    <div className="inline-field">
      <input id={id} type="url" inputMode="url" autoComplete="off" spellCheck={false} value={text} disabled={busy}
        placeholder="Or paste a YouTube or X Space link" aria-describedby={`${id}-result`}
        aria-invalid={link?.kind === 'problem'} onChange={event => { setText(event.target.value); setLink(undefined) }} />
      <button type="submit" className="plain" disabled={busy || !text.trim()}>Go</button>
    </div>
    <div id={`${id}-result`} role="status">
      {link?.kind === 'problem' && <p className="error">{link.message}</p>}
      {link?.kind === 'space' && <>
        <p>{hasKey ? 'GetXAPI will charge your account $0.05 for this download.'
          : 'Spaces need your own GetXAPI key. A download costs $0.05 on your account.'}</p>
        <div className="tools">{hasKey
          ? <button type="button" className="primary" disabled={busy} onClick={() => openSpace(link.id)}>Get this Space</button>
          : <button type="button" className="primary" onClick={addKey}>Add a key</button>}</div>
        <details><summary>Or use the free command line tool</summary>
          <p>Run this in your terminal, or PowerShell on Windows:</p>
          <code>{link.command}</code>
          <div className="tools"><Copy label="Copy command" text={link.command} /><a href="#cli">Install the tool</a></div>
        </details>
      </>}
      {link?.kind === 'command' && <>
        <p>{link.site === 'This site' ? 'Links from this site need' : `${link.site} links need`} the command line tool, which downloads the recording first. Run this in your terminal, or PowerShell on Windows:</p>
        <code>{link.command}</code>
        <div className="tools"><Copy label="Copy command" text={link.command} /><a href="#cli">Install the tool</a></div>
      </>}
    </div>
  </form>
}
