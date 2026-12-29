import { Icon } from './Icon'

const storageKey = 'aurascribe:starPromptDone'
export const repoUrl = 'https://github.com/aunysillyme-dev/aurascribe'

export function hasSeenStarPrompt(): boolean {
  try {
    return localStorage.getItem(storageKey) === '1'
  } catch {
    return true
  }
}

export function markStarPromptSeen(): void {
  try {
    localStorage.setItem(storageKey, '1')
  } catch {
    // Ignore restricted storage environments.
  }
}

export function StarToast({ open, onClose }: { open: boolean; onClose: () => void }) {
  if (!open) return null
  function dismiss() {
    markStarPromptSeen()
    onClose()
  }
  return <aside className="star-toast" aria-label="Support AuraScribe">
    <p><strong>Saved you time?</strong> A GitHub star helps more people discover AuraScribe.</p>
    <div className="actions">
      <a className="primary" href={repoUrl} target="_blank" rel="noopener noreferrer" onClick={dismiss}>
        <Icon name="star" />Star on GitHub
      </a>
      <button type="button" className="plain" onClick={dismiss}>Not now</button>
    </div>
  </aside>
}
