import { Icon } from './Icon'
import { speakerColor } from './voice'

/** Everyone in the recording. Editing a name here changes it everywhere. */
export function Roster({ names, rename, busy }: {
  names: string[]
  rename: (from: string, to: string) => void
  busy: boolean
}) {
  return <ul className="roster" aria-label="Speakers">
    {names.map((name, i) => <li key={name} style={{ color: speakerColor(i) }}>
      <Icon name="person" />
      <input aria-label={`Rename ${name}`} defaultValue={name} disabled={busy} maxLength={80} spellCheck={false}
        onBlur={event => {
          const next = event.target.value.trim()
          if (next && next !== name) rename(name, next)
          else event.target.value = name
        }}
        onKeyDown={event => {
          if (event.key === 'Escape') event.currentTarget.value = name
          if (event.key === 'Escape' || (event.key === 'Enter' && !event.nativeEvent.isComposing)) event.currentTarget.blur()
        }} />
    </li>)}
  </ul>
}
