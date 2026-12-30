use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Turn {
    pub speaker: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Markdown,
    Text,
    Json,
    Srt,
    Vtt,
}

impl OutputFormat {
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        match s.to_lowercase().as_str() {
            "md" | "markdown" => Ok(Self::Markdown),
            "txt" | "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            "srt" | "captions" => Ok(Self::Srt),
            "vtt" | "webvtt" => Ok(Self::Vtt),
            other => anyhow::bail!(
                "Unsupported output format: {other} (expected md, txt, json, srt, vtt)"
            ),
        }
    }
}

/// Put remote text on one line and drop its control characters.
pub fn single_line(text: &str) -> String {
    let mut line = String::new();
    for c in text.chars() {
        if matches!(c, '\u{2028}' | '\u{2029}') || (c.is_control() && c.is_whitespace()) {
            if !line.ends_with(' ') {
                line.push(' ');
            }
        } else if !c.is_control()
            // Direction overrides can make a name read as something else.
            && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            line.push(c);
        }
    }
    line.trim().to_owned()
}

/// Titles, sources and names can hold remote text. Keep each header field on
/// one line, without markup that a Markdown viewer would load or run.
pub(crate) fn header_field(text: &str) -> String {
    single_line(text)
        .replace('\u{2014}', " - ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

pub fn parse_raw_turns(raw: &str) -> Vec<Turn> {
    let re = Regex::new(r"^\*{0,2}\[([^\]\-]+?)\s*-\s*([^\]]+?)\]\s*([^:]+?):\*{0,2}\s*(.*)$")
        .expect("valid regex");

    let mut turns = Vec::new();
    for line in raw.lines() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        if let Some(caps) = re.captures(s) {
            turns.push(Turn {
                start: Some(caps[1].trim().to_string()),
                end: Some(caps[2].trim().to_string()),
                speaker: caps[3].trim().to_string(),
                text: caps[4].trim().to_string(),
            });
        } else if let Some(last) = turns.last_mut() {
            if !s.starts_with("#") && !s.starts_with("---") {
                if !last.text.is_empty() {
                    last.text.push(' ');
                }
                last.text.push_str(s);
            }
        } else {
            turns.push(Turn {
                start: None,
                end: None,
                speaker: "Speaker 1".to_string(),
                text: s.to_string(),
            });
        }
    }
    turns
}

pub fn merge_consecutive_turns(turns: &[Turn], speaker_map: &HashMap<String, String>) -> Vec<Turn> {
    let mut merged: Vec<Turn> = Vec::new();
    for t in turns {
        let resolved = speaker_map
            .get(&t.speaker)
            .cloned()
            .unwrap_or_else(|| t.speaker.clone());
        let clean_text = t.text.replace("\u{2014}", " - ").trim().to_string();
        if clean_text.is_empty() {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if last.speaker == resolved {
                last.text.push(' ');
                last.text.push_str(&clean_text);
                if t.end.is_some() {
                    last.end = t.end.clone();
                }
                continue;
            }
        }
        merged.push(Turn {
            speaker: resolved,
            text: clean_text,
            start: t.start.clone(),
            end: t.end.clone(),
        });
    }
    merged
}

pub fn render_transcript(
    title: &str,
    source: &str,
    model: &str,
    turns: &[Turn],
    format: OutputFormat,
    include_timestamps: bool,
) -> anyhow::Result<String> {
    let clean_title = title.replace("\u{2014}", " - ");
    match format {
        OutputFormat::Json => Ok(serde_json::to_string_pretty(&serde_json::json!({
            "title": clean_title,
            "source": source,
            "model": model,
            "turns": turns,
        }))?),
        OutputFormat::Text => {
            let mut out = String::new();
            for t in turns {
                if include_timestamps {
                    if let (Some(s), Some(e)) = (&t.start, &t.end) {
                        out.push_str(&format!("[{s} - {e}] {}: {}\n\n", t.speaker, t.text));
                        continue;
                    }
                }
                out.push_str(&format!("{}: {}\n\n", t.speaker, t.text));
            }
            Ok(out.trim_end().to_string() + "\n")
        }
        OutputFormat::Srt | OutputFormat::Vtt => Ok(crate::subrip::render(turns, format)),
        OutputFormat::Markdown => {
            let mut out = String::new();
            out.push_str(&format!("# {}\n\n", header_field(title)));
            out.push_str(&format!("- **Source:** {}\n", header_field(source)));
            out.push_str(&format!(
                "- **Model:** `{model}` (speaker-diarized, consecutive turns grouped)\n\n---\n\n"
            ));
            for t in turns {
                if include_timestamps {
                    if let (Some(s), Some(e)) = (&t.start, &t.end) {
                        out.push_str(&format!("**[{s} - {e}] {}:** {}\n\n", t.speaker, t.text));
                        continue;
                    }
                }
                out.push_str(&format!("**{}:** {}\n\n", t.speaker, t.text));
            }
            Ok(out.trim_end().to_string() + "\n")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartSection {
    pub part_number: usize,
    pub time_range: String,
    pub speaker_map: Vec<(String, String)>,
    pub turns: Vec<Turn>,
}

pub struct NamedTranscriptMeta<'a> {
    pub title: &'a str,
    pub source: &'a str,
    pub model: &'a str,
    pub candidate_speakers: &'a [String],
    pub parts: &'a [PartSection],
    pub high_confidence: usize,
    pub medium_confidence: usize,
    pub unconfirmed: usize,
    pub attribution_note: Option<&'a str>,
}

pub fn sanitize_filename_title(title: &str) -> String {
    let cleaned: String = title
        .replace("\u{2014}", " - ")
        .chars()
        .map(|c| match c {
            '/' | '\\' => '-',
            // Windows reads a colon as a drive or stream and refuses the rest.
            ':' | '*' | '?' | '"' | '<' | '>' | '|' if cfg!(windows) => '-',
            c if c.is_control() => '-',
            _ => c,
        })
        .collect();
    // Leave room for " Transcript.json" within a 255-byte component.
    let limit = cleaned
        .char_indices()
        .find(|(i, _)| *i >= 200)
        .map_or(cleaned.len(), |(i, _)| i);
    let trimmed = cleaned[..limit].trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        "Recording".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn default_transcript_filename(title: &str, format: OutputFormat) -> String {
    let ext = match format {
        OutputFormat::Markdown => "md",
        OutputFormat::Text => "txt",
        OutputFormat::Json => "json",
        OutputFormat::Srt => "srt",
        OutputFormat::Vtt => "vtt",
    };
    format!("{} Transcript.{ext}", sanitize_filename_title(title))
}

pub fn default_audio_filename(title: &str) -> String {
    format!("{} Audio.mp3", sanitize_filename_title(title))
}

pub fn parse_timestamp_secs(ts: &str) -> Option<u64> {
    crate::subrip::milliseconds(ts).map(|ms| ms / 1_000)
}

pub fn format_timestamp_secs(total_secs: u64) -> String {
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn shift_turn_timestamps(turns: &[Turn], offset_secs: u64) -> Vec<Turn> {
    if offset_secs == 0 {
        return turns.to_vec();
    }
    let shift = |ts: &Option<String>| {
        ts.as_deref()
            .and_then(crate::subrip::milliseconds)
            .and_then(|ms| {
                let mut stamp = format_timestamp_secs((ms / 1_000).checked_add(offset_secs)?);
                if ms % 1_000 != 0 {
                    stamp.push_str(&format!(".{:03}", ms % 1_000));
                }
                Some(stamp)
            })
            .or_else(|| ts.clone())
    };
    turns
        .iter()
        .map(|t| Turn {
            speaker: t.speaker.clone(),
            text: t.text.clone(),
            start: shift(&t.start),
            end: shift(&t.end),
        })
        .collect()
}

pub fn format_hms(total_secs: u64) -> String {
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

pub fn render_named_transcript(
    meta: &NamedTranscriptMeta<'_>,
    all_turns: &[Turn],
    format: OutputFormat,
    include_timestamps: bool,
) -> anyhow::Result<String> {
    if format != OutputFormat::Markdown {
        return render_transcript(
            meta.title,
            meta.source,
            meta.model,
            all_turns,
            format,
            include_timestamps,
        );
    }

    let mut out = String::new();
    out.push_str(&format!(
        "# {} - Named Transcript\n\n",
        header_field(meta.title)
    ));
    out.push_str(&format!("- **Source:** {}\n", header_field(meta.source)));
    if let Some(note) = meta.attribution_note {
        out.push_str(&format!(
            "- **Transcription:** `{}` | **Speaker attribution:** {}\n",
            meta.model,
            header_field(note)
        ));
    } else if !meta.candidate_speakers.is_empty() {
        out.push_str(&format!(
            "- **Speakers / Roster:** {}\n",
            header_field(&meta.candidate_speakers.join(", "))
        ));
    }
    let seg_count = meta.parts.len().max(1);
    if seg_count > 1 {
        out.push_str(&format!(
            "- **Segments:** {seg_count} x 14-minute segments\n"
        ));
    }
    if let Some(note) = meta.attribution_note {
        out.push_str(&format!(
            "- **Transcription:** `{}` | **Speaker attribution:** {}\n",
            meta.model,
            header_field(note)
        ));
    } else if !meta.candidate_speakers.is_empty() {
        out.push_str(&format!(
            "- **Transcription:** `{}` | **Speaker attribution:** Transcript-based matching against {} candidate speakers\n",
            meta.model,
            meta.candidate_speakers.len()
        ));
        let total_slots = meta.high_confidence + meta.medium_confidence + meta.unconfirmed;
        if total_slots > 0 {
            out.push_str(&format!(
                "- **Attribution coverage:** {} high-confidence, {} medium-confidence (`Likely ...`), {} unconfirmed speaker slots across {} {}\n",
                meta.high_confidence,
                meta.medium_confidence,
                meta.unconfirmed,
                seg_count,
                if seg_count == 1 { "part" } else { "parts" }
            ));
        }
    } else {
        out.push_str(&format!(
            "- **Transcription:** `{}` (speaker-diarized, consecutive turns grouped)\n",
            meta.model
        ));
    }
    out.push_str("\n---\n\n");

    let multi_part = meta.parts.len() > 1;
    for part in meta.parts {
        if multi_part {
            out.push_str(&format!(
                "## Part {} ({})\n\n",
                part.part_number, part.time_range
            ));
        }
        if !part.speaker_map.is_empty() {
            let legend: Vec<String> = part
                .speaker_map
                .iter()
                .map(|(k, v)| format!("{} -> {}", header_field(k), header_field(v)))
                .collect();
            if multi_part {
                out.push_str(&format!(
                    "> **Speakers in Part {}:** {}\n\n",
                    part.part_number,
                    legend.join(" | ")
                ));
            } else {
                out.push_str(&format!("> **Speakers:** {}\n\n", legend.join(" | ")));
            }
        }
        for t in &part.turns {
            if include_timestamps {
                if let (Some(s), Some(e)) = (&t.start, &t.end) {
                    out.push_str(&format!("**{}** `[{s} - {e}]`: {}\n\n", t.speaker, t.text));
                    continue;
                }
            }
            out.push_str(&format!("**{}:** {}\n\n", t.speaker, t.text));
        }
    }

    Ok(out.trim_end().to_string() + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_transcript_matches_shared_fixture() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/formatters.json")).unwrap();
        let f = &fixture["transcript"];
        let parts: Vec<PartSection> = serde_json::from_value(f["parts"].clone()).unwrap();
        let candidates: Vec<String> =
            serde_json::from_value(f["candidate_speakers"].clone()).unwrap();
        let meta = NamedTranscriptMeta {
            title: f["title"].as_str().unwrap(),
            source: f["source"].as_str().unwrap(),
            model: f["model"].as_str().unwrap(),
            candidate_speakers: &candidates,
            parts: &parts,
            high_confidence: f["high_confidence"].as_u64().unwrap() as usize,
            medium_confidence: f["medium_confidence"].as_u64().unwrap() as usize,
            unconfirmed: f["unconfirmed"].as_u64().unwrap() as usize,
            attribution_note: None,
        };
        for ext in ["md", "txt", "json", "srt", "vtt"] {
            let actual = render_named_transcript(
                &meta,
                &parts[0].turns,
                OutputFormat::parse(ext).unwrap(),
                f["include_timestamps"].as_bool().unwrap(),
            )
            .unwrap();
            assert_eq!(actual, f["expected"][ext].as_str().unwrap(), "{ext}");
        }
    }

    #[test]
    fn remote_titles_stay_on_one_line_without_control_characters_or_markup() {
        let title = "Clip\u{1b}[31m\r\n\n<img src=x> Q&A\u{7}";
        assert_eq!(single_line(title), "Clip[31m <img src=x> Q&A");
        let names = ["A & <b>".to_string()];
        let meta = NamedTranscriptMeta {
            title,
            source: "https://example.org/a&b<i>\n# Extra",
            model: "m",
            candidate_speakers: &names,
            parts: &[],
            high_confidence: 0,
            medium_confidence: 0,
            unconfirmed: 0,
            attribution_note: None,
        };
        let named = render_named_transcript(&meta, &[], OutputFormat::Markdown, false).unwrap();
        assert!(named.starts_with("# Clip\\[31m &lt;img src=x> Q&amp;A - Named Transcript\n\n"));
        assert!(named.contains("- **Source:** https://example.org/a&amp;b&lt;i> # Extra\n"));
        assert!(named.contains("- **Speakers / Roster:** A &amp; &lt;b>\n"));
        let plain = render_transcript(title, "s", "m", &[], OutputFormat::Markdown, false).unwrap();
        assert!(plain.starts_with("# Clip\\[31m &lt;img src=x> Q&amp;A\n\n"));
        assert!(!format!("{named}{plain}").contains(['\u{1b}', '\u{7}']));
    }

    #[test]
    fn header_links_are_plain_text_and_direction_overrides_are_dropped() {
        assert_eq!(
            header_field("![x](https:attacker.example/p.gif)"),
            r"!\[x\](https:attacker.example/p.gif)"
        );
        assert_eq!(header_field(r"\[x\](u)"), r"\\\[x\\\](u)");
        for c in ('\u{202a}'..='\u{202e}').chain('\u{2066}'..='\u{2069}') {
            assert_eq!(single_line(&format!("a{c}b")), "ab");
        }
        // Emoji and several scripts depend on joiners.
        for text in ["👩\u{200d}💻", "می\u{200c}خواهم"] {
            assert_eq!(single_line(text), text);
        }
    }

    #[test]
    fn titles_never_choose_a_hidden_filename() {
        for title in [".x", ". .x", " . . .x", "\u{3000}.x"] {
            assert_eq!(sanitize_filename_title(title), "x");
        }
        assert_eq!(sanitize_filename_title(". ."), "Recording");
    }

    #[test]
    fn titles_never_choose_a_windows_drive() {
        let expected = if cfg!(windows) {
            "D-notes- why-"
        } else {
            "D:notes: why?"
        };
        assert_eq!(sanitize_filename_title("D:notes: why?"), expected);
    }

    #[test]
    fn merges_consecutive_same_speaker_and_strips_timestamps() {
        let raw = "**[00:01.00 - 00:03.00] Speaker 1:** Hello there.\n**[00:03.20 - 00:06.50] Speaker 1:** Welcome back!\n**[00:07.00 - 00:09.00] Speaker 2:** Thanks for having me.\n";
        let turns = parse_raw_turns(raw);
        let mut map = HashMap::new();
        map.insert("Speaker 1".to_string(), "Auny".to_string());
        map.insert("Speaker 2".to_string(), "Guest".to_string());
        let merged = merge_consecutive_turns(&turns, &map);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].speaker, "Auny");
        assert_eq!(merged[0].text, "Hello there. Welcome back!");
        assert_eq!(merged[1].speaker, "Guest");

        let md = render_transcript(
            "Demo",
            "sample.mp3",
            "gemini-transcribe-1",
            &merged,
            OutputFormat::Markdown,
            false,
        )
        .unwrap();
        assert!(!md.contains("[00:01.00"));
        assert!(md.contains("**Auny:** Hello there. Welcome back!"));
        assert!(!md.contains('\u{2014}'));
    }

    #[test]
    fn shifts_chunk_turn_timestamps_by_offset() {
        let raw = "[00:00 - 00:10] Speaker 1: Hello.\n[00:10 - 00:20] Speaker 2: Hi.";
        let turns = parse_raw_turns(raw);
        let shifted = shift_turn_timestamps(&turns, 840);
        assert_eq!(shifted[0].start.as_deref(), Some("14:00"));
        assert_eq!(shifted[0].end.as_deref(), Some("14:10"));
        assert_eq!(shifted[1].end.as_deref(), Some("14:20"));
        // A zero offset leaves the strings untouched.
        let same = shift_turn_timestamps(&turns, 0);
        assert_eq!(same[0].start.as_deref(), Some("00:00"));
        assert_eq!(same[0].end.as_deref(), Some("00:10"));
    }

    #[test]
    fn captions_keep_fractional_times_across_chunks() {
        let raw = "[00:01.075 - 00:03.50] Speaker 1: Yes & no <hello> -->";
        let shifted = shift_turn_timestamps(&parse_raw_turns(raw), 5 * 840);
        let vtt = OutputFormat::parse("vtt").unwrap();
        assert_eq!(vtt, OutputFormat::Vtt);
        assert_eq!(
            default_transcript_filename("Clip", vtt),
            "Clip Transcript.vtt"
        );
        let text = render_transcript("Clip", "clip.mp3", "model", &shifted, vtt, false).unwrap();
        assert_eq!(text, "WEBVTT\n\n01:10:01.075 --> 01:10:03.500\nSpeaker 1: Yes &amp; no &lt;hello&gt; --&gt;\n\n");
        let srt = render_transcript(
            "Clip",
            "clip.mp3",
            "model",
            &shifted,
            OutputFormat::Srt,
            false,
        )
        .unwrap();
        assert!(srt.starts_with("1\n01:10:01,075 --> 01:10:03,500\n"));
    }

    #[test]
    fn multibyte_filename_fits_on_disk() {
        let filename = default_transcript_filename(&"語".repeat(120), OutputFormat::Json);
        assert!(filename.len() < 255);
        assert!(filename.ends_with(" Transcript.json"));
    }

    #[test]
    fn timestamp_render_and_parse_handle_hours() {
        assert_eq!(format_timestamp_secs(5 * 840 + 30), "1:10:30");
        assert_eq!(format_timestamp_secs(3600), "1:00:00");
        assert_eq!(format_timestamp_secs(59 * 60 + 59), "59:59");
        assert_eq!(parse_timestamp_secs("14:00"), Some(840));
        assert_eq!(parse_timestamp_secs("1:10:30"), Some(4230));
        assert_eq!(parse_timestamp_secs("00:30"), Some(30));
    }

    #[test]
    fn named_transcript_and_default_filenames() {
        assert_eq!(
            default_transcript_filename("The Salon | AI", OutputFormat::Markdown),
            "The Salon | AI Transcript.md"
        );
        assert_eq!(
            default_audio_filename("The Salon | AI"),
            "The Salon | AI Audio.mp3"
        );
        let parts = vec![PartSection {
            part_number: 1,
            time_range: "00:00:00 - 00:14:00".to_string(),
            speaker_map: vec![("Speaker 1".to_string(), "Auny".to_string())],
            turns: vec![Turn {
                speaker: "Auny".to_string(),
                text: "Hello world.".to_string(),
                start: Some("00:00".to_string()),
                end: Some("00:02".to_string()),
            }],
        }];
        let roster = vec!["Auny".to_string()];
        let meta = NamedTranscriptMeta {
            title: "The Salon | AI",
            source: "https://x.com/i/spaces/123",
            model: "gemini-transcribe-1",
            candidate_speakers: &roster,
            parts: &parts,
            high_confidence: 1,
            medium_confidence: 0,
            unconfirmed: 0,
            attribution_note: None,
        };
        let md =
            render_named_transcript(&meta, &parts[0].turns, OutputFormat::Markdown, false).unwrap();
        assert!(md.contains("# The Salon | AI - Named Transcript"));
        assert!(md.contains("> **Speakers:** Speaker 1 -> Auny"));
        assert!(md.contains("**Auny:** Hello world."));
        assert!(!md.contains('\u{2014}'));
    }
}
