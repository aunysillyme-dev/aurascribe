mod mcp;

use anyhow::{ensure, Context, Result};
use aurascribe_core::format::OutputFormat;
use aurascribe_core::gemini::GeminiClient;
use aurascribe_core::index::{SearchHit, TranscriptIndex};
use aurascribe_core::lyrics::{transcribe_lyrics, LyricsFormat, DEFAULT_MODEL};
use aurascribe_core::media::check_audio;
use aurascribe_core::pipeline::{run_transcription_pipeline, PipelineConfig};
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;

#[derive(Parser)]
#[command(
    name = "aurascribe",
    version,
    about = "Transcribe speech and song lyrics, search transcripts or start the Gemini-powered MCP server"
)]
struct Cli {
    /// Prefer GEMINI_API_KEY. A command-line key is visible in process lists and shell history.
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
        /// Comma-separated BCP-47 language hints, e.g. en,es or en-US,fr-CA
        #[arg(long, value_delimiter = ',', value_parser = language_code)]
        language: Vec<String>,
        /// Optional path to newline-separated custom vocabulary terms (up to 1,000)
        #[arg(long)]
        vocab: Option<PathBuf>,
        /// Transcription mode: verbatim or smart
        #[arg(long, value_enum, default_value_t = TranscribeMode::Verbatim)]
        mode: TranscribeMode,
        /// Output format: md, txt, json, srt, vtt
        #[arg(long, default_value = "md")]
        format: String,
        /// Include line-level timestamps (omitted by default for clean prose)
        #[arg(long)]
        timestamps: bool,
        /// Parallel chunk concurrency (1-6)
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(1..=6))]
        concurrency: u8,
        /// Optional SQLite index path for 768-dim hybrid semantic search
        #[arg(long)]
        index: Option<PathBuf>,
        /// Embedding vector dimension (default 768; up to 1536)
        #[arg(long, default_value_t = 768, value_parser = clap::value_parser!(u16).range(1..=1536))]
        embed_dim: u16,
        /// Override Gemini transcription model
        #[arg(long, default_value = "gemini-transcribe-1")]
        model: String,
        /// Optional title override
        #[arg(long)]
        title: Option<String>,
    },
    /// Transcribe song lyrics as structured Markdown or synced LRC or SRT
    Lyrics {
        /// Local audio/video file or supported URL
        input: String,
        /// Output file or directory (default: "<Title> Lyrics.md", "<Title>.lrc" or "<Title> Lyrics.srt"; "-" for stdout)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// LRC and SRT also request word timestamps from gemini-transcribe-1
        #[arg(long, default_value = "md", value_parser = ["md", "lrc", "srt"])]
        format: String,
        /// Also save a 128 kbps MP3 (default: "<Title> Audio.mp3")
        #[arg(long, num_args = 0..=1, default_missing_value = "", value_parser = parse_save_audio_value)]
        save_audio: Option<PathBuf>,
        /// Lyrics model, with automatic gemini-3.5-flash fallback
        #[arg(long, default_value = DEFAULT_MODEL)]
        model: String,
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
        #[arg(long, default_value = "concise", value_parser = ["concise", "detailed"])]
        response_format: String,
        /// Print a JSON array with doc_id, chunk, speaker, score, and snippet
        #[arg(long)]
        json: bool,
    },
    /// Start the embedded JSON-RPC 2.0 stdio MCP server
    Mcp,
}

fn language_code(input: &str) -> Result<String, String> {
    let value = input.trim();
    if value.split('-').all(|part| {
        (1..=8).contains(&part.len()) && part.bytes().all(|c| c.is_ascii_alphanumeric())
    }) && value
        .split('-')
        .next()
        .unwrap_or_default()
        .bytes()
        .all(|c| c.is_ascii_alphabetic())
    {
        Ok(value.to_string())
    } else {
        Err("Expected a language code such as en or fr-CA".into())
    }
}

fn normalize_list(values: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    values
        .into_iter()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && seen.insert(v.to_lowercase()))
        .collect()
}

fn gemini(key: String) -> Result<GeminiClient> {
    ensure!(!key.trim().starts_with("${"), "Unexpanded GEMINI_API_KEY placeholder. Set GEMINI_API_KEY in the environment inherited by AuraScribe.");
    GeminiClient::new(key)
}

