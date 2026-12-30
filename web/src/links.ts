export type Link =
  | { kind: 'video'; id: string; url: string }
  | { kind: 'command'; site: string; command: string }
  | { kind: 'problem'; message: string }

const sites: [string, string][] = [
  ['x.com', 'X'], ['twitter.com', 'X'], ['loom.com', 'Loom'], ['vimeo.com', 'Vimeo'],
  ['twitch.tv', 'Twitch'], ['tiktok.com', 'TikTok'], ['instagram.com', 'Instagram'],
]
const within = (host: string, domain: string) => host === domain || host.endsWith(`.${domain}`)

/** Quotes a link for a terminal. Percent encoding keeps bash, zsh and PowerShell from reading it as code. */
function shellCommand(url: string) {
  // A stray % could name a variable in the old Windows prompt, so only real escapes stay.
  const safe = url.replace(/["'$`\\!]|%(?![\da-f]{2})/gi, char => `%${char.charCodeAt(0).toString(16).toUpperCase()}`)
  return `npx aurascribe transcribe "${safe}"`
}

function videoId(url: URL, host: string) {
  const [first = '', second = ''] = url.pathname.split('/').filter(Boolean)
  const id = within(host, 'youtu.be') ? first
    : ['shorts', 'live', 'embed'].includes(first) ? second : url.searchParams.get('v') ?? ''
  return /^[\w-]{11}$/.test(id) ? id : ''
}

/** Decides what a pasted link needs: Gemini alone, the command line tool, or a file. */
export function readLink(text: string): Link {
  const typed = text.trim()
  const unreadable: Link = { kind: 'problem', message: 'Paste a full link, such as https://www.youtube.com/watch?v=…' }
  if (!typed || /\s/.test(typed)) return unreadable
  let url: URL
  try {
    url = new URL(/^[a-z][a-z\d+.-]*:/i.test(typed) ? typed : `https://${typed}`)
  } catch {
    return unreadable
  }
  if (!/^https?:$/.test(url.protocol) || !url.hostname.includes('.')) return unreadable
  if (url.username || url.password) return { kind: 'problem', message: 'This link contains a password. Remove it and paste the link again.' }
  const host = url.hostname.toLowerCase()
  if (['youtube.com', 'youtu.be', 'youtube-nocookie.com'].some(domain => within(host, domain))) {
    const id = videoId(url, host)
    return id ? { kind: 'video', id, url: `https://www.youtube.com/watch?v=${id}` }
      : { kind: 'problem', message: 'Open one YouTube video and paste its link. Channels and playlists hold many.' }
  }
  if (/^\/i\/spaces\//.test(url.pathname) && (within(host, 'x.com') || within(host, 'twitter.com'))) {
    return { kind: 'problem', message: 'For a recorded X Space, use Choose a file with a recording you have permission to use.' }
  }
  const site = sites.find(([domain]) => within(host, domain))?.[1] ?? 'This site'
  return { kind: 'command', site, command: shellCommand(url.href) }
}
