mod mcp;

use anyhow::Result;
use aurascribe_core::format::OutputFormat;
use aurascribe_core::gemini::GeminiClient;
use aurascribe_core::index::TranscriptIndex;
use aurascribe_core::media::detect_mime;
use aurascribe_core::pipeline::{run_transcription_pipeline, PipelineConfig};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "aurascribe",
    version,
    about = "Fast audio and video transcription CLI and MCP server powered by Gemini Transcribe 1"
)]
struct Cli {
    /// Gemini API key (reads GEMINI_API_KEY from environment by default)
    #[arg(long, env = "GEMINI_API_KEY", hide_env_values = true, global = true)]
    api_key: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
enum TranscribeMode {
    #[default]
    Verbatim,
    Smart,
}

fn mode_str(mode: &TranscribeMode) -> &'static str {
    match mode {
        TranscribeMode::Verbatim => "verbatim",
        TranscribeMode::Smart => "smart",
    }
}

fn parse_save_audio_value(s: &str) -> Result<PathBuf, String> {
    // An empty value (bare --save-audio) is the "use the default name" sentinel
    // that the pipeline already understands.
    Ok(PathBuf::from(s))
}

#[derive(Subcommand)]
enum Commands {
    /// Transcribe an audio file, video file, YouTube/Loom/Vimeo URL, podcast MP3 URL, or X Space
    Transcribe {
        /// Local file path or URL
        input: String,
        /// Output file or directory path (defaults to "<Title> Transcript.<ext>"; pass "-" for stdout)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Also save a clean 128 kbps MP3 audio copy (defaults to "<Title> Audio.mp3" when no path is given)
        #[arg(long, num_args = 0..=1, default_missing_value = "", value_parser = parse_save_audio_value)]
        save_audio: Option<PathBuf>,
        /// Comma-separated speaker names for attribution and custom vocabulary
        #[arg(long, value_delimiter = ',')]
        speakers: Vec<String>,
        /// Optional path to newline-separated custom vocabulary terms (up to 1,000)
        #[arg(long)]
        vocab: Option<PathBuf>,
        /// Transcription mode: verbatim or smart
        #[arg(long, value_enum, default_value_t = TranscribeMode::Verbatim)]
        mode: TranscribeMode,
        /// Output format: md, txt, json, srt
        #[arg(long, default_value = "md")]
        format: String,
        /// Include line-level timestamps (omitted by default for clean prose)
        #[arg(long)]
        timestamps: bool,
        /// Parallel chunk concurrency (1-6)
        #[arg(long, default_value_t = 3)]
        concurrency: usize,
        /// Optional SQLite index path for 768-dim hybrid semantic search
        #[arg(long)]
        index: Option<PathBuf>,
        /// Embedding vector dimension (default 768; up to 1536)
        #[arg(long, default_value_t = 768)]
        embed_dim: usize,
        /// Override Gemini transcription model
        #[arg(long, default_value = "gemini-transcribe-1")]
        model: String,
        /// Optional title override
        #[arg(long)]
        title: Option<String>,
    },
    /// Analyze tone, emotion, emphasis, or ask questions over a recorded audio file
    Analyze {
        /// Local audio file path
        input: PathBuf,
        /// Question or analysis prompt
        question: String,
        /// Gemini audio understanding model
        #[arg(long, default_value = "gemini-4-hydrogen")]
        model: String,
    },
    /// Hybrid FTS5 + semantic vector search over an AuraScribe SQLite transcript index
    Search {
        /// Path to AuraScribe SQLite index
        index: PathBuf,
        /// Search query
        query: String,
        /// Optional speaker name filter
        #[arg(long)]
        speaker: Option<String>,
        /// Number of results to return
        #[arg(long, default_value_t = 8)]
        top_k: usize,
        /// Output detail level: concise or detailed
        #[arg(long, default_value = "concise")]
        response_format: String,
    },
    /// Start the embedded JSON-RPC 2.0 stdio MCP server
    Mcp,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Transcribe {
            input,
            out,
            save_audio,
            speakers,
            vocab,
            mode,
            format,
            timestamps,
            concurrency,
            index,
            embed_dim,
            model,
            title,
        } => {
            let key = cli.api_key.unwrap_or_default();
            let client = GeminiClient::new(key)?;
            let mut vocab_terms = Vec::new();
            if let Some(vp) = vocab {
                let txt = tokio::fs::read_to_string(&vp).await?;
                vocab_terms = txt
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
            let cfg = PipelineConfig {
                input,
                title_override: title,
                speakers,
                vocab: vocab_terms,
                mode: mode_str(&mode).to_string(),
                format: OutputFormat::parse(&format)?,
                include_timestamps: timestamps,
                concurrency,
                index_db: index,
                embed_dim,
                model,
                save_audio,
            };
            let res = run_transcription_pipeline(&client, &cfg).await?;
            let to_stdout = out.as_ref().map(|p| p.as_os_str() == "-").unwrap_or(false);
            if to_stdout {
                print!("{}", res.rendered);
            } else {
                let out_path = match out {
                    Some(p) if p.is_dir() => p.join(&res.default_filename),
                    Some(p) => p,
                    None => PathBuf::from(&res.default_filename),
                };
                if let Some(parent) = out_path.parent() {
                    if !parent.as_os_str().is_empty() {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                }
                tokio::fs::write(&out_path, &res.rendered).await?;
                eprintln!(
                    "Wrote {} ({} words, {} merged turns from {} chunks)",
                    out_path.display(),
                    res.words,
                    res.merged_turns,
                    res.chunks_processed
                );
            }
            if let Some(ap) = &res.audio_path {
                eprintln!("Saved MP3 audio to {}", ap.display());
            }
        }
        Commands::Analyze { input, question, model } => {
            let key = cli.api_key.unwrap_or_default();
            let client = GeminiClient::new(key)?;
            let bytes = tokio::fs::read(&input).await?;
            let mime = detect_mime(&input);
            let ans = client.analyze_audio(&bytes, mime, &question, &model).await?;
            println!("{ans}");
        }
        Commands::Search { index, query, speaker, top_k, response_format } => {
            let idx = TranscriptIndex::open_read_only(&index)?;
            let key = cli.api_key.unwrap_or_default();
            let qvec = if key.trim().is_empty() {
                None
            } else if let Some(dim) = idx.embedding_dim()? {
                let client = GeminiClient::new(key)?;
                client.embed_texts(&[query.to_string()], dim).await.ok().and_then(|v| v.into_iter().next())
            } else {
                None
            };
            let hits = idx.hybrid_search(&query, qvec.as_deref(), speaker.as_deref(), top_k)?;
            if response_format == "detailed" {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else {
                for h in hits {
                    let snippet: String = h.content.chars().take(220).collect();
                    println!("[doc:{} chunk:{} score:{:.3}] {}: {}", h.document_id, h.chunk_index, h.score, h.speaker, snippet);
                }
            }
        }
        Commands::Mcp => {
            mcp::run_stdio_server(cli.api_key).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_transcribe(args: &[&str]) -> Commands {
        let mut full = vec!["aurascribe", "transcribe"];
        full.extend_from_slice(args);
        Cli::try_parse_from(&full).unwrap().command
    }

    #[test]
    fn bare_save_audio_flag_parses() {
        let cmd = parse_transcribe(&["in.mp4", "--save-audio"]);
        match cmd {
            Commands::Transcribe { save_audio, .. } => {
                // Bare flag means "use the default name": present but empty.
                assert_eq!(save_audio, Some(PathBuf::from("")));
            }
            _ => panic!("expected transcribe"),
        }
    }

    #[test]
    fn bare_save_audio_before_other_flag_parses() {
        let cmd = parse_transcribe(&["in.mp4", "--save-audio", "--out", "x.md"]);
        match cmd {
            Commands::Transcribe { save_audio, out, .. } => {
                assert_eq!(save_audio, Some(PathBuf::from("")));
                assert_eq!(out.unwrap().to_str().unwrap(), "x.md");
            }
            _ => panic!("expected transcribe"),
        }
    }

    #[test]
    fn save_audio_with_explicit_path_parses() {
        let cmd = parse_transcribe(&["in.mp4", "--save-audio", "a.mp3"]);
        match cmd {
            Commands::Transcribe { save_audio, .. } => {
                assert_eq!(save_audio.unwrap().to_str().unwrap(), "a.mp3");
            }
            _ => panic!("expected transcribe"),
        }
    }

    #[test]
    fn mode_rejects_unknown_values() {
        let full = vec!["aurascribe", "transcribe", "in.mp4", "--mode", "banana"];
        assert!(Cli::try_parse_from(&full).is_err());
    }

    #[test]
    fn mode_accepts_smart_and_verbatim() {
        let full = vec!["aurascribe", "transcribe", "in.mp4", "--mode", "smart"];
        match Cli::try_parse_from(&full).unwrap().command {
            Commands::Transcribe { mode, .. } => assert_eq!(mode_str(&mode), "smart"),
            _ => panic!("expected transcribe"),
        }
        let full = vec!["aurascribe", "transcribe", "in.mp4", "--mode", "verbatim"];
        match Cli::try_parse_from(&full).unwrap().command {
            Commands::Transcribe { mode, .. } => assert_eq!(mode_str(&mode), "verbatim"),
            _ => panic!("expected transcribe"),
        }
    }
}
