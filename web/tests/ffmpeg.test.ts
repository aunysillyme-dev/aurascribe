import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { exportAudioMp3, prepareAudio } from '../src/lib/ffmpeg'

const worker = vi.hoisted(() => ({
  load: vi.fn(),
  createDir: vi.fn(),
  mount: vi.fn(async () => true),
  exec: vi.fn(async () => 0),
  ffprobe: vi.fn(async () => -1),
  readFile: vi.fn(async (path: string): Promise<string | Uint8Array> =>
    path === 'duration.txt' ? '850' : new Uint8Array([1, 2])),
  deleteFile: vi.fn(),
  terminate: vi.fn(),
}))

vi.mock('@ffmpeg/ffmpeg', () => ({
  FFmpeg: class { constructor() { return worker } },
  FFFSType: { WORKERFS: 'WORKERFS' },
}))

const video = new File(['test'], 'example.mp4', { type: 'video/mp4' })
const limit = 12 * 1024 * 1024
beforeEach(() => vi.resetAllMocks())
afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.useRealTimers()
})

function metadata(duration: number, stalled = false) {
  vi.stubGlobal('Audio', class {
    duration = duration
    onloadedmetadata?: () => void
    set src(_url: string) { if (!stalled) this.onloadedmetadata?.() }
    removeAttribute() {}
    load() {}
  })
}

describe('audio preparation', () => {
  it('passes through audio at the inline limit, even without a browser MIME type', async () => {
    metadata(840)
    const revoke = vi.spyOn(URL, 'revokeObjectURL')
    const file = new File([new Uint8Array(limit)], 'sample.WAV')
    const chunks = prepareAudio(file)
    const first = await chunks.next()
    expect(first.value).toEqual({ blob: file, offsetSeconds: 0, mimeType: 'audio/wav' })
    expect((await chunks.next()).done).toBe(true)
    expect(worker.load).not.toHaveBeenCalled()
    expect(revoke).toHaveBeenCalledOnce()
  })

  it('keeps the tail after a delayed track and deletes every MP3 before yielding', async () => {
    const file = new File([new Uint8Array(limit + 1)], 'large.wav', { type: 'audio/wav' })
    worker.readFile.mockResolvedValueOnce('850').mockResolvedValueOnce(new Uint8Array(5_022_432))
    const chunks = prepareAudio(file)
    const first = await chunks.next()
    expect(first.value).toMatchObject({ offsetSeconds: 0, mimeType: 'audio/mpeg' })
    expect(worker.load).toHaveBeenCalledWith({ coreURL: '/ffmpeg.js' })
    expect(worker.mount).toHaveBeenCalledWith('WORKERFS', { blobs: [{ name: 'media', data: file }] }, '/input')
    expect(worker.exec).toHaveBeenCalledTimes(1)
    expect(worker.exec).toHaveBeenCalledWith(expect.arrayContaining([
      '-vn', '-t', '840', '-ar', '16000', '-ac', '1', '-b:a', '48k', 'aresample=16000:async=1:first_pts=0',
    ]))
    expect(worker.deleteFile).toHaveBeenCalledTimes(1)
    expect((await chunks.next()).value).toMatchObject({ offsetSeconds: 840 })
    expect(worker.exec).toHaveBeenLastCalledWith(expect.arrayContaining(['-ss', '840']))
    expect(worker.deleteFile).toHaveBeenCalledTimes(2)
    expect((await chunks.next()).done).toBe(true)
    expect(worker.terminate).toHaveBeenCalled()
  })

  it('ends on a full final chunk without emitting empty audio', async () => {
    worker.readFile.mockResolvedValueOnce('840').mockResolvedValueOnce(new Uint8Array(5_040_576))
    const chunks = prepareAudio(video)
    expect((await chunks.next()).done).toBe(false)
    expect((await chunks.next()).done).toBe(true)
    expect(worker.exec).toHaveBeenCalledOnce()
    expect(worker.terminate).toHaveBeenCalled()
  })

  it('skips an empty window and reports unreadable durations', async () => {
    worker.readFile.mockResolvedValueOnce('850').mockResolvedValueOnce(new Uint8Array())
    const chunks = prepareAudio(video)
    expect((await chunks.next()).value).toMatchObject({ offsetSeconds: 840 })
    expect((await chunks.next()).done).toBe(true)
    worker.readFile.mockResolvedValueOnce('N/A')
    await expect(prepareAudio(video).next()).rejects.toThrow(/duration.*CLI/)
  })

  it('releases the worker when a video has no audio or processing stops early', async () => {
    worker.exec.mockResolvedValueOnce(1)
    await expect(prepareAudio(video).next()).rejects.toThrow(/audio track/)
    const chunks = prepareAudio(video)
    await chunks.next()
    await chunks.return(undefined)
    expect(worker.terminate).toHaveBeenCalledTimes(2)
  })

  it('honors cancellation before startup and while waiting for the next part', async () => {
    const controller = new AbortController()
    const chunks = prepareAudio(video, controller.signal)
    await chunks.next()
    controller.abort()
    expect(worker.terminate).toHaveBeenCalled()
    await expect(chunks.next()).rejects.toMatchObject({ name: 'AbortError' })
    await expect(exportAudioMp3(video, controller.signal)).rejects.toMatchObject({ name: 'AbortError' })
    expect(worker.load).toHaveBeenCalledTimes(1)
  })
})

