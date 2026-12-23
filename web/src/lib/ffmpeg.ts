import type { FFmpeg } from '@ffmpeg/ffmpeg'
import type { AudioChunk } from './types'

const chunkSeconds = 14 * 60
const directLimit = 12 * 1024 * 1024
const mp3 = 'audio/mpeg'
const audioTypes: Record<string, string> = {
  aac: 'audio/aac', aif: 'audio/aiff', aiff: 'audio/aiff', flac: 'audio/flac',
  m4a: 'audio/mp4', mp3, oga: 'audio/ogg', ogg: 'audio/ogg', opus: 'audio/ogg',
  wav: 'audio/wav', wave: 'audio/wav', weba: 'audio/webm',
}
const supported = new Set([...Object.values(audioTypes), 'audio/m4a', 'audio/opus'])

function audioType(file: File) {
  const type = file.type.split(';')[0]
  if (type.startsWith('video/')) return
  const extension = file.name.split('.').pop()?.toLowerCase() ?? ''
  if (Object.hasOwn(audioTypes, extension)) return audioTypes[extension]
  if (type.startsWith('audio/')) return type === 'audio/mp3' ? mp3 : type
}

function durationOf(file: File, signal?: AbortSignal): Promise<number> {
  const audio = new Audio()
  const url = URL.createObjectURL(file)
  return new Promise(resolve => {
    function finish() {
      clearTimeout(timer)
      signal?.removeEventListener('abort', finish)
      audio.onloadedmetadata = audio.onerror = null
      resolve(audio.duration)
      audio.removeAttribute('src')
      audio.load()
      URL.revokeObjectURL(url)
    }
    const timer = setTimeout(finish, 4000)
    signal?.addEventListener('abort', finish, { once: true })
    audio.preload = 'metadata'
    audio.onloadedmetadata = audio.onerror = finish
    audio.src = url
  })
}

export async function* prepareAudio(file: File, signal?: AbortSignal): AsyncGenerator<AudioChunk> {
  signal?.throwIfAborted()
  const mimeType = audioType(file)
  if (mimeType && file.size <= directLimit) {
    const duration = await durationOf(file, signal)
    signal?.throwIfAborted()
    if (duration > 0 && duration <= chunkSeconds && supported.has(mimeType)) {
      yield { blob: file, offsetSeconds: 0, mimeType }
    } else {
      yield* nativeAudio(file, mimeType, duration, signal)
    }
    return
  }
  yield* convert(file, true, signal)
}

const sampleRate = 16000
const wavSamples = sampleRate * 6 * 60

async function* nativeAudio(file: File, mimeType: string, duration: number, signal?: AbortSignal) {
  const bytes = await file.arrayBuffer()
  signal?.throwIfAborted()
  if (mimeType === mp3 && duration > chunkSeconds && Number.isFinite(duration)) {
    const parts = splitMp3(file, new Uint8Array(bytes), duration)
    if (parts) {
      for (const part of parts) {
        signal?.throwIfAborted()
        yield part
      }
      return
    }
  }

  // decodeAudioData expands the whole input to float PCM, even on a mono context.
  const maxSeconds = 30 * 60
  const tooLong = 'This recording is too long to decode safely in memory. Use the AuraScribe CLI.'
  if (Number.isFinite(duration) && duration > maxSeconds) throw new Error(tooLong)
  let audio: AudioBuffer
  try {
    audio = await new OfflineAudioContext(1, 1, sampleRate).decodeAudioData(bytes)
  } catch {
    signal?.throwIfAborted()
    throw new Error('Your browser could not decode this recording. Try WAV or use the AuraScribe CLI.')
  }
  signal?.throwIfAborted()
  if (audio.duration > maxSeconds || audio.length * audio.numberOfChannels > maxSeconds * sampleRate * 2) {
    throw new Error(tooLong)
  }
  if (audio.duration <= chunkSeconds && supported.has(mimeType)) {
    yield { blob: file, offsetSeconds: 0, mimeType }
    return
  }
  for (let start = 0; start < audio.length; start += wavSamples) {
    signal?.throwIfAborted()
    yield { blob: monoWav(audio, start), offsetSeconds: start / sampleRate, mimeType: 'audio/wav' }
  }
}

function monoWav(audio: AudioBuffer, start: number) {
  const length = Math.min(wavSamples, audio.length - start)
  const bytes = new ArrayBuffer(44 + 2 * length)
  const data = new DataView(bytes)
  const tag = (offset: number, text: string) => new Uint8Array(bytes, offset, 4).set(new TextEncoder().encode(text))
  tag(0, 'RIFF')
  data.setUint32(4, bytes.byteLength - 8, true)
  tag(8, 'WAVE')
  tag(12, 'fmt ')
  data.setUint32(16, 16, true)
  data.setUint16(20, 1, true)
  data.setUint16(22, 1, true)
  data.setUint32(24, sampleRate, true)
  data.setUint32(28, 2 * sampleRate, true)
  data.setUint16(32, 2, true)
  data.setUint16(34, 16, true)
  tag(36, 'data')
  data.setUint32(40, length * 2, true)
  const channels = Array.from({ length: audio.numberOfChannels }, (_, i) => audio.getChannelData(i))
  for (let i = 0; i < length; i++) {
    let total = 0
    for (const channel of channels) total += channel[start + i]
    data.setInt16(44 + i * 2, Math.max(-32768, Math.min(32767, total * 32768 / channels.length)), true)
  }
  return new Blob([bytes], { type: 'audio/wav' })
}

