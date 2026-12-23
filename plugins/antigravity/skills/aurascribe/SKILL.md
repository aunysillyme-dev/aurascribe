---
name: aurascribe
description: Fast audio and video transcription, speaker-named Markdown grouping, audio analysis, and compact SQLite hybrid search powered by Gemini Transcribe 1 via the aurascribe CLI and MCP server.
---

# AuraScribe

Use `aurascribe` (CLI or MCP server) whenever the user wants to transcribe or search audio files, video files, direct podcast audio, YouTube/Loom/Vimeo URLs, recorded meetings, or X Spaces.

## Requirements
- `aurascribe` binary installed on `PATH`
- `GEMINI_API_KEY` set in the environment (BYOK; free tier or paid)
- `ffmpeg` and `ffprobe` on `PATH` for media conversion and chunking, plus `yt-dlp` for video links

## MCP tools
- `transcribe_media` accepts `language_codes` and a transcript format including `srt` and `vtt`. Set `out` to a file, directory, or `-` for inline text.
- `analyze_audio` takes a short local audio file and a question.
- `search_transcript_index` and `get_transcript_section` read an existing index.
- Set `response_format` to `detailed` for full transcription or search results.

## Common commands
- Transcribe with real speaker names and clean grouped Markdown:
  `aurascribe transcribe <input> --speakers "Host,Guest" --out transcript.md`
- Transcribe and index for fast semantic search:
  `aurascribe transcribe <input> --index transcripts.db --out transcript.md`
- Search an existing index:
  `aurascribe search transcripts.db "<query>" --top-k 8 --json`
- Analyze tone or ask a direct question about audio:
  `aurascribe analyze <audio_file> "<question>"`

- Transcribe with automatic `<Title> Transcript.md` naming and save a clean 128 kbps `<Title> Audio.mp3` copy:
  `aurascribe transcribe <input> --save-audio`
