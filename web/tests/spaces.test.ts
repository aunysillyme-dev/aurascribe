import { afterEach, describe, expect, it, vi } from 'vitest'
import { onRequest } from '../functions/api/space/[[path]]'
import { readKey, saveKey } from '../src/KeySettings'
import { fetchSpace } from '../src/spaces'

const placeholder = 'offline-placeholder'
const job = 'spc_1f1e0d24cdd9480880b9ad3f7b44640d'
const stored = 'https://files.example.org/signed/a.mp3?token=1'
const quiet = () => {}
const sound = () => new Response('sound', { headers: { 'content-type': 'audio/mpeg' } })
const live = () => new AbortController().signal

afterEach(() => vi.unstubAllGlobals())

/** Answers for GetXAPI in order, recording what the pass-through sends. */
function service(...answers: Response[]) {
  const calls: { url: string; init: RequestInit }[] = []
  vi.stubGlobal('fetch', async (url: string, init: RequestInit = {}) => {
    calls.push({ url: String(url), init })
    const next = answers.shift()
    if (!next) throw new Error('Unexpected request')
    return next
  })
  return calls
}

function ask(path: string, { method = 'GET', key = placeholder, site = 'same-origin' } = {}) {
  return onRequest({
    request: new Request(`https://example.org/api/space/${path}`, {
      method, headers: { ...(key && { authorization: `Bearer ${key}` }), 'sec-fetch-site': site },
    }),
    params: { path: path.split('/') },
  })
}

describe('pass-through', () => {
  it('starts one download without a paid transcript', async () => {
    const calls = service(Response.json({ data: { job_id: job, title: 'Launch day', space_url: 'x' } }))
    const response = await ask('1OwxWwQOPlNxQ', { method: 'POST' })
    expect(await response.json()).toEqual({ job, title: 'Launch day' })
    expect(response.headers.get('cache-control')).toBe('no-store')
    expect(calls[0].url).toBe('https://api.getxapi.com/twitter/spaces/download')
    expect(calls[0].url).not.toContain(placeholder)
    expect(JSON.parse(String(calls[0].init.body))).toEqual({ space_url: 'https://x.com/i/spaces/1OwxWwQOPlNxQ', transcribe: false })
  })

  it('streams finished audio without sending the key to storage or the address to the browser', async () => {
    const done = { data: { status: 'done', mp3_url: stored } }
    let calls = service(Response.json(done))
    expect(JSON.stringify(await (await ask(job)).json())).not.toContain('files.example.org')
    calls = service(Response.json(done), sound())
    const response = await ask(`${job}/audio`)
    expect(await response.text()).toBe('sound')
    expect(response.headers.get('content-type')).toBe('audio/mpeg')
    expect(calls[1].url).toBe(stored)
    expect(JSON.stringify(calls[1].init)).not.toContain(placeholder)
  })

  it.each([
    ['other sites', '1OwxWwQOPlNxQ', { method: 'POST', site: 'cross-site' }, 403],
    ['a missing key', '1OwxWwQOPlNxQ', { method: 'POST', key: '' }, 401],
    ['other addresses', 'https:/example.org', { method: 'POST' }, 404],
    ['unknown jobs', 'other', {}, 404],
    ['extra paths', `${job}/audio/more`, {}, 404],
    ['other methods', job, { method: 'DELETE' }, 404],
  ])('refuses %s without calling GetXAPI', async (_, path, options, status) => {
    const calls = service()
    expect((await ask(path, options)).status).toBe(status)
    expect(calls).toHaveLength(0)
  })

  it.each([[401, /did not accept/], [402, /credit/], [422, /replay/], [429, /limiting/], [500, /not answering/]])(
    'explains a %i answer', async (status, message) => {
      service(Response.json({ error: 'raw detail' }, { status }))
      expect((await (await ask(job)).json()).error).toMatch(message)
    })

  it('refuses unfinished audio and insecure addresses', async () => {
    service(Response.json({ data: { status: 'downloading' } }))
    expect((await ask(`${job}/audio`)).status).toBe(409)
    service(Response.json({ data: { status: 'done', mp3_url: 'http://127.0.0.1/a' } }))
    expect((await ask(`${job}/audio`)).status).toBe(409)
  })
})

