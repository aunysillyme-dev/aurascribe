import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises'

const output = new URL('../public/wasm/', import.meta.url)
const wasm = await readFile(new URL(import.meta.resolve('@ffmpeg/core/wasm')))
const middle = Math.ceil(wasm.length / 2)
if (middle > 25 * 1024 ** 2) throw new Error('FFmpeg parts exceed the Pages file limit')

await mkdir(output, { recursive: true })
await Promise.all([
  copyFile(new URL(import.meta.resolve('@ffmpeg/core')), new URL('core.js', output)),
  writeFile(new URL('core.wasm.0', output), wasm.subarray(0, middle)),
  writeFile(new URL('core.wasm.1', output), wasm.subarray(middle)),
])
