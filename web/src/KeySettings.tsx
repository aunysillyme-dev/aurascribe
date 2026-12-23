import { useEffect, useRef, useState, useSyncExternalStore, type RefObject } from 'react'
import { Icon } from './Icon'

const slot = 'aurascribe.gemini'

export function readKey() {
  try {
    const session = sessionStorage.getItem(slot)
    return session || localStorage.getItem(slot) || ''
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
  return useSyncExternalStore(subscribe, storageLabel, storageLabel)
}

export function KeySettings({ dialog, cancel }: {
  dialog: RefObject<HTMLDialogElement | null>
  cancel: () => void
}) {
  const input = useRef<HTMLInputElement>(null)
  const label = useKeyLabel()
  const [error, setError] = useState('')

  useEffect(() => {
    // React's autoFocus runs at mount, when a closed dialog cannot receive focus.
    input.current!.autofocus = true
  }, [])

  function resetForm() {
    // A background tab can defer the native close event until the next frame.
    input.current!.value = ''
    input.current!.form!.remember.checked = storageLabel() === 'This browser'
    setError('')
  }

  function close() {
    resetForm()
    dialog.current?.close()
  }

  function update(value: string, remember = false) {
    try {
      saveKey(value, remember)
      cancel()
      close()
    } catch {
      setError('Storage is blocked. Check this site’s browser storage settings and try again.')
    }
  }

  return <>
    <button type="button" aria-label={label ? `Gemini key: ${label}` : undefined}
      onClick={() => dialog.current?.showModal()}>
      <Icon name="key" />
      {label ? <>
        <span className="key-full">Gemini key: {label}</span>
        <span className="key-short">Key: {label}</span>
      </> : 'Add Gemini key'}
    </button>
    <dialog ref={dialog} aria-labelledby="key-title" onCancel={resetForm}
      onClose={event => { if (!event.currentTarget.open) resetForm() }}>
      <h2 id="key-title">Your Gemini API key</h2>
      <p>Get a key from <a href="https://aistudio.google.com/apikey" target="_blank" rel="noreferrer">Google AI Studio</a>.
        Your browser sends it directly to Google Gemini with your requests. Google’s usage limits and charges apply.</p>
      <form aria-labelledby="key-title" method="dialog" onSubmit={event => {
        event.preventDefault()
        const field = input.current!
        const value = field.value.trim() || readKey()
        if (!value) {
          setError('Enter a Gemini API key.')
          field.focus()
          return
        }
        update(value, event.currentTarget.remember.checked)
      }}>
        <label htmlFor="api-key">{label ? 'Replacement key (optional)' : 'API key (required)'}</label>
        <input type="password" required={!label} autoComplete="off" spellCheck={false}
          ref={input} id="api-key" aria-describedby="key-error" onChange={() => setError('')} />
        <div className="check">
          <input type="checkbox" id="remember" name="remember" defaultChecked={label === 'This browser'} />
          <label htmlFor="remember">Remember on this browser</label>
        </div>
        <p>By default the key stays in this tab’s session storage. Remembering it saves it in local storage until you clear it. Both are readable by scripts on this site.</p>
        <p role="alert" id="key-error">{error}</p>
        <div className="actions">
          <button type="submit" className="primary">Save key</button>
          {label && <button type="button" onClick={() => update('')}>Clear key</button>}
          <button type="button" onClick={close}>Cancel</button>
        </div>
      </form>
    </dialog>
  </>
}
