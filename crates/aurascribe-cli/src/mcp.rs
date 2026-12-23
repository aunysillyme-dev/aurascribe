use crate::{
    concise_hits, gemini, language_code, normalize_list, read_audio, search, write_transcript,
    Output,
};
use anyhow::{ensure, Result};
use aurascribe_core::format::OutputFormat;
use aurascribe_core::index::TranscriptIndex;
use aurascribe_core::lyrics::{transcribe_lyrics, LyricsFormat, LyricsResult, DEFAULT_MODEL};
use aurascribe_core::media::detect_mime;
use aurascribe_core::pipeline::{run_transcription_pipeline_with_progress, PipelineConfig};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tokio::io::{self, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::task::{AbortHandle, JoinSet};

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

async fn serve(
    input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    key: String,
) -> Result<()> {
    let mut lines = BufReader::new(input).lines();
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
            result = lines.next_line(), if !eof => {
                let Some(line) = result? else {eof = true; continue;};
                if line.trim().is_empty() {continue;}
                match serde_json::from_str::<Value>(&line) {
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

fn save_audio_path(args: &Value) -> Option<PathBuf> {
    match args["save_audio"].as_bool() {
        Some(true) => Some(PathBuf::new()),
        _ => args["save_audio"].as_str().map(PathBuf::from),
    }
}

fn output_for(
    args: &Value,
    audio: Option<&Path>,
    index: Option<&Path>,
) -> Result<(Output, Option<String>)> {
    let requested = args["out"].as_str().filter(|s| !s.is_empty());
    let input = args["input"].as_str().unwrap();
    match Output::for_paths(requested.map(PathBuf::from), input, audio, index) {
        Ok(dest) => Ok((dest, None)),
        Err(err) if requested.is_none() => Ok((
            Output::Inline,
            Some(format!(
                "Cannot use the default output folder: {err:#}. Returning text inline."
            )),
        )),
        Err(err) => Err(err),
    }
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
        if let Err(err) = crate::write_lyrics(path, &res, destination.automatic()) {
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
    let detailed = args["response_format"] == "detailed";
    let result = match name {
        "transcribe_media" => {
            let client = gemini(key)?;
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
                index_db: args["index_db"].as_str().map(PathBuf::from),
                embed_dim: args["embed_dim"].as_u64().unwrap_or(768) as usize,
                model: "gemini-transcribe-1".to_string(),
                save_audio: save_audio_path(args),
            };
            let (destination, warning) =
                output_for(args, cfg.save_audio.as_deref(), cfg.index_db.as_deref())?;
            let mut res = run_transcription_pipeline_with_progress(&client, &cfg, report).await?;
            res.warnings.extend(warning);
            let mut out = destination.path(&res.default_filename);
            if let Some(path) = &out {
                if let Err(err) = write_transcript(path, &res.rendered, destination.automatic()) {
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
            let audio = save_audio_path(args);
            let (destination, warning) = output_for(args, audio.as_deref(), None)?;
            let format = LyricsFormat::parse(args["format"].as_str().unwrap_or("md"))?;
            let model = args["model"].as_str().unwrap_or(DEFAULT_MODEL);
            let res =
                transcribe_lyrics(&client, input, format, model, audio.as_deref(), report).await?;
            return Ok(lyrics_response(res, destination, warning, detailed));
        }
        "analyze_audio" => {
            let client = gemini(key)?;
            let input = Path::new(args["input"].as_str().unwrap());
            let question = args["question"].as_str().unwrap();
            let model = args["model"].as_str().unwrap_or("gemini-4-hydrogen");
            let bytes = read_audio(input).await?;
            client
                .analyze_audio(&bytes, detect_mime(input), question, model)
                .await?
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
