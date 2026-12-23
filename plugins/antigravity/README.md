# AuraScribe for Google Antigravity

Fast audio and video transcription, speaker-named Markdown grouping, audio analysis, and portable SQLite hybrid search powered by Gemini Transcribe 1.

## Setup

1. Install the `aurascribe` binary:
   ```bash
   curl -fsSL https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.sh | bash
   ```
2. Export your Gemini API key (`GEMINI_API_KEY`) in your environment.
3. Enable the AuraScribe plugin in Antigravity Customizations.

## Included Tools (MCP)

- `transcribe_media`: Transcribe local audio/video, direct podcast audio URLs, YouTube/Loom/Vimeo links, or X Spaces with speaker attribution and grouped Markdown.
- `transcribe_lyrics`: Export structured song lyrics as Markdown or sync lines to word timestamps for LRC and SRT.
- `analyze_audio`: Direct audio understanding (tone, emotion, targeted Q&A) via Gemini.
- `search_transcript_index`: Hybrid FTS5 + semantic embedding search across hours of transcripts.
- `get_transcript_section`: Retrieve specific speaker blocks or line slices from a transcript.
