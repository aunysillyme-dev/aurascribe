# Audio, video and transcript formats

## Choose an input

- **Audio files.** MP3, WAV, M4A, AAC, FLAC, OGG, Opus and AIFF can go directly to the transcription model when they fit within both limits of 12 MiB and 14 minutes.
- **Video and other containers.** Use a local recording such as MP4, MOV, MKV, WebM, AVI or M4V. FFmpeg extracts the audio. Export meeting recordings and voice notes to a local file if the hosting service requires a login.
- **Direct links.** Use the HTTP or HTTPS address of the media itself. For podcasts, copy the episode's audio enclosure URL from the feed. A feed address or a private sharing page is not a media URL.
- **Platform links.** Use one recording at a time on supported sites such as YouTube, Loom and Vimeo. Install `yt-dlp` and FFmpeg. A video URL that includes a playlist still selects one item.

Install `ffmpeg` and `ffprobe` together for duration checks and splitting. If the duration cannot be read, even a short recording goes through FFmpeg. Long recordings and large files are divided into parts of up to 14 minutes. Each part is transcribed independently. A part without speech can be empty.

## Guide the transcription

Pass a comma-separated list of language codes as hints. For example, an interview might switch between English and Spanish.

```sh
aurascribe transcribe interview.m4a --language en,es --speakers "Maya, Javier"
aurascribe transcribe lecture.wav --language fr-CA --vocab glossary.txt --mode smart
```

Leave out `--language` for automatic detection. Supply one term per line in the vocabulary file. Speaker names take priority in the combined 1,000-term list. AuraScribe trims whitespace, ignores duplicate terms and reports how many entries were left out. Smart mode asks the model to clean up disfluencies.

## Choose an output

| Flag | Result |
| --- | --- |
| `--format md` (default) | Markdown with a heading, source, actual transcription model or models, and speaker labels. Multi-part recordings have a section per part. |
| `--format txt` | Plain text with speaker labels. |
| `--format json` | Metadata and a `turns` array with speaker, text and available timestamps. |
| `--format srt` | Numbered SubRip cues with timestamps such as `00:00:01,250`. |
| `--format vtt` | WebVTT captions with a `WEBVTT` header and timestamps such as `00:00:01.250`. |

```sh
aurascribe transcribe interview.mp4 --format vtt --out interview.vtt
aurascribe transcribe lecture.wav --format srt --out lecture.srt
```

Use `--timestamps` to show times in Markdown or plain text. Use the default verbatim mode for captions. Smart mode omits the word timings that captions require. They keep the model's timed spans before paragraph grouping. When a span is too long or timing is missing, the renderer estimates cue boundaries. Review these against the recording before publishing.

Diarization labels restart in each part. For instance, `Speaker 1 (Part 2)` could be a different person from `Speaker 1 (Part 1)`. A name from `--speakers` is used only with proof in the transcript. A voice that says its own name gets the name in every part where it does so. A voice that answers when someone says a name is marked `Likely`. Other voices stay `unconfirmed`. Likely and unconfirmed assignments keep their part numbers. Review names against the recording.

## Check the result

The reported word count covers spoken text. The displayed source keeps the local filename or the URL without user information, query or fragment. Check any private details in the filename, URL path, title or speech before sharing.

If a part fails, AuraScribe reports the missing part numbers and keeps the successful parts at their original times. Partial and empty transcripts skip indexing. An index failure leaves the transcript available. If embedding fails, keyword search can still work. Run transcription with the same input and index again to replace that entry and retry embedding. This requests another transcription.
