use anyhow::Result;
use futures::stream::{self, StreamExt};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use tempfile::TempDir;

use crate::format::{
    default_audio_filename, default_transcript_filename, format_hms, merge_consecutive_turns,
    parse_raw_turns, parse_timestamp_secs, render_named_transcript, shift_turn_timestamps,
    NamedTranscriptMeta, OutputFormat, PartSection, Turn,
};
use crate::gemini::{GeminiClient, TranscribeOptions};
use crate::index::TranscriptIndex;
use crate::media::{export_audio_mp3, prepare_chunks, resolve_input};

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub input: String,
    pub title_override: Option<String>,
    pub speakers: Vec<String>,
    pub vocab: Vec<String>,
    pub mode: String,
    pub format: OutputFormat,
    pub include_timestamps: bool,
    pub concurrency: usize,
    pub index_db: Option<PathBuf>,
    pub embed_dim: usize,
    pub model: String,
    pub save_audio: Option<PathBuf>,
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
}

pub async fn run_transcription_pipeline(
    client: &GeminiClient,
    cfg: &PipelineConfig,
) -> Result<PipelineResult> {
    let tmp = TempDir::new()?;
    let resolved = resolve_input(&cfg.input, tmp.path()).await?;
    let title = cfg.title_override.clone().unwrap_or(resolved.title);
    let default_filename = default_transcript_filename(&title, cfg.format);

    let mut audio_path = None;
    if let Some(requested_audio) = &cfg.save_audio {
        let dest = if requested_audio.as_os_str().is_empty() {
            PathBuf::from(default_audio_filename(&title))
        } else if requested_audio.is_dir() {
            requested_audio.join(default_audio_filename(&title))
        } else {
            requested_audio.clone()
        };
        export_audio_mp3(&resolved.local_audio_path, &dest)?;
        audio_path = Some(dest);
    }

    let mut candidate_speakers = cfg.speakers.clone();
    for s in resolved.candidate_speakers {
        if !candidate_speakers.contains(&s) {
            candidate_speakers.push(s);
        }
    }

    let mut vocab = cfg.vocab.clone();
    for s in &candidate_speakers {
        if !vocab.contains(s) {
            vocab.push(s.clone());
        }
    }

    let chunks = prepare_chunks(&resolved.local_audio_path, tmp.path())?;
    let opts = TranscribeOptions {
        model: cfg.model.clone(),
        fallback_model: Some("gemini-3.5-transcribe".to_string()),
        mode: cfg.mode.clone(),
        custom_vocabulary: vocab,
        language_codes: Vec::new(),
    };

    let concurrency = cfg.concurrency.clamp(1, 6);
    let indexed_chunks: Vec<(usize, PathBuf, String)> = chunks
        .into_iter()
        .enumerate()
        .map(|(i, (p, m))| (i, p, m))
        .collect();
    let total_chunks = indexed_chunks.len();

    let mut results: Vec<(usize, String)> = stream::iter(indexed_chunks)
        .map(|(idx, path, mime)| {
            let cli = client.clone();
            let o = opts.clone();
            async move {
                let bytes = tokio::fs::read(&path).await?;
                let (raw_text, _used_model) = cli.transcribe_bytes(&bytes, &mime, &o).await?;
                Ok::<(usize, String), anyhow::Error>((idx, raw_text))
            }
        })
        .buffer_unordered(concurrency)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<Vec<_>>>()?;

    results.sort_by_key(|(idx, _)| *idx);

    let mut all_turns: Vec<Turn> = Vec::new();
    let mut parts: Vec<PartSection> = Vec::new();
    let mut raw_turns_count = 0usize;
    let mut high_confidence = 0usize;
    let mut medium_confidence = 0usize;
    let mut unconfirmed = 0usize;

    for (idx, raw_text) in results {
        let parsed = parse_raw_turns(&raw_text);
        let turns = shift_turn_timestamps(&parsed, (idx as u64) * CHUNK_SECS);
        raw_turns_count += turns.len();
        let detected: Vec<String> = turns
            .iter()
            .map(|t| t.speaker.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        let spk_map: HashMap<String, String> = if !candidate_speakers.is_empty() {
            client
                .attribute_speakers(&raw_text, &detected, &candidate_speakers, &title)
                .await
                .unwrap_or_default()
        } else {
            HashMap::new()
        };

        let mut ordered_map: Vec<(String, String)> = Vec::new();
        for label in &detected {
            if let Some(mapped) = spk_map.get(label) {
                if mapped.to_lowercase().contains("unconfirmed") {
                    unconfirmed += 1;
                } else if mapped.starts_with("Likely ") {
                    medium_confidence += 1;
                } else {
                    high_confidence += 1;
                }
                ordered_map.push((label.clone(), mapped.clone()));
            } else if !candidate_speakers.is_empty() {
                unconfirmed += 1;
            }
        }

        let chunk_merged = merge_consecutive_turns(&turns, &spk_map);
        parts.push(PartSection {
            part_number: idx + 1,
            time_range: part_time_range(idx, total_chunks, &chunk_merged),
            speaker_map: ordered_map,
            turns: chunk_merged.clone(),
        });
        all_turns.extend(chunk_merged);
    }

    let final_turns = merge_consecutive_turns(&all_turns, &HashMap::new());
    let meta = NamedTranscriptMeta {
        title: &title,
        source: &cfg.input,
        model: &cfg.model,
        candidate_speakers: &candidate_speakers,
        parts: &parts,
        high_confidence,
        medium_confidence,
        unconfirmed,
    };
    let rendered = render_named_transcript(
        &meta,
        &final_turns,
        cfg.format,
        cfg.include_timestamps,
    )?;

    let mut indexed_doc_id = None;
    if let Some(db_path) = &cfg.index_db {
        let mut idx = TranscriptIndex::open(db_path)?;
        let texts: Vec<String> = final_turns
            .iter()
            .map(|t| format!("{}: {}", t.speaker, t.text))
            .collect();
        let embs = client.embed_texts(&texts, cfg.embed_dim).await.ok();
        let doc_id = idx.insert_document(
            &title,
            &cfg.input,
            &cfg.model,
            &final_turns,
            embs.as_deref(),
        )?;
        indexed_doc_id = Some(doc_id);
    }

    Ok(PipelineResult {
        title,
        default_filename,
        source: cfg.input.clone(),
        chunks_processed: total_chunks,
        raw_turns: raw_turns_count,
        merged_turns: final_turns.len(),
        words: rendered.split_whitespace().count(),
        rendered,
        indexed_doc_id,
        audio_path,
    })
}

const CHUNK_SECS: u64 = 840;

fn part_time_range(idx: usize, total_chunks: usize, turns: &[Turn]) -> String {
    let start_sec = (idx as u64) * CHUNK_SECS;
    let end_sec = if idx + 1 == total_chunks {
        turns
            .last()
            .and_then(|t| t.end.as_deref())
            .and_then(parse_timestamp_secs)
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
