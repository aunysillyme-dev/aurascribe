import type { Turn } from './types'

const introduction = '(?:^| )(?:i am|im|my name is|my names|soy|me llamo|mi nombre es|je suis|je mappelle|ich bin|ich heiße|mein name ist|eu sou|meu nome é|sono|mi chiamo|我是|我叫|私は|저는) ?'
const role = '(?:(?:your|the|a|host|dr|doctor|professor|mr|mrs|ms) ){0,2}'
const unspaced = /[\u3040-\ud7af]/

/** Lowercase words separated by single spaces, without punctuation. */
const plain = (text: string) =>
  text.toLowerCase().replace(/['\u2019]/g, '').replace(/[^\p{L}\p{N}]+/gu, ' ').trim()

/** Says whether a voice introduces itself, or answers when another voice calls the name. */
function proof(turns: Turn[], label: string, names: string[], name: string, quote: string) {
  const others = new Set(names.filter(n => n !== name).flatMap(n => n.split(' ')))
  // Part of a name counts only when no other candidate shares it.
  const keys = [name, ...name.split(' ').filter(word => [...word].length > 1 && !others.has(word))].filter(Boolean)
  if (!keys.some(key => ` ${quote} `.includes(` ${key} `) || (unspaced.test(key) && quote.includes(key)))) return ''
  const own = new RegExp(`${introduction}${role}(?:${keys.join('|')})`, 'u')
  let result = ''
  for (const [i, turn] of turns.entries()) {
    if (!plain(turn.text).includes(quote)) continue
    if (turn.speaker === label) {
      if (own.test(quote)) return 'own'
    } else if (turns.slice(i).find(t => t.speaker !== turn.speaker)?.speaker === label) {
      result = 'answers'
    }
  }
  return result
}

/**
 * Keeps a name only when the transcript contains its proof. A voice that says its own name is
 * confirmed and one that answers to a name is likely. Everyone else stays unconfirmed, because
 * a wrong name is worse than none.
 */
export function provenSpeakers(turns: Turn[], names: string[], claims: Record<string, unknown>) {
  const words = names.map(plain)
  const proven = new Map<string, { name: string; own: boolean }>()
  for (const [label, claim] of Object.entries(claims)) {
    const { name, quote } = (claim ?? {}) as { name?: unknown; quote?: unknown }
    const index = names.indexOf(name as string)
    if (index < 0 || typeof quote !== 'string') continue
    const found = proof(turns, label, words, words[index], plain(quote))
    if (found) proven.set(label, { name: names[index], own: found === 'own' })
  }
  const used = [...proven.values()].map(p => p.name)
  return Object.fromEntries(Object.keys(claims).map(label => {
    const match = proven.get(label)
    // Two voices cannot share one name.
    if (!match || used.filter(name => name === match.name).length > 1) return [label, `${label} (unconfirmed)`]
    return [label, match.own ? match.name : `Likely ${match.name}`]
  }))
}
