// Measures public/sample.mp3 into public/sample-shape.bin. Run again whenever the sample changes. Needs FFmpeg.
import { execFileSync } from 'node:child_process'
import { writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { createServer } from 'vite'

const at = name => fileURLToPath(new URL(`../public/${name}`, import.meta.url))
const pcm = execFileSync('ffmpeg', ['-v', 'error', '-i', at('sample.mp3'), '-ac', '1', '-ar', '16000', '-f', 'f32le', '-'], { maxBuffer: 1e9 })
const samples = new Float32Array(new Uint8Array(pcm).buffer)
const server = await createServer({ appType: 'custom', server: { middlewareMode: true, ws: false }, optimizeDeps: { noDiscovery: true } })
try {
  const { analyzeShape, packShape } = await server.ssrLoadModule('/src/voice.ts')
  const packed = packShape(await analyzeShape(samples, 16_000))
  writeFileSync(at('sample-shape.bin'), packed)
  console.log(`${packed.length} bytes`)
} finally {
  await server.close()
}
