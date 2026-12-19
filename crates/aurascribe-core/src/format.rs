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
}

impl OutputFormat {
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        match s.to_lowercase().as_str() {
            "md" | "markdown" => Ok(Self::Markdown),
            "txt" | "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            "srt" | "captions" => Ok(Self::Srt),
            other => anyhow::bail!("Unsupported output format: {other} (expected md, txt, json, srt)"),
        }
    }
}

pub fn parse_raw_turns(raw: &str) -> Vec<Turn> {
    let re = Regex::new(
        r"^\*{0,2}\[([^\]\-]+?)\s*-\s*([^\]]+?)\]\s*([^:]+?):\*{0,2}\s*(.*)$",
    )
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
        OutputFormat::Srt => {
            let mut out = String::new();
            for (idx, t) in turns.iter().enumerate() {
                let s = t.start.as_deref().unwrap_or("00:00:00,000");
                let e = t.end.as_deref().unwrap_or("00:00:05,000");
                out.push_str(&format!("{}\n{} --> {}\n{}: {}\n\n", idx + 1, s, e, t.speaker, t.text));
            }
            Ok(out.trim_end().to_string() + "\n")
        }
        OutputFormat::Markdown => {
            let mut out = String::new();
            out.push_str(&format!("# {clean_title}\n\n"));
            out.push_str(&format!("- **Source:** {source}\n"));
            out.push_str(&format!("- **Model:** `{model}` (speaker-diarized, consecutive turns grouped)\n\n---\n\n"));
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

#[cfg(test)]
mod tests {
    use super::*;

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

        let md = render_transcript("Demo", "sample.mp3", "gemini-transcribe-1", &merged, OutputFormat::Markdown, false).unwrap();
        assert!(!md.contains("[00:01.00"));
        assert!(md.contains("**Auny:** Hello there. Welcome back!"));
        assert!(!md.contains('\u{2014}'));
    }
}
