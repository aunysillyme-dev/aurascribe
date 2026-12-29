use crate::{
    concise_hits, gemini, language_code, normalize_list, read_audio, search, write_transcript,
    Output,
};
use anyhow::{ensure, Context, Result};
use aurascribe_core::format::OutputFormat;
use aurascribe_core::gemini::check_model;
use aurascribe_core::index::TranscriptIndex;
use aurascribe_core::lyrics::{transcribe_lyrics, LyricsFormat, LyricsResult, DEFAULT_MODEL};
use aurascribe_core::pipeline::{run_transcription_pipeline_with_progress, PipelineConfig};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use tokio::io::{
    self, AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::task::{AbortHandle, JoinSet};

const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
const MAX_CALLS: usize = 8;

// Clients and the server consume the exact same tool names and input schemas.
static MANIFEST: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../plugins/openai/tools.json"))
        .expect("valid tool manifest")
});

pub async fn run_stdio_server(api_key: Option<String>) -> Result<()> {
    serve(io::stdin(), io::stdout(), api_key.unwrap_or_default()).await
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

enum Line {
    Message(Vec<u8>),
    TooLong,
    End,
}

/// Reads one JSON-RPC message per line and discards the rest of a long one.
struct Lines<R> {
    reader: R,
    line: Vec<u8>,
    too_long: bool,
}

impl<R: AsyncBufRead + Unpin> Lines<R> {
    // Partial lines stay in self, so select! can cancel this at the await.
    async fn next(&mut self) -> io::Result<Line> {
        loop {
            let buffer = self.reader.fill_buf().await?;
            if buffer.is_empty() && self.line.is_empty() && !self.too_long {
                return Ok(Line::End);
            }
            let newline = buffer.iter().position(|&byte| byte == b'\n');
            let part = &buffer[..newline.unwrap_or(buffer.len())];
            self.too_long |= self.line.len() + part.len() > MAX_LINE_BYTES;
            if self.too_long {
                self.line = Vec::new();
            } else {
                self.line.extend_from_slice(part);
            }
            let complete = newline.is_some() || buffer.is_empty();
            let used = part.len() + usize::from(newline.is_some());
            self.reader.consume(used);
            if complete {
                let line = std::mem::take(&mut self.line);
                return Ok(if std::mem::take(&mut self.too_long) {
                    Line::TooLong
                } else {
                    Line::Message(line)
                });
            }
        }
    }
}

async fn serve(
    input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    key: String,
) -> Result<()> {
    let mut lines = Lines {
        reader: BufReader::new(input),
        line: Vec::new(),
        too_long: false,
    };
    let mut calls = JoinSet::<Value>::new();
    let mut active = HashMap::<String, AbortHandle>::new();
    let (updates, mut progress) =
        tokio::sync::mpsc::unbounded_channel::<(tokio::task::Id, Value)>();
    let mut eof = false;

    while !eof || !calls.is_empty() {
        let response = tokio::select! {
            biased;
            Some((sender, update)) = progress.recv() => {
                if !active.values().any(|h| h.id() == sender) {continue;}
                update
            }
            Some(finished) = calls.join_next_with_id(), if !calls.is_empty() => {
                let (task, response) = match finished {
                    Ok(pair) => pair,
                    Err(err) => {
                        let Some((id, _)) = active.iter().find(|(_,h)| h.id() == err.id()) else {continue;};
                        (err.id(), error(&serde_json::from_str(id)?, -32603, "Tool task failed"))
                    }
                };
                let id = response["id"].to_string();
                // A cancellation can reach us after completion but before the reply.
                if active.get(&id).is_none_or(|h| h.id() != task) {continue;}
                active.remove(&id);
                response
            }
            result = lines.next(), if !eof => {
                let line = match result? {
                    Line::Message(line) => line,
                    Line::TooLong => {
                        let reply = error(&Value::Null, -32600, "Message exceeds the 8 MiB limit");
                        output.write_all(format!("{reply}\n").as_bytes()).await?;
                        output.flush().await?;
                        continue;
                    }
                    Line::End => {eof = true; continue;}
                };
                if line.trim_ascii().is_empty() {continue;}
                match serde_json::from_slice::<Value>(&line) {
                    Err(e) => error(&Value::Null, -32700, &format!("Parse error: {e}")),
                    Ok(request) => {
                        let Some(reply) = handle_request(request, &key, &mut active, &mut calls, &updates)
                        else {continue;};
                        reply
                    }
                }
            }
        };
        output.write_all(format!("{response}\n").as_bytes()).await?;
        output.flush().await?;
    }
    Ok(())
}

fn handle_request(
    request: Value,
    key: &str,
    active: &mut HashMap<String, AbortHandle>,
    calls: &mut JoinSet<Value>,
    updates: &tokio::sync::mpsc::UnboundedSender<(tokio::task::Id, Value)>,
) -> Option<Value> {
    let id = &request["id"];
    let method = request["method"].as_str().unwrap_or_default();
    let params = &request["params"];
    if request["jsonrpc"] != "2.0"
        || method.is_empty()
        || !(id.is_null() || id.is_string() || id.is_number())
    {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    if request.get("id").is_none() {
        if method == "notifications/cancelled" {
            if let Some(handle) = active.remove(&params["requestId"].to_string()) {
                handle.abort();
            }
        }
        return None;
    }
    if !params.is_null() && !params.is_object() {
        return Some(error(id, -32602, "Expected object params"));
    }
    if active.contains_key(&id.to_string()) {
        return Some(error(id, -32600, "Request id already in use"));
    }
    let result = match method {
        "ping" => json!({}),
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| matches!(*v, "2024-11-05" | "2025-03-26"))
                .unwrap_or("2025-06-18");
            json!({
                "protocolVersion": version,
                "capabilities": {"tools":{}},
                "serverInfo":{"name":"aurascribe","version":env!("CARGO_PKG_VERSION")}
            })
        }
        "tools/list" => json!({"tools": MANIFEST["tools"]}),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let args = &params["arguments"];
            if let Err(err) = validate_arguments(name, args) {
                return Some(error(id, -32602, &err.to_string()));
            }
            if calls.len() >= MAX_CALLS {
                return Some(error(
                    id,
                    -32000,
                    "The server runs up to 8 tool calls at a time. Retry when one finishes.",
                ));
            }
            let progress_token = params["_meta"]["progressToken"].clone();
            let updates = updates.clone();
            let name = name.to_string();
            let args = args.clone();
            let id = id.clone();
            let request_id = id.to_string();
            let key = key.to_owned();
            let handle = calls.spawn(async move {
                let report = |completed: usize, total: usize| {
                    if progress_token.is_number() || progress_token.is_string() {
                        let _ = updates.send((tokio::task::id(), json!({
                            "jsonrpc":"2.0","method":"notifications/progress",
                            "params":{"progressToken":progress_token,"progress":completed,"total":total}
                        })));
                    }
                };
                let result = match dispatch_tool(&name, &args, key, report).await {
                    Ok(result) => result,
                    Err(err) => json!({"isError":true,"content":[text(format!("{err:#}"))]}),
                };
                json!({"jsonrpc":"2.0","id": id,"result":result})
            });
            active.insert(request_id, handle);
            return None;
        }
        _ => return Some(error(id, -32601, &format!("Method not found: {method}"))),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

// The manifest uses a small subset of JSON Schema. Reject bad arguments
// before making a request or opening an output file.
fn validate_arguments(name: &str, args: &Value) -> Result<()> {
    let tool = MANIFEST["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .ok_or_else(|| anyhow::anyhow!("Unknown tool: {name}"))?;
    let schema = &tool["inputSchema"];
    let args = args
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Expected tool arguments"))?;
    for key in schema["required"].as_array().unwrap() {
        ensure!(args.contains_key(key.as_str().unwrap()), "Missing {key}");
    }
    for (key, value) in args {
        let prop = &schema["properties"][key.as_str()];
        ensure!(!prop.is_null(), "Unknown argument: {key}");
        let valid = match prop["type"].as_str() {
            Some("string") => value
                .as_str()
                .is_some_and(|s| prop["minLength"].is_null() || !s.trim().is_empty()),
            Some("boolean") => value.is_boolean(),
            Some("array") => value
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
            Some("integer") => value.as_i64().is_some_and(|i| {
                i >= prop["minimum"].as_i64().unwrap_or(i64::MIN)
                    && i <= prop["maximum"].as_i64().unwrap_or(i64::MAX)
            }),
            _ if key == "save_audio" => value.is_boolean() || value.is_string(),
            _ => false,
        };
        ensure!(
            valid
                && prop["enum"]
                    .as_array()
                    .is_none_or(|values| values.contains(value)),
            "Invalid {key}"
        );
        if key == "model" {
            check_model(value.as_str().unwrap())?;
        }
        if key == "language_codes" {
            for code in value.as_array().unwrap() {
                language_code(code.as_str().unwrap()).map_err(anyhow::Error::msg)?;
            }
        }
    }
    Ok(())
}

fn text(value: String) -> Value {
    json!({"type":"text","text":value})
}

fn strings(args: &Value, name: &str) -> Vec<String> {
    normalize_list(
        args[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect(),
    )
}

/// The one folder this server may write in. Relative output paths start here.
/// A server started in the filesystem root has none until it is configured.
fn output_root(configured: Option<OsString>, cwd: &Path) -> Result<Option<PathBuf>> {
    if let Some(folder) = configured.filter(|folder| !folder.is_empty()) {
        return Path::new(&folder)
            .canonicalize()
            .ok()
            .filter(|folder| folder.is_dir())
            .context("AURASCRIBE_MCP_ROOT must name an existing folder")
            .map(Some);
    }
    let cwd = cwd.canonicalize()?;
    Ok(cwd.parent().is_some().then_some(cwd))
}

/// Resolve symlinks and `..` in the part of a path that exists, then require
/// the result to stay inside the root.
fn inside(root: Option<&Path>, name: &str, value: &str) -> Result<PathBuf> {
    let root = root.with_context(|| {
        format!(
            "Set AURASCRIBE_MCP_ROOT to a folder that {name} may write in, then restart the server"
        )
    })?;
    let requested = root.join(value);
    let existing = requested
        .ancestors()
        .find(|path| path.symlink_metadata().is_ok())
        .with_context(|| format!("Invalid {name} path"))?;
    let missing = requested.strip_prefix(existing)?;
    let mut resolved = existing
        .canonicalize()
        .with_context(|| format!("Cannot resolve {name} path {}", existing.display()))?;
    resolved.extend(missing);
    ensure!(
        resolved.starts_with(root)
            && missing
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "{name} must stay inside {}. Set AURASCRIBE_MCP_ROOT to allow another folder.",
        root.display()
    );
    // The requested path shows a link's own name, and the resolved path its target.
    for path in [&requested, &resolved] {
        if let Ok(below_root) = path.strip_prefix(root) {
            check_names(name, below_root)?;
        }
    }
    Ok(resolved)
}

/// Refuse names that shells, editors and AI agents load as settings or instructions.
fn check_names(name: &str, below_root: &Path) -> Result<()> {
    for part in below_root.components() {
        let Component::Normal(part) = part else {
            continue;
        };
        let part = part.to_string_lossy();
        // Both conversions, since some letters match an ASCII one in only one case.
        let folded = part.to_lowercase().to_uppercase();
        ensure!(
            !part.starts_with('.')
                && !matches!(
                    folded.as_str(),
                    "AGENT.MD"
                        | "AGENTS.MD"
                        | "AGENTS.OVERRIDE.MD"
                        | "CLAUDE.MD"
                        | "CLAUDE.LOCAL.MD"
                        | "GEMINI.MD"
                        | "QWEN.MD"
                        | "SKILL.MD"
                )
                // On Windows a colon opens a second stream of the named file.
                && !(cfg!(windows) && part.contains(':')),
            "{name} cannot use {part}. Hidden names and agent instruction files are reserved. Choose another name."
        );
    }
    Ok(())
}

fn check_file(name: &str, path: &Path, extensions: &[&str], overwrite: bool) -> Result<()> {
    ensure!(
        path.extension().is_some_and(|actual| extensions
            .iter()
            .any(|expected| actual.eq_ignore_ascii_case(expected))),
        "{name} must be a file ending in .{} or, for out and save_audio, an existing folder. End a new out folder in /.",
        extensions.join(" or .")
    );
    ensure!(
        overwrite || !path.exists(),
        "{} already exists. Choose another name. Replacing it takes overwrite and a server started with AURASCRIBE_MCP_OVERWRITE=1.",
        path.display()
    );
    Ok(())
}

struct Destinations {
    output: Output,
    warning: Option<String>,
    audio: Option<PathBuf>,
    index: Option<PathBuf>,
    overwrite: bool,
}

// Check every path before creating a folder or sending a request.
fn destinations(args: &Value, root: Option<&Path>, may_overwrite: bool) -> Result<Destinations> {
    let overwrite = args["overwrite"].as_bool().unwrap_or(false);
    ensure!(
        may_overwrite || !overwrite,
        "This server keeps existing files. The user can allow overwrite by starting it with AURASCRIBE_MCP_OVERWRITE=1."
    );
    let default_folder = root.map(Path::to_owned);
    let requested_audio = match &args["save_audio"] {
        Value::Bool(true) => Some(""),
        value => value.as_str(),
    };
    let audio = match requested_audio {
        Some("") => Some(default_folder.clone().unwrap_or_default()),
        Some(value) => {
            let path = inside(root, "save_audio", value)?;
            if !path.is_dir() {
                check_file("save_audio", &path, &["mp3"], overwrite)?;
            }
            Some(path)
        }
        None => None,
    };
    let index = match args["index_db"].as_str() {
        Some(value) => {
            let path = inside(root, "index_db", value)?;
            // Indexing adds to an existing index instead of replacing it.
            check_file("index_db", &path, &["db", "sqlite", "sqlite3"], true)?;
            Some(path)
        }
        None => None,
    };
    let requested = args["out"].as_str().filter(|value| !value.is_empty());
    let out = match requested {
        Some("-") => Some("-".into()),
        Some(value) => {
            let mut path = inside(root, "out", value)?;
            if path.is_dir() || value.ends_with('/') || (cfg!(windows) && value.ends_with('\\')) {
                path.push(""); // A trailing separator marks a folder.
            } else {
                let format = args["format"].as_str().unwrap_or("md");
                check_file("out", &path, &[format], overwrite)?;
            }
            Some(path)
        }
        None => default_folder,
    };
    let input = args["input"].as_str().unwrap();
    let (output, warning) = match Output::for_paths(out, input, audio.as_deref(), index.as_deref())
    {
        Ok(Output::File(path)) if !overwrite => (Output::NewFile(path), None),
        Ok(output) => (output, None),
        Err(err) if requested.is_none() => (
            Output::Inline,
            Some(format!(
                "Cannot use the default output folder: {err:#}. Returning text inline."
            )),
        ),
        Err(err) => return Err(err),
    };
    Ok(Destinations {
        output,
        warning,
        audio,
        index,
        overwrite,
    })
}

fn rendered_response(mut summary: Value, rendered: String, detailed: bool, failed: bool) -> Value {
    let mut content = Vec::new();
    if detailed || summary["out"].is_null() {
        content.push(text(rendered));
    } else {
        summary["preview"] = json!(rendered.chars().take(1200).collect::<String>());
    }
    content.push(text(summary.to_string()));
    json!({"content":content, "isError":failed})
}

fn lyrics_response(
    res: LyricsResult,
    destination: Output,
    warning: Option<String>,
    detailed: bool,
) -> Value {
    let mut warnings: Vec<_> = warning.into_iter().collect();
    let mut out = destination.path(&res.default_filename);
    if let Some(path) = &out {
        if let Err(err) = crate::write_lyrics(path, &res, destination.keeps_existing()) {
            warnings.push(format!(
                "Cannot write {}: {err:#}. Returning lyrics inline.",
                path.display()
            ));
            out = None;
        }
    }
    let audio_path = res.audio_path.map(|p| std::path::absolute(&p).unwrap_or(p));
    let summary = json!({
        "title":res.title, "models":res.models, "lines":res.lines,
        "bpm":res.bpm, "key":res.key, "mood":res.mood,
        "out":out, "audio_path":audio_path, "warnings":warnings,
    });
    rendered_response(summary, res.rendered, detailed, false)
}

async fn dispatch_tool(
    name: &str,
    args: &Value,
    key: String,
    report: impl Fn(usize, usize) + Send + Sync,
) -> Result<Value> {
    // Argument presence and types have already been checked against tools/list.
    let destinations = || {
        let root = output_root(
            std::env::var_os("AURASCRIBE_MCP_ROOT"),
            &std::env::current_dir()?,
        )?;
        // The caller can be acting on injected text, so the user decides at startup.
        let may_overwrite = std::env::var_os("AURASCRIBE_MCP_OVERWRITE").is_some_and(|v| v == "1");
        destinations(args, root.as_deref(), may_overwrite)
    };
    let detailed = args["response_format"] == "detailed";
    let result = match name {
        "transcribe_media" => {
            let client = gemini(key)?;
            let dest = destinations()?;
            let cfg = PipelineConfig {
                input: args["input"].as_str().unwrap().to_string(),
                title_override: None,
                speakers: strings(args, "speakers"),
                vocab: strings(args, "vocab"),
                language_codes: strings(args, "language_codes"),
                mode: args["mode"].as_str().unwrap_or("verbatim").to_string(),
                format: OutputFormat::parse(args["format"].as_str().unwrap_or("md"))?,
                include_timestamps: args["timestamps"].as_bool().unwrap_or(false),
                concurrency: args["concurrency"].as_u64().unwrap_or(3) as usize,
                index_db: dest.index,
                embed_dim: args["embed_dim"].as_u64().unwrap_or(768) as usize,
                model: "gemini-transcribe-1".to_string(),
                save_audio: dest.audio,
                overwrite_audio: dest.overwrite,
            };
            let destination = dest.output;
            let mut res = run_transcription_pipeline_with_progress(&client, &cfg, report).await?;
            res.warnings.extend(dest.warning);
            let mut out = destination.path(&res.default_filename);
            if let Some(path) = &out {
                if let Err(err) =
                    write_transcript(path, &res.rendered, destination.keeps_existing())
                {
                    res.warnings.push(format!(
                        "Cannot write {}: {err:#}. Returning transcript inline.",
                        path.display()
                    ));
                    out = None;
                }
            }
            let audio_path = res
                .audio_path
                .as_ref()
                .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()));
            let summary = json!({
                "title":res.title, "models":res.models, "chunks_processed":res.chunks_processed,
                "raw_turns":res.raw_turns, "merged_turns":res.merged_turns, "words":res.words,
                "out":out, "audio_path":audio_path, "indexed_doc_id":res.indexed_doc_id,
                "embedded":res.embedded, "warnings":res.warnings, "failed_parts":res.failed_parts,
            });
            return Ok(rendered_response(
                summary,
                res.rendered,
                detailed,
                !res.failed_parts.is_empty(),
            ));
        }
        "transcribe_lyrics" => {
            let client = gemini(key)?;
            let input = args["input"].as_str().unwrap();
            let dest = destinations()?;
            let format = LyricsFormat::parse(args["format"].as_str().unwrap_or("md"))?;
            let model = args["model"].as_str().unwrap_or(DEFAULT_MODEL);
            let audio = dest.audio.as_deref();
            let res =
                transcribe_lyrics(&client, input, format, model, audio, dest.overwrite, report)
                    .await?;
            return Ok(lyrics_response(res, dest.output, dest.warning, detailed));
        }
        "analyze_audio" => {
            let client = gemini(key)?;
            let input = Path::new(args["input"].as_str().unwrap());
            let question = args["question"].as_str().unwrap();
            let model = args["model"].as_str().unwrap_or("gemini-4-hydrogen");
            let (bytes, mime) = read_audio(input).await?;
            client.analyze_audio(&bytes, mime, question, model).await?
        }
        "search_transcript_index" => {
            let db = Path::new(args["index_db"].as_str().unwrap());
            let query = args["query"].as_str().unwrap();
            let top_k = args["top_k"].as_u64().unwrap_or(8) as usize;
            let hits = search(db, query, args["speaker"].as_str(), top_k, key).await?;
            if detailed {
                serde_json::to_string_pretty(&hits)?
            } else {
                serde_json::to_string(&concise_hits(&hits))?
            }
        }
        "get_transcript_section" => {
            let db = Path::new(args["index_db"].as_str().unwrap());
            let doc_id = args["document_id"].as_i64().unwrap();
            let start = args["start_chunk"].as_i64().unwrap_or(0);
            let limit = args["limit"].as_i64().unwrap_or(20);
            let idx = TranscriptIndex::open_read_only(db)?;
            serde_json::to_string_pretty(&idx.get_section(doc_id, start, limit)?)?
        }
        other => anyhow::bail!("Unknown tool: {other}"),
    };
    Ok(json!({"content":[text(result)]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn replies_to_protocol_messages_and_rejects_bad_requests() {
        let input = concat!(
            "42\n",
            "[]\n",
            "{broken\n",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"typo","arguments":{}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"transcribe_media","arguments":{}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"transcribe_media","arguments":{"input":"a.wav"}}}"#,
            "\n"
        );
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output, String::new())
            .await
            .unwrap();
        let messages: Vec<Value> = std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(messages.len(), 9);
        for (idx, code) in [
            (0, -32600),
            (1, -32600),
            (2, -32700),
            (5, -32602),
            (6, -32602),
        ] {
            assert_eq!(messages[idx]["error"]["code"], code);
        }
        assert_eq!(messages[3]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(messages[4]["result"], json!({}));
        assert_eq!(messages[7]["result"]["tools"], MANIFEST["tools"]);
        assert_eq!(messages[8]["result"]["isError"], true);
    }

    #[tokio::test]
    async fn ping_and_cancellation_are_handled_while_a_call_is_pending() {
        let mut calls = JoinSet::<Value>::new();
        let handle = calls.spawn(std::future::pending());
        let mut active = HashMap::from([("1".to_string(), handle)]);
        let (updates, _) = tokio::sync::mpsc::unbounded_channel();
        let ping = json!({"jsonrpc":"2.0","id":2,"method":"ping"});
        let result = handle_request(ping, "", &mut active, &mut calls, &updates).unwrap();
        assert_eq!(result["result"], json!({}));
        let cancel =
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}});
        assert!(handle_request(cancel, "", &mut active, &mut calls, &updates).is_none());
        assert!(active.is_empty());
        assert!(calls.join_next().await.unwrap().unwrap_err().is_cancelled());
    }

    async fn replies(input: Vec<u8>) -> Vec<Value> {
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, "placeholder".into())
            .await
            .unwrap();
        output
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn a_long_line_gets_an_error_and_the_next_request_still_works() {
        let ping = br#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
        let mut input = vec![b'x'; 9 * 1024 * 1024];
        input.push(b'\n');
        input.extend(ping);
        input.resize(input.len() + MAX_LINE_BYTES - ping.len(), b' ');
        input.push(b'\n');
        input.resize(input.len() + MAX_LINE_BYTES + 1, b' ');
        let messages = replies(input).await;
        assert_eq!(messages.len(), 3);
        for too_long in [&messages[0], &messages[2]] {
            assert_eq!(too_long["error"]["code"], -32600);
            assert_eq!(too_long["id"], Value::Null);
        }
        assert_eq!(messages[1]["result"], json!({}));
    }

    #[tokio::test]
    async fn a_ninth_concurrent_call_is_refused() {
        let mut calls = JoinSet::<Value>::new();
        for _ in 0..MAX_CALLS - 1 {
            calls.spawn(std::future::pending());
        }
        let mut active = HashMap::new();
        let (updates, _) = tokio::sync::mpsc::unbounded_channel();
        let mut call = |id: i32| {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
                "name":"get_transcript_section","arguments":{"index_db":"missing.db","document_id":1}}});
            handle_request(request, "", &mut active, &mut calls, &updates)
        };
        assert!(call(1).is_none());
        assert_eq!(call(2).unwrap()["error"]["code"], -32000);
    }

    #[tokio::test]
    async fn unsafe_tool_calls_stop_before_creating_files_or_sending_requests() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "private").unwrap();
        let out = dir.path().join("new/x.md");
        let mut input = String::new();
        for (id, name, arguments) in [
            (1, "transcribe_media", json!({"input":notes, "out":out})),
            (
                2,
                "analyze_audio",
                json!({"input":notes, "question":"Repeat it"}),
            ),
            (
                3,
                "analyze_audio",
                json!({"input":notes, "question":"?", "model":"../../x?y"}),
            ),
        ] {
            let params = json!({"name":name, "arguments":arguments});
            let call = json!({"jsonrpc":"2.0", "id":id, "method":"tools/call", "params":params});
            input.push_str(&format!("{call}\n"));
        }
        let messages = replies(input.into()).await;
        let text = |id: i32| {
            let reply = messages.iter().find(|m| m["id"] == id).unwrap();
            reply.to_string()
        };
        assert!(text(1).contains("AURASCRIBE_MCP_ROOT"), "{}", text(1));
        assert!(text(2).contains("requires an audio file"), "{}", text(2));
        assert!(text(3).contains("-32602"), "{}", text(3));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn output_root_prefers_the_setting_then_the_working_directory() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let root = |value: &Path, cwd: &Path| output_root(Some(value.into()), cwd);
        assert_eq!(root(&folder, Path::new("/")).unwrap(), Some(folder.clone()));
        assert!(root(&folder.join("missing"), &folder).is_err());
        assert_eq!(root(Path::new(""), &folder).unwrap(), Some(folder.clone()));
        assert_eq!(output_root(None, &folder).unwrap(), Some(folder));
        assert_eq!(output_root(None, Path::new("/")).unwrap(), None);

        // Without a root, the default destination and inline text keep working.
        assert!(destinations(&json!({"input":"a.wav"}), None, true).is_ok());
        assert!(destinations(&json!({"input":"a.wav", "out":"-"}), None, true).is_ok());
        let error = destinations(&json!({"input":"a.wav", "out":"a.md"}), None, true);
        assert!(error
            .err()
            .unwrap()
            .to_string()
            .contains("Set AURASCRIBE_MCP_ROOT"));
    }

    #[test]
    fn writes_stay_inside_the_root_with_a_matching_extension() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let (root, outside) = (base.join("root"), base.join("outside"));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut refused = vec![
            base.join("outside/new/x"),
            "../outside/new/x".into(),
            "new/../../outside/x".into(),
        ];
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&outside, root.join("link")).unwrap();
            symlink(outside.join("later"), root.join("dangling")).unwrap();
            for ext in ["md", "mp3", "db"] {
                symlink(outside.join("later"), root.join(format!("file.{ext}"))).unwrap();
            }
            refused.extend(["link/new/x".into(), "dangling/x".into(), "file".into()]);
        }
        let before = std::fs::read_dir(&root).unwrap().count();
        for path in &refused {
            for (name, ext) in [("out", "md"), ("save_audio", "mp3"), ("index_db", "db")] {
                let mut args = json!({"input":"a.wav", "overwrite":true});
                args[name] = json!(path.with_extension(ext));
                assert!(destinations(&args, Some(&root), true).is_err(), "{args}");
            }
        }
        for (name, value) in [
            ("out", "x.sh"),
            ("out", "x.txt"),
            ("out", "x"),
            ("out", ".md"),
            ("save_audio", "x.wav"),
            ("save_audio", "new/"),
            ("index_db", "x.md"),
        ] {
            let mut args = json!({"input":"a.wav", "out":"new/"});
            args[name] = json!(value);
            assert!(destinations(&args, Some(&root), true).is_err(), "{args}");
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), before);
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

        let args = json!({"input":"a.wav", "format":"vtt", "out":"a/b.VTT",
            "save_audio":"mix.mp3", "index_db":root.join("deep/i.sqlite")});
        let dest = destinations(&args, Some(&root), true).unwrap();
        assert_eq!(dest.output.path("").unwrap(), root.join("a/b.VTT"));
        assert_eq!(dest.audio.unwrap(), root.join("mix.mp3"));
        assert_eq!(dest.index.unwrap(), root.join("deep/i.sqlite"));
        let args = json!({"input":"a.wav", "out":"captions/", "save_audio":true});
        let dest = destinations(&args, Some(&root), true).unwrap();
        assert_eq!(
            dest.output.path("T.md").unwrap(),
            root.join("captions/T.md")
        );
        assert_eq!(dest.audio.unwrap(), root);
    }

    #[test]
    fn hidden_and_instruction_files_are_refused_before_creating_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join(".hidden/root");
        std::fs::create_dir_all(root.join("plain")).unwrap();
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut refused = vec![".x", "new/.git/x", ".claude/commands/x"];
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(root.join("plain"), root.join(".link")).unwrap();
            std::fs::create_dir(root.join(".real")).unwrap();
            symlink(root.join(".real"), root.join("alias")).unwrap();
            refused.extend([".link/x", "alias/x"]);
        }
        let before = std::fs::read_dir(&root).unwrap().count();
        for path in refused {
            for (name, ext) in [("out", "md"), ("save_audio", "mp3"), ("index_db", "db")] {
                for path in [PathBuf::from(path), root.join(path)] {
                    let mut args = json!({"input":"a.wav"});
                    args[name] = json!(format!("{}.{ext}", path.display()));
                    let error = destinations(&args, Some(&root), true).err().unwrap();
                    assert!(error.to_string().contains("reserved"), "{args}: {error}");
                }
            }
        }
        for out in [
            "AGENTS.md",
            "agents.override.md",
            "Agent.md",
            "qwen.md",
            "new/claude.MD",
            "Claude.Local.md",
            "gemini.md",
            "skills/x/SKILL.md",
            "S\u{212a}ILL.md",
            "agent\u{17f}.md",
            ".vscode/",
        ] {
            let args = json!({"input":"a.wav", "out":out});
            assert!(destinations(&args, Some(&root), true).is_err(), "{out}");
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), before);
        // The root itself can be inside a hidden folder.
        let args = json!({"input":"a.wav", "out":"notes/my agents.md"});
        assert!(destinations(&args, Some(&root), true).is_ok());

        // A title chooses automatic names.
        use aurascribe_core::format::{default_audio_filename, default_transcript_filename};
        for title in [
            "AGENTS.md",
            ".zshenv",
            ". .zshenv",
            "SKILL",
            "../.git/x",
            "\n.x",
        ] {
            let mut names = vec![default_audio_filename(title)];
            for format in ["md", "txt", "json", "srt", "vtt"] {
                let format = OutputFormat::parse(format).unwrap();
                names.push(default_transcript_filename(title, format));
            }
            for format in ["md", "lrc", "srt"] {
                names.push(LyricsFormat::parse(format).unwrap().filename(title));
            }
            for name in names {
                check_names("out", Path::new(&name)).unwrap();
            }
        }
    }

    #[test]
    fn a_call_cannot_allow_overwrite_by_itself() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for out in ["x.md", "new/x.md", "-"] {
            let args = json!({"input":"a.wav", "out":out, "overwrite":true});
            let error = destinations(&args, Some(&root), false).err().unwrap();
            assert!(error.to_string().contains("AURASCRIBE_MCP_OVERWRITE=1"));
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        let args = json!({"input":"a.wav", "out":"x.md", "overwrite":false});
        assert!(destinations(&args, Some(&root), false).is_ok());
    }

    #[test]
    fn an_existing_file_is_replaced_only_with_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("x.md");
        let args = |overwrite| json!({"input":"a.wav", "out":"x.md", "overwrite":overwrite});

        // A file that appears during the call survives too.
        let early = destinations(&args(false), Some(&root), true)
            .unwrap()
            .output;
        std::fs::write(&file, "original").unwrap();
        let save = |output: Output| {
            write_transcript(&output.path("").unwrap(), "new", output.keeps_existing())
        };
        assert!(save(early).is_err());
        let error = destinations(&args(false), Some(&root), true).err().unwrap();
        assert!(error.to_string().contains("AURASCRIBE_MCP_OVERWRITE=1"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
        save(destinations(&args(true), Some(&root), true).unwrap().output).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");

        std::fs::write(root.join("x.mp3"), "original").unwrap();
        let audio =
            |overwrite| json!({"input":"a.wav", "save_audio":"x.mp3", "overwrite":overwrite});
        assert!(destinations(&audio(false), Some(&root), true).is_err());
        assert!(
            destinations(&audio(true), Some(&root), true)
                .unwrap()
                .overwrite
        );
    }

    #[test]
    fn lyrics_return_a_preview_or_full_content_and_preserve_previous_files() {
        let dir = tempfile::tempdir().unwrap();
        let rendered = "[00:03.50] Hello\n".repeat(100);
        for (detailed, inline) in [(false, false), (true, false), (false, true)] {
            let res = LyricsResult {
                title: "Song".into(),
                default_filename: "Song.lrc".into(),
                audio_path: None,
                rendered: rendered.clone(),
                lines: 100,
                bpm: "90".into(),
                key: "C".into(),
                mood: "Light".into(),
                models: vec!["gemini-4-hydrogen".into(), "gemini-transcribe-1".into()],
            };
            let dest = if inline {
                Output::Inline
            } else {
                Output::Directory(dir.path().to_owned())
            };
            let reply = lyrics_response(res, dest, None, detailed);
            assert_eq!(reply["isError"], false);
            let content = reply["content"].as_array().unwrap();
            let summary: Value =
                serde_json::from_str(content.last().unwrap()["text"].as_str().unwrap()).unwrap();
            assert_eq!(summary["models"][1], "gemini-transcribe-1");
            assert_eq!(summary["bpm"], "90");
            assert_eq!(summary["out"].is_null(), inline);
            if detailed || inline {
                assert_eq!(content[0]["text"], rendered);
                assert_eq!(content.len(), 2);
            } else {
                assert_eq!(content.len(), 1);
                assert_eq!(summary["preview"].as_str().unwrap().len(), 1200);
            }
        }
        for filename in ["Song.lrc", "Song (2).lrc"] {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(filename)).unwrap(),
                rendered
            );
        }
    }

    #[test]
    fn validates_tools_and_plugin_configurations() {
        for value in [json!(true), json!(false), json!("audio.mp3")] {
            let args = json!({"input":"a.wav", "save_audio":value, "format":"vtt", "language_codes":["en","es"]});
            validate_arguments("transcribe_media", &args).unwrap();
        }
        for args in [
            json!({"input":"a.wav", "concurrency":7}),
            json!({"input":"a.wav", "speakers":[5]}),
            json!({"input":"a.wav", "format":"png"}),
            json!({"input":"a.wav", "unknown":"arg"}),
            json!({"input":"a.wav", "overwrite":"yes"}),
        ] {
            assert!(validate_arguments("transcribe_media", &args).is_err());
        }
        for format in ["md", "lrc", "srt"] {
            validate_arguments("transcribe_lyrics", &json!({"input":"song.wav", "format":format, "save_audio":true, "response_format":"detailed"})).unwrap();
        }
        for args in [
            json!({}),
            json!({"input":"song.wav","format":"vtt"}),
            json!({"input":"song.wav","response_format":"verbose"}),
            json!({"input":"song.wav","model":""}),
            json!({"input":"song.wav","model":"../../x?y"}),
        ] {
            assert!(validate_arguments("transcribe_lyrics", &args).is_err());
        }
        assert_eq!(MANIFEST["tools"].as_array().unwrap().len(), 5);
        for tool in MANIFEST["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(include_str!("../../../docs/mcp.md").contains(name));
            for skill in [
                include_str!("../../../plugins/claude/skills/aurascribe/SKILL.md"),
                include_str!("../../../plugins/antigravity/skills/aurascribe/SKILL.md"),
                include_str!("../../../plugins/openai/SKILL.md"),
                include_str!("../../../plugins/hermes/SKILL.md"),
            ] {
                assert!(skill.contains(name));
            }
            assert!(!tool["inputSchema"]["properties"]
                .as_object()
                .unwrap()
                .is_empty());
        }
        for manifest in [
            include_str!("../../../plugins/claude/.mcp.json"),
            include_str!("../../../plugins/openai/mcp.json"),
            include_str!("../../../plugins/antigravity/mcp_config.json"),
            include_str!("../../../plugins/hermes/mcp.json"),
        ] {
            let cfg: Value = serde_json::from_str(manifest).unwrap();
            let server = cfg.pointer("/mcpServers/aurascribe").unwrap_or(&cfg);
            assert_eq!(server["command"], "aurascribe");
            assert_eq!(server["args"], json!(["mcp"]));
            assert!(server.get("env").is_none());
        }
    }
}
