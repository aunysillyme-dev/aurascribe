use anyhow::{ensure, Result};
use futures::stream::{self, StreamExt};
use reqwest::Url;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::format::{
    default_audio_filename, default_transcript_filename, format_hms, merge_consecutive_turns,
    parse_raw_turns, render_named_transcript, shift_turn_timestamps, NamedTranscriptMeta,
    OutputFormat, PartSection, Turn,
};
use crate::gemini::{check_model, GeminiClient, TranscribeOptions};
use crate::index::{index_passages, TranscriptIndex};
use crate::media::{prepare_chunks, private_temp_dir, resolve_input, PreparedMp3, CHUNK_SECS};

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub input: String,
    pub title_override: Option<String>,
    pub speakers: Vec<String>,
    pub vocab: Vec<String>,
    pub language_codes: Vec<String>,
    pub mode: String,
    pub format: OutputFormat,
    pub include_timestamps: bool,
    pub concurrency: usize,
    pub index_db: Option<PathBuf>,
    pub embed_dim: usize,
    pub model: String,
    pub save_audio: Option<PathBuf>,
    /// Replace an existing file when `save_audio` names one.
    pub overwrite_audio: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PipelineResult {
    pub title: String,
    pub default_filename: String,
    pub source: String,
    pub chunks_processed: usize,
    pub raw_turns: usize,
    pub merged_turns: usize,
    pub words: usize,
    pub rendered: String,
    pub indexed_doc_id: Option<i64>,
    pub audio_path: Option<PathBuf>,
    pub models: Vec<String>,
    pub embedded: bool,
    pub warnings: Vec<String>,
    /// One-based part numbers, matching the Markdown headings.
    pub failed_parts: Vec<usize>,
}

pub async fn run_transcription_pipeline(
    client: &GeminiClient,
    cfg: &PipelineConfig,
) -> Result<PipelineResult> {
    run_transcription_pipeline_with_progress(client, cfg, |_, _| {}).await
}

pub async fn run_transcription_pipeline_with_progress(
    client: &GeminiClient,
    cfg: &PipelineConfig,
    progress: impl Fn(usize, usize) + Send + Sync,
) -> Result<PipelineResult> {
    ensure!(
        (1..=6).contains(&cfg.concurrency),
        "Concurrency must be between 1 and 6"
    );
    ensure!(
        cfg.mode != "smart" || !matches!(cfg.format, OutputFormat::Srt | OutputFormat::Vtt),
        "Captions require word timestamps. Use --mode verbatim with SRT or WebVTT."
    );
    check_model(&cfg.model)?;
    let mut warnings = Vec::new();
    let tmp = private_temp_dir()?;
    let resolved = resolve_input(&cfg.input, tmp.path()).await?;
    let title = cfg.title_override.clone().unwrap_or(resolved.title);

    let source_path = resolved.local_audio_path;
    let audio = match &cfg.save_audio {
        Some(path) => {
            let name = default_audio_filename(&title);
            Some(PreparedMp3::new(&source_path, path, &name, true, cfg.overwrite_audio).await?)
        }
        None => None,
    };
    let chunks = prepare_chunks(&source_path, tmp.path()).await?;

    let candidate_speakers = unique_terms(
        cfg.speakers
            .iter()
            .chain(&resolved.candidate_speakers)
            .map(|name| speaker_name(name)),
    );
    let vocab = vocabulary(&candidate_speakers, &cfg.vocab, &mut warnings);
    let total_chunks = chunks.len();
    ensure!(total_chunks > 0, "No audio chunks to transcribe");
    let opts = TranscribeOptions {
        model: cfg.model.clone(),
        mode: cfg.mode.clone(),
        custom_vocabulary: vocab,
        language_codes: unique_terms(cfg.language_codes.iter().cloned()),
        ..TranscribeOptions::default()
    };

    // Indexing is optional. Check the database before the first billed call,
    // but preserve the transcript even when opening or writing the index fails.
    let index = cfg
        .index_db
        .as_deref()
        .and_then(|db_path| match open_index(db_path) {
            Ok(index) => Some(index),
            Err(err) => {
                warnings.push(format!("Cannot open index {}: {err:#}", db_path.display()));
                None
            }
        });
    let jobs = stream::iter(chunks.into_iter().enumerate())
        .map(|(idx, (path, mime))| {
            let opts = &opts;
            async move {
                let result = match tokio::fs::read(path).await {
                    Ok(bytes) => client.transcribe_bytes(&bytes, &mime, opts).await,
                    Err(err) => Err(err.into()),
                };
                (idx, result)
            }
        })
        .buffer_unordered(cfg.concurrency)
        .enumerate()
        .map(|(done, result)| {
            progress(done + 1, total_chunks);
            result
        });
    let mut results = jobs.collect::<Vec<_>>().await;
    results.sort_by_key(|(idx, _)| *idx);
    let recording = Recording {
        title,
        audio,
        candidate_speakers,
        speaker_timeline: resolved.speaker_timeline,
        index,
        warnings,
    };
    finish_transcript(
        client,
        cfg,
        recording,
        results.into_iter().map(|(_, result)| result).collect(),
    )
    .await
}

