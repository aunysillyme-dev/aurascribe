# Supported Formats and Sources

## Local audio files
- MP3 (`audio/mp3`), WAV (`audio/wav`), M4A (`audio/mp4`), AAC (`audio/aac`), FLAC (`audio/flac`), OGG/OPUS (`audio/ogg`), AIFF (`audio/aiff`), WEBM (`audio/webm`).
- Recordings under 12 MB go straight to `gemini-transcribe-1` with zero re-encoding.
- Longer recordings are segmented into 14-minute 16 kHz mono 48 kbps chunks so up-to-8-speaker diarization stays active across up to 8 hours of audio.

## Local video files
- MP4, MOV, MKV, WEBM, AVI, M4V.
- AuraScribe extracts the speech audio track via `ffmpeg` and removes temporary chunks immediately after transcription.

## Remote URLs and platforms
- **X Spaces:** 13-character and 14-character Space replay URLs. AuraScribe fetches the HLS audio replay and automatically loads the official host and speaker roster for speaker naming and custom vocabulary.
- **Podcasts and direct links:** Direct `.mp3`, `.m4a`, `.wav` URLs and podcast RSS enclosures.
- **YouTube and web video (via `yt-dlp`):** YouTube, Loom, Vimeo, Twitch VODs, TikTok, X video posts, and 1,000+ `yt-dlp` extractors.
- **Recorded meetings and voice notes:** Zoom cloud recording downloads, Google Meet Drive recordings, Microsoft Teams/Riverside/OBS exports, iPhone Voice Memos, and WhatsApp/Telegram `.ogg`/`.opus` voice notes.

## Accuracy features
- **93 languages** with automatic language detection and code-switching.
- **Custom vocabulary (`--vocab`):** Up to 1,000 domain terms, brand names, acronyms, and speaker names biased before transcription begins.
- **Smart mode (`--mode smart`):** Cleans filler words and resolves mid-sentence self-corrections automatically.
- **Consecutive speaker grouping:** Merges back-to-back turns from the same speaker into clean readable blocks, including across 14-minute chunk boundaries.
