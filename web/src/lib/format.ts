import type { Lyrics, PartSection, TimedLine, Transcript, TranscribedChunk, Turn } from './types'

const clean = (s: string) => s.replaceAll('\u2014', ' - ')
const singleLine = (s: string) => clean(s).trim().replace(/\s+/g, ' ')
const pad = (value: number, width = 2) => String(Math.floor(value)).padStart(width, '0')

export function cleanSpeaker(name: string) {
  return clean(name.trim().replace(/\s+/g, ' ').replace(/[*_[\]<>`\\|~]/g, '')).trim()
}

export function distinctTerms(terms: string[]) {
  const seen = new Set<string>()
  return terms.map(t => t.trim()).filter(t => {
    const key = t.toLowerCase()
    if (!key || seen.has(key)) return false
    seen.add(key)
    return true
  })
}

function filenameTitle(title: string) {
  const encoder = new TextEncoder()
  let size = 0, name = ''
  for (const char of clean(title).replace(/[/\\\p{Cc}]/gu, '-')) {
    if (size >= 200) break
    name += char
    size += encoder.encode(char).length
  }
  return name.trim().replace(/^\.+|\.+$/g, '').trim() || 'Recording'
}

export function defaultTranscriptFilename(title: string, ext = 'md') {
  return `${filenameTitle(title)} Transcript.${ext}`
}

export function defaultLyricsFilename(title: string, ext = 'md') {
  return `${filenameTitle(title)}${ext === 'lrc' ? '' : ' Lyrics'}.${ext}`
}

export function defaultAudioFilename(title: string) {
  return `${filenameTitle(title)} Audio.mp3`
}

function milliseconds(stamp?: string) {
  if (!stamp) return
  const match = /^(?:(\d+):)?(\d+):(\d+)(?:[.,](\d*))?$/.exec(stamp.trim())
  if (!match || (match[1] && +match[2] >= 60) || +match[3] >= 60) return
  const seconds = (Number(match[1] || 0) * 60 + Number(match[2])) * 60 + Number(match[3])
  const ms = seconds * 1000 + Number((match[4] || '').slice(0, 3).padEnd(3, '0'))
  return Number.isSafeInteger(ms) ? ms : undefined
}

export function timestampSeconds(stamp?: string) {
  return (milliseconds(stamp) ?? 0) / 1000
}

function hms(seconds: number) {
  return `${pad(seconds / 3600)}:${pad(seconds / 60 % 60)}:${pad(seconds % 60)}`
}

export function turnStamp(ms: number, unshifted = false) {
  const hours = Math.floor(ms / 3600000)
  const minutes = Math.floor(ms / 60000)
  const prefix = !unshifted && hours ? `${hours}:${pad(minutes % 60)}` : pad(minutes)
  return `${prefix}:${pad(ms / 1000 % 60)}${unshifted || ms % 1000 ? '.' + pad(ms % 1000, 3) : ''}`
}

function groupTurns(turns: Turn[]) {
  const grouped: Turn[] = []
  for (const turn of turns) {
    const text = clean(turn.text).trim()
    if (!text) continue
    const last = grouped.at(-1)
    if (last?.speaker === turn.speaker) {
      last.text += ` ${text}`
      if (turn.end) last.end = turn.end
    } else grouped.push({ ...turn, text })
  }
  return grouped
}

export function buildTranscript(
  title: string, source: string, chunks: TranscribedChunk[], speakers: string[] = [],
  renames: Record<string, string> = {},
): Transcript {
  const roster = distinctTerms(speakers.map(cleanSpeaker))
  const ordered = chunks.toSorted((a, b) => a.offsetSeconds - b.offsetSeconds)
  const result: Transcript = {
    title: clean(title), source: clean(source), model: [...new Set(ordered.map(c => c.model))].join(', '),
    candidate_speakers: roster, parts: [], high_confidence: 0, medium_confidence: 0, unconfirmed: 0,
    captions: [],
  }
  for (const [index, chunk] of ordered.entries()) {
    const part = index + 1
    const names = new Map<string, string>()
    const legend: PartSection['speaker_map'] = []
    for (const raw of [...new Set(chunk.turns.map(t => t.speaker))].sort()) {
      const label = cleanSpeaker(raw) || 'Speaker 1'
      const mapped = Object.hasOwn(chunk.names, raw) ? chunk.names[raw] : ''
      const confirmed = roster.includes(mapped)
      const likely = mapped.startsWith('Likely ') && roster.includes(mapped.slice(7))
      const suffix = ordered.length > 1 && !confirmed ? ` (Part ${part})` : ''
      const fallback = roster.length ? `${label} (unconfirmed)` : label
      const original = (confirmed || likely ? mapped : fallback) + suffix
      const rename = Object.hasOwn(renames, original) ? cleanSpeaker(renames[original]) : ''
      const name = rename || original
      names.set(raw, name)
      if (roster.length || rename) legend.push([label, name])
      if (roster.length) {
        if (confirmed || rename) result.high_confidence++
        else if (likely) result.medium_confidence++
        else result.unconfirmed++
      }
    }
    const spans = chunk.turns.map(t => ({ ...t, speaker: names.get(t.speaker)!, text: clean(t.text) }))
    const turns = groupTurns(spans)
    const offset = chunk.offsetSeconds
    if (offset && spans.length && !spans[0].start && !spans[0].end) spans[0].start = hms(offset)
    result.captions!.push(...spans)
    const last = turns.reduce((end, t) => Math.max(end, Math.ceil(timestampSeconds(t.end))), 0)
    const until = ordered[index + 1]?.offsetSeconds ?? (last > offset ? last : offset + 840)
    result.parts.push({
      part_number: part, time_range: `${hms(offset)} - ${hms(until)}`, speaker_map: legend, turns,
    })
  }
  return result
}

export function renderNamedTranscript(t: Transcript, timestamps = false) {
  const count = Math.max(1, t.parts.length)
  const roster = t.candidate_speakers
  let md = `# ${t.title} - Named Transcript\n\n- **Source:** ${t.source}\n`
  if (roster.length) md += `- **Speakers / Roster:** ${roster.join(', ')}\n`
  if (count > 1) md += `- **Segments:** ${count} x 14-minute segments\n`
  md += `- **Transcription:** \`${t.model}\``
  if (roster.length) {
    md += ` | **Speaker attribution:** Transcript-based matching against ${roster.length} candidate speakers\n`
    if (t.high_confidence + t.medium_confidence + t.unconfirmed) {
      md += `- **Attribution coverage:** ${t.high_confidence} high-confidence, ${t.medium_confidence} medium-confidence (\`Likely ...\`), ${t.unconfirmed} unconfirmed speaker slots across ${count} ${count === 1 ? 'part' : 'parts'}\n`
    }
  } else md += ' (speaker-diarized, consecutive turns grouped)\n'
  md += '\n---\n\n'
  for (const part of t.parts) {
    if (count > 1) md += `## Part ${part.part_number} (${part.time_range})\n\n`
    if (part.speaker_map.length) {
      const legend = part.speaker_map.map(([label, name]) => `${label} -> ${name}`).join(' | ')
      md += `> **Speakers${count > 1 ? ` in Part ${part.part_number}` : ''}:** ${legend}\n\n`
    }
    for (const turn of groupTurns(part.turns)) {
      md += timestamps && turn.start && turn.end
        ? `**${turn.speaker}** \`[${turn.start} - ${turn.end}]\`: ${turn.text}\n\n`
        : `**${turn.speaker}:** ${turn.text}\n\n`
    }
  }
  return clean(md.trimEnd()) + '\n'
}

function prose(t: Transcript) {
  return groupTurns(t.parts.flatMap(part => part.turns))
}

export function renderText(t: Transcript, timestamps = false) {
  return clean(prose(t).map(({ speaker, text, start, end }) => {
    const stamp = timestamps && start && end ? `[${start} - ${end}] ` : ''
    return `${stamp}${speaker}: ${text}`
  }).join('\n\n').trimEnd()) + '\n'
}

export function renderJson(t: Transcript) {
  const turns = prose(t).map(({ end, speaker, start, text }) => ({ end, speaker, start, text }))
  return clean(JSON.stringify({ model: t.model, source: t.source, title: t.title, turns }, null, 2))
}

function captions(t: Transcript) {
  const spans = t.captions ?? t.parts.flatMap(part => part.turns)
  const cues: { start_ms: number; end_ms: number; text: string }[] = []
  const starts = spans.map(turn => milliseconds(turn.start))
  let cursor = 0
  let estimate: { group: number; until: number } | undefined
  for (const [index, turn] of spans.entries()) {
    if (!turn.text.trim()) continue
    const words = clean(turn.text).trim().split(/\s+/)
    let end = milliseconds(turn.end)
    let start = starts[index] ?? Math.max(cursor, (end ?? 0) - 5000)
    if (end === undefined || end <= start) {
      const group = start
      if (estimate?.group === group) start = estimate.until
      let next = index + 1
      while (next < starts.length && (starts[next] ?? 0) <= start) next++
      const span = next < starts.length ? Math.floor((starts[next]! - start) / (next - index)) : 5000
      end = start + Math.min(5000, Math.max(1, span))
      estimate = { group, until: end }
    } else estimate = undefined
    const duration = end - start
    const count = Math.min(words.length, duration, Math.max(Math.ceil(words.length / 12), Math.ceil(duration / 6000)))
    const at = (i: number) => start + Math.floor(duration * i / count)
    for (let i = 0; i < count; i++) {
      const text = words.slice(words.length * i / count, words.length * (i + 1) / count).join(' ')
      cues.push({ start_ms: at(i), end_ms: at(i + 1), text: `${singleLine(turn.speaker)}: ${text}` })
    }
    cursor = Math.max(cursor, end)
  }
  return cues.sort((a, b) => a.start_ms - b.start_ms)
}

function subtitles(cues: { start_ms: number; end_ms: number; text: string }[], vtt = false) {
  const stamp = (ms: number) => hms(ms / 1000) + (vtt ? '.' : ',') + pad(ms % 1000, 3)
  let out = vtt ? 'WEBVTT\n\n' : ''
  for (const [i, cue] of cues.entries()) {
    if (!vtt) out += `${i + 1}\n`
    const text = vtt ? cue.text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;') : cue.text
    out += `${stamp(cue.start_ms)} --> ${stamp(cue.end_ms)}\n${text}\n\n`
  }
  return clean(out)
}

export function renderVtt(t: Transcript) {
  return subtitles(captions(t), true)
}

export function renderSrt(t: Transcript | Lyrics) {
  return subtitles('sections' in t ? requireTimings(t) : captions(t))
}

export function mergeLyrics(chunks: Lyrics[]): Lyrics {
  if (!chunks.some(chunk => chunk.sections.some(section => section.lines.length))) {
    throw new Error('No sung lyrics detected.')
  }
  const sections = chunks.flatMap(chunk => chunk.sections)
  const lines = chunks.flatMap(timedLines)
  const complete = lines.length === sections.reduce((n, section) => n + section.lines.length, 0)
  return { ...chunks[0], sections, words: chunks.flatMap(chunk => chunk.words), aligned: complete ? lines : [] }
}

export function renderLyricsMarkdown(song: Lyrics) {
  let md = `# ${singleLine(song.title)} - Lyrics\n\n- **BPM:** ${song.bpm}\n- **Key:** ${song.key}\n- **Mood:** ${song.mood}\n\n---\n`
  for (const { label, lines } of song.sections) {
    md += `\n[${label}]\n`
    if (lines.length) md += `\n${lines.join('  \n')}\n`
  }
  return clean(md)
}

function tokens(text: string) {
  const separated = text.replace(/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]/gu, ' $& ')
  return separated.split(/\s+/).map(word => word.replace(/[^\p{L}\p{N}]/gu, '').toLowerCase()).filter(Boolean)
}

export function timedLines(song: Lyrics): TimedLine[] {
  if (song.aligned) return song.aligned
  const lines = song.sections.flatMap(s => s.lines.map(text => ({ section: s.label, text })))
  const lyrics = lines.flatMap(({ text }, line) => tokens(text).map(token => ({ line, token })))
  const audio = song.words.flatMap(word => tokens(word.text).map(token => ({ word, token })))
  const n = audio.length
  if (!n || lyrics.length * n > 32_000_000) return []
  // Maximize matched tokens first, then the number of lines with a real timestamp.
  // Track both cases because matching an echo on an already covered line earns no bonus.
  const weight = lines.length + 1
  const actions = new Uint8Array(lyrics.length * n)
  const score = [new Uint32Array(n + 1), new Uint32Array(n + 1)]
  const match = 1, skipWord = 2
  for (let i = lyrics.length - 1; i >= 0; i--) {
    const continues = lyrics[i].line === lyrics[i + 1]?.line
    let diagonal = 0
    for (let j = n - 1; j >= 0; j--) {
      const fresh = score[0][j]
      const covered = continues ? score[1][j] : fresh
      const same = lyrics[i].token === audio[j].token
      for (let state = 0; state < 2; state++) {
        const below = state ? covered : fresh
        const right = score[state][j + 1]
        const take = same ? diagonal + weight + 1 - state : -1
        const best = Math.max(take, below, right)
        const action = best === take ? match : right > below ? skipWord : 0
        actions[i * n + j] |= action << (2 * state)
        score[state][j] = best
      }
      diagonal = covered
    }
  }
  const spans: TimedLine[] = []
  for (let i = 0, j = 0; i < lyrics.length && j < n;) {
    const { line } = lyrics[i]
    const { word } = audio[j]
    const action = (actions[i * n + j] >> (spans[line] ? 2 : 0)) & 3
    if (action === match) {
      const span = spans[line] ??= { ...lines[line], start_ms: word.start_ms, end_ms: word.end_ms }
      span.end_ms = Math.max(span.end_ms, word.end_ms)
      i++
      j++
    } else if (action === skipWord) j++
    else i++
  }
  return lines.every((_, i) => spans[i] && spans[i].end_ms > spans[i].start_ms &&
    (!i || spans[i].start_ms >= spans[i - 1].start_ms)) ? spans : []
}

function requireTimings(song: Lyrics) {
  const lines = timedLines(song)
  if (!lines.length) throw new Error('Missing lyric timings. Download Markdown instead.')
  return lines
}

export function renderLrc(song: Lyrics) {
  return requireTimings(song).map(({ text, start_ms: ms }) =>
    `[${pad(ms / 60000)}:${pad(ms / 1000 % 60)}.${pad(ms / 10 % 100)}] ${clean(text)}\n`).join('')
}
