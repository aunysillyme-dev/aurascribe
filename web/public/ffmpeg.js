import createCore from './wasm/core.js'

async function readPart(index) {
  const response = await fetch(`/wasm/core.wasm.${index}`)
  if (!response.ok) throw new Error('Could not download the audio converter.')
  return response.arrayBuffer()
}

// Pages limits each asset to 25 MiB. Supply the reconstructed binary directly
// in the worker so the page never needs to allow blob: network requests.
export default async function loadCore(options) {
  const parts = await Promise.all([readPart(0), readPart(1)])
  const wasmBinary = await new Blob(parts).arrayBuffer()
  return createCore({ ...options, wasmBinary })
}