// Only cut at independent MPEG Layer III frames. A nonzero main_data_begin
// borrows bytes from a previous frame, so a split there would lose samples.
function splitMp3(file: File, bytes: Uint8Array, duration: number) {
  const parts: AudioChunk[] = []
  const id3 = bytes[0] === 73 && bytes[1] === 68 && bytes[2] === 51
  let pos = id3 ? 10 + bytes.subarray(6, 10).reduce((n, b) => n * 128 + b, 0) : 0
  // Whole-file seek tables would give the first slice the original duration.
  if (/Xing|Info|VBRI/.test(new TextDecoder().decode(bytes.subarray(pos, pos + 48)))) return
  let start = pos, seconds = 0, offset = 0
  while (pos < bytes.length) {
    const header = bytes[pos + 1]
    const version = (header >> 3) & 3
    if (bytes[pos] !== 255 || (header & 0xe6) !== 0xe2 || version === 1) return
    const rate = [44100, 48000, 32000][(bytes[pos + 2] >> 2) & 3] / [4, 0, 2, 1][version]
    const rates = version === 3
      ? [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320]
      : [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    const bitrate = rates[bytes[pos + 2] >> 4]
    if (!rate || !bitrate) return
    const frameSeconds = (version === 3 ? 1152 : 576) / rate
    const side = pos + (header & 1 ? 4 : 6)
    const independent = bytes[side] === 0 && (version !== 3 || bytes[side + 1] < 128)
    if (seconds - offset >= chunkSeconds - 1 && independent) {
      parts.push({ blob: file.slice(start, pos, mp3), offsetSeconds: offset, mimeType: mp3 })
      start = pos
      offset = seconds
    }
    seconds += frameSeconds
    if (seconds - offset > chunkSeconds) return
    pos += Math.floor(bitrate * 125 * frameSeconds) + ((bytes[pos + 2] >> 1) & 1)
  }
  if (pos !== bytes.length || Math.abs(duration - seconds) > 1) return
  parts.push({ blob: file.slice(start, pos, mp3), offsetSeconds: offset, mimeType: mp3 })
  return parts
}

export async function exportAudioMp3(file: File, signal?: AbortSignal): Promise<Blob> {
  signal?.throwIfAborted()
  if (audioType(file) === mp3) return file
  for await (const { blob } of convert(file, false, signal)) return blob
  throw new Error('No audio found in this file.')
}

async function* convert(file: File, chunked: boolean, signal?: AbortSignal): AsyncGenerator<AudioChunk> {
  const { FFmpeg, FFFSType } = await import('@ffmpeg/ffmpeg')
  signal?.throwIfAborted()
  const ffmpeg = new FFmpeg()
  const stop = () => ffmpeg.terminate()
  signal?.addEventListener('abort', stop, { once: true })
  try {
    await ffmpeg.load({ coreURL: '/ffmpeg.js' })
    // WORKERFS reads slices of the File on demand instead of copying a whole video into WASM.
    await ffmpeg.createDir('/input')
    if (!await ffmpeg.mount(FFFSType.WORKERFS, { blobs: [{ name: 'media', data: file }] }, '/input')) {
      throw new Error('This browser could not open the media file.')
    }
    const duration = chunked ? await sourceDuration(ffmpeg) : 1
    let found = false
    for (let offsetSeconds = 0; offsetSeconds < duration; offsetSeconds += chunkSeconds) {
      signal?.throwIfAborted()
      const blob = await encode(ffmpeg, chunked, offsetSeconds)
      if (!blob.size) continue
      found = true
      yield { blob, offsetSeconds, mimeType: mp3 }
      signal?.throwIfAborted()
    }
    if (!found) throw new Error('No audio found in this file.')
  } catch (error) {
    signal?.throwIfAborted()
    throw error instanceof Error ? error : new Error('Could not prepare audio. Try another media file.')
  } finally {
    signal?.removeEventListener('abort', stop)
    stop()
  }
}

// A late first packet or a gap can make even a non-final MP3 short or empty.
async function sourceDuration(ffmpeg: FFmpeg) {
  // The 0.12 core can return -1 on successful probes. Validate the result file instead.
  await ffmpeg.ffprobe([
    '-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0',
    '/input/media', '-o', 'duration.txt',
  ])
  const seconds = Number(await ffmpeg.readFile('duration.txt', 'utf8').catch(() => NaN))
  if (!Number.isFinite(seconds) || seconds <= 0) {
    throw new Error('Could not determine the recording duration. Try the AuraScribe CLI.')
  }
  return seconds
}

async function encode(ffmpeg: FFmpeg, chunked: boolean, offset: number) {
  // Low sample rates such as 8 kHz cannot represent 128 kbps in MP3.
  const rate = chunked ? '16000' : '44100'
  const status = await ffmpeg.exec([
    ...(offset ? ['-ss', String(offset)] : []),
    '-i', '/input/media', '-map', '0:a:0', '-vn', '-map_metadata', '-1', '-c:a', 'libmp3lame',
    // Keep the player's silence and gaps on the same timeline as the captions.
    '-af', `aresample=${rate}:async=1:first_pts=0`, '-ar', rate,
    ...(chunked
      ? ['-t', String(chunkSeconds), '-ac', '1', '-b:a', '48k',
          '-write_xing', '0', '-id3v2_version', '0']
      : ['-b:a', '128k']),
    'audio.mp3',
  ])
  if (status !== 0) throw new Error('Could not extract audio. Choose a file with an audio track.')
  const bytes = await ffmpeg.readFile('audio.mp3')
  await ffmpeg.deleteFile('audio.mp3')
  if (typeof bytes === 'string') throw new Error('Expected binary audio.')
  return new Blob([bytes as Uint8Array<ArrayBuffer>], { type: mp3 })
}
