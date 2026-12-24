import { Copy } from './Actions'
import { faqs } from './faq'

const repo = 'https://github.com/aunysillyme-dev/aurascribe'
const sources = {
  'X Spaces': 'https://x.com/i/spaces/SPACE_ID',
  YouTube: 'https://www.youtube.com/watch?v=VIDEO_ID',
  Loom: 'https://www.loom.com/share/VIDEO_ID',
  Vimeo: 'https://vimeo.com/VIDEO_ID',
  'Podcast RSS': 'https://example.org/episode.mp3',
}
const installers = {
  'macOS / Linux': 'curl -fsSL https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.sh | bash',
  'Windows (PowerShell)': 'irm https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.ps1 | iex',
  'npm (macOS / Linux / Windows)': 'npx aurascribe --help',
}
const plugins = {
  'Claude Code': 'claude', Antigravity: 'antigravity', 'OpenAI Codex': 'openai', Hermes: 'hermes',
}

export function Help() {
  return <footer>
    <section id="cli" aria-labelledby="cli-title">
      <h2 id="cli-title">Transcribe a link with the CLI</h2>
      <p>Install the standalone Rust binary or run with Node.js 18+. Install FFmpeg and yt-dlp, set <code>GEMINI_API_KEY</code> in your terminal, then pass any local file or supported URL. For podcast RSS, copy an episode’s audio enclosure URL, not the feed itself.</p>
      <details>
        <summary>Install the standalone CLI (macOS, Linux, Windows)</summary>
        {Object.entries(installers).map(([name, command]) => <div className="command" key={name}>
          <code>{command}</code>
          <Copy label={`Copy ${name} install`} text={command} />
        </div>)}
      </details>
      <details>
        <summary>Commands for X Spaces, YouTube, Loom, Vimeo and podcast RSS</summary>
        {Object.entries(sources).map(([name, url]) => {
          const command = `npx aurascribe transcribe "${url}"`
          return <div className="command" key={name}>
            <code>{command}</code>
            <Copy label={`Copy ${name} command`} text={command} />
          </div>
        })}
      </details>
      <details id="setup">
        <summary>Set up an agent or GitHub Actions</summary>
        <p><a href={`${repo}/blob/main/docs/install.md`}>Install AuraScribe</a>, then register <code>aurascribe mcp</code> as a stdio server. Launch your client with <code>GEMINI_API_KEY</code> set.</p>
        <ul>
          {Object.entries(plugins).map(([name, plugin]) => <li key={name}>
            <a href={`${repo}/tree/main/plugins/${plugin}`}>{name} setup</a>
          </li>)}
          <li><a href={`${repo}#ai-agent-plugins`}>GitHub Actions workflow steps</a></li>
        </ul>
        <Copy label="Copy MCP command" text="npx aurascribe mcp" />
      </details>
    </section>
    <section aria-labelledby="questions-title">
      <h2 id="questions-title">Common questions</h2>
      {faqs.map(({ question, answer }) => <details key={question}>
        <summary>{question}</summary>
        <p>{answer}</p>
      </details>)}
    </section>
    <div className="actions">
      <a href={repo}>AuraScribe on GitHub</a>
      <a href="/third-party-notices.txt">Third-party notices</a>
    </div>
  </footer>
}
