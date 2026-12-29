import type { Progress } from './jobs'

interface Status { status?: string; progress?: string; title?: string; error?: string }

// GetXAPI charges when a download starts, so a retry continues the one already paid for.
const started = new Map<string, string>()

function pause(ms: number, signal: AbortSignal) {
  return new Promise<void>((resolve, reject) => {
    const stop = () => { clearTimeout(timer); reject(signal.reason) }
    const timer = setTimeout(() => { signal.removeEventListener('abort', stop); resolve() }, ms)
    signal.addEventListener('abort', stop, { once: true })
  })
}

async function call(path: string, key: string, signal: AbortSignal, method = 'GET') {
  const response = await fetch(`/api/space/${path}`, {
    method, signal, cache: 'no-store', headers: { authorization: `Bearer ${key}` },
  })
  if (response.ok) return response
  const { error } = await response.json().catch(() => ({})) as Status
  throw Object.assign(new Error(error || 'Could not reach the Spaces download. Try again later.'), { status: response.status })
}

/** Downloads a recorded Space with the visitor's own GetXAPI key. */
export async function fetchSpace(
  key: string, id: string, signal: AbortSignal, report: (progress: Progress) => void, wait = 4000,
) {
  let job = started.get(id)
  if (!job) {
    const answer = await (await call(id, key, signal, 'POST')).json() as { job?: string }
    if (!answer.job) throw new Error('GetXAPI did not start the download. Try again later.')
    started.set(id, job = answer.job)
  }
  let title = '', misses = 0
  const deadline = Date.now() + 20 * 60_000
  for (;;) {
    let state: Status = {}
    try {
      state = await (await call(job, key, signal)).json() as Status
      misses = 0
    } catch (error) {
      const { status = 0 } = error as { status?: number }
      signal.throwIfAborted()
      if (status === 404) started.delete(id)
      if ((status && status !== 429 && status < 500) || ++misses > 4) throw error
    }
    title = state.title || title
    if (state.status === 'done') break
    if (state.status === 'failed' || state.status === 'expired') {
      started.delete(id)
      throw new Error(state.error || 'GetXAPI could not download this Space.')
    }
    if (Date.now() > deadline) throw new Error('This Space is taking too long. Try again in a few minutes at no extra charge.')
    report({ message: `Getting the Space${state.progress ? `, ${state.progress}` : ''}…` })
    await pause(wait, signal)
  }
  report({ message: 'Loading the audio…' })
  const blob = await (await call(`${job}/audio`, key, signal)).blob()
  if (!blob.size) throw new Error('The recording was empty. Try again later.')
  const name = title.replace(/[\\/:*?"<>|\p{Cc}]+/gu, ' ').replace(/\s+/g, ' ').trim().slice(0, 100) || `X Space ${id}`
  return new File([blob], `${name}.mp3`, { type: 'audio/mpeg' })
}