describe('audio address', () => {
  const done = (mp3_url: string) => Response.json({ data: { status: 'done', mp3_url } })
  const moved = (location: string) => new Response(null, { status: 302, headers: { location } })

  it('follows a redirect to another public host', async () => {
    const calls = service(done(stored), moved('https://cdn.example.com/a.mp3'), sound())
    expect(await (await ask(`${job}/audio`)).text()).toBe('sound')
    expect(calls.at(-1)!.url).toBe('https://cdn.example.com/a.mp3')
    expect(calls.slice(1).every(({ init }) => init.redirect === 'manual' && !init.headers)).toBe(true)
  })

  it.each(['http://cdn.example.com/a', 'https://127.0.0.1/a', 'https://[::1]/a', 'https://localhost/a', 'https://db.internal/a',
    'https://cdn.example.com:8443/a', 'https://me@cdn.example.com/a', 'https://:pw@cdn.example.com/a'])('stops at %s', async address => {
    const calls = service(done(stored), moved(address))
    expect((await ask(`${job}/audio`)).status).toBe(502)
    expect(calls).toHaveLength(2)
  })

  it('refuses pages, endless redirects and oversized files', async () => {
    for (const type of ['text/html', 'text/html; charset=octet-stream']) {
      service(done(stored), new Response('<html>', { headers: { 'content-type': type } }))
      expect((await ask(`${job}/audio`)).status).toBe(502)
    }
    service(done(stored), ...Array.from({ length: 4 }, () => moved(stored)))
    expect((await ask(`${job}/audio`)).status).toBe(502)
    service(done(stored), new Response('x', { headers: { 'content-type': 'audio/mpeg', 'content-length': '9000000000' } }))
    expect((await ask(`${job}/audio`)).status).toBe(502)
  })
})

it.each(['abc.aurascribe-live.pages.dev', 'aurascribe-live.pages.dev.'])('answers nothing at %s', async host => {
  const calls = service()
  const response = await onRequest({
    request: new Request(`https://${host}/api/space/x`, { headers: { authorization: `Bearer ${placeholder}` } }),
    params: { path: [job] },
  })
  expect(response.status).toBe(403)
  expect(calls).toHaveLength(0)
})

it('refuses a job id that is not one', async () => {
  service(Response.json({ data: { job_id: '../other' } }))
  expect((await ask('1OwxWwQOPlNxQ', { method: 'POST' })).status).toBe(502)
})

describe('Space download', () => {
  it('waits for the recording and names the file after the Space', async () => {
    const calls = service(Response.json({ job }), Response.json({ status: 'downloading', progress: '62%' }),
      new Response('', { status: 502 }), Response.json({ status: 'done', title: 'Launch: day/one?' }), new Response('sound'))
    const seen: string[] = []
    const file = await fetchSpace(placeholder, 'space_waits', live(), p => seen.push(p.message), 1)
    expect(file.name).toBe('Launch day one.mp3')
    expect(file.type).toBe('audio/mpeg')
    expect(seen).toContain('Getting the Space, 62%…')
    expect(calls.every(({ url }) => url.startsWith('/api/space/') && !url.includes(placeholder))).toBe(true)
  })

  it('continues a paid download after a failure instead of starting another', async () => {
    const calls = service(Response.json({ job }), Response.json({ status: 'done' }), new Response('', { status: 502 }))
    await expect(fetchSpace(placeholder, 'space_again', live(), quiet, 1)).rejects.toThrow(/Try again/)
    calls.length = 0
    const retry = service(Response.json({ status: 'done' }), new Response('sound'))
    expect((await fetchSpace(placeholder, 'space_again', live(), quiet, 1)).name).toBe('X Space space_again.mp3')
    expect(retry.some(({ init }) => init.method === 'POST')).toBe(false)
  })

  it('stops on failed downloads, wrong keys and cancellation', async () => {
    service(Response.json({ job }), Response.json({ status: 'failed', error: 'Replay was not enabled.' }))
    await expect(fetchSpace(placeholder, 'space_fails', live(), quiet, 1)).rejects.toThrow('Replay was not enabled.')
    const calls = service(Response.json({ error: 'GetXAPI did not accept your key.' }, { status: 401 }))
    await expect(fetchSpace(placeholder, 'space_wrong', live(), quiet, 1)).rejects.toThrow(/did not accept/)
    expect(calls).toHaveLength(1)
    const stop = new AbortController()
    service(Response.json({ job }), Response.json({ status: 'queued' }))
    const waiting = fetchSpace(placeholder, 'space_stops', stop.signal, () => stop.abort(new Error('Canceled')), 1000)
    await expect(waiting).rejects.toThrow('Canceled')
  })
})

it('keeps the two keys apart', () => {
  const store = () => {
    const values = new Map<string, string>()
    return { getItem: (k: string) => values.get(k) ?? null, removeItem: (k: string) => values.delete(k), setItem: (k: string, v: string) => values.set(k, v) }
  }
  vi.stubGlobal('window', new EventTarget())
  vi.stubGlobal('sessionStorage', store())
  vi.stubGlobal('localStorage', store())
  saveKey('first')
  saveKey('second', true, 'getxapi')
  expect([readKey(), readKey('getxapi')]).toEqual(['first', 'second'])
  saveKey('', false, 'getxapi')
  expect([readKey(), readKey('getxapi')]).toEqual(['first', ''])
})