async fn read_audio(input: &Path) -> Result<(Vec<u8>, &'static str)> {
    const LIMIT: u64 = 12 * 1024 * 1024;
    let mime = check_audio(input).await?;
    let file = tokio::fs::File::open(input).await?;
    let meta = file.metadata().await?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "Analysis requires a regular audio file up to 12 MiB"
    );
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).await?;
    ensure!(bytes.len() as u64 <= LIMIT, "Analysis audio exceeds 12 MiB");
    Ok((bytes, mime))
}

/// Remove control characters that could move the cursor, change colors or send
/// commands to a terminal. Newlines and tabs stay.
fn terminal_text(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

fn warn(text: &str) {
    eprintln!("Warning: {}", terminal_text(text));
}

async fn search(
    index: &Path,
    query: &str,
    speaker: Option<&str>,
    top_k: usize,
    key: String,
) -> Result<Vec<SearchHit>> {
    ensure!(top_k > 0, "top_k must be positive");
    let idx = TranscriptIndex::open_read_only(index)?;
    let qvec = if key.trim().is_empty() {
        None
    } else if let Some(dim) = idx.embedding_dim()? {
        let client = match gemini(key) {
            Ok(client) => client,
            Err(err) => {
                warn(&format!(
                    "semantic search unavailable. Using keyword search. {err:#}"
                ));
                return idx.hybrid_search(query, None, speaker, top_k);
            }
        };
        match client.embed_texts(&[query.to_string()], dim).await {
            Ok(mut vecs) if vecs.len() == 1 && vecs[0].len() == dim => vecs.pop(),
            Ok(_) => anyhow::bail!("Expected one {dim}-dimensional query embedding"),
            Err(err) => {
                warn(&format!(
                    "query embedding failed. Using keyword search. {err:#}"
                ));
                None
            }
        }
    } else {
        None
    };
    idx.hybrid_search(query, qvec.as_deref(), speaker, top_k)
}

fn concise_hits(hits: &[SearchHit]) -> Vec<Value> {
    hits.iter().map(|h| json!({
        "doc_id": h.document_id, "chunk": h.chunk_index,
        "speaker": h.speaker, "score": h.score,
        "snippet": h.snippet.as_ref().unwrap_or(&h.content).chars().take(280).collect::<String>(),
    })).collect()
}

enum Output {
    Inline,
    Directory(PathBuf),
    File(PathBuf),
    /// An explicit name that must stay unused until the file is saved.
    NewFile(PathBuf),
}

impl Output {
    fn prepare(out: Option<PathBuf>, cfg: &PipelineConfig) -> Result<Self> {
        Self::for_paths(
            out,
            &cfg.input,
            cfg.save_audio.as_deref(),
            cfg.index_db.as_deref(),
        )
    }

    fn for_paths(
        out: Option<PathBuf>,
        input: &str,
        audio: Option<&Path>,
        index: Option<&Path>,
    ) -> Result<Self> {
        let requested = out.unwrap_or_default();
        if requested.as_os_str() == "-" {
            return Ok(Self::Inline);
        }
        let directory = requested.as_os_str().is_empty()
            || requested.is_dir()
            || requested.as_os_str().as_encoded_bytes().ends_with(b"/")
            || (cfg!(windows) && requested.as_os_str().as_encoded_bytes().ends_with(b"\\"));
        let absolute = std::path::absolute(if requested.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &requested
        })?;
        let parent = if directory {
            absolute.as_path()
        } else {
            absolute.parent().context("Invalid output path")?
        };
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create {}", parent.display()))?;
        tempfile::NamedTempFile::new_in(parent)
            .context("Transcript destination is not writable")?;
        if directory {
            return Ok(Self::Directory(absolute));
        }
        ensure!(
            !absolute.exists() || absolute.is_file(),
            "Transcript destination must be a regular file"
        );
        for path in [Some(Path::new(input)), index, audio].into_iter().flatten() {
            if path.as_os_str().is_empty() {
                continue;
            }
            ensure!(
                std::path::absolute(path)? != absolute
                    && !std::fs::canonicalize(path)
                        .is_ok_and(|v| std::fs::canonicalize(&absolute).ok() == Some(v)),
                "Choose separate input, audio, index and transcript paths"
            );
        }
        Ok(Self::File(absolute))
    }

    fn path(&self, default_filename: &str) -> Option<PathBuf> {
        match self {
            Self::Inline => None,
            Self::Directory(dir) => {
                let file = dir.join(default_filename);
                if !file.exists() {
                    return Some(file);
                }
                let (stem, ext) = default_filename
                    .rsplit_once('.')
                    .unwrap_or((default_filename, "txt"));
                // Retain prior exports on reruns. persist_noclobber still handles concurrent calls.
                (2..=10_000)
                    .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
                    .find(|candidate| !candidate.exists())
                    .or(Some(file))
            }
            Self::File(file) | Self::NewFile(file) => Some(file.clone()),
        }
    }

    /// Whether saving must leave an existing file alone.
    fn keeps_existing(&self) -> bool {
        matches!(self, Self::Directory(_) | Self::NewFile(_))
    }
}

