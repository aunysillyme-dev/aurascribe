import { useRef, useState, type RefObject } from 'react'
import type { AudioChunk } from './lib/types'
import { readKey } from './KeySettings'

export type Progress = { message: string; completed?: number; total?: number }
type Report = (progress: Progress) => void
export type Run = (message: string, work: (key: string, signal: AbortSignal, report: Report) => Promise<void>) => void

export function useJob(dialog: RefObject<HTMLDialogElement | null>) {
  const current = useRef<AbortController | null>(null)
  const [progress, report] = useState<Progress | null>(null)
  const [status, setStatus] = useState('')
  const [error, setError] = useState('')

  function reset() {
    current.current?.abort()
    current.current = null
    report(null)
    setStatus('')
    setError('')
  }

  async function run(message: string, work: Parameters<Run>[1], local = false) {
    if (current.current) return
    const key = local ? '' : readKey()
    if (!local && !key) {
      dialog.current?.showModal()
      return
    }
    const controller = new AbortController()
    current.current = controller
    const { signal } = controller
    setStatus('')
    setError('')
    report({ message })
    try {
      await work(key, signal, update => { if (!signal.aborted) report(update) })
      if (!signal.aborted) setStatus(`${message} complete.`)
    } catch (reason) {
      if (!signal.aborted) {
        const detail = reason instanceof Error ? reason.message : 'Try again or choose a different file.'
        setError(key ? detail.replaceAll(key, '[hidden]') : detail)
      }
    } finally {
      if (controller === current.current) {
        current.current = null
        report(null)
      }
    }
  }

  return { run, progress, status, error, reset, cancel() {
    reset()
    setStatus('Canceled. Google may charge for requests already sent.')
  } }
}

export async function processChunks<T>(
  source: AsyncIterable<AudioChunk>,
  signal: AbortSignal,
  report: Report,
  process: (chunk: AudioChunk, signal: AbortSignal) => Promise<T>,
): Promise<T[]> {
  const controller = new AbortController()
  const stop = () => controller.abort(signal.reason)
  signal.throwIfAborted()
  signal.addEventListener('abort', stop, { once: true })
  const chunks = source[Symbol.asyncIterator]()
  const results: T[] = []
  let prepared = 0
  let completed = 0
  let done = false
  function update() {
    report({
      message: `${completed} of ${prepared} parts complete${done ? '' : ', preparing audio…'}`,
      completed, total: done ? prepared : undefined,
    })
  }
  // Async generators queue next() calls. Bound the number of audio blobs held
  // while the next parts are prepared, and keep results in source order.
  async function worker() {
    while (!done) {
      const next = await chunks.next()
      controller.signal.throwIfAborted()
      if (next.done) {
        done = true
        update()
        return
      }
      const index = prepared++
      update()
      results[index] = await process(next.value, controller.signal)
      controller.signal.throwIfAborted()
      completed++
      update()
    }
  }
  try {
    await Promise.all([worker(), worker(), worker()])
    if (!prepared) throw new Error('No audio found. Choose a recording with an audio track.')
    return results
  } catch (error) {
    if (!signal.aborted && (prepared > 1 || completed > 0)) {
      const detail = error instanceof Error ? error.message : 'Could not process all parts.'
      throw new Error(`${detail} No partial result was saved. Retry the recording to process all parts.`)
    }
    throw error
  } finally {
    controller.abort()
    signal.removeEventListener('abort', stop)
    await chunks.return?.()
  }
}
