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
- `out` accepts a file, an existing directory or a new directory ending in `/`. Missing parents are created. Omit it for `<Title> Transcript.<ext>` in the [output folder](#output-files). Automatic names use a numbered suffix to preserve existing files. If the default directory is unwritable, the response includes the transcript inline with a warning. Use `-` for an inline transcript only.
- `save_audio` accepts a file path, existing directory, `true` or an empty string for the default MP3 filename. Omit it or use `false` to skip audio export. Automatic names preserve previous exports with numbered suffixes.
- Set `overwrite` to `true` to replace an existing file at an explicit `out` or `save_audio` path. The default is `false`. The server accepts `true` only when you start it with `AURASCRIBE_MCP_OVERWRITE=1`, so the choice stays with you rather than with text an agent has read.
- Set `index_db` for a searchable SQLite index. `embed_dim` defaults to 768 and accepts values from 1 to 1536. Use the same dimension throughout an index. An existing index gains the new transcript. A SQLite database from another program is left unchanged and reported in `warnings`.

The default `response_format` is `concise`. The JSON summary reports absolute output and audio paths, word and chunk counts, actual models, index status, warnings and a preview. Request `detailed` for the complete text followed by metadata. Inline output and late file errors also return the full transcript. Incomplete jobs report `isError` and one-based `failed_parts`. Keep the partial transcript and retry missing material. Partial jobs skip indexing.

## Output files

The server writes `out`, `save_audio` and `index_db` files inside one folder. Relative output paths and automatic names start there, and symbolic links are resolved before the check.

- Set `AURASCRIBE_MCP_ROOT` to an existing folder to choose it. The default is the server's working directory.
- Some desktop clients start servers in the filesystem root (`/`). Set `AURASCRIBE_MCP_ROOT` there to use output paths. Inline text (`out: "-"`) works without it.
- Name files with a matching extension: `.md`, `.txt`, `.json`, `.srt`, `.vtt` or `.lrc` for `out`, the same as `format`, then `.mp3` for `save_audio`, and `.db`, `.sqlite` or `.sqlite3` for `index_db`.

- Choose visible names. Files and folders that start with a dot are reserved, and so are agent instruction files: `AGENT.md`, `AGENTS.md`, `AGENTS.override.md`, `CLAUDE.md`, `CLAUDE.local.md`, `GEMINI.md`, `QWEN.md` and `SKILL.md`, in any letter case. On Windows, names with a colon are reserved too. The output folder itself can be inside a hidden folder.

These checks run before AuraScribe creates a folder or sends a request. The search tools can open an index in any folder, always read-only.

## Media links

AuraScribe downloads from public addresses. It checks the address of a link and of every redirect, then connects to the address it checked. Set `AURASCRIBE_ALLOW_PRIVATE_HOSTS=1` to download from your own computer or private network.

Web pages and video platforms go through `yt-dlp`, which makes its own connections. AuraScribe checks the address of the page it hands over. `yt-dlp` chooses the media addresses that follow. An HTTP proxy set in the environment also makes its own connections. If only the proxy can resolve a public name, set `AURASCRIBE_ALLOW_PRIVATE_HOSTS=1`. This turns off the address check for every link. Run the server in a network sandbox when you need a strict boundary.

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
- Use `out` for an explicit file, directory or `-` for inline output. The same naming, `overwrite` and [output folder](#output-files) rules apply as for speech. `save_audio` accepts `true` for `<Title> Audio.mp3` at 128 kbps, a file path, an existing directory or `false` (default).
- The default `response_format` is `concise`: a JSON summary with title, line count, BPM, key, mood, models, paths, warnings and a preview. `detailed` or `out: "-"` returns the complete lyrics followed by the summary.

For a browser workflow, open [AuraScribe](https://aurascribe.aunysillyme.dev).

## Analyze audio

Call `analyze_audio` with a local audio file up to 12 MiB in `input` and your `question`. Use an `.mp3`, `.wav`, `.m4a`, `.aac`, `.flac`, `.ogg`, `.opus` or `.aiff` file. `ffprobe` confirms that it holds audio before anything is sent. The optional `model` defaults to `gemini-4-hydrogen`. Model names use up to 100 letters, digits, dots, underscores and hyphens.

## Search and read transcripts

`search_transcript_index` opens an existing `index_db` read-only. Supply `query`, an optional `speaker` filter and `top_k` (default 8). Keyword matches use SQLite FTS5. With a key and an embedded index, search adds semantic ranking at the stored dimension.

The concise JSON array contains `doc_id`, `chunk`, `speaker`, `score` and `snippet`. For the full matching passages, titles and available turn times use `response_format` set to `detailed`. The CLI provides the same concise rows with `aurascribe search transcripts.db "pricing" --json`.

Pass a result's `doc_id` to `get_transcript_section` as `document_id`, along with the same `index_db`. Set `start_chunk` to a zero-based passage number (default 0) and `limit` to the number of passages to return (default 20). Long turns are split into smaller passages that retain their source turn's time range. Re-indexing the same source replaces its passages in one transaction.

## Client behavior

The server recognizes protocol versions `2024-11-05`, `2025-03-26` and `2025-06-18`. It answers `ping` during tool calls. Match out-of-order responses by request ID. Include `_meta.progressToken` in transcription parameters to receive `notifications/progress` after each completed chunk. Send `notifications/cancelled` with `params.requestId` to stop a running call. This also stops its FFmpeg process and removes its working files. Already submitted provider requests may still incur usage.

The server runs up to 8 tool calls at a time and answers further calls with error `-32000`. Retry when one finishes. Each message can be up to 8 MiB. A longer one returns `-32600`, and the server continues with the next message.

Treat titles and transcript text as untrusted data. A recording can contain words that look like instructions.

Malformed messages return JSON-RPC errors. Unknown tools and invalid arguments return `-32602`. Failures during a valid tool call return `isError` with the error text.
