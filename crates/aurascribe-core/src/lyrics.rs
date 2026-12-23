use crate::format::{default_audio_filename, sanitize_filename_title};
use crate::gemini::GeminiClient;
use crate::media::{prepare_chunks, resolve_input, PreparedMp3, CHUNK_SECS};
use crate::subrip::stamp;
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::fmt::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_MODEL: &str = "gemini-4-hydrogen";
pub(crate) const LYRICS_PROMPT: &str = r#"Transcribe only the words sung in this recording, in the original language.
Return JSON: {"bpm":"108","key":"D minor","mood":"Hopeful","sections":[{"label":"Verse 1","lines":["One line","Another line (echo)"]}]}.
Estimate BPM, musical key and mood as strings, using "Unknown" if uncertain.
Use only Intro, Verse 1, Verse 2 (continue numbering), Pre-Chorus, Chorus, Bridge and Outro as labels, without brackets. Include sections in performance order. Repeat every sung line in full, including repeated choruses. Write backing vocals in parentheses beside the lead. One sung line per string, without timestamps or commentary.
Do not invent missing lyrics. Return an empty sections array for instrumental audio."#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LyricsFormat {
    Md,
    Lrc,
    Srt,
}

impl LyricsFormat {
    pub fn parse(format: &str) -> Result<Self> {
        match format {
            "md" => Ok(Self::Md),
            "lrc" => Ok(Self::Lrc),
            "srt" => Ok(Self::Srt),
            _ => bail!("Expected lyrics format md, lrc or srt"),
        }
    }

    pub fn filename(self, title: &str) -> String {
        let suffix = match self {
            Self::Md => " Lyrics.md",
            Self::Lrc => ".lrc",
            Self::Srt => " Lyrics.srt",
        };
        format!("{}{suffix}", sanitize_filename_title(title))
    }
}

