# Security Policy

## Reporting a Vulnerability
Please report security issues privately using GitHub's Private Vulnerability Reporting on https://github.com/aunysillyme-dev/aurascribe/security/advisories/new rather than opening a public issue.

## Credential Handling
The CLI and MCP server read `GEMINI_API_KEY` from the environment or `--api-key`. They send it to Gemini only in the `x-goog-api-key` HTTP header and do not save keys to disk.

Prefer the environment variable or a secret manager. A value passed to `--api-key` is visible in shell history and process listings. Keep keys out of checked-in MCP configuration. GitHub Actions users should pass the key through a repository secret.

The [browser app](https://aurascribe.aunysillyme.dev) sends requests directly to Gemini. By default the key stays in the current tab's `sessionStorage`. If you opt in to remembering it in this browser, the app uses `localStorage` instead, so the key survives closing the tab. Use session storage on shared devices. Clear the key in the app or clear site data to remove a saved key.

Treat transcripts and SQLite indexes as private data. The displayed source omits URL user information, query strings and fragments. File names, paths within a URL, titles and spoken content can still identify people or recordings. Review them before sharing. Use links you are authorized to download.
