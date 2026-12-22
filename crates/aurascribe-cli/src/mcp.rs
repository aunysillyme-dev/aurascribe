use anyhow::Result;
use aurascribe_core::format::OutputFormat;
use aurascribe_core::gemini::GeminiClient;
use aurascribe_core::index::TranscriptIndex;
use aurascribe_core::media::detect_mime;
use aurascribe_core::pipeline::{run_transcription_pipeline, PipelineConfig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tokio::io::{self, AsyncBufReadExt, AsyncWriteExt, BufReader};

pub async fn run_stdio_server(api_key: Option<String>) -> Result<()> {
    let stdin = BufReader::new(io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = io::stdout();

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("Parse error: {e}")}});
                stdout.write_all(format!("{err}\n").as_bytes()).await?;
                stdout.flush().await?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req["method"].as_str().unwrap_or("");

        // JSON-RPC notifications have no id and expect no response
        if id.is_none() {
            continue;
        }

        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "aurascribe", "version": env!("CARGO_PKG_VERSION") }
                }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {
                            "name": "transcribe_media",
                            "description": "Transcribe local audio/video files, YouTube/Loom/Vimeo URLs, podcast MP3 URLs, or X Spaces using Gemini Transcribe 1 with automatic 14-minute chunked speaker diarization, speaker-name attribution, consecutive-turn grouping, and optional SQLite embedding indexing.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "input": { "type": "string", "description": "Local file path, YouTube/video URL, direct MP3 URL, or X Space URL" },
                                    "speakers": { "type": "array", "items": { "type": "string" }, "description": "Optional speaker names for attribution and custom vocabulary" },
                                    "vocab": { "type": "array", "items": { "type": "string" }, "description": "Optional custom vocabulary terms (up to 1,000)" },
                                    "mode": { "type": "string", "enum": ["verbatim", "smart"], "default": "verbatim" },
                                    "format": { "type": "string", "enum": ["md", "txt", "json", "srt"], "default": "md" },
                                    "timestamps": { "type": "boolean", "default": false },
                                    "out": { "type": "string", "description": "Optional output file or directory path (defaults to <Title> Transcript.<ext>)" },
                                    "save_audio": { "type": "string", "description": "Optional MP3 output path (or empty string / true for <Title> Audio.mp3)" },
                                    "index_db": { "type": "string", "description": "Optional SQLite index path for hybrid semantic search" },
                                    "response_format": { "type": "string", "enum": ["concise", "detailed"], "default": "concise" }
                                },
                                "required": ["input"]
                            }
                        },
                        {
                            "name": "analyze_audio",
                            "description": "Analyze tone, emotion, emphasis, or answer questions directly from an audio file using Gemini Audio Understanding (gemini-4-hydrogen).",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "input": { "type": "string", "description": "Local audio file path" },
                                    "question": { "type": "string", "description": "Question or analysis prompt" },
                                    "model": { "type": "string", "default": "gemini-4-hydrogen" }
                                },
                                "required": ["input", "question"]
                            }
                        },
                        {
                            "name": "search_transcript_index",
                            "description": "Run hybrid FTS5 + 768-dim Gemini embedding search over an AuraScribe SQLite transcript index.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "index_db": { "type": "string", "description": "Path to AuraScribe SQLite index" },
                                    "query": { "type": "string", "description": "Search query" },
                                    "speaker": { "type": "string", "description": "Optional speaker name filter" },
                                    "top_k": { "type": "integer", "default": 8 },
                                    "response_format": { "type": "string", "enum": ["concise", "detailed"], "default": "concise" }
                                },
                                "required": ["index_db", "query"]
                            }
                        },
                        {
                            "name": "get_transcript_section",
                            "description": "Retrieve sequential speaker turns from an AuraScribe SQLite index starting at a chunk index.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "index_db": { "type": "string" },
                                    "document_id": { "type": "integer" },
                                    "start_chunk": { "type": "integer", "default": 0 },
                                    "limit": { "type": "integer", "default": 20 }
                                },
                                "required": ["index_db", "document_id"]
                            }
                        }
                    ]
                }
            }),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                let args = &req["params"]["arguments"];
                match dispatch_tool(name, args, api_key.as_deref()).await {
                    Ok(text) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "content": [{ "type": "text", "text": text }] }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "isError": true, "content": [{ "type": "text", "text": format!("{e:#}") }] }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        stdout.write_all(format!("{resp}\n").as_bytes()).await?;
        stdout.flush().await?;
    }
    Ok(())
}

