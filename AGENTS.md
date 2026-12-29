# AGENTS.md

Instructions for AI coding agents working in or using `aurascribe`.

## What this repo is
AuraScribe is a Rust workspace (`crates/aurascribe-core` + `crates/aurascribe-cli`) that builds a single `aurascribe` binary for fast audio/video transcription via `gemini-transcribe-1`, audio analysis via `gemini-4-hydrogen`, compact 768-dim `gemini-embedding-001` SQLite hybrid search, and an embedded JSON-RPC 2.0 stdio MCP server (`aurascribe mcp`).

## Build and test commands
- Run unit tests: `cargo test`
- Build release binary: `cargo build --release`
- Run CLI help: `cargo run -- --help`
- Start stdio MCP server: `GEMINI_API_KEY=... aurascribe mcp`

## Architecture rules
- Keep `aurascribe-core` pure and reusable; CLI argument parsing and MCP JSON-RPC dispatch live in `crates/aurascribe-cli`.
- Always pass `x-goog-api-key` in HTTP headers, never in URL query strings.
- Never put API keys in logs, repository files or build artifacts. The CLI, MCP server and any other server must never save keys to disk.
- Only the browser app may store a user's Gemini key. Use `sessionStorage` by default and `localStorage` only when the user explicitly selects **Remember on this browser**. Clear both stores on removal. Send the key only to `https://generativelanguage.googleapis.com`.
- The browser app may also store a user's optional GetXAPI key for X Space downloads, under the same storage rules. Send it only to the site's own `/api/space/` function in the `Authorization` header. That function forwards it only to `https://api.getxapi.com` and must never store or log keys, links or audio.
- Keep README front-page code blocks at or under 8 lines, use positive framing (state what AuraScribe is and gives), and avoid em dashes in prose and generated headers.
- Keep all four marketplace manifests (`plugins/claude`, `plugins/antigravity`, `plugins/openai`, `plugins/hermes`) in sync when adding or changing MCP tools.

## MCP tools exposed by `aurascribe mcp`
1. `transcribe_media` (supports `response_format`: `concise` | `detailed`)
2. `analyze_audio`
3. `search_transcript_index` (supports `response_format`: `concise` | `detailed`)
4. `get_transcript_section`
5. `transcribe_lyrics` (supports `format`: `md` | `lrc` | `srt`, `response_format`: `concise` | `detailed`)
