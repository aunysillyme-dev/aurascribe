# Security Policy

## Reporting a Vulnerability
Please report security issues privately using GitHub's Private Vulnerability Reporting on https://github.com/aunysillyme-dev/aurascribe/security/advisories/new rather than opening a public issue.

## Credential Handling
The CLI and MCP server read `GEMINI_API_KEY` from the environment or `--api-key`. They send it to Gemini only in the `x-goog-api-key` HTTP header and do not save keys to disk.

Prefer the environment variable or a secret manager. A value passed to `--api-key` is visible in shell history and process listings. Keep keys out of checked-in MCP configuration. GitHub Actions users should pass the key through a repository secret.

The [browser app](https://aurascribe.aunysillyme.dev) sends requests directly to Gemini. By default the key stays in the current tab's `sessionStorage`. If you opt in to remembering it in this browser, the app uses `localStorage` instead, so the key survives closing the tab. Use session storage on shared devices. Clear the key in the app or clear site data to remove a saved key.

X Space downloads in the browser app are optional and use your own [GetXAPI](https://www.getxapi.com) key, stored under the same rules. GetXAPI does not accept requests from browsers, so this key and the downloaded audio pass through a function on the site (`web/functions/api/space`). The function forwards the key only to GetXAPI and does not store or log keys, links or audio. Cloudflare hosts the site and may keep routine request records, which can include the Space id in the address. GetXAPI is an independent service with its own terms and prices.

## Files and Network Access
The MCP server writes only inside its working directory, or the folder named in `AURASCRIBE_MCP_ROOT`, and keeps existing files. Replacing one takes both `overwrite` in the call and a server started with `AURASCRIBE_MCP_OVERWRITE=1`. Hidden files and agent instruction files such as `AGENTS.md` are always refused. The CLI writes to any path you name. Both leave SQLite databases from other programs unchanged. The analysis tool sends only files that `ffprobe` confirms as audio.

Direct downloads connect to public addresses, checked again at every redirect. Set `AURASCRIBE_ALLOW_PRIVATE_HOSTS=1` to turn off this check, for private addresses or for names that only your HTTP proxy can resolve. `yt-dlp` and any HTTP proxy you configure make their own connections: AuraScribe checks the page address it hands over, and they choose the addresses that follow. Use a network sandbox when you need a strict boundary.

On macOS and Linux, working folders and indexes are readable only by your user. An index from an earlier release becomes private when AuraScribe next writes to it. When a job ends, is cancelled or receives Ctrl-C, SIGTERM or SIGHUP, AuraScribe stops its FFmpeg process and removes the working folder.

## Private Data
Treat transcripts and SQLite indexes as private data. The displayed source omits URL user information, query strings and fragments. File names, paths within a URL, titles and spoken content can still identify people or recordings. Review them before sharing. Use links you are authorized to download. Titles and transcripts come from the recording, so treat them as untrusted text, especially when an AI agent reads them.