fn write_transcript(path: &Path, text: &str, keep_existing: bool) -> Result<()> {
    use std::io::Write;
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().context("Invalid transcript path")?)?;
    tmp.write_all(text.as_bytes())?;
    if !keep_existing {
        if let Ok(existing) = std::fs::metadata(path) {
            tmp.as_file().set_permissions(existing.permissions())?;
        }
    }
    if keep_existing {
        tmp.persist_noclobber(path).with_context(|| {
            format!(
                "Cannot create {}. To replace it, name it with --out, or set overwrite to true in an MCP call.",
                path.display()
            )
        })?;
    } else {
        tmp.persist(path)
            .with_context(|| format!("Cannot save transcript to {}", path.display()))?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let runtime = tokio::runtime::Runtime::new()?;
    let finished = runtime.block_on(async {
        tokio::select! {
            result = run(cli) => Ok(result),
            code = stop_signal() => Err(code),
        }
    });
    finished.unwrap_or_else(|code| {
        // Stopped MCP calls end on other threads. Let each one stop its media
        // program and remove its working folder.
        let deadline = Instant::now() + Duration::from_secs(5);
        while runtime.metrics().num_alive_tasks() > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::process::exit(code)
    })
}

/// Wait for Ctrl-C, SIGTERM or SIGHUP and return the conventional exit code.
async fn stop_signal() -> i32 {
    #[cfg(unix)]
    return tokio::select! {
        _ = received(libc::SIGINT) => 130,
        _ = received(libc::SIGTERM) => 143,
        _ = received(libc::SIGHUP) => 129,
    };
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        130
    }
}

/// Wait for a signal, unless the parent asked to ignore it as nohup does.
#[cfg(unix)]
async fn received(signal: libc::c_int) {
    use tokio::signal::unix::{self, SignalKind};
    // SAFETY: with no new action, sigaction only reports the current one.
    let ignored = unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        libc::sigaction(signal, std::ptr::null(), &mut current) == 0
            && current.sa_sigaction == libc::SIG_IGN
    };
    if !ignored {
        if let Ok(mut signals) = unix::signal(SignalKind::from_raw(signal)) {
            signals.recv().await;
            return;
        }
    }
    std::future::pending().await
}