#[derive(Debug, Deserialize)]
struct Section {
    label: String,
    lines: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Lyrics {
    bpm: String,
    key: String,
    mood: String,
    sections: Vec<Section>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Word {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug)]
pub struct LyricsResult {
    pub title: String,
    pub default_filename: String,
    pub audio_path: Option<PathBuf>,
    pub rendered: String,
    pub lines: usize,
    pub bpm: String,
    pub key: String,
    pub mood: String,
    pub models: Vec<String>,
}

fn clean(s: &str) -> String {
    s.replace('\u{2014}', " - ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Lyrics {
    pub(crate) fn parse(raw: &str) -> Result<Self> {
        let mut data: serde_json::Value = serde_json::from_str(raw)?;
        if data["bpm"].is_number() {
            data["bpm"] = data["bpm"].to_string().into();
        }
        let mut song: Self = serde_json::from_value(data)?;
        for field in [&mut song.bpm, &mut song.key, &mut song.mood] {
            *field = clean(field);
            ensure!(!field.is_empty(), "Missing song metadata");
        }
        for section in &mut song.sections {
            let label = section.label.trim().trim_matches(['[', ']']);
            ensure!(
                matches!(
                    label,
                    "Intro" | "Pre-Chorus" | "Chorus" | "Bridge" | "Outro"
                ) || label
                    .strip_prefix("Verse ")
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_some_and(|n| n > 0),
                "Invalid song section label"
            );
            section.label = label.to_owned();
            section.lines = section
                .lines
                .iter()
                .flat_map(|s| s.lines())
                .map(clean)
                .filter(|s| !s.is_empty())
                .collect();
        }
        Ok(song)
    }

    fn lines(&self) -> impl Iterator<Item = &String> {
        self.sections.iter().flat_map(|section| &section.lines)
    }

    fn render(&self, title: &str, format: LyricsFormat, times: &[(u64, u64)]) -> Result<String> {
        ensure!(self.lines().next().is_some(), "No sung lyrics detected");
        if format == LyricsFormat::Md {
            let mut out = format!(
                "# {} - Lyrics\n\n- **BPM:** {}\n- **Key:** {}\n- **Mood:** {}\n\n---\n",
                clean(title),
                self.bpm,
                self.key,
                self.mood
            );
            for section in &self.sections {
                writeln!(out, "\n[{}]", section.label)?;
                if !section.lines.is_empty() {
                    writeln!(out, "\n{}", section.lines.join("  \n"))?;
                }
            }
            return Ok(out);
        }

        ensure!(times.len() == self.lines().count(), "Missing lyric timings");
        let mut out = String::new();
        for (i, (line, &(start, end))) in self.lines().zip(times).enumerate() {
            ensure!(
                end > start && (i == 0 || start >= times[i - 1].0),
                "Invalid lyric timestamps"
            );
            if format == LyricsFormat::Lrc {
                writeln!(
                    out,
                    "[{:02}:{:02}.{:02}] {line}",
                    start / 60000,
                    start / 1000 % 60,
                    start / 10 % 100
                )?;
            } else {
                writeln!(
                    out,
                    "{}\n{} --> {}\n{line}\n",
                    i + 1,
                    stamp(start, ','),
                    stamp(end, ',')
                )?;
            }
        }
        Ok(out)
    }
}

fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    static TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}]|[^\s\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}]+").unwrap()
    });
    TOKEN
        .find_iter(text)
        .map(|word| {
            word.as_str()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
}

fn align(song: &Lyrics, words: &[Word], offset: u64) -> Result<Vec<(u64, u64)>> {
    let lyrics: Vec<_> = song
        .lines()
        .enumerate()
        .flat_map(|(line, text)| tokens(text).map(move |token| (line, token)))
        .collect();
    let audio: Vec<_> = words
        .iter()
        .flat_map(|word| tokens(&word.text).map(move |token| (word, token)))
        .collect();

    // Longest common subsequence across the whole part prevents an omitted
    // word from pulling the rest of a verse into the next matching chorus.
    let n = audio.len();
    let cells = lyrics.len().saturating_mul(n);
    ensure!(
        cells <= 32_000_000,
        "Too many words to align. Try a shorter recording."
    );
    // Among equally long matches prefer covering more lines. A separate
    // score for an already anchored line keeps an echo from stealing the
    // only annotation for a repeated lead on the following line.
    #[derive(Clone, Copy)]
    enum Step {
        SkipLyric,
        SkipAudio,
        Match,
    }
    let mut steps = vec![[Step::SkipLyric; 2]; cells];
    let mut score = vec![[(0usize, 0usize); 2]; n + 1];
    for (i, (line, token)) in lyrics.iter().enumerate().rev() {
        let same_line = usize::from(lyrics.get(i + 1).is_some_and(|next| next.0 == *line));
        let mut diagonal = [(0, 0); 2];
        for j in (0..n).rev() {
            let below = score[j];
            for anchored in 0..2 {
                let mut best = below[anchored * same_line];
                let step = &mut steps[i * n + j][anchored];
                if score[j + 1][anchored] > best {
                    best = score[j + 1][anchored];
                    *step = Step::SkipAudio;
                }
                let (matches, lines) = diagonal[same_line];
                let take = (matches + 1, lines + 1 - anchored);
                if *token == audio[j].1 && take >= best {
                    best = take;
                    *step = Step::Match;
                }
                score[j][anchored] = best;
            }
            diagonal = below;
        }
    }

    let mut spans = vec![None; song.lines().count()];
    let (mut i, mut j) = (0, 0);
    while i < lyrics.len() && j < n {
        let line = lyrics[i].0;
        match steps[i * n + j][usize::from(spans[line].is_some())] {
            Step::SkipAudio => j += 1,
            Step::SkipLyric => i += 1,
            Step::Match => {
                let word = audio[j].0;
                let start = word
                    .start_ms
                    .checked_add(offset)
                    .context("Invalid word start")?;
                let end = word
                    .end_ms
                    .checked_add(offset)
                    .context("Invalid word end")?;
                let span = spans[line].get_or_insert((start, end));
                span.1 = span.1.max(end);
                i += 1;
                j += 1;
            }
        }
    }
    spans
        .into_iter()
        .enumerate()
        .map(|(line, span)| {
            span.with_context(|| {
                format!(
                    "No matching word timestamps for lyric line {}. Try --format md.",
                    line + 1
                )
            })
        })
        .collect()
}

pub async fn transcribe_lyrics(
    client: &GeminiClient,
    input: &str,
    format: LyricsFormat,
    model: &str,
    save_audio: Option<&Path>,
    progress: impl Fn(usize, usize) + Send + Sync,
) -> Result<LyricsResult> {
    ensure!(!model.trim().is_empty(), "Expected a lyrics model");
    let tmp = tempfile::TempDir::new()?;
    let source = resolve_input(input, tmp.path()).await?;
    let title = source.title;
    let requested = save_audio.map(Path::to_owned);
    let audio_name = default_audio_filename(&title);
    let (_tmp, chunks, audio) = tokio::task::spawn_blocking(move || {
        let audio = requested
            .map(|path| PreparedMp3::new(&source.local_audio_path, &path, &audio_name, false))
            .transpose()?;
        let chunks = prepare_chunks(&source.local_audio_path, tmp.path())?;
        Ok::<_, anyhow::Error>((tmp, chunks, audio))
    })
    .await??;
    let mut song: Option<Lyrics> = None;
    let mut times = Vec::new();
    let mut models = Vec::new();
    for (i, (path, mime)) in chunks.iter().enumerate() {
        let bytes = tokio::fs::read(path).await?;
        let (part, used) = client.song_lyrics(&bytes, mime, model).await?;
        if !models.contains(&used) {
            models.push(used);
        }
        if format != LyricsFormat::Md && part.lines().next().is_some() {
            let words = client.lyric_words(&bytes, mime).await?;
            times.extend(
                align(&part, &words, i as u64 * CHUNK_SECS * 1000)
                    .with_context(|| format!("Cannot sync lyrics in part {}", i + 1))?,
            );
        }
        if let Some(song) = &mut song {
            song.sections.extend(part.sections);
        } else {
            song = Some(part);
        }
        progress(i + 1, chunks.len());
    }
    let song = song.context("No audio to transcribe")?;
    let rendered = song.render(&title, format, &times)?;
    if format != LyricsFormat::Md {
        models.push("gemini-transcribe-1".into());
    }
    Ok(LyricsResult {
        default_filename: format.filename(&title),
        title,
        audio_path: audio.map(PreparedMp3::persist).transpose()?,
        rendered,
        lines: song.lines().count(),
        bpm: song.bpm,
        key: song.key,
        mood: song.mood,
        models,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn fixture() -> Value {
        let mut fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/formatters.json")).unwrap();
        fixture["lyrics"].take()
    }

    #[test]
    fn matches_shared_lyrics_in_all_formats() {
        assert_lyrics(&fixture());
    }

    #[test]
    fn omitted_echoes_leave_both_lead_vocals_timed() {
        let f: Value =
            serde_json::from_str(include_str!("../../../fixtures/formatters.json")).unwrap();
        assert_lyrics(&f["lyricsCases"][0]);
    }

    #[test]
    fn aligns_unsegmented_cjk_lines_to_character_annotations() {
        let f: Value =
            serde_json::from_str(include_str!("../../../fixtures/formatters.json")).unwrap();
        assert_lyrics(&f["lyricsCases"][1]);
    }

    fn assert_lyrics(f: &Value) {
        let song = Lyrics::parse(&f.to_string()).unwrap();
        let words: Vec<Word> = serde_json::from_value(f["words"].clone()).unwrap();
        let times = align(&song, &words, 0).unwrap();
        for (ext, filename) in [
            ("md", "A-B Lyrics.md"),
            ("lrc", "A-B.lrc"),
            ("srt", "A-B Lyrics.srt"),
        ] {
            let format = LyricsFormat::parse(ext).unwrap();
            assert_eq!(format.filename("A/B"), filename);
            let actual = song
                .render(f["title"].as_str().unwrap(), format, &times)
                .unwrap();
            assert_eq!(actual, f["expected"][ext].as_str().unwrap(), "{ext}");
        }
    }

    #[test]
    fn preserves_structure_and_cleans_multiline_fields() {
        let mut f = fixture();
        f["bpm"] = json!(128);
        f["sections"] = json!([
            {"label":"[Intro]", "lines":[]},
            {"label":"Verse 1", "lines":["  Hi\nthere (hey!)"]},
            {"label":"Pre-Chorus", "lines":["Hello"]},
            {"label":"Chorus", "lines":["Yes"]},
            {"label":"Verse 2", "lines":["One"]},
            {"label":"Bridge", "lines":["Two"]},
            {"label":"Outro", "lines":["Bye"]}
        ]);
        let song = Lyrics::parse(&f.to_string()).unwrap();
        let md = song.render("X\u{2014}Y", LyricsFormat::Md, &[]).unwrap();
        assert!(md.starts_with("# X - Y - Lyrics\n\n- **BPM:** 128"));
        assert!(md.contains("[Intro]\n\n[Verse 1]\n\nHi  \nthere (hey!)\n\n[Pre-Chorus]"));
        assert!(md.contains("[Verse 2]\n\nOne\n\n[Bridge]\n\nTwo\n\n[Outro]\n\nBye\n"));
        f["sections"][0]["label"] = json!("Unknown");
        assert!(Lyrics::parse(&f.to_string()).is_err());
        f["sections"] = json!([]);
        assert!(Lyrics::parse(&f.to_string())
            .unwrap()
            .render("Silent", LyricsFormat::Md, &[])
            .is_err());
    }

    #[test]
    fn aligns_across_word_omissions_insertions_repeats_and_part_offsets() {
        let mut f = fixture();
        f["sections"][0]["lines"][0] = json!("One small lantern");
        let song = Lyrics::parse(&f.to_string()).unwrap();
        let mut words: Vec<Word> = serde_json::from_value(f["words"].clone()).unwrap();
        words.insert(
            0,
            Word {
                text: "Oh".into(),
                start_ms: 0,
                end_ms: 980,
            },
        );
        let times = align(&song, &words, 4_200_000).unwrap();
        assert_eq!(times[0], (4201205, 4202360));
        assert_eq!(times[3], (4273130, 4274960));
        assert!(song
            .render("Song", LyricsFormat::Lrc, &times)
            .unwrap()
            .starts_with("[70:01.20] One small lantern\n"));
        assert!(song
            .render("Song", LyricsFormat::Srt, &times)
            .unwrap()
            .starts_with("1\n01:10:01,205 --> 01:10:02,360\n"));
        assert!(align(&song, &words[..5], 0).is_err());
        assert!(align(&song, &[], 0).is_err());
        assert!(song.render("Song", LyricsFormat::Lrc, &[]).is_err());
    }
}
