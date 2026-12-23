import { readFileSync } from 'node:fs'
import { gzipSync } from 'node:zlib'

const dist = new URL('../dist/', import.meta.url)
const html = readFileSync(new URL('index.html', dist), 'utf8')
const limit = 150_000
const assets = new Set()
let bytes = 0

// Vite lists eager chunks in the built HTML. Lazy imports and the media worker
// are downloaded only when needed, so summing the assets directory overcounts.
for (const [, tag, attributes, inline] of html.matchAll(/<(link|script|style)\b([^>]*)>(?:([\s\S]*?)<\/\1>)?/gi)) {
  const attr = Object.fromEntries([...attributes.matchAll(/([\w-]+)=["']([^"']*)["']/g)].map(([, key, value]) => [key, value]))
  if (tag === 'link' && !['stylesheet', 'modulepreload'].includes(attr.rel) &&
      !(attr.rel === 'preload' && ['script', 'style'].includes(attr.as))) continue
  if (tag === 'script' && attr.type && !['module', 'text/javascript', 'application/javascript'].includes(attr.type)) continue

  const src = attr.src || attr.href
  if (src) {
    const url = new URL(src, 'https://aurascribe.aunysillyme.dev/')
    if (url.origin !== 'https://aurascribe.aunysillyme.dev') throw new Error(`External asset: ${src}`)
    assets.add(url.pathname)
  } else if (inline?.trim()) {
    bytes += gzipSync(inline).length
  }
}

if (!assets.size) throw new Error('No entry assets found in dist/index.html')
for (const path of assets) {
  const size = gzipSync(readFileSync(new URL(`.${path}`, dist))).length
  console.log(`${path}: ${size} bytes gzipped`)
  bytes += size
}
console.log(`Initial JS and CSS: ${bytes} / ${limit} bytes gzipped`)
if (bytes >= limit) process.exitCode = 1
