# Provenance

AuraScribe is written fresh in Rust for public BYOK distribution under the MIT License (Copyright Auny LLC and contributors).

## Upstream dependencies and protocols

- **Google Gemini API** (`gemini-transcribe-1`, `gemini-3.5-transcribe`, `gemini-3.5-flash-lite`, `gemini-4-hydrogen`, `gemini-embedding-001`): public REST APIs documented at https://ai.google.dev
- **Model Context Protocol (MCP)**: JSON-RPC 2.0 stdio transport specification at https://modelcontextprotocol.io
- **SQLite / rusqlite**: bundled SQLite with FTS5 full-text search (MIT)
- **Departure Mono**: open-source monospace font (SIL OFL) used for outlined README section headings (credited in `CREDITS.md`)