struct Recording {
    title: String,
    audio: Option<PreparedMp3>,
    candidate_speakers: Vec<String>,
    speaker_timeline: Option<crate::spaces::SpeakerTimeline>,
    index: Option<TranscriptIndex>,
    warnings: Vec<String>,
}

async fn finish_transcript(
    client: &GeminiClient,
    cfg: &PipelineConfig,
    recording: Recording,
    results: Vec<Result<(String, String)>>,
) -> Result<PipelineResult> {
    let Recording {
        title,
        audio,
        candidate_speakers,
        speaker_timeline,
        index,
        mut warnings,
    } = recording;
    let source = display_source(&cfg.input);
    let default_filename = default_transcript_filename(&title, cfg.format);
    let total_chunks = results.len();
    let mut failed_parts = Vec::new();
    let mut models = Vec::new();
    let mut all_turns: Vec<Turn> = Vec::new();
    let mut parts: Vec<PartSection> = Vec::new();
    let mut raw_turns_count = 0usize;
    let mut high_confidence = 0usize;
    let mut medium_confidence = 0usize;
    let mut unconfirmed = 0usize;

    let speaker_maps: Vec<Result<HashMap<String, String>>> = if speaker_timeline.is_some() {
        (0..total_chunks).map(|_| Ok(HashMap::new())).collect()
    } else {
        let texts: Vec<String> = results
            .iter()
            .map(|result| {
                result
                    .as_ref()
                    .map_or(String::new(), |(text, _)| text.clone())
            })
            .collect();
        stream::iter(texts)
            .map(|text| {
                let (names, title) = (&candidate_speakers, &title);
                async move {
                    let detected = detected_speakers(&parse_raw_turns(&text));
                    client
                        .attribute_speakers(&text, &detected, names, title)
                        .await
                }
            })
            .buffered(cfg.concurrency)
            .collect::<Vec<_>>()
            .await
    };

    for (idx, (result, speaker_map)) in results.into_iter().zip(speaker_maps).enumerate() {
        let (raw_text, used_model) = match result {
            Ok(output) => output,
            Err(err) => {
                failed_parts.push(idx + 1);
                warnings.push(format!(
                    "Transcription failed for part {}: {err:#}",
                    idx + 1
                ));
                parts.push(PartSection {
                    part_number: idx + 1,
                    time_range: part_time_range(idx, total_chunks, &[]),
                    speaker_map: Vec::new(),
                    turns: Vec::new(),
                });
                continue;
            }
        };
        if !models.contains(&used_model) {
            models.push(used_model);
        }
        let parsed = parse_raw_turns(&raw_text);
        let offset = idx as u64 * CHUNK_SECS;
        let mut turns = shift_turn_timestamps(&parsed, offset);
        if idx > 0 && matches!(cfg.format, OutputFormat::Srt | OutputFormat::Vtt) {
            // A chunk of plain text still starts on its own timeline.
            if let Some(first) = turns.first_mut() {
                if first.start.is_none() && first.end.is_none() {
                    first.start = Some(format_hms(offset));
                }
            }
        }
        raw_turns_count += turns.len();
        let mut ordered_map = Vec::new();
        if let Some(ref timeline) = speaker_timeline {
            let (conf, uns) = timeline.assign_part_turns(&mut turns);
            high_confidence += conf;
            unconfirmed += uns;
        } else {
            let detected = detected_speakers(&turns);
            let spk_map = speaker_map.unwrap_or_else(|err| {
                warnings.push(format!(
                    "Speaker attribution failed for part {}: {err:#}",
                    idx + 1
                ));
                HashMap::new()
            });

            let mut names = HashMap::new();
            for label in &detected {
                let (name, confidence) = resolve_speaker(
                    label,
                    spk_map.get(label).map(String::as_str),
                    &candidate_speakers,
                    (total_chunks > 1).then_some(idx + 1),
                );
                if !candidate_speakers.is_empty() {
                    match confidence {
                        Confidence::Confirmed => high_confidence += 1,
                        Confidence::Likely => medium_confidence += 1,
                        Confidence::Unconfirmed => unconfirmed += 1,
                    }
                    ordered_map.push((speaker_name(label), name.clone()));
                }
                names.insert(label.as_str(), name);
            }

            // Keep raw timed spans for captions. Group prose within each part
            // before merging confirmed speakers across adjacent parts.
            for turn in &mut turns {
                turn.speaker = names[turn.speaker.as_str()].clone();
            }
        }
        let chunk_merged = merge_consecutive_turns(&turns, &HashMap::new());
        parts.push(PartSection {
            part_number: idx + 1,
            time_range: part_time_range(idx, total_chunks, &chunk_merged),
            speaker_map: ordered_map,
            turns: chunk_merged,
        });
        all_turns.extend(turns);
    }

    ensure!(!models.is_empty(), "{}", warnings.join("\n"));
    let model = models.join(", ");
    // A missed part must never join speech on opposite sides of the gap.
    let final_turns = if failed_parts.is_empty() {
        merge_consecutive_turns(&all_turns, &HashMap::new())
    } else {
        parts
            .iter()
            .flat_map(|part| part.turns.iter().cloned())
            .collect()
    };
    let attribution_note = speaker_timeline.as_ref().map(|_| {
        "Matched to X's active-microphone record. \"(unsure, H:MM:SS)\" marks overlaps or unclear mic windows."
    });
    let meta = NamedTranscriptMeta {
        title: &title,
        source: &source,
        model: &model,
        candidate_speakers: &candidate_speakers,
        parts: &parts,
        high_confidence,
        medium_confidence,
        unconfirmed,
        attribution_note,
    };
    let render_turns = match cfg.format {
        OutputFormat::Srt | OutputFormat::Vtt => &all_turns,
        _ => &final_turns,
    };
    let rendered =
        render_named_transcript(&meta, render_turns, cfg.format, cfg.include_timestamps)?;

    let mut indexed_doc_id = None;
    let mut embedded = false;
    if let Some(mut idx) = index {
        if !failed_parts.is_empty() || final_turns.is_empty() {
            warnings.push("Skipped indexing a partial or empty transcript".into());
        } else {
            let passages = index_passages(&final_turns);
            let texts: Vec<_> = passages
                .iter()
                .map(|t| format!("{}: {}", t.speaker, t.text))
                .collect();
            let embs = match client.embed_texts(&texts, cfg.embed_dim).await {
                Ok(v)
                    if v.len() == passages.len()
                        && v.iter()
                            .all(|row| row.len() == cfg.embed_dim && !row.is_empty()) =>
                {
                    Some(v)
                }
                Ok(_) => {
                    warnings.push(
                        "Embedding count or dimension mismatch. Using keyword search only.".into(),
                    );
                    None
                }
                Err(err) => {
                    warnings.push(format!(
                        "Embedding failed. Using keyword search only. {err:#}"
                    ));
                    None
                }
            };
            match idx.insert_document_for_input(
                &cfg.input,
                &title,
                &source,
                &model,
                &passages,
                embs.as_deref(),
            ) {
                Ok(id) => {
                    indexed_doc_id = Some(id);
                    embedded = embs.is_some();
                }
                Err(err) => warnings.push(format!("Cannot store transcript in index: {err:#}")),
            }
        }
    }

    let audio_path = if failed_parts.is_empty() {
        audio.map(PreparedMp3::persist).transpose()?
    } else {
        None
    };
    Ok(PipelineResult {
        title,
        default_filename,
        source,
        models,
        embedded,
        warnings,
        chunks_processed: total_chunks - failed_parts.len(),
        failed_parts,
        raw_turns: raw_turns_count,
        merged_turns: final_turns.len(),
        words: final_turns
            .iter()
            .map(|turn| turn.text.split_whitespace().count())
            .sum(),
        rendered,
        indexed_doc_id,
        audio_path,
    })
}

