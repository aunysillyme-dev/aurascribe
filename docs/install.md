# Install and Configuration

## Prebuilt binary
```bash
curl -fsSL https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.sh | bash
```

## Build from source (Rust 1.80+)
```bash
git clone https://github.com/aunysillyme-dev/aurascribe.git
cd aurascribe
cargo install --path crates/aurascribe-cli
```

## API key setup (BYOK)
Create a free-tier or paid Gemini API key in [Google AI Studio](https://aistudio.google.com/api-keys) and export it in your shell:

```bash
export GEMINI_API_KEY="your-key"
```

## Optional companion tools
- **`ffmpeg`** (recommended): Required for video audio extraction and automatic 14-minute chunking on recordings over 12 MB (`brew install ffmpeg` on macOS, `sudo apt install ffmpeg` on Debian/Ubuntu).
- **`yt-dlp`** (optional): Required for ingesting YouTube, Loom, Vimeo, Twitch VODs, and 1,000+ web video URLs (`brew install yt-dlp`).