describe('native small-file handling', () => {
  it('splits independent 64 kbps MP3 frames without decoding or loading the worker', async () => {
    // MPEG-2 Layer III: 576 samples at 16 kHz, 288 bytes per frame.
    const bytes = new Uint8Array(33_334 * 288)
    for (let i = 0; i < bytes.length; i += 288) bytes.set([255, 243, 136, 192], i)
    metadata(1200)
    const chunks = prepareAudio(new File([bytes], 'long.mp3'))
    const first = (await chunks.next()).value!
    const second = (await chunks.next()).value!
    expect(first.blob.size + second.blob.size).toBe(bytes.length)
    expect(second.offsetSeconds).toBeCloseTo(first.blob.size / 8000)
    expect(second.offsetSeconds).toBeLessThanOrEqual(840)
    expect((await chunks.next()).done).toBe(true)
    expect(worker.load).not.toHaveBeenCalled()
  })

  it('mixes unsupported audio to bounded mono WAV segments', async () => {
    metadata(900)
    const samples = new Float32Array(900 * 16000 + 1)
    samples[0] = 1
    vi.stubGlobal('OfflineAudioContext', class {
      async decodeAudioData() {
        return {
          duration: 900, length: 900 * 16000, numberOfChannels: 2,
          getChannelData: (channel: number) => channel ? samples.subarray(0, -1) : samples.subarray(1),
        }
      }
    })
    const file = new File(['data'], 'song.unknown', { type: 'audio/x-unknown' })
    const offsets = []
    for await (const chunk of prepareAudio(file)) {
      offsets.push(chunk.offsetSeconds)
      expect(chunk.mimeType).toBe('audio/wav')
      expect(chunk.blob.size).toBeLessThan(limit)
      const header = new DataView(await chunk.blob.slice(0, 46).arrayBuffer())
      expect(header.getUint16(22, true)).toBe(1)
      expect(header.getUint32(24, true)).toBe(16000)
      expect(header.getUint32(40, true)).toBe(chunk.blob.size - 44)
      if (!chunk.offsetSeconds) expect(header.getInt16(44, true)).toBe(16384)
    }
    expect(offsets).toEqual([0, 360, 720])
    expect(worker.load).not.toHaveBeenCalled()
  })

  it('times out metadata, revokes its URL and refuses undecodable audio', async () => {
    vi.useFakeTimers()
    metadata(NaN, true)
    const revoke = vi.spyOn(URL, 'revokeObjectURL')
    const result = prepareAudio(new File(['unknown'], 'sample.wav')).next()
    const check = expect(result).rejects.toThrow(/decode.*CLI/)
    await vi.advanceTimersByTimeAsync(4000)
    await check
    expect(revoke).toHaveBeenCalledOnce()
    expect(worker.load).not.toHaveBeenCalled()
  })

  it('does not expand very long recordings to whole-file PCM', async () => {
    metadata(7200)
    await expect(prepareAudio(new File(['test'], 'sample.ogg')).next()).rejects.toThrow(/memory.*CLI/)
    expect(worker.load).not.toHaveBeenCalled()
  })
})

describe('MP3 export', () => {
  it('preserves the original MP3 bytes regardless of file size', async () => {
    const file = new File([new Uint8Array(limit + 1)], 'song.MP3')
    expect(await exportAudioMp3(file)).toBe(file)
    expect(worker.load).not.toHaveBeenCalled()
  })

  it('keeps initial silence and timestamp gaps in the full 128 kbps player track', async () => {
    const blob = await exportAudioMp3(video)
    expect(blob.type).toBe('audio/mpeg')
    expect(worker.exec).toHaveBeenCalledWith(expect.arrayContaining([
      '-vn', '-af', 'aresample=44100:async=1:first_pts=0', '-ar', '44100', '-b:a', '128k',
    ]))
    expect(worker.exec).not.toHaveBeenCalledWith(expect.arrayContaining(['-t']))
    expect(worker.terminate).toHaveBeenCalled()
  })
})
