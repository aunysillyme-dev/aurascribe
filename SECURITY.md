# Security Policy

## Reporting a Vulnerability
Please report security issues privately using GitHub's Private Vulnerability Reporting on https://github.com/aunysillyme-dev/aurascribe/security/advisories/new rather than opening a public issue.

## Credential Handling
AuraScribe reads `GEMINI_API_KEY` from the environment or `--api-key`, passes it strictly in the `x-goog-api-key` HTTP header, and writes no keys or telemetry to disk.
