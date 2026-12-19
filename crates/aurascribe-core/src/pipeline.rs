use anyhow::Result;
use futures::stream::{self, StreamExt};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use tempfile::TempDir;

use crate::format::{merge_consecutive_turns, parse_raw_turns, render_transcript, OutputFormat, Turn};
use crate::gemini::{GeminiClient, TranscribeOptions};
use crate::index::TranscriptIndex;
use crate::media::{prepare_chunks, resolve_input};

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
}

#[derive(Debug, Clone, Serialize)]
pub struct PipelineResult {
    pub title: String,
    pub source: String,
    pub chunks_processed: usize,
    pub raw_turns: usize,
    pub merged_turns: usize,
    pub words: usize,
    pub rendered: String,
    pub indexed_doc_id: Option<i64>,
}

pub async fn run_transcription_pipeline(
    client: &GeminiClient,
    cfg: &PipelineConfig,
) -> Result<PipelineResult> {
    let tmp = TempDir::new()?;
    let resolved = resolve_input(&cfg.input, tmp.path()).await?;
    let title = cfg.title_override.clone().unwrap_or(resolved.title);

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

    let concurrency = cfg.concurrency.max(1).min(6);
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
    let mut raw_turns_count = 0usize;

    for (_idx, raw_text) in results {
        let turns = parse_raw_turns(&raw_text);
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

        let chunk_merged = merge_consecutive_turns(&turns, &spk_map);
        all_turns.extend(chunk_merged);
    }

    let final_turns = merge_consecutive_turns(&all_turns, &HashMap::new());
    let rendered = render_transcript(
        &title,
        &cfg.input,
        &cfg.model,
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
        source: cfg.input.clone(),
        chunks_processed: total_chunks,
        raw_turns: raw_turns_count,
        merged_turns: final_turns.len(),
        words: rendered.split_whitespace().count(),
        rendered,
        indexed_doc_id,
    })
}
