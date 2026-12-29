import { expect, it } from 'vitest'
import { readLink } from '../src/links'

const id = 'dQw4w9WgXcQ'

it.each([
  `https://www.youtube.com/watch?v=${id}&t=42s&list=PL123`, `youtube.com/watch?v=${id}`, `https://youtu.be/${id}?si=abc`,
  `https://m.youtube.com/shorts/${id}`, `https://www.youtube.com/live/${id}?feature=share`,
  `https://music.youtube.com/watch?v=${id}`, `https://www.youtube-nocookie.com/embed/${id}`, `  https://YOUTU.BE/${id}  `,
])('opens %s as one video', text => {
  expect(readLink(text)).toEqual({ kind: 'video', id, url: `https://www.youtube.com/watch?v=${id}` })
})

it.each([
  ['https://www.loom.com/share/abc', 'Loom', 'https://www.loom.com/share/abc'],
  ['https://vimeo.com/123', 'Vimeo', 'https://vimeo.com/123'],
  ['https://example.org/episode.mp3', 'This site', 'https://example.org/episode.mp3'],
  ['https://notyoutube.com/watch?v=dQw4w9WgXcQ', 'This site', 'https://notyoutube.com/watch?v=dQw4w9WgXcQ'],
])('gives the command for %s', (text, site, url) => {
  expect(readLink(text)).toEqual({ kind: 'command', site, command: `npx aurascribe transcribe "${url}"` })
})

it.each(['https://x.com/i/spaces/1OwxWwQOPlNxQ?s=20', 'mobile.twitter.com/i/spaces/1OwxWwQOPlNxQ/peek'])('opens %s as a Space', text => {
  expect(readLink(text)).toEqual({ kind: 'space', id: '1OwxWwQOPlNxQ',
    command: 'npx aurascribe transcribe "https://x.com/i/spaces/1OwxWwQOPlNxQ"' })
})

it('keeps shell code out of the command', () => {
  const link = readLink('https://example.org/a$(id)`id`!!"\'\\b?c=$HOME&d="$(id)"')
  expect(link.kind === 'command' && link.command.slice('npx aurascribe transcribe "'.length, -1)).not.toMatch(/["'$`\\!\s]/)
})

it('leaves no Windows variable in the command', () => {
  const command = (url: string) => { const link = readLink(url); return link.kind === 'command' ? link.command : '' }
  expect(command('https://example.org/a?k=%GEMINI_API_KEY%')).toContain('?k=%25GEMINI_API_KEY%25"')
  expect(command('https://example.org/%CMDCMDLINE:~0,1%&calc.exe&')).not.toMatch(/%(?![\dA-F]{2})/i)
  expect(command('https://example.org/a%20b%C3%A9.mp3')).toContain('/a%20b%C3%A9.mp3"')
})

it.each(['', 'hello', 'two words.com', 'javascript:alert(1)', 'file:///etc/passwd', 'https://me:pw@example.org/a.mp3',
  'https://www.youtube.com/@channel', 'https://www.youtube.com/playlist?list=PL123', 'https://youtu.be/short'])(
  'explains the problem with "%s"', text => {
    expect(readLink(text)).toMatchObject({ kind: 'problem', message: expect.stringMatching(/\.|…$/) })
  })
