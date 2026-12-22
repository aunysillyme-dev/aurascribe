---
name: aurascribe
description: Fast audio and video transcription, speaker-named Markdown grouping, audio analysis, and compact SQLite hybrid search powered by Gemini Transcribe 1 via the aurascribe CLI and MCP server.
---

# AuraScribe

Use `aurascribe` (CLI or MCP server) whenever the user wants to transcribe or search audio files, video files, podcasts, YouTube/Loom/Vimeo URLs, recorded meetings, or X Spaces.

## Requirements
- `aurascribe` binary installed on `PATH`
- `GEMINI_API_KEY` set in the environment (BYOK; free tier or paid)
- `ffmpeg` on `PATH` for video extraction and recordings over 14 minutes (`yt-dlp` optional for YouTube/Loom/Vimeo URLs)

## Common commands
- Transcribe with real speaker names and clean grouped Markdown:
  `aurascribe transcribe <input> --speakers "Host,Guest" --out transcript.md`
- Transcribe and index for fast semantic search:
  `aurascribe transcribe <input> --index transcripts.db --out transcript.md`
- Search an existing index:
  `aurascribe search transcripts.db "<query>" --top-k 8`
- Analyze tone or ask a direct question about audio:
  `aurascribe analyze <audio_file> "<question>"`

- Transcribe with automatic `<Title> Transcript.md` naming and save a clean 128 kbps `<Title> Audio.mp3` copy:
  `aurascribe transcribe <input> --save-audio`
