import { repoUrl } from './StarToast'
import { Copy } from './Actions'
import { faqs } from './faq'

const sources = {
  'X Spaces': 'https://x.com/i/spaces/SPACE_ID',
  YouTube: 'https://www.youtube.com/watch?v=VIDEO_ID',
  Loom: 'https://www.loom.com/share/VIDEO_ID',
  Vimeo: 'https://vimeo.com/VIDEO_ID',
  'Podcast RSS': 'https://example.org/episode.mp3',
}
const installers = {
  'macOS / Linux': 'curl -fsSL https://aurascribe.aunysillyme.dev/install.sh | bash',
  'Windows (PowerShell)': 'irm https://aurascribe.aunysillyme.dev/install.ps1 | iex',
  'Any system, with Node.js': 'npx aurascribe --help',
}
const plugins = {
  'Claude Code': 'claude', Antigravity: 'antigravity', 'OpenAI Codex': 'openai', Hermes: 'hermes',
}

function Command({ name, command }: { name: string; command: string }) {
  return <div className="command">
    <span>{name}</span>
    <code>{command}</code>
    <Copy label="Copy" spoken={`Copy ${name} command`} text={command} />
  </div>
}

export function Help() {
  return <footer>
    <section id="cli" aria-labelledby="cli-title">
      <h2 id="cli-title">Working from a link, or an agent?</h2>
      <p>The command line takes X Spaces, YouTube, Loom, Vimeo and podcast feeds. The MCP server gives the same tools to Claude Code, Codex, Antigravity and Hermes.</p>
      <details>
        <summary>Install the command line tool</summary>
        <p>Use the standalone binary, or npx with Node.js 18 or newer. You also need FFmpeg and yt-dlp, and <code>GEMINI_API_KEY</code> set in your terminal.</p>
        {Object.entries(installers).map(([name, command]) => <Command key={name} name={name} command={command} />)}
      </details>
      <details>
        <summary>Commands for each kind of link</summary>
        <p>For a podcast, copy the episode’s audio link, not the feed itself.</p>
        {Object.entries(sources).map(([name, url]) =>
          <Command key={name} name={name} command={`npx aurascribe transcribe "${url}"`} />)}
      </details>
      <details id="setup">
        <summary>Set up an agent or GitHub Actions</summary>
        <p><a href={`${repoUrl}/blob/main/docs/install.md`}>Install AuraScribe</a>, then register <code>aurascribe mcp</code> as a stdio server. Launch your client with <code>GEMINI_API_KEY</code> set.</p>
        <ul>
          {Object.entries(plugins).map(([name, plugin]) => <li key={name}>
            <a href={`${repoUrl}/tree/main/plugins/${plugin}`}>{name} setup</a>
          </li>)}
          <li><a href={`${repoUrl}#ai-agent-plugins`}>GitHub Actions workflow steps</a></li>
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
    <div className="links">
      <a href={repoUrl}>AuraScribe on GitHub</a>
      <a href="/third-party-notices.txt">Third-party notices</a>
    </div>
  </footer>
}