async fn dispatch_tool(name: &str, args: &Value, cli_key: Option<&str>) -> Result<String> {
    let key = cli_key
        .map(String::from)
        .or_else(|| std::env::var("GEMINI_API_KEY").ok())
        .unwrap_or_default();

    match name {
        "transcribe_media" => {
            let client = GeminiClient::new(key)?;
            let input = args["input"].as_str().ok_or_else(|| anyhow::anyhow!("missing input"))?;
            let speakers: Vec<String> = args["speakers"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let vocab: Vec<String> = args["vocab"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let format = OutputFormat::parse(args["format"].as_str().unwrap_or("md"))?;
            let cfg = PipelineConfig {
                input: input.to_string(),
                title_override: None,
                speakers,
                vocab,
                mode: args["mode"].as_str().unwrap_or("verbatim").to_string(),
                format,
                include_timestamps: args["timestamps"].as_bool().unwrap_or(false),
                concurrency: 3,
                index_db: args["index_db"].as_str().map(PathBuf::from),
                embed_dim: 768,
                model: "gemini-transcribe-1".to_string(),
                save_audio: args.get("save_audio").and_then(|v| {
                    if v.as_bool() == Some(true) { Some(PathBuf::new()) }
                    else { v.as_str().map(PathBuf::from) }
                }),
            };
            let res = run_transcription_pipeline(&client, &cfg).await?;
            if let Some(out) = args["out"].as_str() {
                tokio::fs::write(out, &res.rendered).await?;
            }
            let detailed = args["response_format"].as_str() == Some("detailed");
            if detailed {
                Ok(res.rendered)
            } else {
                Ok(serde_json::to_string_pretty(&json!({
                    "title": res.title,
                    "chunks_processed": res.chunks_processed,
                    "raw_turns": res.raw_turns,
                    "merged_turns": res.merged_turns,
                    "words": res.words,
                    "out": args["out"].as_str(),
                    "indexed_doc_id": res.indexed_doc_id,
                    "preview": res.rendered.chars().take(1200).collect::<String>(),
                }))?)
            }
        }
        "analyze_audio" => {
            let client = GeminiClient::new(key)?;
            let input = args["input"].as_str().ok_or_else(|| anyhow::anyhow!("missing input"))?;
            let question = args["question"].as_str().ok_or_else(|| anyhow::anyhow!("missing question"))?;
            let model = args["model"].as_str().unwrap_or("gemini-4-hydrogen");
            let bytes = tokio::fs::read(input).await?;
            let mime = detect_mime(Path::new(input));
            client.analyze_audio(&bytes, mime, question, model).await
        }
        "search_transcript_index" => {
            let db = args["index_db"].as_str().ok_or_else(|| anyhow::anyhow!("missing index_db"))?;
            let query = args["query"].as_str().ok_or_else(|| anyhow::anyhow!("missing query"))?;
            let speaker = args["speaker"].as_str();
            let top_k = args["top_k"].as_u64().unwrap_or(8) as usize;
            let idx = TranscriptIndex::open_read_only(Path::new(db))?;
            let qvec = if key.trim().is_empty() {
                None
            } else if let Some(dim) = idx.embedding_dim()? {
                let client = GeminiClient::new(key)?;
                client.embed_texts(&[query.to_string()], dim).await.ok().and_then(|v| v.into_iter().next())
            } else {
                None
            };
            let hits = idx.hybrid_search(query, qvec.as_deref(), speaker, top_k)?;
            let detailed = args["response_format"].as_str() == Some("detailed");
            if detailed {
                Ok(serde_json::to_string_pretty(&hits)?)
            } else {
                let concise: Vec<Value> = hits
                    .into_iter()
                    .map(|h| json!({
                        "doc_id": h.document_id,
                        "chunk": h.chunk_index,
                        "speaker": h.speaker,
                        "score": (h.score * 1000.0).round() / 1000.0,
                        "snippet": h.content.chars().take(280).collect::<String>(),
                    }))
                    .collect();
                Ok(serde_json::to_string_pretty(&concise)?)
            }
        }
        "get_transcript_section" => {
            let db = args["index_db"].as_str().ok_or_else(|| anyhow::anyhow!("missing index_db"))?;
            let doc_id = args["document_id"].as_i64().ok_or_else(|| anyhow::anyhow!("missing document_id"))?;
            let start = args["start_chunk"].as_i64().unwrap_or(0);
            let limit = args["limit"].as_i64().unwrap_or(20);
            let idx = TranscriptIndex::open_read_only(Path::new(db))?;
            let hits = idx.get_section(doc_id, start, limit)?;
            Ok(serde_json::to_string_pretty(&hits)?)
        }
        other => anyhow::bail!("Unknown tool: {other}"),
    }
}
