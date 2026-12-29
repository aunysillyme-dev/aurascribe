import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode, type RefObject } from 'react'
import { Icon } from './Icon'

export type KeyName = 'gemini' | 'getxapi'
const slot = (name: KeyName) => `aurascribe.${name}`

export function readKey(name: KeyName = 'gemini') {
  try {
    return sessionStorage.getItem(slot(name)) || localStorage.getItem(slot(name)) || ''
  } catch {
    return ''
  }
}

export function saveKey(value: string, remember = false, name: KeyName = 'gemini') {
  try {
    sessionStorage.removeItem(slot(name))
    localStorage.removeItem(slot(name))
    if (value.trim()) (remember ? localStorage : sessionStorage).setItem(slot(name), value.trim())
  } finally {
    // Storage events only notify other tabs.
    window.dispatchEvent(new Event('keychange'))
  }
}

function storageLabel(name: KeyName) {
  if (!readKey(name)) return ''
  return sessionStorage.getItem(slot(name)) ? 'This tab' : 'This browser'
}

function subscribe(callback: () => void) {
  window.addEventListener('storage', callback)
  window.addEventListener('keychange', callback)
  return () => {
    window.removeEventListener('storage', callback)
    window.removeEventListener('keychange', callback)
  }
}

export function useKeyLabel(name: KeyName = 'gemini') {
  const label = () => storageLabel(name)
  return useSyncExternalStore(subscribe, label, () => '')
}

function KeyForm({ name, id, title, service, first, done, children }: {
  name: KeyName
  id: string
  title: string
  service: string
  first?: boolean
  done: () => void
  children: ReactNode
}) {
  const input = useRef<HTMLInputElement>(null)
  const label = useKeyLabel(name)
  const [error, setError] = useState('')

  useEffect(() => {
    // React's autoFocus runs at mount, when a closed dialog cannot receive focus.
    if (first) input.current!.autofocus = true
  }, [first])

  function update(value: string, remember = false) {
    try {
      saveKey(value, remember, name)
      done()
    } catch {
      setError('Storage is blocked. Check this site’s browser storage settings and try again.')
    }
  }

  return <section aria-labelledby={`${id}-title`}>
    <h3 id={`${id}-title`}>{title}{label && <small>Saved: {label.toLowerCase()}</small>}</h3>
    {children}
    <form aria-labelledby={`${id}-title`} method="dialog" onReset={() => setError('')} onSubmit={event => {
      event.preventDefault()
      const field = input.current!
      const value = field.value.trim() || readKey(name)
      if (!value) {
        setError(`Enter a ${service} key.`)
        field.focus()
        return
      }
      update(value, event.currentTarget.remember.checked)
    }}>
      <label htmlFor={id}>{label ? `Replacement ${service} key` : `${service} key`}</label>
      <input type="password" autoComplete="off" spellCheck={false}
        ref={input} id={id} aria-describedby={`${id}-error`} onChange={() => setError('')} />
      <div className="check">
        <input type="checkbox" id={`${id}-remember`} name="remember" key={label} defaultChecked={label === 'This browser'} />
        <label htmlFor={`${id}-remember`}>Remember on this browser</label>
      </div>
      <p role="alert" id={`${id}-error`}>{error}</p>
      <div className="actions">
        <button type="submit" className="primary">Save key</button>
        {label && <button type="button" className="plain" onClick={() => update('')}>Clear key</button>}
      </div>
    </form>
  </section>
}

function Costs({ rows, children }: { rows: [string, string][]; children: ReactNode }) {
  return <details className="costs">
    <summary>What it may cost</summary>
    <dl>{rows.map(([task, price]) => <div key={task}><dt>{task}</dt><dd>{price}</dd></div>)}</dl>
    {children}
  </details>
}

const outside = { target: '_blank', rel: 'noopener noreferrer' }

export function KeySettings({ dialog, cancel }: {
  dialog: RefObject<HTMLDialogElement | null>
  cancel: () => void
}) {
  const saved = [useKeyLabel('gemini') && 'Gemini', useKeyLabel('getxapi') && 'X Spaces'].filter(Boolean).join(' and ')

  function clearFields() {
    // A background tab can defer the native close event until the next frame.
    dialog.current?.querySelectorAll('form').forEach(form => form.reset())
  }

  function close() {
    clearFields()
    dialog.current?.close()
  }

  function done() {
    cancel()
    close()
  }

  return <>
    <button type="button" className="plain" aria-label={saved ? `API key, saved: ${saved}` : 'API key'}
      title={saved ? `Saved: ${saved}` : 'Add an API key'} data-saved={!!saved} onClick={() => dialog.current?.showModal()}>
      <Icon name="key" />
      <span>API key</span>
    </button>
    <dialog ref={dialog} aria-labelledby="key-title" className="keys" onCancel={clearFields}
      onClose={event => { if (!event.currentTarget.open) clearFields() }}>
      <div className="dialog-head">
        <h2 id="key-title">Your API keys</h2>
        <button type="button" className="plain" onClick={close}><Icon name="close" />Close</button>
      </div>
      <KeyForm name="gemini" id="api-key" title="Gemini" service="Gemini" first done={done}>
        <p>Transcripts, lyrics and answers. Get a key from <a href="https://aistudio.google.com/apikey" {...outside}>Google AI Studio</a>.
          Your browser sends it straight to Google.</p>
        <Costs rows={[
          ['Free tier, with daily limits', '$0'],
          ['1 hour of audio, transcribed', 'about $0.20'],
          ['1 hour of YouTube, transcribed', 'up to $0.85'],
          ['A question about 1 hour of audio', 'about $0.20'],
          ['A question about 1 hour of YouTube', 'up to $0.60'],
          ['Lyrics for one song', 'about $0.05'],
        ]}>
          <p>Paid prices are estimates, checked in December 2026. See <a href="https://ai.google.dev/gemini-api/docs/pricing" {...outside}>Google’s prices</a>.
            On the free tier, Google may use what you send to improve its products.</p>
        </Costs>
      </KeyForm>
      <KeyForm name="getxapi" id="spaces-key" title="X Spaces (optional)" service="GetXAPI" done={done}>
        <p>Downloads recorded Spaces. Get a key from <a href="https://www.getxapi.com" {...outside}>GetXAPI</a>, an independent service
          that is not part of X. The key and audio pass through this site’s server, which does not store them.</p>
        <Costs rows={[
          ['Download one Space, any length', '$0.05'],
          ['Then transcribe it, per hour, with your Gemini key', 'about $0.20'],
        ]}>
          <p>Checked in December 2026. GetXAPI gives new accounts $0.10 in free credits. See <a href="https://www.getxapi.com/pricing" {...outside}>GetXAPI’s prices</a>.</p>
        </Costs>
      </KeyForm>
      <p>Keys stay in this tab unless you choose to remember them on this browser. Scripts on this site can read them.</p>
    </dialog>
  </>
}
