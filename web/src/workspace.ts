import type { AudioChunk, VideoLink } from './lib/types'

export type ProcessAudio = <T>(
  message: string,
  process: (key: string, chunk: AudioChunk | VideoLink, signal: AbortSignal) => Promise<T>,
  complete: (result: T[]) => void,
) => void

export const extensions = ['aac', 'aif', 'aiff', 'flac', 'm4a', 'mp3', 'oga', 'ogg', 'opus',
  'wav', 'wave', 'weba', 'webm', 'mp4', 'mov', 'mkv', 'avi', 'm4v']

export function checkFile(file: File) {
  if (!file.size) return 'This file is empty. Choose a recording with audio.'
  if (!/^(audio|video)\//.test(file.type) &&
    !extensions.includes(file.name.split('.').pop()?.toLowerCase() ?? '')) {
    return 'Choose an audio or video file, such as MP3, WAV or MP4.'
  }
  return ''
}
