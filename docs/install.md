# Install and configure AuraScribe

## Try it with npm

With Node.js 18 or newer, run `npx aurascribe --help`. The launcher downloads the matching binary for macOS, Windows, or glibc Linux (ARM64 and x86-64), checks its release checksum and caches it locally (`${XDG_CACHE_HOME:-$HOME/.cache}/aurascribe` on macOS/Linux, `%LOCALAPPDATA%\aurascribe` on Windows). Set `AURASCRIBE_BIN` to use an existing executable instead.

## Install a standalone binary

**macOS and Linux:**

```bash
curl -fsSL https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
aurascribe --version
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.ps1 | iex
aurascribe --version
```

Set `AURASCRIBE_INSTALL_DIR` before running either installer to change the destination and put that directory on your PATH. Set `AURASCRIBE_VERSION` to a tag such as `v0.2.0` to pin a release. The default is the latest release. On musl Linux or a platform without a prebuilt download, `install.sh` tries a source build with Cargo. Older glibc distributions may also need a source build.

## Build from source with Rust 1.89 or newer

```bash
git clone https://github.com/aunysillyme-dev/aurascribe.git
cd aurascribe
cargo install --locked --path crates/aurascribe-cli
```

For an existing Homebrew tap, generate a formula after the release has all four binaries and checksum files. From a checkout, run `bash scripts/homebrew-formula.sh v0.1.7 > /path/to/tap/Formula/aurascribe.rb`. The script generates a file for tap maintainers. It does not publish a tap.

## Media tools

Install FFmpeg with ffprobe to check durations, extract audio and split recordings over 14 minutes or 12 MiB. Use yt-dlp for supported hosted video and replay links. On macOS, run `brew install ffmpeg yt-dlp`. On Ubuntu, run `sudo apt-get update && sudo apt-get install -y ffmpeg yt-dlp`. Keep yt-dlp current for sites whose extractors change. When ffprobe cannot determine the duration, AuraScribe uses FFmpeg to segment the recording. Downloads are limited to 1 GiB per recording. For a podcast, use the direct episode media link.

## Gemini access

Create a key in [Google AI Studio](https://aistudio.google.com/api-keys). Supply it through your shell or secret manager as `GEMINI_API_KEY` before launching the CLI or MCP client. Transcription, analysis and embeddings send data to Gemini and can incur charges. Keyword search on an existing index works without a key.

```bash
aurascribe transcribe interview.mp4 --speakers "Maya, Sam" --index archive.db
aurascribe search archive.db "launch date" --json
```

## Long requests

Set `AURASCRIBE_GEMINI_TIMEOUT_SECS` to change the request timeout (180 seconds by default) or `AURASCRIBE_GEMINI_CONNECT_TIMEOUT_SECS` for the connection timeout (15 seconds). Use positive whole seconds. A timed-out upload may already have reached Gemini. Check usage before submitting the same recording again.

## Remove local installations

Remove the installed binary and, if used, the npm launcher's versioned cache. Keep transcripts and databases you want to use again.

```bash
rm -f "${AURASCRIBE_INSTALL_DIR:-$HOME/.local/bin}/aurascribe" "$HOME/.cargo/bin/aurascribe"
rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/aurascribe"
```
