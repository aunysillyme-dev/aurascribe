# Embedded MCP Server (`aurascribe mcp`)

AuraScribe ships a native JSON-RPC 2.0 `stdio` MCP server inside the same binary.

## Launch command
```bash
GEMINI_API_KEY="your-key" aurascribe mcp
```

## Tools
1. **`transcribe_media`**: Transcribe local audio/video, YouTube/Loom/Vimeo URLs, direct MP3s, or X Spaces. Supports `speakers`, `vocab`, `mode` (`verbatim` | `smart`), `format` (`md` | `txt` | `json` | `srt`), `timestamps`, `out`, `index_db`, and `response_format` (`concise` | `detailed`).
2. **`analyze_audio`**: Query tone, emotion, emphasis, or specific questions over recorded audio using `gemini-4-hydrogen`.
3. **`search_transcript_index`**: Run hybrid SQLite FTS5 + 768-dim `gemini-embedding-001` cosine search over an AuraScribe index, with optional `speaker` filter and `response_format` (`concise` | `detailed`).
4. **`get_transcript_section`**: Retrieve sequential speaker turns from an indexed transcript by `document_id`, `start_chunk`, and `limit`.