async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Commands::Transcribe {
            input,
            out,
            save_audio,
            speakers,
            language,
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
            let client = gemini(key)?;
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
                speakers: normalize_list(speakers),
                language_codes: normalize_list(language),
                vocab: vocab_terms,
                mode: mode_str(&mode).to_string(),
                format: OutputFormat::parse(&format)?,
                include_timestamps: timestamps,
                concurrency: concurrency.into(),
                index_db: index,
                embed_dim: embed_dim.into(),
                model,
                save_audio,
                overwrite_audio: true,
            };
            let destination = Output::prepare(out, &cfg)?;
            let res = run_transcription_pipeline(&client, &cfg).await?;
            let print = || match cfg.format {
                OutputFormat::Json => print!("{}", res.rendered),
                _ => print!("{}", terminal_text(&res.rendered)),
            };
            for warning in &res.warnings {
                warn(warning);
            }
            if let Some(out_path) = destination.path(&res.default_filename) {
                if let Err(e) =
                    write_transcript(&out_path, &res.rendered, destination.keeps_existing())
                {
                    print();
                    return Err(
                        e.context("Transcript sent to stdout because the file could not be saved")
                    );
                }
                eprintln!(
                    "Wrote {} ({} words, {} merged turns from {} chunks)",
                    out_path.display(),
                    res.words,
                    res.merged_turns,
                    res.chunks_processed
                );
            } else {
                print();
            }
            ensure!(
                res.failed_parts.is_empty(),
                "Incomplete transcript. Missing parts: {:?}",
                res.failed_parts
            );
            if let Some(ap) = &res.audio_path {
                eprintln!("Saved MP3 audio to {}", ap.display());
            }
            if !matches!(destination, Output::Inline) {
                maybe_print_star_tip();
            }
        }
        Commands::Lyrics {
            input,
            out,
            format,
            save_audio,
            model,
        } => {
            let client = gemini(cli.api_key.unwrap_or_default())?;
            let destination = Output::for_paths(out, &input, save_audio.as_deref(), None)?;
            let res = transcribe_lyrics(
                &client,
                &input,
                LyricsFormat::parse(&format)?,
                &model,
                save_audio.as_deref(),
                true,
                |_, _| {},
            )
            .await?;
            if let Some(path) = destination.path(&res.default_filename) {
                if let Err(err) = write_lyrics(&path, &res, destination.keeps_existing()) {
                    print!("{}", terminal_text(&res.rendered));
                    return Err(
                        err.context("Lyrics sent to stdout because the file could not be saved")
                    );
                }
                eprintln!(
                    "Wrote {} ({} lines, {})",
                    path.display(),
                    res.lines,
                    res.models.join(", ")
                );
            } else {
                print!("{}", terminal_text(&res.rendered));
            }
            if let Some(path) = res.audio_path {
                eprintln!("Saved MP3 audio to {}", path.display());
            }
            if !matches!(destination, Output::Inline) {
                maybe_print_star_tip();
            }
        }
        Commands::Analyze {
            input,
            question,
            model,
        } => {
            let key = cli.api_key.unwrap_or_default();
            let client = gemini(key)?;
            let (bytes, mime) = read_audio(&input).await?;
            let ans = client
                .analyze_audio(&bytes, mime, &question, &model)
                .await?;
            println!("{}", terminal_text(&ans));
            maybe_print_star_tip();
        }
        Commands::Search {
            index,
            query,
            speaker,
            top_k,
            response_format,
            json,
        } => {
            let hits = search(
                &index,
                &query,
                speaker.as_deref(),
                top_k,
                cli.api_key.unwrap_or_default(),
            )
            .await?;
            if json {
                println!("{}", serde_json::to_string(&concise_hits(&hits))?);
            } else if response_format == "detailed" {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else {
                for h in hits {
                    let snippet = h
                        .snippet
                        .as_ref()
                        .unwrap_or(&h.content)
                        .chars()
                        .take(220)
                        .collect::<String>();
                    println!(
                        "[doc:{} chunk:{} score:{:.3}] {}: {}",
                        h.document_id,
                        h.chunk_index,
                        h.score,
                        terminal_text(&h.speaker),
                        terminal_text(&snippet)
                    );
                }
                maybe_print_star_tip();
            }
        }
        Commands::Mcp => {
            mcp::run_stdio_server(cli.api_key).await?;
        }
    }
    Ok(())
}

const STAR_PROMPT_AFTER_RUNS: u32 = 3;
const REPO_URL: &str = "https://github.com/aunysillyme-dev/aurascribe";

#[derive(Debug, Default, Serialize, Deserialize)]
struct CliState {
    runs: u32,
    prompted: bool,
}

fn cli_state_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".cache")))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    }?;
    Some(base.join("aurascribe").join("cli-state.json"))
}

fn star_prompt_disabled() -> bool {
    if std::env::var_os("CI").is_some() {
        return true;
    }
    match std::env::var("AURASCRIBE_NO_STAR_PROMPT") {
        Ok(val) => {
            let trimmed = val.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        }
        Err(_) => false,
    }
}

