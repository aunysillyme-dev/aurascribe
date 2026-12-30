# Changelog

All notable changes to AuraScribe are documented in this file.

## [Unreleased]

### Fixed
- In the web app, answers and searches stay when you go back to the home page.
- In the web app, the selected tab no longer shows a thin line down its side on screens with fractional scaling.

### Removed
- The web app no longer downloads X Spaces or asks for a GetXAPI key. Choose a recording file instead.

## [0.3.0] - 2026-12-29

### Added
- `overwrite` for `transcribe_media` and `transcribe_lyrics`, honored when the MCP server starts with `AURASCRIBE_MCP_OVERWRITE=1`, and `AURASCRIBE_MCP_ROOT` to choose the folder the server writes in.

### Changed
- The MCP server writes only inside its output folder, with a matching extension, and keeps existing files by default. Hidden names and agent instruction files are reserved.
- Audio analysis accepts files that `ffprobe` confirms as audio, and direct downloads connect to public addresses. Set `AURASCRIBE_ALLOW_PRIVATE_HOSTS=1` for private ones.
- Speakers are named only with proof from the transcript.
- On Windows, characters that file names cannot hold become hyphens in default names.
- X Spaces need yt-dlp 2026.12.12 or newer, which reads the longer Space IDs. The error message and install guide say so.

### Security
- Titles, search results and transcripts print without terminal control characters. Links in titles stay plain text in Markdown headers. Working folders and indexes are readable only by your user.
- Cancelling a call or stopping AuraScribe, including by closing its terminal, stops FFmpeg and removes the working folder.

## [0.2.0] - 2026-12-24

### Added
- Prebuilt Windows x64 release binary (`aurascribe-x86_64-pc-windows-msvc.zip`), PowerShell one-line installer (`scripts/install.ps1`), and Windows support in the `npx aurascribe` launcher.
- One-click **Try sample** mode in the web app (`aurascribe.aunysillyme.dev`) with playable audio, speaker-named transcript, search, and synced lyrics requiring no API key.
- Tasteful one-time GitHub star prompt after a completed web transcription/lyrics run and after 3 interactive CLI runs (disabled in CI, non-TTY, JSON/stdout piping, MCP, or via `AURASCRIBE_NO_STAR_PROMPT=1`).
- Simplified Chinese documentation (`docs/README.zh-CN.md`) and web UI screenshots in the README.

## [0.1.8] - 2026-12-23

### Added
- Use [AuraScribe in the browser](https://aurascribe.aunysillyme.dev) for named transcripts, lyrics, search and audio Q&A.
- Run `aurascribe lyrics` or call `transcribe_lyrics` to get structured Markdown, a synced LRC file or SRT subtitles. Timed lyrics use word annotations from `gemini-transcribe-1`.
- Select `command: lyrics` in the GitHub Action or request lyrics through any of the four agent plugins.

### Fixed
- Send M4A recordings to Gemini with the `audio/m4a` media type for transcription, lyrics and audio analysis.

## [0.1.7] - 2026-12-23

### Added
- Export WebVTT captions, pass multiple language hints with `--language` and pipe `search --json` into other tools.
- Generate a Homebrew formula from the four release checksums.
- Use MCP ping, progress notifications and cancellation while tools run.

### Fixed
- Keep fractional cue timing, group prose separately from captions and distinguish uncertain speaker labels across parts.
- Check duration as well as size before splitting recordings. Select one hosted item and limit direct downloads.
- Preserve completed speech after an optional indexing failure and report missing parts, attribution errors and embedding failures.
- Open search indexes read-only, match embedding dimensions, index shorter passages and replace duplicate sources.
- Check the installer and npm downloads before use and launch the Action binary that matches its pinned tag.

## [0.1.6] - 2026-12-22

- Published matching macOS and Linux binaries and the npm launcher. Updated the GitHub Action description for Marketplace.

## [0.1.3] - 2026-12-22

### Fixed
- Emitted `[MM:SS - MM:SS]` start and end offsets from Gemini Interactions word annotations so Markdown, SRT, and speaker-turn merging parse cleanly without leaking raw timestamps.
- Direct single-speaker mapping when one speaker is detected and one `--speakers` name is provided.

## [0.1.2] - 2026-12-22

### Fixed
- Placed `custom_vocabulary` at `generation_config.transcription_config.custom_vocabulary` for Gemini Transcribe 1 Interactions API compatibility.
- Parsed `steps[].content[].annotations[]` word-level speaker diarization (`spk:N` and offsets) and `steps[].content[].text` from Gemini Interactions responses.
- Added automatic retry and fallback (`gemini-3.5-flash`, `gemini-2.5-flash`) for `aurascribe analyze` when `gemini-4-hydrogen` returns transient HTTP 503/429 responses.

## [0.1.1] - 2026-12-22

### Added
- Antigravity plugin `displayName`, SVG icon (`assets/logo.svg`), `suggestedPrompts`, and plugin `README.md`.
- Prebuilt GitHub Release binaries for macOS (ARM64 + x64) and Linux (x64 + ARM64) with manual `workflow_dispatch` support.

## [0.1.0] - 2026-12-19

### Added
- Rust workspace (`aurascribe-core` + `aurascribe-cli`) compiled into a single `aurascribe` binary.
- `aurascribe transcribe`: automatic 14-minute 16 kHz mono chunking via `ffmpeg`, parallel `gemini-transcribe-1` transcription (with `gemini-3.5-transcribe` fallback), up to 1,000 custom vocabulary terms, Verbatim and Smart modes, speaker attribution, consecutive same-speaker turn grouping, and clean Markdown/Text/JSON/SRT output.
- Direct ingestion for local audio/video, podcast MP3 URLs, X Spaces (13-character and 14-character IDs with speaker roster lookup), and YouTube/Loom/Vimeo via `yt-dlp`.
- `aurascribe analyze`: direct Gemini Audio Understanding (`gemini-4-hydrogen`) over audio files.
- `aurascribe search`: portable SQLite FTS5 + 768-dim `gemini-embedding-001` hybrid search.
- `aurascribe mcp`: embedded JSON-RPC 2.0 stdio MCP server exposing `transcribe_media`, `analyze_audio`, `search_transcript_index`, and `get_transcript_section`.
- Marketplace plugin packages for Anthropic Claude Code, Google Antigravity, OpenAI Codex/Agents, and Hermes Agent.
