// Passes X Space downloads to GetXAPI, which does not accept requests from browsers.
// The visitor's key and audio only pass through: nothing here is stored or logged.
const service = 'https://api.getxapi.com/twitter/spaces/download'
const headers = {
  'cache-control': 'no-store', 'x-content-type-options': 'nosniff', 'referrer-policy': 'no-referrer',
  'content-security-policy': "default-src 'none'; frame-ancestors 'none'", 'cross-origin-resource-policy': 'same-origin',
}
const jobId = /^spc_\w{8,64}$/
const largest = 2_000_000_000

const reply = (body: object, status = 200) => Response.json(body, { status, headers })
const text = (value: unknown) => typeof value === 'string' ? value.slice(0, 300) : undefined

function problem(status: number) {
  if (status === 401 || status === 403) return reply({ error: 'GetXAPI did not accept your key. Check it under API key.' }, 401)
  if (status === 402) return reply({ error: 'Your GetXAPI credit has run out. Add credit there, then try again.' }, 402)
  if (status === 404) return reply({ error: 'GetXAPI could not find this Space.' }, 404)
  if (status === 422) return reply({ error: 'This Space has no recording. The host must leave replay on.' }, 422)
  if (status === 429) return reply({ error: 'GetXAPI is limiting requests. Wait a minute, then try again.' }, 429)
  return reply({ error: 'GetXAPI is not answering. Try again later.' }, 502)
}

/** Follows GetXAPI's audio address, allowing only https and named hosts at every step. */
async function openAudio(address: string) {
  const stop = new AbortController()
  // The limit covers the wait for an answer. A long Space may stream for longer.
  const timer = setTimeout(() => stop.abort(), 30_000)
  try {
    let url = new URL(address)
    for (let hop = 0; hop < 4; hop++) {
      const named = /\.[a-z][a-z\d-]*$/i.test(url.hostname) && !/\.(local|internal|localhost)$/i.test(url.hostname)
      if (url.protocol !== 'https:' || url.port || url.username || url.password || !named) return
      const response = await fetch(url.href, { redirect: 'manual', signal: stop.signal })
      const next = response.headers.get('location')
      if (response.status >= 300 && response.status < 400 && next) {
        await response.body?.cancel()
        url = new URL(next, url)
        continue
      }
      const type = response.headers.get('content-type') ?? ''
      // Counting a stream of unknown length here would cost more processing time than the function has.
      const fits = Number(response.headers.get('content-length') ?? 0) <= largest
      if (response.ok && response.body && fits && (!type || /^(audio|video)\/|^application\/octet-stream\b/i.test(type))) return response
      await response.body?.cancel()
      return
    }
  } finally {
    clearTimeout(timer)
  }
}

export async function onRequest({ request, params }: { request: Request; params: { path?: string[] } }) {
  const from = request.headers.get('sec-fetch-site')
  // The preview address answers nothing here, so limits set on the real domain cannot be bypassed.
  if ((from && from !== 'same-origin') || /\.pages\.dev\.?$/.test(new URL(request.url).hostname)) return reply({ error: 'Not allowed.' }, 403)
  const authorization = request.headers.get('authorization') ?? ''
  if (!/^Bearer [\x21-\x7e]{8,256}$/.test(authorization)) return problem(401)
  const [id = '', part, ...rest] = params.path ?? []

  async function ask(path = '', init: RequestInit = {}) {
    const response = await fetch(service + path, {
      ...init, redirect: 'manual', signal: AbortSignal.timeout(30_000),
      headers: { authorization, 'content-type': 'application/json' },
    })
    if (!response.ok) return { failed: problem(response.status) }
    const body = await response.json() as { data?: Record<string, unknown> }
    return { data: body.data ?? {} }
  }

  try {
    if (request.method === 'POST' && /^\w{8,20}$/.test(id) && !part) {
      const { data, failed } = await ask('', {
        method: 'POST', body: JSON.stringify({ space_url: `https://x.com/i/spaces/${id}`, transcribe: false }),
      })
      if (failed) return failed
      const job = text(data.job_id) ?? ''
      return jobId.test(job) ? reply({ job, title: text(data.title) }) : problem(502)
    }
    if (request.method !== 'GET' || !jobId.test(id) || rest.length || (part && part !== 'audio')) {
      return reply({ error: 'Not found.' }, 404)
    }
    const { data, failed } = await ask(`/${id}`)
    if (failed) return failed
    if (!part) {
      return reply({ status: text(data.status), progress: text(data.progress), title: text(data.title), error: text(data.error) })
    }
    const address = typeof data.mp3_url === 'string' ? data.mp3_url : ''
    if (data.status !== 'done' || !address.startsWith('https://')) return reply({ error: 'The recording is not ready.' }, 409)
    const audio = await openAudio(address)
    if (!audio) return problem(502)
    const size = audio.headers.get('content-length')
    return new Response(audio.body, { headers: { ...headers, 'content-type': 'audio/mpeg', ...(size && { 'content-length': size }) } })
  } catch {
    return problem(502)
  }
}