fn detected_speakers(turns: &[Turn]) -> Vec<String> {
    let labels: BTreeSet<_> = turns.iter().map(|turn| turn.speaker.clone()).collect();
    labels.into_iter().collect()
}

fn open_index(path: &Path) -> Result<TranscriptIndex> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    TranscriptIndex::open(path)
}

fn display_source(input: &str) -> String {
    if let Ok(mut url) = Url::parse(input) {
        if matches!(url.scheme(), "http" | "https") {
            url.set_query(None);
            url.set_fragment(None);
            let _ = url.set_username("");
            let _ = url.set_password(None);
            return url.to_string();
        }
    }
    Path::new(input)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn unique_terms(terms: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    terms
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && seen.insert(s.to_lowercase()))
        .collect()
}

fn vocabulary(speakers: &[String], terms: &[String], warnings: &mut Vec<String>) -> Vec<String> {
    let mut vocab = unique_terms(speakers.iter().chain(terms).cloned());
    if vocab.len() > 1_000 {
        warnings.push(format!(
            "Omitted {} terms beyond the 1,000-term vocabulary limit",
            vocab.len() - 1_000
        ));
        vocab.truncate(1_000);
    }
    vocab
}

fn speaker_name(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['*', '_', '[', ']', '<', '>', '`', '\\', '|', '~'], "")
        .replace('\u{2014}', " - ")
        .trim()
        .to_owned()
}

