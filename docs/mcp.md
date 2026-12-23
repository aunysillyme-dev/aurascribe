# AuraScribe MCP server

Run `aurascribe mcp` from your MCP client. The server uses JSON-RPC 2.0 over standard input and output. Set `GEMINI_API_KEY` in the environment inherited by the client for transcription, analysis and semantic search. The four plugin examples inherit the environment. Keyword search and reading transcript sections work without a key.

The server loads its tool definitions from the [OpenAI plugin manifest](../plugins/openai/tools.json) at compile time. Send `tools/list` to read the schema embedded in your installed version.

## Transcribe media

Call `transcribe_media` with a local audio or video path, a direct audio link or a supported video URL. For example, this request creates a caption file in the server's `captions` folder.

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "tools/call",
  "params": {
    "name": "transcribe_media",
    "arguments": {
      "input": "interview.mp4",
      "speakers": ["Host", "Guest"],
      "language_codes": ["en", "es"],
      "format": "vtt",
      "out": "captions/"
    },
    "_meta": {"progressToken": "interview"}
  }
}
```

- Choose `md`, `txt`, `json`, `srt` or `vtt` for `format`. Set `mode` to `verbatim` or `smart`. Use `timestamps` for timed prose.
- `speakers` and `vocab` accept arrays of strings. Speaker names take priority within the 1,000-term vocabulary. Supply BCP-47 language hints in `language_codes`.
- `concurrency` controls how many chunks run in parallel, from 1 to 6. The default is 3.
- `out` accepts a file, an existing directory or a new directory ending in `/`. Missing parents are created. Omit it for `<Title> Transcript.<ext>` in the server's working directory. An explicit filename allows replacement. Automatic names use a numbered suffix to preserve existing files. If the default directory is unwritable, the response includes the transcript inline with a warning. Use `-` for an inline transcript only.
- `save_audio` accepts a file path, existing directory, `true` or an empty string for the default MP3 filename. Omit it or use `false` to skip audio export. Automatic names preserve previous exports with numbered suffixes. An explicit file path allows replacement.
- Set `index_db` for a searchable SQLite index. `embed_dim` defaults to 768 and accepts values from 1 to 1536. Use the same dimension throughout an index.

The default `response_format` is `concise`. The JSON summary reports absolute output and audio paths, word and chunk counts, actual models, index status, warnings and a preview. Request `detailed` for the complete text followed by metadata. Inline output and late file errors also return the full transcript. Incomplete jobs report `isError` and one-based `failed_parts`. Keep the partial transcript and retry missing material. Partial jobs skip indexing.

## Transcribe lyrics

Call `transcribe_lyrics` with the same local file or URL types as `transcribe_media`. This request writes `Lantern.lrc` and returns its full contents:

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "method": "tools/call",
  "params": {
    "name": "transcribe_lyrics",
    "arguments": {
      "input": "Lantern.wav",
      "format": "lrc",
      "response_format": "detailed"
    }
  }
}
```

- `format` defaults to `md` for `<Title> Lyrics.md`, with BPM, key, mood, section labels such as `[Verse 1]` and `[Chorus]`, and backing vocals in parentheses. Choose `lrc` for `<Title>.lrc` or `srt` for `<Title> Lyrics.srt`.
- `model` defaults to `gemini-4-hydrogen` with automatic `gemini-3.5-flash` fallback when unavailable. Each synced format adds a `gemini-transcribe-1` request per sung part. The first and last matching words set each line's timing. If any line lacks a match, request `md` instead.
- Use `out` for an explicit file, directory or `-` for inline output. The same automatic naming and overwrite rules apply as for speech. `save_audio` accepts `true` for `<Title> Audio.mp3` at 128 kbps, a file path, an existing directory or `false` (default).
- The default `response_format` is `concise`: a JSON summary with title, line count, BPM, key, mood, models, paths, warnings and a preview. `detailed` or `out: "-"` returns the complete lyrics followed by the summary.

For a browser workflow, open [AuraScribe](https://aurascribe.aunysillyme.dev).

## Analyze audio

Call `analyze_audio` with a local audio file up to 12 MiB in `input` and your `question`. The optional `model` defaults to `gemini-4-hydrogen`.

## Search and read transcripts

`search_transcript_index` opens an existing `index_db` read-only. Supply `query`, an optional `speaker` filter and `top_k` (default 8). Keyword matches use SQLite FTS5. With a key and an embedded index, search adds semantic ranking at the stored dimension.

The concise JSON array contains `doc_id`, `chunk`, `speaker`, `score` and `snippet`. For the full matching passages, titles and available turn times use `response_format` set to `detailed`. The CLI provides the same concise rows with `aurascribe search transcripts.db "pricing" --json`.

Pass a result's `doc_id` to `get_transcript_section` as `document_id`, along with the same `index_db`. Set `start_chunk` to a zero-based passage number (default 0) and `limit` to the number of passages to return (default 20). Long turns are split into smaller passages that retain their source turn's time range. Re-indexing the same source replaces its passages in one transaction.

## Client behavior

The server recognizes protocol versions `2024-11-05`, `2025-03-26` and `2025-06-18`. It answers `ping` during tool calls. Match out-of-order responses by request ID. Include `_meta.progressToken` in transcription parameters to receive `notifications/progress` after each completed chunk. Send `notifications/cancelled` with `params.requestId` to stop a running call. Already submitted provider requests may still incur usage.

Malformed messages return JSON-RPC errors. Unknown tools and invalid arguments return `-32602`. Failures during a valid tool call return `isError` with the error text.
