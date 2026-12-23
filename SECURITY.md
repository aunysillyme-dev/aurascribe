# Security Policy

## Reporting a Vulnerability
Please report security issues privately using GitHub's Private Vulnerability Reporting on https://github.com/aunysillyme-dev/aurascribe/security/advisories/new rather than opening a public issue.

## Credential Handling
AuraScribe reads `GEMINI_API_KEY` from the environment or `--api-key`, passes it strictly in the `x-goog-api-key` HTTP header, and writes no keys or telemetry to disk.

Prefer the environment variable or a secret manager. A value passed to `--api-key` is visible in shell history and process listings. Keep keys out of checked-in MCP configuration. GitHub Actions users should pass the key through a repository secret.

Treat transcripts and SQLite indexes as private data. The displayed source omits URL user information, query strings and fragments. File names, paths within a URL, titles and spoken content can still identify people or recordings. Review them before sharing. Use links you are authorized to download.