fn record_run_and_should_prompt(state_path: &Path) -> bool {
    let mut state = std::fs::read_to_string(state_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<CliState>(&raw).ok())
        .unwrap_or_default();
    if state.prompted {
        return false;
    }
    state.runs = state.runs.saturating_add(1);
    let should_prompt = state.runs >= STAR_PROMPT_AFTER_RUNS;
    if should_prompt {
        state.prompted = true;
    }
    if let Some(parent) = state_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(encoded) = serde_json::to_string(&state) {
        let _ = std::fs::write(state_path, encoded);
    }
    should_prompt
}

fn maybe_print_star_tip() {
    if star_prompt_disabled() || !std::io::stderr().is_terminal() {
        return;
    }
    let Some(state_path) = cli_state_path() else {
        return;
    };
    if record_run_and_should_prompt(&state_path) {
        eprintln!(
            "Tip: If AuraScribe saved you time, a GitHub star helps others find it: {REPO_URL}"
        );
    }
}

fn write_lyrics(
    path: &Path,
    res: &aurascribe_core::lyrics::LyricsResult,
    keep_existing: bool,
) -> Result<()> {
    if let Some(audio) = &res.audio_path {
        ensure!(
            !path.exists() || path.canonicalize()? != audio.canonicalize()?,
            "Choose separate lyrics and MP3 paths"
        );
    }
    write_transcript(path, &res.rendered, keep_existing)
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
    fn lyrics_defaults_and_explicit_flags() {
        let Commands::Lyrics {
            format,
            out,
            save_audio,
            model,
            ..
        } = Cli::try_parse_from(["aurascribe", "lyrics", "song.wav"])
            .unwrap()
            .command
        else {
            panic!()
        };
        assert_eq!(format, "md");
        assert_eq!(model, "gemini-4-hydrogen");
        assert!(out.is_none() && save_audio.is_none());
        for ext in ["lrc", "srt"] {
            let Commands::Lyrics {
                format,
                out,
                save_audio,
                model,
                ..
            } = Cli::try_parse_from([
                "aurascribe",
                "lyrics",
                "song.mp4",
                "--format",
                ext,
                "--save-audio",
                "--out",
                "-",
                "--model",
                "custom",
            ])
            .unwrap()
            .command
            else {
                panic!()
            };
            assert_eq!(format, ext);
            assert_eq!(out, Some("-".into()));
            assert_eq!(save_audio, Some(PathBuf::new()));
            assert_eq!(model, "custom");
        }
        let Commands::Lyrics { save_audio, .. } = Cli::try_parse_from([
            "aurascribe",
            "lyrics",
            "song.mp4",
            "--save-audio",
            "mix.mp3",
        ])
        .unwrap()
        .command
        else {
            panic!()
        };
        assert_eq!(save_audio, Some("mix.mp3".into()));
        assert!(
            Cli::try_parse_from(["aurascribe", "lyrics", "song.wav", "--format", "vtt"]).is_err()
        );
        assert!(Output::for_paths(
            Some("mix.mp3".into()),
            "song.wav",
            Some(Path::new("mix.mp3")),
            None
        )
        .is_err());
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
            Commands::Transcribe {
                save_audio, out, ..
            } => {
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

    #[test]
    fn checks_concurrency_before_continuing_and_trims_hints() {
        for bad in ["0", "7", "-1"] {
            assert!(Cli::try_parse_from([
                "aurascribe",
                "transcribe",
                "a.wav",
                "--concurrency",
                bad
            ])
            .is_err());
        }
        let Commands::Transcribe {
            language, speakers, ..
        } = parse_transcribe(&[
            "a.wav",
            "--language",
            "en, fr-CA",
            "--speakers",
            "A, B, a, ",
        ])
        else {
            panic!("expected transcribe");
        };
        assert_eq!(language, ["en", "fr-CA"]);
        assert_eq!(normalize_list(speakers), ["A", "B"]);
        assert!(gemini("${GEMINI_API_KEY}".into()).is_err());
    }

    #[tokio::test]
    async fn json_search_is_machine_readable_without_a_key() {
        use aurascribe_core::format::Turn;
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let turn = Turn {
            speaker: "Guest".into(),
            text: "Let's discuss timing.".into(),
            start: None,
            end: None,
        };
        idx.insert_document("Interview", "a.wav", "model", &[turn], None)
            .unwrap();
        let command = Cli::try_parse_from(["aurascribe", "search", "a.db", "timing", "--json"])
            .unwrap()
            .command;
        assert!(matches!(command, Commands::Search { json: true, .. }));
        let hits = search(tmp.path(), "timing", None, 5, String::new())
            .await
            .unwrap();
        let values = concise_hits(&hits);
        assert_eq!(values[0]["doc_id"], 1);
        assert_eq!(values[0]["chunk"], 0);
        assert_eq!(values[0]["speaker"], "Guest");
        assert!(values[0]["score"].is_number());
        assert!(values[0]["snippet"].as_str().unwrap().contains("timing"));
    }

    #[test]
    fn terminal_text_keeps_only_newlines_and_tabs() {
        assert_eq!(
            terminal_text("a\u{1b}[2J\tb\r\n\u{9b}31m\u{7}文"),
            "a[2J\tb\n31m文"
        );
    }

    #[tokio::test]
    async fn analysis_reads_only_recordings_with_an_audio_extension() {
        let dir = tempfile::tempdir().unwrap();
        for (name, reason) in [
            ("notes.txt", "audio file ending in"),
            ("notes", "audio file ending in"),
            ("notes.mp3", "no audio in"),
            ("notes.aac", "no audio in"),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, "Private notes, line by line.\n".repeat(2000)).unwrap();
            let error = read_audio(&path).await.unwrap_err().to_string();
            assert!(error.contains(reason), "{name}: {error}");
        }
        if std::process::Command::new("ffprobe")
            .arg("-version")
            .output()
            .is_err()
        {
            return;
        }
        // One second of silence: 8 kHz, mono, 8-bit PCM.
        let mut wav = b"RIFF\x64\x1f\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(b"\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\x40\x1f\0\0");
        wav.resize(44 + 8000, 0x80);
        let path = dir.path().join("silence.wav");
        std::fs::write(&path, &wav).unwrap();
        assert_eq!(read_audio(&path).await.unwrap(), (wav, "audio/wav"));
    }

    #[test]
    fn output_paths_preflight_and_automatic_names_do_not_clobber_files() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = PipelineConfig {
            input: "a.wav".into(),
            title_override: None,
            speakers: vec![],
            vocab: vec![],
            language_codes: vec![],
            mode: "verbatim".into(),
            format: OutputFormat::Markdown,
            include_timestamps: false,
            concurrency: 3,
            index_db: None,
            embed_dim: 768,
            model: "m".into(),
            save_audio: None,
            overwrite_audio: true,
        };
        let default = Output::prepare(None, &cfg)
            .unwrap()
            .path("Transcript.md")
            .unwrap();
        assert!(default.is_absolute() && default.ends_with("Transcript.md"));
        let dir = Output::prepare(Some(tmp.path().join("nested/")), &cfg).unwrap();
        let path = dir.path("Transcript.md").unwrap();
        assert_eq!(path, tmp.path().join("nested/Transcript.md"));
        write_transcript(&path, "first", dir.keeps_existing()).unwrap();
        assert_eq!(
            dir.path("Transcript.md").unwrap(),
            tmp.path().join("nested/Transcript (2).md")
        );
        assert!(write_transcript(&path, "replace", dir.keeps_existing()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        assert!(Output::prepare(Some(path.join("child.md")), &cfg).is_err());
        assert!(Output::prepare(Some("a.wav".into()), &cfg).is_err());
        assert!(Output::prepare(Some("-".into()), &cfg)
            .unwrap()
            .path("ignored")
            .is_none());
    }

    #[test]
    fn star_prompt_triggers_once_on_third_run() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("aurascribe/cli-state.json");
        assert!(!record_run_and_should_prompt(&state));
        assert!(!record_run_and_should_prompt(&state));
        assert!(record_run_and_should_prompt(&state));
        assert!(!record_run_and_should_prompt(&state));
        assert!(!record_run_and_should_prompt(&state));
    }
}
