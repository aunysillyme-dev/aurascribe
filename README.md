<p align="center"><b>English</b> | <a href="docs/README.zh-CN.md">简体中文</a></p>

# AuraScribe

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/readme/wordmark-light.svg">
  <img alt="AuraScribe" src="docs/readme/wordmark-dark.svg" width="960" height="96">
</picture>

[![CI](https://img.shields.io/github/actions/workflow/status/aunysillyme-dev/aurascribe/ci.yml?branch=main&style=flat-square&label=CI&labelColor=0E1712&color=0E1712&logo=githubactions&logoColor=3DF07A)](https://github.com/aunysillyme-dev/aurascribe/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-0E1712?style=flat-square&labelColor=0E1712&color=0E1712&logo=opensourceinitiative&logoColor=3DF07A)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-single%20binary-0E1712?style=flat-square&labelColor=0E1712&color=0E1712&logo=rust&logoColor=3DF07A)](Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP-stdio%20server-0E1712?style=flat-square&labelColor=0E1712&color=0E1712&logo=modelcontextprotocol&logoColor=3DF07A)](docs/mcp.md)
[![npm](https://img.shields.io/npm/v/aurascribe?style=flat-square&label=npm&labelColor=0E1712&color=0E1712&logo=npm&logoColor=3DF07A)](https://www.npmjs.com/package/aurascribe)
[![Release](https://img.shields.io/github/v/release/aunysillyme-dev/aurascribe?style=flat-square&label=release&labelColor=0E1712&color=0E1712&logo=github&logoColor=3DF07A)](https://github.com/aunysillyme-dev/aurascribe/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/aunysillyme-dev/aurascribe/total?style=flat-square&label=downloads&labelColor=0E1712&color=0E1712&logo=github&logoColor=3DF07A)](https://github.com/aunysillyme-dev/aurascribe/releases)
[![Open in Codespaces](https://img.shields.io/badge/codespaces-try%20now-0E1712?style=flat-square&labelColor=0E1712&color=0E1712&logo=github&logoColor=3DF07A)](https://codespaces.new/aunysillyme-dev/aurascribe?quickstart=1)

**One fast, open-source tool for speaker-named transcripts, synced song lyrics, audio Q&A, and local SQLite search.** Drop any audio, video, YouTube link, or X Space and work in your browser, terminal (macOS, Linux, Windows), or MCP client with your own Gemini API key.

[Open Web App (Try Sample)](https://aurascribe.aunysillyme.dev) · [Install CLI](#install) · [Song Lyrics](#song-lyrics) · [AI Agent Plugins](#ai-agent-plugins) · [Caption Formats](docs/formats.md)

<p align="center">
  <img src="docs/screenshots/web-speech.png" alt="AuraScribe web app showing a speaker-named transcript with live 3D audio spectrum, one-click exports, and playback dock" width="880">
</p>

## Why AuraScribe

I kept switching between local Whisper scripts for files, paid transcription apps for speaker labels, and separate tools for synced `.lrc` song lyrics. AuraScribe puts all three in one free, open-source browser app, single Rust binary, and MCP server using your own Gemini API key, with local SQLite search and zero accounts or subscriptions.

| Capability | AuraScribe | Whisper CLI | Paid cloud apps | Manual LRC / SRT tools |
| --- | --- | --- | --- | --- |
| **Free, open source, BYO key** | Yes (MIT) | Yes | Subscription | Varies |
| **Speaker diarization + custom vocab** | Up to 1,000 terms | Extra pipeline | Yes | Manual |
| **YouTube, X Spaces, Loom, podcasts** | Built-in (`yt-dlp`) | Separate download | Upload only | Separate download |
| **Synced song lyrics (`.lrc` / `.srt`)** | Automatic + BPM/key | Manual alignment | Rarely | Manual timing |
| **Local hybrid search (FTS5 + vectors)** | Built-in SQLite | External DB | Cloud lock-in | None |
| **Browser app + CLI + MCP server** | All three | CLI only | Web only | Desktop / web |

| Synced song lyrics (`.lrc`, `.srt`, click-to-seek) | Instant transcript & speaker search |
| :---: | :---: |
| <img src="docs/screenshots/web-lyrics.png" alt="AuraScribe synced song lyrics with BPM, key, mood, and active line highlight"> | <img src="docs/screenshots/web-search.png" alt="AuraScribe transcript search with highlighted SQLite match and speaker jump"> |

### Try in 10 seconds (Browser)

Open **[aurascribe.aunysillyme.dev](https://aurascribe.aunysillyme.dev)** and click **Try sample** to test speaker renaming, search, and synced lyrics immediately with no API key. Add your Gemini API key when ready to process your own files directly from your browser.

### Try in your terminal (macOS, Linux, Windows)

```bash
npx aurascribe transcribe interview.mp4 --speakers "Host Name,Guest Name" --out transcript.md
```

Or install the standalone Rust binary directly:

```bash
# macOS and Linux
curl -fsSL https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.sh | bash
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.ps1 | iex
```

**For agents:** Read [llms.txt](llms.txt), [AGENTS.md](AGENTS.md), or launch the embedded stdio MCP server with `aurascribe mcp`.

<p align="center">
  <img src="docs/aurascribe-trailer.gif" alt="AuraScribe transcribing an X Space into speaker-named Markdown and searching it in milliseconds" width="880">
</p>

<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="what-aurascribe-transcribes"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-01-light.svg"><img alt="01 / What AuraScribe transcribes" src="docs/readme/section-01.svg" width="550" height="40"></picture>


Transcribe a local file, direct media URL or supported replay. Add language hints such as `--language en,es` for a multilingual conversation.

| Source type | Supported formats & platforms | How AuraScribe handles it |
| --- | --- | --- |
| **Audio files** | MP3, WAV, M4A, AAC, FLAC, OGG, OPUS, AIFF | Files over 12 MiB or 14 minutes are split into parts |
| **Video files** | MP4, MOV, MKV, WEBM, AVI, M4V | Extracts 16 kHz mono speech audio via `ffmpeg` and chunks automatically |
| **YouTube & web video** | YouTube, Loom, Vimeo, Twitch VODs, X video, TikTok | Pulls audio via `yt-dlp` when installed on your machine |
| **X Spaces** | Public replay links supported by your downloader | Use `--speakers` to supply candidate names |
| **Podcasts & direct URLs** | Direct podcast episode URLs, direct CDN audio/video links | Downloads audio directly into temporary storage and cleans up per chunk |
| **Meetings & voice notes** | Zoom/Meet/Teams/Riverside recordings, iPhone Voice Memos, WhatsApp/Telegram `.ogg`/`.opus` | Transcribes recorded files and downloadable links with speaker labels |

See [docs/formats.md](docs/formats.md) for full format notes and vocabulary options.


<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="install"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-02-light.svg"><img alt="02 / Install" src="docs/readme/section-02.svg" width="550" height="40"></picture>


1. Install `aurascribe` using `npx aurascribe`, the macOS/Linux script (`install.sh`), the Windows PowerShell script (`install.ps1`), or Cargo (`cargo install --locked --path crates/aurascribe-cli`).
2. Export your own Gemini API key (free tier or paid from Google AI Studio):
   ```bash
   export GEMINI_API_KEY="your-key"
   ```
3. Run your first transcription:
   ```bash
   aurascribe transcribe interview.mp4 --speakers "Host Name,Guest Name" --out transcript.md
   ```

AuraScribe runs with your own `GEMINI_API_KEY` and writes no telemetry. Full install flags, Windows PowerShell setup, and `ffmpeg` / `yt-dlp` notes live in [docs/install.md](docs/install.md).


<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="what-you-get"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-03-light.svg"><img alt="03 / What you get" src="docs/readme/section-03.svg" width="550" height="40"></picture>


| Component | What it does for you |
| --- | --- |
| **Chunked Diarization Engine** | Splits long recordings into parts and labels speakers independently in each part |
| **Custom Vocabulary Biasing** | Reserves space for speaker names first, then adds vocabulary within a combined 1,000-term limit |
| **Speaker Naming & Turn Grouping** | Suggests names from your list, groups consecutive speech and marks uncertain matches for review |
| **Song lyrics (`lyrics`)** | Gives you a structured lyric sheet, a synced LRC file or one SRT cue per sung line |
| **Audio Understanding (`analyze`)** | Calls `gemini-4-hydrogen` directly on audio for tone, emotion, emphasis, and targeted Q&A |
| **Compact Hybrid Search (`search`)** | Stores speaker-labeled turns in a portable SQLite database with FTS5 + 768-dim `gemini-embedding-001` cosine search |
| **Embedded MCP Server (`mcp`)** | Exposes 5 structured tools over stdio for Claude Code, OpenAI Codex, Hermes, and Google Antigravity |

> [!TIP]
> Choose **Open in Codespaces** and wait for the container to build AuraScribe and install FFmpeg and yt-dlp. Add `GEMINI_API_KEY` as a Codespaces secret for transcription.

```mermaid
flowchart LR
    In["Audio / Video / URL / X Space"] --> Chunk["Auto 14m Mono Chunker"]
    Chunk --> ASR["Parallel Gemini Transcribe 1 + 1,000-term Vocab"]
    ASR --> Attr["Speaker Attribution + Turn Grouping"]
    Attr --> MD["Markdown / SRT / WebVTT / JSON"]
    Attr --> DB["SQLite FTS5 + 768d Embeddings"]
    DB --> MCP["Embedded stdio MCP Server"]
```


<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="commands"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-04-light.svg"><img alt="04 / Commands" src="docs/readme/section-04.svg" width="550" height="40"></picture>


- **Transcribe audio, video, or URLs (`aurascribe transcribe`):**
  ```bash
  aurascribe transcribe https://x.com/i/spaces/SPACE_ID --index archive.db --save-audio
  ```
- **Smart mode with custom vocabulary (`--mode smart --vocab`):**
  ```bash
  aurascribe transcribe call.m4a --mode smart --vocab jargon.txt --speakers "Alex,Sam" --out call.md
  ```
- **Analyze tone or ask questions over audio (`aurascribe analyze`):**
  ```bash
  aurascribe analyze pitch.wav "Where did the speaker hesitate or emphasize pricing?"
  ```
- **Search a transcript index (`aurascribe search`):**
  ```bash
  aurascribe search archive.db "launch timeline" --speaker "Alex" --top-k 6 --json
  ```
- **Start the stdio MCP server (`aurascribe mcp`):**
  ```bash
  aurascribe mcp
  ```

### Song lyrics

```bash
aurascribe lyrics Lantern.wav
aurascribe lyrics Lantern.wav --format lrc --save-audio
aurascribe lyrics Lantern.wav --format srt --out captions.srt
aurascribe lyrics Lantern.wav --model gemini-3.5-flash --out -
```

The first command writes `Lantern Lyrics.md` with estimated BPM, key and mood. The sheet uses `[Intro]`, `[Verse 1]`, `[Verse 2]`, `[Pre-Chorus]`, `[Chorus]`, `[Bridge]` and `[Outro]` where sung. Backing vocals appear in parentheses.

Choose `--format lrc` for `Lantern.lrc` with lines like `[00:01.20] One lantern`, or `--format srt` for `Lantern Lyrics.srt`. Use `--out` for a file or directory and `--out -` for stdout. `--save-audio` adds `Lantern Audio.mp3` at 128 kbps. Automatic names get a numbered suffix on reruns. Supply a file path after the flag to name or replace the MP3 yourself.

`--model` defaults to `gemini-4-hydrogen` with `gemini-3.5-flash` fallback when unavailable. LRC and SRT also send each sung part to `gemini-transcribe-1` for word timestamps. The first and last matching words anchor each line. If a line has no match, use `--format md` for the untimed sheet. For MCP, call [`transcribe_lyrics`](docs/mcp.md#transcribe-lyrics).


<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="ai-agent-plugins"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-05-light.svg"><img alt="05 / AI agent plugins" src="docs/readme/section-05.svg" width="550" height="40"></picture>


AuraScribe ships thin plugin packages for four AI agent ecosystems, all powered by the same `aurascribe` binary:

<details>
<summary><strong>MCP configuration for clients that read mcpServers</strong></summary>

Install the binary first, then start the client with `GEMINI_API_KEY` available in its environment.

```json
{
  "mcpServers": {
    "aurascribe": { "command": "aurascribe", "args": ["mcp"] }
  }
}
```

</details>

<details>
<summary><strong>GitHub Actions steps for Ubuntu runners</strong></summary>

For hosted media, install `yt-dlp` before the transcription step. This example reads a local file from the checkout.

```yaml
- uses: actions/checkout@v7
- run: sudo apt-get update && sudo apt-get install -y ffmpeg
- uses: aunysillyme-dev/aurascribe@v0.2.0
  with:
    input: "interview.mp4"
    speakers: "Host Name,Guest Name"
    out: "transcript.md"
    gemini-api-key: ${{ secrets.GEMINI_API_KEY }}
```

For a song, use `command: lyrics`, `format: lrc` and `out: Lantern.lrc` with the song as `input`. Use `save-audio: true` for the MP3 copy.

</details>

| Ecosystem | Plugin path | What it registers |
| --- | --- | --- |
| **Anthropic (Claude Code)** | [`plugins/claude/`](plugins/claude/) | `.claude-plugin/plugin.json`, `aurascribe` skill, and stdio MCP server |
| **Google Antigravity** | [`plugins/antigravity/`](plugins/antigravity/) | `plugin.json`, `aurascribe` skill, and `mcp_config.json` |
| **OpenAI (Codex & Agents)** | [`plugins/openai/`](plugins/openai/) | `SKILL.md`, `mcp.json`, and JSON tool schemas (`tools.json`) |
| **Hermes Agent** | [`plugins/hermes/`](plugins/hermes/) | `SKILL.md` and `mcp.json` stdio configuration |

With a local checkout, start Claude Code with `claude --plugin-dir ./plugins/claude`. For the other clients, use the matching plugin directory and register `aurascribe mcp` as a stdio server. See [docs/mcp.md](docs/mcp.md) for tool schemas and `concise` vs `detailed` response formats.


<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="common-questions"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-06-light.svg"><img alt="06 / Common questions" src="docs/readme/section-06.svg" width="550" height="40"></picture>


### How do I transcribe an audio or video file longer than 15 minutes with speaker labels?
Install FFmpeg with ffprobe. AuraScribe splits recordings longer than 14 minutes or larger than 12 MiB and transcribes the parts in parallel. Speaker numbers restart per part. Only confident name matches carry across parts. Run `aurascribe transcribe long_video.mp4 --speakers "Host,Guest" --out out.md`.

### Can AuraScribe transcribe YouTube links, X Spaces, and recorded meetings?
- **YouTube, Loom, Vimeo and other supported sites:** Pass the URL directly when `yt-dlp` is installed on your machine.
- **X Spaces:** Use a public replay that your installed version of `yt-dlp` supports, or supply the saved recording. Add speaker names with `--speakers`.
- **Meetings:** Pass downloaded Zoom, Google Meet, Microsoft Teams, or Riverside recording files or direct download links.

### How do I keep technical terms, brand names, and speaker names spelled accurately?
Pass `--speakers "Name One,Name Two"` and an optional newline-separated `--vocab terms.txt` file (up to 1,000 terms). AuraScribe sends those terms directly in `gemini-transcribe-1`'s `custom_vocabulary` parameter before transcription starts.

### How do I search across hours of transcripts without loading everything into an LLM context window?
Add `--index transcripts.db` when transcribing to store speaker-attributed blocks with FTS5 full-text search and compact 768-dimensional `gemini-embedding-001` vectors. Query anytime with `aurascribe search transcripts.db "your question"`.

### How do I include timestamps or export SRT subtitles?
Pass `--timestamps` to include `[start - end]` markers in Markdown or plain text, or pass `--format srt` or `--format vtt` for subtitle files and `--format json` for structured turn data. SRT output uses hour, minute, second and millisecond timestamps. Long turns with space-separated words are split into shorter captions with estimated timing inside each turn.


<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="uninstall"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-07-light.svg"><img alt="07 / Uninstall" src="docs/readme/section-07.svg" width="550" height="40"></picture>


Remove the installed binary from `~/.local/bin/aurascribe` (or `~/.cargo/bin/aurascribe` if installed via Cargo):

```bash
rm -f "${AURASCRIBE_INSTALL_DIR:-$HOME/.local/bin}/aurascribe" "$HOME/.cargo/bin/aurascribe"
rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/aurascribe"
```

On Windows PowerShell, remove `$HOME\.local\bin\aurascribe.exe` and `$env:LOCALAPPDATA\aurascribe`. Remove any optional SQLite index files you created (`*.db`) if you want to clear local transcript indexes.


<p align="center"><img src="docs/readme/divider.svg" alt="" width="960" height="3"></p>

<a id="credits-and-license"></a>

## <picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/section-08-light.svg"><img alt="08 / Credits and license" src="docs/readme/section-08.svg" width="550" height="40"></picture>


- **Read next:** [Install & flags](docs/install.md) · [Supported formats](docs/formats.md) · [MCP server & plugins](docs/mcp.md) · [Changelog](CHANGELOG.md)
- **Contributing:** PRs for new source resolvers, output formats, benchmarks, and marketplace manifest updates are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).
- **Credits:** Built by Auny ([@AunySillyMe](https://github.com/aunysillyme-dev)). See [CREDITS.md](CREDITS.md).
- **Browser media conversion:** The web app serves its own copy of `@ffmpeg/core` (GPL-2.0-or-later). See [third-party notices](web/public/third-party-notices.txt).
- **License:** MIT License. Copyright (c) 2026 Auny LLC and contributors. See [LICENSE](LICENSE).