#[derive(Debug, PartialEq, Eq)]
enum Confidence {
    Confirmed,
    Likely,
    Unconfirmed,
}

fn resolve_speaker(
    label: &str,
    mapped: Option<&str>,
    candidates: &[String],
    part: Option<usize>,
) -> (String, Confidence) {
    let label = speaker_name(label);
    let scoped = |name: &str| match part {
        Some(n) => format!("{name} (Part {n})"),
        None => name.to_owned(),
    };
    if let Some(name) = mapped {
        if candidates.iter().any(|candidate| candidate == name) {
            return (name.to_owned(), Confidence::Confirmed);
        }
        if let Some(likely) = name.strip_prefix("Likely ") {
            if candidates.iter().any(|candidate| candidate == likely) {
                return (scoped(name), Confidence::Likely);
            }
        }
    }
    let fallback = if candidates.is_empty() {
        label
    } else {
        format!("{label} (unconfirmed)")
    };
    (scoped(&fallback), Confidence::Unconfirmed)
}

fn part_time_range(idx: usize, total_chunks: usize, turns: &[Turn]) -> String {
    let start_sec = (idx as u64) * CHUNK_SECS;
    let end_sec = if idx + 1 == total_chunks {
        turns
            .iter()
            .filter_map(|t| t.end.as_deref().and_then(crate::subrip::milliseconds))
            .max()
            .map(|ms| ms.div_ceil(1_000))
            .filter(|&end| end > start_sec)
            .unwrap_or_else(|| (idx as u64 + 1) * CHUNK_SECS)
    } else {
        (idx as u64 + 1) * CHUNK_SECS
    };
    format!("{} - {}", format_hms(start_sec), format_hms(end_sec))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_readable_sources_omit_private_details() {
        assert_eq!(
            display_source("https://example.com/audio.wav?part=123#start"),
            "https://example.com/audio.wav"
        );
        assert_eq!(display_source("/home/studio/lecture.wav"), "lecture.wav");
    }

    #[test]
    fn speaker_names_get_priority_and_terms_are_deduplicated() {
        let speakers = vec![" A ".into(), "a".into(), " B ".into(), "".into()];
        let terms = (0..1_000).map(|n| n.to_string()).collect::<Vec<_>>();
        let mut warnings = Vec::new();
        let words = vocabulary(&speakers, &terms, &mut warnings);
        assert_eq!(words.len(), 1_000);
        assert_eq!(words[0], "A");
        assert_eq!(words[1], "B");
        assert!(warnings[0].contains("Omitted 2"));
        assert_eq!(speaker_name("**Jana\nSmith**"), "Jana Smith");
    }

    #[test]
    fn only_confirmed_names_get_a_cross_part_identity() {
        let roster = vec!["Jana".to_string()];
        let name = |mapped, part| resolve_speaker("Speaker 1", mapped, &roster, Some(part)).0;
        assert_eq!(name(Some("Jana"), 2), "Jana");
        assert_ne!(name(Some("Likely Jana"), 1), name(Some("Likely Jana"), 2));
        assert_eq!(name(Some("Wrong"), 2), "Speaker 1 (unconfirmed) (Part 2)");
        assert_eq!(name(None, 2), name(Some("Wrong"), 2));
    }

    #[tokio::test]
    async fn a_failed_part_preserves_speech_and_timing_without_replacing_the_index() {
        let client = GeminiClient::new("unused".into()).unwrap();
        let dir = private_temp_dir().unwrap();
        let db_path = dir.path().join("nested/archive.db");
        let cfg = PipelineConfig {
            input: "https://example.com/audio.wav?part=123".into(),
            title_override: None,
            speakers: vec![],
            vocab: vec![],
            language_codes: vec![],
            mode: "verbatim".into(),
            format: OutputFormat::Vtt,
            include_timestamps: false,
            concurrency: 1,
            index_db: Some(db_path.clone()),
            embed_dim: 768,
            model: "primary".into(),
            save_audio: None,
            overwrite_audio: true,
        };
        let recording = Recording {
            title: "A long recording".into(),
            audio: None,
            candidate_speakers: vec![],
            speaker_timeline: None,
            index: Some(open_index(&db_path).unwrap()),
            warnings: vec![],
        };
        let parts = vec![
            Ok(("[00:00.055 - 00:01.550] Speaker 1: Hello there\n[00:03.2 - 00:04] Speaker 1: Again".into(), "primary".into())),
            Err(anyhow::anyhow!("unavailable")),
            Ok(("[00:00.25 - 00:01] Speaker 1: Goodbye".into(), "fallback".into())),
            Ok((String::new(), "primary".into())),
        ];
        let result = finish_transcript(&client, &cfg, recording, parts)
            .await
            .unwrap();
        assert_eq!(result.words, 4);
        assert_eq!(result.failed_parts, vec![2]);
        assert_eq!(result.chunks_processed, 3);
        assert_eq!(result.merged_turns, 2);
        assert_eq!(result.models, ["primary", "fallback"]);
        assert!(result.rendered.contains("00:00:03.200 --> 00:00:04.000"));
        assert!(result.rendered.contains("00:28:00.250 --> 00:28:01.000"));
        assert!(result.rendered.contains("Speaker 1 (Part 3): Goodbye"));
        assert_eq!(result.source, "https://example.com/audio.wav");
        assert!(!result.embedded);
        assert!(result.indexed_doc_id.is_none());
        assert!(result.warnings[0].contains("unavailable"));
    }

    #[test]
    fn last_part_header_ends_at_last_turn_end() {
        let turns = vec![Turn {
            speaker: "Auny".to_string(),
            text: "Bye.".to_string(),
            start: Some("14:00".to_string()),
            end: Some("27:33".to_string()),
        }];
        assert_eq!(part_time_range(1, 2, &turns), "00:14:00 - 00:27:33");
        // Non-last parts keep the fixed 14-minute boundary.
        assert_eq!(part_time_range(0, 2, &turns), "00:00:00 - 00:14:00");
        // An empty last part falls back to the fixed boundary.
        assert_eq!(part_time_range(1, 2, &[]), "00:14:00 - 00:28:00");
    }

    #[test]
    fn second_chunk_turns_start_at_14_minutes() {
        let raw = "[00:00 - 00:10] Speaker 1: Hello from part two.";
        let turns = parse_raw_turns(raw);
        let shifted = crate::format::shift_turn_timestamps(&turns, 840);
        assert_eq!(shifted[0].start.as_deref(), Some("14:00"));
        assert_eq!(shifted[0].end.as_deref(), Some("14:10"));
    }
}
