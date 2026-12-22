# Changelog

All notable changes to AuraScribe are documented in this file.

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
