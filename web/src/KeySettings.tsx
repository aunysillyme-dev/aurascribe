import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode, type RefObject } from 'react'
import { Icon } from './Icon'

const slot = 'aurascribe.gemini'

export function readKey() {
  try {
    return sessionStorage.getItem(slot) || localStorage.getItem(slot) || ''
  } catch {
    return ''
  }
}

export function saveKey(value: string, remember = false) {
  try {
    sessionStorage.removeItem(slot)
    localStorage.removeItem(slot)
    if (value.trim()) (remember ? localStorage : sessionStorage).setItem(slot, value.trim())
  } finally {
    // Storage events only notify other tabs.
    window.dispatchEvent(new Event('keychange'))
  }
}

function storageLabel() {
  if (!readKey()) return ''
  return sessionStorage.getItem(slot) ? 'This tab' : 'This browser'
}

function subscribe(callback: () => void) {
  window.addEventListener('storage', callback)
  window.addEventListener('keychange', callback)
  return () => {
    window.removeEventListener('storage', callback)
    window.removeEventListener('keychange', callback)
  }
}

export function useKeyLabel() {
  return useSyncExternalStore(subscribe, storageLabel, () => '')
}

function KeyForm({ done, children }: { done: () => void; children: ReactNode }) {
  const input = useRef<HTMLInputElement>(null)
  const label = useKeyLabel()
  const [error, setError] = useState('')

  useEffect(() => {
    // React's autoFocus runs at mount, when a closed dialog cannot receive focus.
    input.current!.autofocus = true
  }, [])

  function update(value: string, remember = false) {
    try {
      saveKey(value, remember)
      done()
    } catch {
      setError('Storage is blocked. Check this site’s browser storage settings and try again.')
    }
  }

  return <section aria-labelledby="api-key-title">
    <h3 id="api-key-title">Gemini{label && <small>Saved: {label.toLowerCase()}</small>}</h3>
    {children}
    <form aria-labelledby="api-key-title" method="dialog" onReset={() => setError('')} onSubmit={event => {
      event.preventDefault()
      const field = input.current!
      const value = field.value.trim() || readKey()
      if (!value) {
        setError('Enter a Gemini key.')
        field.focus()
        return
      }
      update(value, event.currentTarget.remember.checked)
    }}>
      <label htmlFor="api-key">{label ? 'Replacement Gemini key' : 'Gemini key'}</label>
      <input type="password" autoComplete="off" spellCheck={false}
        ref={input} id="api-key" aria-describedby="api-key-error" onChange={() => setError('')} />
      <div className="check">
        <input type="checkbox" id="api-key-remember" name="remember" key={label} defaultChecked={label === 'This browser'} />
        <label htmlFor="api-key-remember">Remember on this browser</label>
      </div>
      <p role="alert" id="api-key-error">{error}</p>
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
  const saved = !!useKeyLabel()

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
    <button type="button" className="plain" aria-label={saved ? 'API key, saved' : 'API key'}
      title={saved ? 'Gemini key saved' : 'Add an API key'} data-saved={saved} onClick={() => dialog.current?.showModal()}>
      <Icon name="key" />
      <span>API key</span>
    </button>
    <dialog ref={dialog} aria-labelledby="key-title" className="keys" onCancel={clearFields}
      onClose={event => { if (!event.currentTarget.open) clearFields() }}>
      <div className="dialog-head">
        <h2 id="key-title">Your API key</h2>
        <button type="button" className="plain" onClick={close}><Icon name="close" />Close</button>
      </div>
      <KeyForm done={done}>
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
      <p>Your key stays in this tab unless you choose to remember it on this browser. Scripts on this site can read it.</p>
    </dialog>
  </>
}
