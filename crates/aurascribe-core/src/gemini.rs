use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine;
use reqwest::{header::HeaderValue, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::lyrics::{Lyrics, Word, LYRICS_PROMPT};
use crate::media::MAX_INLINE_BYTES;

const REQUEST_TIMEOUT: &str = "AURASCRIBE_GEMINI_TIMEOUT_SECS";
const CONNECT_TIMEOUT: &str = "AURASCRIBE_GEMINI_CONNECT_TIMEOUT_SECS";

fn configured_timeout(name: &str, default: u32) -> Result<Duration> {
    let seconds = match std::env::var(name) {
        Ok(raw) => raw.trim().parse::<u32>().ok().filter(|&n| n > 0),
        Err(std::env::VarError::NotPresent) => Some(default),
        Err(_) => None,
    }
    .with_context(|| format!("{name} must be a positive number of seconds"))?;
    Ok(Duration::from_secs(seconds.into()))
}

#[derive(Clone, Copy)]
enum Operation {
    Transcribe,
    Attribute,
    Analyze,
    Lyrics,
    Embed,
}

#[derive(Clone)]
pub struct GeminiClient {
    http: Client,
    api_key: String,
    base_url: String,
}

#[derive(Debug, Clone)]
pub struct TranscribeOptions {
    pub model: String,
    pub fallback_model: Option<String>,
    pub mode: String, // "verbatim" or "smart"
    pub custom_vocabulary: Vec<String>,
    pub language_codes: Vec<String>,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            model: "gemini-transcribe-1".to_string(),
            fallback_model: Some("gemini-3.5-transcribe".to_string()),
            mode: "verbatim".to_string(),
            custom_vocabulary: Vec::new(),
            language_codes: Vec::new(),
        }
    }
}

impl GeminiClient {
    fn http_builder() -> reqwest::ClientBuilder {
        Client::builder()
            // A custom API-key header must never follow a redirect.
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .user_agent(concat!("aurascribe/", env!("CARGO_PKG_VERSION")))
    }

    /// Configure total and connection timeouts in seconds via
    /// AURASCRIBE_GEMINI_TIMEOUT_SECS and AURASCRIBE_GEMINI_CONNECT_TIMEOUT_SECS.
    pub fn new(api_key: String) -> Result<Self> {
        if api_key.trim().is_empty() {
            return Err(anyhow!(
                "Set GEMINI_API_KEY in the environment before starting AuraScribe."
            ));
        }
        let http = Self::http_builder()
            .timeout(configured_timeout(REQUEST_TIMEOUT, 180)?)
            .connect_timeout(configured_timeout(CONNECT_TIMEOUT, 15)?)
            .build()?;
        Ok(Self {
            http,
            api_key,
            base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
        })
    }

    /// Each model has its own attempt limit. Only a definite failure can
    /// trigger a retry or a model switch. Replaying a timed-out upload can
    /// submit the same paid request twice.
    async fn post<'a>(
        &self,
        operation: Operation,
        models: &[(&'a str, u32)],
        mut body: Value,
    ) -> Result<(Value, &'a str)> {
        let name = match operation {
            Operation::Transcribe => "transcribe",
            Operation::Attribute => "speaker attribution",
            Operation::Analyze => "analyze_audio",
            Operation::Lyrics => "lyrics",
            Operation::Embed => "embed",
        };
        let mut key =
            HeaderValue::from_str(&self.api_key).context("Invalid GEMINI_API_KEY header")?;
        key.set_sensitive(true);
        let mut errors = Vec::new();
        'models: for &(model, attempts) in models {
            let path = match operation {
                Operation::Transcribe => {
                    body["model"] = json!(model);
                    "interactions".to_string()
                }
                Operation::Attribute | Operation::Analyze | Operation::Lyrics => {
                    format!("models/{model}:generateContent")
                }
                Operation::Embed => format!("models/{model}:batchEmbedContents"),
            };
            let url = format!("{}/{path}", self.base_url);
            let transport_error = |error: reqwest::Error| {
                let hint = if error.is_timeout() {
                    format!(" timed out. The request may have been processed. Check {REQUEST_TIMEOUT} and {CONNECT_TIMEOUT}")
                } else {
                    " failed".to_string()
                };
                anyhow::Error::new(error.without_url())
                    .context(format!("Gemini {name} ({model}){hint}"))
            };
            for attempt in 1..=attempts {
                let result = self
                    .http
                    .post(&url)
                    .header("x-goog-api-key", key.clone())
                    .json(&body)
                    .send()
                    .await;
                let response = match result {
                    Ok(response) => response,
                    Err(error)
                        if error.is_connect() && !error.is_timeout() && attempt < attempts =>
                    {
                        tokio::time::sleep(Duration::from_secs(3 * u64::from(attempt))).await;
                        continue;
                    }
                    Err(error) => return Err(transport_error(error)),
                };
                let status = response.status();
                let text = response.text().await.map_err(transport_error)?;
                if status.is_success() {
                    let value: Value = serde_json::from_str(&text)
                        .with_context(|| format!("Invalid Gemini {name} JSON ({model})"))?;
                    if let Some(error) = value.get("error").filter(|e| !e.is_null()) {
                        let detail = error.to_string().replace(&self.api_key, "[redacted]");
                        bail!("Gemini {name} ({model}) failed: {detail}");
                    }
                    return Ok((value, model));
                }

                // 408 and 504 can leave the outcome of an upload unknown.
                let transient = matches!(status.as_u16(), 429 | 500 | 502 | 503);
                if transient && attempt < attempts {
                    tokio::time::sleep(Duration::from_secs(3 * u64::from(attempt))).await;
                    continue;
                }
                let detail = text.replace(&self.api_key, "[redacted]");
                errors.push(format!("{model} HTTP {status}: {detail}"));
                if transient || matches!(status.as_u16(), 403 | 404) {
                    continue 'models;
                }
                break 'models;
            }
        }
        bail!("Gemini {name} failed: {}", errors.join("\n"))
    }

    pub async fn transcribe_bytes(
        &self,
        audio_bytes: &[u8],
        mime_type: &str,
        opts: &TranscribeOptions,
    ) -> Result<(String, String)> {
        let (response, model) = self.transcribe_audio(audio_bytes, mime_type, opts).await?;
        let text = extract_interaction_text(&response).with_context(|| {
            format!("Malformed or incomplete Gemini transcription response ({model})")
        })?;
        Ok((text, model))
    }

    async fn transcribe_audio(
        &self,
        audio_bytes: &[u8],
        mime_type: &str,
        opts: &TranscribeOptions,
    ) -> Result<(Value, String)> {
        let mut tcfg = json!({ "mode": transcription_mode_object(&opts.mode) });
        if !opts.custom_vocabulary.is_empty() {
            tcfg["custom_vocabulary"] =
                json!(opts.custom_vocabulary.iter().take(1000).collect::<Vec<_>>());
        }
        if !opts.language_codes.is_empty() {
            tcfg["language_codes"] = json!(opts.language_codes);
        }
        let body = json!({
            "store": false,
            "stream": false,
            "generation_config": { "transcription_config": tcfg },
            "input": [{
                "type": "audio",
                "mime_type": gemini_audio_mime(mime_type),
                "data": base64::engine::general_purpose::STANDARD.encode(audio_bytes),
            }]
        });

        let mut models = vec![(opts.model.as_str(), 4)];
        if let Some(fallback) = opts.fallback_model.as_deref() {
            if !fallback.trim().is_empty() && fallback != opts.model {
                models.push((fallback, 2));
            }
        }
        let (response, model) = self.post(Operation::Transcribe, &models, body).await?;
        Ok((response, model.to_string()))
    }

    pub(crate) async fn lyric_words(&self, audio: &[u8], mime: &str) -> Result<Vec<Word>> {
        let opts = TranscribeOptions {
            fallback_model: None,
            ..Default::default()
        };
        let (response, _) = self.transcribe_audio(audio, mime, &opts).await?;
        extract_words(&response)
            .context("No usable word timestamps from gemini-transcribe-1. Try --format md.")
    }

    pub(crate) async fn song_lyrics(
        &self,
        audio: &[u8],
        mime: &str,
        model: &str,
    ) -> Result<(Lyrics, String)> {
        let mut body = audio_request(audio, mime, LYRICS_PROMPT)?;
        body["generationConfig"] = json!({"responseMimeType": "application/json"});
        let mut models = vec![(model, 2)];
        if model != "gemini-3.5-flash" {
            models.push(("gemini-3.5-flash", 2));
        }
        let (response, used) = self.post(Operation::Lyrics, &models, body).await?;
        let text = generated_text(&response).context("Missing Gemini lyrics")?;
        let song = Lyrics::parse(&text).with_context(|| format!("Invalid lyrics from {used}"))?;
        Ok((song, used.to_owned()))
    }

    pub async fn attribute_speakers(
        &self,
        transcript_excerpt: &str,
        detected_speakers: &[String],
        candidate_names: &[String],
        context_hint: &str,
    ) -> Result<HashMap<String, String>> {
        if detected_speakers.is_empty() || candidate_names.is_empty() {
            return Ok(HashMap::new());
        }
        let prompt = format!(
            "Map speaker labels in this transcript segment to real names from the candidate list.\n\
             Context: {context_hint}\n\
             Candidate names: {}\n\
             Detected labels: {}\n\n\
             Transcript excerpt:\n{}\n\n\
             Return ONLY a single JSON object (NOT a JSON array) mapping every detected label to: the exact candidate name if high confidence, \"Likely <candidate name>\" if medium confidence, or \"<label> (unconfirmed)\" if unsure. Never invent names.",
            json!(candidate_names),
            json!(detected_speakers),
            truncate_at_char_boundary(transcript_excerpt, 10000)
        );
        let body = json!({
            "contents": [{"parts": [{"text": prompt}]}],
            "generationConfig": {
                "temperature": 0.0,
                "responseMimeType": "application/json"
            }
        });
        let models = [
            ("gemini-3.5-flash-lite", 1),
            ("gemini-2.5-flash", 1),
            ("gemini-4-hydrogen", 1),
        ];
        let (response, model) = self.post(Operation::Attribute, &models, body).await?;
        let text = generated_text(&response)
            .with_context(|| format!("Empty Gemini speaker attribution response ({model})"))?;
        validated_speaker_map(&text, detected_speakers, candidate_names)
    }

    pub async fn analyze_audio(
        &self,
        audio_bytes: &[u8],
        mime_type: &str,
        question: &str,
        model: &str,
    ) -> Result<String> {
        let body = audio_request(audio_bytes, mime_type, question)?;
        let mut models = vec![(model, 2)];
        for fallback in ["gemini-3.5-flash", "gemini-2.5-flash"] {
            if fallback != model {
                models.push((fallback, 2));
            }
        }
        let (response, used_model) = self.post(Operation::Analyze, &models, body).await?;
        generated_text(&response)
            .with_context(|| format!("Empty Gemini audio analysis answer ({used_model})"))
    }

    pub async fn embed_texts(&self, texts: &[String], dim: usize) -> Result<Vec<Vec<f32>>> {
        ensure!(dim > 0, "Embedding dimension must be positive");
        let mut all = Vec::with_capacity(texts.len());
        for batch in texts.chunks(50) {
            let reqs: Vec<Value> = batch
                .iter()
                .map(|t| {
                    json!({
                        "model": "models/gemini-embedding-001",
                        "content": {"parts": [{"text": t}]},
                        "outputDimensionality": dim
                    })
                })
                .collect();
            let body = json!({ "requests": reqs });
            let (response, _) = self
                .post(Operation::Embed, &[("gemini-embedding-001", 5)], body)
                .await?;
            all.extend(parse_embeddings(&response, batch.len(), dim)?);
        }
        Ok(all)
    }
}

fn gemini_audio_mime(mime: &str) -> &str {
    match mime {
        "audio/mp4" | "audio/x-m4a" => "audio/m4a",
        other => other,
    }
}

fn audio_request(audio: &[u8], mime: &str, question: &str) -> Result<Value> {
    ensure!(
        !audio.is_empty(),
        "Audio analysis requires a nonempty audio file"
    );
    ensure!(
        audio.len() as u64 <= MAX_INLINE_BYTES,
        "Audio analysis supports at most {} MiB per request. Trim or compress the audio first.",
        MAX_INLINE_BYTES / (1024 * 1024)
    );
    Ok(json!({"contents": [{"parts": [
        {"text": question},
        {"inline_data": {"mime_type": gemini_audio_mime(mime), "data": base64::engine::general_purpose::STANDARD.encode(audio)}}
    ]}]}))
}

fn generated_text(response: &Value) -> Option<String> {
    let parts = response["candidates"][0]["content"]["parts"].as_array()?;
    let text = parts
        .iter()
        .filter(|part| is_model_output(part))
        .filter_map(|part| part["text"].as_str())
        .filter(|text| !text.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

fn parse_embeddings(response: &Value, expected: usize, dim: usize) -> Result<Vec<Vec<f32>>> {
    let embeddings = response["embeddings"]
        .as_array()
        .context("Missing Gemini embeddings array")?;
    ensure!(
        embeddings.len() == expected,
        "Expected {expected} Gemini embeddings, got {}",
        embeddings.len()
    );
    let mut batch = Vec::with_capacity(expected);
    for (index, embedding) in embeddings.iter().enumerate() {
        let values = embedding["values"]
            .as_array()
            .with_context(|| format!("Missing values for Gemini embedding {index}"))?;
        ensure!(
            values.len() == dim,
            "Expected dimension {dim} for Gemini embedding {index}, got {}",
            values.len()
        );
        let mut vector = Vec::with_capacity(dim);
        for (i, value) in values.iter().enumerate() {
            let number = value
                .as_f64()
                .map(|n| n as f32)
                .filter(|n| n.is_finite())
                .with_context(|| {
                    format!("Invalid value at index {i} of Gemini embedding {index}")
                })?;
            vector.push(number);
        }
        batch.push(vector);
    }
    Ok(batch)
}

fn truncate_at_char_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn transcription_mode_object(mode: &str) -> Value {
    if mode == "smart" {
        // The API rejects both diarization_mode and timestamp_granularities
        // for smart mode (HTTP 400 "Unknown parameter"), so send the type only.
        return json!({ "type": "smart" });
    }
    json!({
        "type": mode,
        "diarization_mode": "speaker",
        "timestamp_granularities": ["word"],
    })
}

fn format_speaker_tag(raw: &str) -> Option<String> {
    // Raw turns are line based and use a colon to terminate the speaker label.
    if raw.chars().any(char::is_control) {
        return None;
    }
    let label = raw.trim();
    if let Some(id) = label.strip_prefix("spk:") {
        let n = id.parse::<usize>().ok()?.checked_add(1)?;
        return Some(format!("Speaker {n}"));
    }
    match label {
        "" => Some("Speaker 1".into()),
        _ if label.contains(':') => None,
        _ => Some(label.to_owned()),
    }
}

fn offset_ms(value: Option<&Value>, default: u64) -> Option<u64> {
    let Some(value) = value else {
        return Some(default);
    };
    let offset = value.as_str()?;
    let seconds = offset
        .strip_suffix('s')
        .unwrap_or(offset)
        .parse::<f64>()
        .ok()?;
    let millis = (seconds * 1000.0).round();
    (seconds >= 0.0 && millis < u64::MAX as f64).then_some(millis as u64)
}

fn format_offset_mmss(ms: u64) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

fn append_word_turns(annotations: &[Value], lines: &mut Vec<String>) -> Option<()> {
    let mut speaker = String::new();
    let (mut start, mut end) = (0, 0);
    let mut words = Vec::new();
    let turn = |start, end, speaker: &str, words: &[&str]| {
        format!(
            "[{} - {}] {speaker}: {}",
            format_offset_mmss(start),
            format_offset_mmss(end),
            words.join(" ")
        )
    };
    for ann in annotations {
        let word = ann["text"].as_str()?.trim();
        if word.is_empty() {
            continue;
        }
        let next = format_speaker_tag(ann.get("speaker").map_or(Some(""), Value::as_str)?)?;
        // Untimed punctuation must not reset a known end time to zero.
        let word_start = offset_ms(ann.get("start_offset"), end)?;
        let word_end = offset_ms(ann.get("end_offset"), word_start)?;
        if word_end < word_start {
            return None;
        }
        // Keep word-level boundaries for caption spans. The pipeline
        // recombines consecutive spans from a speaker for prose.
        if !words.is_empty()
            && (speaker != next
                || words.len() >= 12
                || word_start.saturating_sub(end) >= 1000
                || word_start.saturating_sub(start) >= 6000)
        {
            lines.push(turn(start, end, &speaker, &words));
            words.clear();
        }
        if words.is_empty() {
            speaker = next;
            start = word_start;
            end = word_end;
        } else {
            end = end.max(word_end);
        }
        words.push(word);
    }
    if !words.is_empty() {
        lines.push(turn(start, end, &speaker, &words));
    }
    Some(())
}

fn is_model_output(value: &Value) -> bool {
    !matches!(
        value["type"].as_str(),
        Some("user_input" | "system_input" | "thought" | "thought_summary")
    ) && !matches!(value["role"].as_str(), Some("user" | "system"))
        && value["thought"] != true
}

fn append_output_items(items: &[Value], lines: &mut Vec<String>) -> Option<bool> {
    let mut saw_output = items.is_empty();
    for item in items.iter().filter(|item| is_model_output(item)) {
        let before = lines.len();
        let text = match item.get("text") {
            Some(text) => text.as_str()?.trim(),
            None if item.get("annotations").is_some() => "",
            None => return None,
        };
        if let Some(annotations) = item.get("annotations") {
            if annotations
                .as_array()
                .and_then(|words| append_word_turns(words, lines))
                .is_none()
            {
                // Drop only this item's partial spans and prefer its complete text.
                lines.truncate(before);
                if text.is_empty() {
                    return None;
                }
            }
        }
        saw_output = true;
        // Prefer word annotations per item. A plain item may appear before
        // or after an annotated item in the same response.
        if lines.len() == before && !text.is_empty() {
            lines.push(text.to_string());
        }
    }
    Some(saw_output)
}

fn check_interaction(v: &Value) -> Option<()> {
    if v.get("error").is_some_and(|e| !e.is_null()) {
        return None;
    }
    if let Some(status) = v.get("status") {
        if !matches!(status.as_str()?, "completed" | "success" | "succeeded") {
            return None;
        }
    }

    Some(())
}

fn extract_words(v: &Value) -> Option<Vec<Word>> {
    check_interaction(v)?;
    let mut words = Vec::new();
    let steps = v["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|step| is_model_output(step))
        .flat_map(|step| step["content"].as_array().into_iter().flatten());
    // Newer and legacy envelopes can contain the same output. Use one only.
    for items in [
        steps.collect::<Vec<_>>(),
        v["outputs"].as_array().into_iter().flatten().collect(),
    ] {
        for item in items.into_iter().filter(|item| is_model_output(item)) {
            for ann in item["annotations"].as_array().into_iter().flatten() {
                let text = ann["text"].as_str()?.trim();
                if !text.chars().any(char::is_alphanumeric)
                    || ann.get("start_offset").is_none()
                    || ann.get("end_offset").is_none()
                {
                    continue;
                }
                let start_ms = offset_ms(ann.get("start_offset"), 0)?;
                let end_ms = offset_ms(ann.get("end_offset"), 0)?;
                if end_ms > start_ms {
                    words.push(Word {
                        text: text.to_owned(),
                        start_ms,
                        end_ms,
                    });
                }
            }
        }
        if !words.is_empty() {
            words.sort_by_key(|word| word.start_ms);
            return Some(words);
        }
    }
    None
}

fn extract_interaction_text(v: &Value) -> Option<String> {
    check_interaction(v)?;
    // Only an explicitly empty output in a recognized response can mean
    // silence. Unknown schemas and failed interactions must remain errors.
    let mut saw_output = false;
    let mut lines = Vec::new();
    if let Some(steps) = v.get("steps") {
        let steps = steps.as_array()?;
        saw_output |= steps.is_empty();
        for step in steps.iter().filter(|step| is_model_output(step)) {
            saw_output |= append_output_items(step["content"].as_array()?, &mut lines)?;
        }
        if !lines.is_empty() {
            return Some(lines.join("\n"));
        }
    }
    if let Some(text) = v.get("output_text") {
        let text = text.as_str()?;
        saw_output = true;
        if !text.trim().is_empty() {
            return Some(text.to_string());
        }
    }
    if let Some(outputs) = v.get("outputs") {
        saw_output |= append_output_items(outputs.as_array()?, &mut lines)?;
    }
    saw_output.then(|| lines.join("\n"))
}

pub fn parse_speaker_map_json(raw: &str) -> Option<HashMap<String, String>> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let object = match &value {
        Value::Array(items) if items.len() == 1 => items[0].as_object()?,
        _ => value.as_object()?,
    };
    let object = match object.get("speakers") {
        Some(inner) if object.len() == 1 && inner.is_object() => inner.as_object()?,
        _ => object,
    };
    let mut map = HashMap::new();
    for (label, value) in object {
        let name = value.as_str()?;
        if label.trim().is_empty()
            || name.trim().is_empty()
            || label.chars().chain(name.chars()).any(char::is_control)
        {
            return None;
        }
        map.insert(label.clone(), name.to_string());
    }
    (!map.is_empty()).then_some(map)
}

fn validated_speaker_map(
    raw: &str,
    detected: &[String],
    candidates: &[String],
) -> Result<HashMap<String, String>> {
    let map = parse_speaker_map_json(raw).context("Invalid Gemini speaker attribution JSON")?;
    for label in detected {
        ensure!(
            map.contains_key(label),
            "Gemini speaker attribution is missing a detected label"
        );
    }
    for (label, name) in &map {
        ensure!(
            detected.contains(label),
            "Gemini speaker attribution returned an unknown label"
        );
        let matches_candidate = candidates.iter().any(|candidate| {
            !candidate.trim().is_empty()
                && (name == candidate || name.strip_prefix("Likely ") == Some(candidate.as_str()))
        });
        ensure!(
            matches_candidate || *name == format!("{label} (unconfirmed)"),
            "Gemini speaker attribution returned a name outside the candidate list"
        );
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;
    use tokio::time::timeout;

    const PLACEHOLDER: &str = "offline-placeholder";

    fn local_client(listener: &TcpListener, deadline: Duration) -> GeminiClient {
        GeminiClient {
            http: GeminiClient::http_builder()
                .no_proxy()
                .timeout(deadline)
                .build()
                .unwrap(),
            api_key: PLACEHOLDER.into(),
            base_url: format!("http://{}", listener.local_addr().unwrap()),
        }
    }

    // Serve a finite sequence of fixtures on loopback and capture the requests.
    async fn fixtures(
        replies: Vec<(u16, Value)>,
    ) -> (GeminiClient, JoinHandle<Vec<(String, Value)>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = local_client(&listener, Duration::from_secs(3));
        let handle = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, reply) in replies {
                let (stream, _) = timeout(Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
                let mut stream = BufReader::new(stream);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    assert!(stream.read_line(&mut head).await.unwrap() > 0);
                }
                let path = head.split_whitespace().nth(1).unwrap();
                assert!(!path.contains('?') && !path.contains(PLACEHOLDER));
                let headers = head
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .map(|(key, value)| (key.to_ascii_lowercase(), value.trim()))
                    .collect::<HashMap<_, _>>();
                assert_eq!(headers["x-goog-api-key"], PLACEHOLDER);
                let mut data = vec![0; headers["content-length"].parse().unwrap()];
                stream.read_exact(&mut data).await.unwrap();
                requests.push((path.to_string(), serde_json::from_slice(&data).unwrap()));
                let body = reply.to_string();
                let response = format!(
                    "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nLocation: /redirect\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
            requests
        });
        (client, handle)
    }

    fn generation(text: &str) -> Value {
        json!({"candidates":[{"content":{"parts":[{"text": text}]}}]})
    }

    #[tokio::test]
    async fn m4a_uploads_use_gemini_mime_for_every_audio_request() {
        let mime = crate::media::detect_mime(std::path::Path::new("song.m4a"));
        assert_eq!(mime, "audio/mp4");
        let song = json!({"bpm":"92","key":"C","mood":"Light","sections":[{"label":"Verse 1","lines":["Hi"]}]});
        let words = json!({"outputs":[{"annotations":[
            {"text":"hi","start_offset":"0s","end_offset":"0.5s"}
        ]}]});
        let (client, calls) = fixtures(vec![
            (200, words.clone()),
            (200, words),
            (200, generation(&song.to_string())),
            (200, generation("Quiet.")),
        ])
        .await;
        client
            .transcribe_bytes(b"sample", mime, &TranscribeOptions::default())
            .await
            .unwrap();
        client.lyric_words(b"sample", mime).await.unwrap();
        client.song_lyrics(b"sample", mime, "custom").await.unwrap();
        client
            .analyze_audio(b"sample", mime, "Mood?", "custom")
            .await
            .unwrap();
        let calls = calls.await.unwrap();
        for (_, body) in &calls[..2] {
            assert_eq!(body["input"][0]["mime_type"], "audio/m4a");
        }
        for (_, body) in &calls[2..] {
            assert_eq!(
                body["contents"][0]["parts"][1]["inline_data"]["mime_type"],
                "audio/m4a"
            );
        }
    }

    #[tokio::test]
    async fn lyrics_pipeline_syncs_audio_and_exports_a_128k_mp3() {
        use crate::lyrics::{transcribe_lyrics, LyricsFormat};
        use std::process::Command;

        if ["ffmpeg", "ffprobe"]
            .iter()
            .any(|tool| Command::new(tool).arg("-version").output().is_err())
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Song.mp3");
        assert!(Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=2:sample_rate=8000",
                "-b:a",
                "64k"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success());
        let song = json!({"bpm":"92","key":"C","mood":"Light","sections":[{"label":"Verse 1","lines":["Hi","Again"]}]});
        let words = json!({"outputs":[{"annotations":[
            {"text":"hi","start_offset":"0.120s","end_offset":"0.540s"},
            {"text":"again","start_offset":"0.940s","end_offset":"1.5s"}
        ]}]});
        let (client, calls) = fixtures(vec![
            (200, generation(&song.to_string())),
            (200, generation(&song.to_string())),
            (200, words),
        ])
        .await;
        let input = source.to_str().unwrap();
        let md = transcribe_lyrics(&client, input, LyricsFormat::Md, "custom", None, |_, _| {})
            .await
            .unwrap();
        assert_eq!(md.default_filename, "Song Lyrics.md");
        assert!(md.rendered.contains("[Verse 1]\n\nHi  \nAgain"));
        assert_eq!(md.models, ["custom"]);
        let (failed, failed_calls) = fixtures(vec![(200, generation("{}"))]).await;
        assert!(transcribe_lyrics(
            &failed,
            input,
            LyricsFormat::Md,
            "custom",
            Some(dir.path()),
            |_, _| {}
        )
        .await
        .is_err());
        assert_eq!(failed_calls.await.unwrap().len(), 1);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let prior = dir.path().join("Song Audio.mp3");
        std::fs::write(&prior, b"keep").unwrap();
        let lrc = transcribe_lyrics(
            &client,
            input,
            LyricsFormat::Lrc,
            crate::lyrics::DEFAULT_MODEL,
            Some(dir.path()),
            |done, total| assert_eq!((done, total), (1, 1)),
        )
        .await
        .unwrap();
        assert_eq!(lrc.default_filename, "Song.lrc");
        assert_eq!(lrc.rendered, "[00:00.12] Hi\n[00:00.94] Again\n");
        assert_eq!(lrc.models, ["gemini-4-hydrogen", "gemini-transcribe-1"]);
        let saved = lrc.audio_path.unwrap();
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=bit_rate",
                "-of",
                "json",
            ])
            .arg(&saved)
            .output()
            .unwrap();
        let probe: Value = serde_json::from_slice(&probe.stdout).unwrap();
        assert_eq!(probe["streams"][0]["bit_rate"], "128000");
        assert_eq!(std::fs::read(prior).unwrap(), b"keep");
        assert_eq!(saved, dir.path().join("Song Audio (2).mp3"));
        let calls = calls.await.unwrap();
        assert_eq!(calls[0].0, "/models/custom:generateContent");
        assert_eq!(calls[1].0, "/models/gemini-4-hydrogen:generateContent");
        assert_eq!(calls[2].0, "/interactions");
    }

    #[tokio::test]
    async fn lyrics_use_flash_fallback_and_unmerged_word_offsets() {
        let song = json!({"bpm":"92","key":"C","mood":"Light","sections":[{"label":"Verse 1","lines":["hi","again"]}]});
        let words = json!({"status":"completed","steps":[
            {"type":"user_input", "content":[{"annotations":[{"text":"ignore","start_offset":"0s","end_offset":"1s"}]}]},
            {"type":"model_output","content":[{"annotations":[
                {"text":"hi","start_offset":"1.000s","end_offset":"1.070s"},
                {"text":"!"},
                {"text":"again","start_offset":"1.245s","end_offset":"1.500s"}
            ]}]}
        ]});
        let (client, calls) = fixtures(vec![
            (404, json!({"error":"unavailable"})),
            (200, generation(&song.to_string())),
            (200, words),
        ])
        .await;
        let (_, model) = client
            .song_lyrics(b"sample", "audio/wav", crate::lyrics::DEFAULT_MODEL)
            .await
            .unwrap();
        assert_eq!(model, "gemini-3.5-flash");
        let words = client.lyric_words(b"sample", "audio/wav").await.unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].end_ms, 1070);
        assert_eq!(words[1].start_ms, 1245);
        let calls = calls.await.unwrap();
        assert_eq!(calls[0].0, "/models/gemini-4-hydrogen:generateContent");
        assert_eq!(calls[1].0, "/models/gemini-3.5-flash:generateContent");
        assert_eq!(
            calls[1].1["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert_eq!(calls[2].0, "/interactions");
        assert_eq!(calls[2].1["model"], "gemini-transcribe-1");
        assert_eq!(
            calls[2].1["generation_config"]["transcription_config"]["mode"]
                ["timestamp_granularities"],
            json!(["word"])
        );
    }

    #[test]
    fn lyric_alignment_never_substitutes_plain_text_or_failed_annotations() {
        let mut v = json!({"outputs":[{"text":"plain", "annotations":[{"text":"word","start_offset":"0s","end_offset":"0.221s"}]}]});
        assert_eq!(extract_words(&v).unwrap()[0].end_ms, 221);
        v["status"] = json!("failed");
        assert!(extract_words(&v).is_none());
        v["status"] = json!("completed");
        v["outputs"][0]["annotations"][0]["start_offset"] = json!("bad");
        assert!(extract_words(&v).is_none());
        assert!(extract_words(&json!({"output_text":"plain text"})).is_none());
    }

    #[tokio::test]
    async fn unavailable_transcription_model_falls_back_and_reports_silence() {
        for code in [403, 404] {
            let (client, requests) = fixtures(vec![
                (code, json!({"error":"model unavailable"})),
                (200, json!({"status":"completed","outputs":[]})),
            ])
            .await;
            let opts = TranscribeOptions::default();
            let (text, used) = client
                .transcribe_bytes(b"sample", "audio/mp3", &opts)
                .await
                .unwrap();
            assert!(text.is_empty());
            assert_eq!(Some(&used), opts.fallback_model.as_ref());
            let calls = requests.await.unwrap();
            assert_eq!(calls[0].0, "/interactions");
            assert_eq!(calls[0].1["model"], opts.model);
            assert_eq!(calls[1].1["model"], used);
        }
    }

    #[tokio::test]
    async fn successful_http_error_envelope_cannot_be_mistaken_for_silence() {
        let (client, requests) = fixtures(vec![(
            200,
            json!({"outputs":[], "error":{"message":"failed","detail":PLACEHOLDER}}),
        )])
        .await;
        let error = client
            .transcribe_bytes(b"sample", "audio/mp3", &TranscribeOptions::default())
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("failed") && error.contains("[redacted]"));
        assert!(!error.contains(PLACEHOLDER));
        assert_eq!(requests.await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn ambiguous_upload_timeout_never_replays_a_request() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = local_client(&listener, Duration::from_millis(100));
        let opts = TranscribeOptions::default();
        let error = timeout(
            Duration::from_secs(2),
            client.transcribe_bytes(b"sample", "audio/mp3", &opts),
        )
        .await
        .unwrap()
        .unwrap_err()
        .to_string();
        assert!(error.contains("timed out") && error.contains(REQUEST_TIMEOUT));
        let _first = timeout(Duration::from_secs(1), listener.accept())
            .await
            .unwrap()
            .unwrap();
        assert!(timeout(Duration::from_millis(25), listener.accept())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn redirects_and_ambiguous_http_timeouts_are_terminal() {
        for status in [307, 408, 504] {
            let (client, requests) = fixtures(vec![(status, json!({}))]).await;
            let error = client
                .analyze_audio(b"sample", "audio/mp3", "tone?", "primary")
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains(&status.to_string()));
            assert_eq!(requests.await.unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn analysis_checks_input_before_upload_and_rejects_empty_answers() {
        let (client, requests) = fixtures(vec![
            (403, json!({})),
            (404, json!({})),
            (200, generation(" \n")),
        ])
        .await;
        for audio in [vec![], vec![0; MAX_INLINE_BYTES as usize + 1]] {
            let error = client
                .analyze_audio(&audio, "audio/mp3", "tone?", "primary")
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains("Audio analysis"));
        }
        let error = client
            .analyze_audio(b"sample", "audio/mp3", "tone?", "primary")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("Empty Gemini audio analysis"));
        let calls = requests.await.unwrap();
        assert_eq!(calls[0].0, "/models/primary:generateContent");
        assert_eq!(calls[1].0, "/models/gemini-3.5-flash:generateContent");
        assert_eq!(calls[2].0, "/models/gemini-2.5-flash:generateContent");
    }

    #[tokio::test]
    async fn one_candidate_still_requires_attribution_and_failures_are_reported() {
        let (client, requests) = fixtures(vec![
            (
                200,
                generation(r#"{"Speaker 1":"Speaker 1 (unconfirmed)"}"#),
            ),
            (403, json!({"error": PLACEHOLDER})),
            (404, json!({"error":"model unavailable"})),
            (403, json!({"error":"permission denied"})),
        ])
        .await;
        let labels = ["Speaker 1".to_string()];
        let names = ["Lee".to_string()];
        let map = client
            .attribute_speakers("Hello", &labels, &names, "")
            .await
            .unwrap();
        assert_eq!(map["Speaker 1"], "Speaker 1 (unconfirmed)");
        let error = client
            .attribute_speakers("Hello", &labels, &names, "")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("speaker attribution") && error.contains("permission denied"));
        assert!(error.contains("model unavailable") && error.contains("[redacted]"));
        assert!(!error.contains(PLACEHOLDER));
        assert_eq!(requests.await.unwrap().len(), 4);
    }

    #[test]
    fn speaker_attribution_only_accepts_the_exact_roster_and_detected_labels() {
        let labels = ["Speaker 1".to_string()];
        let names = ["Lee".to_string()];
        for name in ["Lee", "Likely Lee", "Speaker 1 (unconfirmed)"] {
            let response = json!({"Speaker 1": name}).to_string();
            assert!(validated_speaker_map(&response, &labels, &names).is_ok());
        }
        for response in [
            "{}",
            "[]",
            "malformed",
            r#"{"Speaker 1":"Alex"}"#,
            r#"{"Speaker 1":"Likely Alex"}"#,
            r#"{"Speaker 1":"Lee\n"}"#,
            r#"{"Speaker 1":"Speaker 2 (unconfirmed)"}"#,
            r#"{"Speaker 1":"Lee","Speaker 2":"Lee"}"#,
            r#"{"Speaker 1":"Lee","extra":false}"#,
            r#"{"Speaker 2":"Lee"}"#,
        ] {
            assert!(validated_speaker_map(response, &labels, &names).is_err());
        }
    }

    #[test]
    fn embedding_count_dimensions_and_elements_must_all_match() {
        let response = json!({"embeddings":[{"values":[0.5,-1]}]});
        assert_eq!(
            parse_embeddings(&response, 1, 2).unwrap(),
            vec![vec![0.5, -1.0]]
        );
        assert!(parse_embeddings(&response, 2, 2).is_err());
        assert!(parse_embeddings(&response, 1, 3).is_err());
        for malformed in [
            json!({}),
            json!({"embeddings":[{}]}),
            json!({"embeddings":[{"values":[0,"1"]}]}),
            json!({"embeddings":[{"values":[0,1e100]}]}),
        ] {
            assert!(parse_embeddings(&malformed, 1, 2).is_err());
        }
    }

    #[tokio::test]
    async fn embeddings_preserve_order_and_validate_each_batch() {
        let texts: Vec<_> = (0..51).map(|i| format!("text {i}")).collect();
        let full = vec![json!({"values":[1,2]}); 50];
        let (client, requests) = fixtures(vec![
            (200, json!({"embeddings": full})),
            (200, json!({"embeddings":[{"values":[3,4]}]})),
        ])
        .await;
        assert!(client.embed_texts(&texts, 0).await.is_err());
        let embeddings = client.embed_texts(&texts, 2).await.unwrap();
        assert_eq!(embeddings.len(), 51);
        assert_eq!(embeddings[49], [1.0, 2.0]);
        assert_eq!(embeddings[50], [3.0, 4.0]);
        let calls = requests.await.unwrap();
        assert_eq!(calls[0].1["requests"].as_array().unwrap().len(), 50);
        let last = &calls[1].1["requests"][0];
        assert_eq!(last["content"]["parts"][0]["text"], "text 50");
        assert_eq!(last["outputDimensionality"], 2);
    }

    #[test]
    fn explicit_empty_output_is_silence_but_invalid_responses_are_errors() {
        for silent in [
            json!({"steps":[]}),
            json!({"steps":[{"content":[]}]}),
            json!({"steps":[{"content":[{"annotations":[]}]}]}),
            json!({"steps":[{"content":[{"text":" "}]}]}),
            json!({"output_text":"\n"}),
            json!({"outputs":[{"text":""}]}),
        ] {
            assert_eq!(extract_interaction_text(&silent).as_deref(), Some(""));
        }
        for malformed in [
            json!({}),
            json!({"status":"failed", "steps":[]}),
            json!({"error":"bad request", "outputs":[]}),
            json!({"steps":[{}]}),
            json!({"steps":[{"content":[{"annotations":[{}]}]}]}),
            json!({"outputs":[{"unexpected":true}]}),
            json!({"steps":[], "outputs":[{"unexpected":true}]}),
            json!({"outputs":[{"text":""}, 42]}),
            json!({"steps":[{"content":[]}, null]}),
            json!({"output_text":false}),
        ] {
            assert!(extract_interaction_text(&malformed).is_none());
        }
    }

    #[test]
    fn untimed_words_keep_the_previous_end_and_malformed_annotations_fail() {
        let last = json!({"text":"hello","start_offset":"5s","end_offset":"6.125s"});
        let response = json!({"outputs":[{"annotations":[last, {"text":"again"}]}]});
        assert_eq!(
            extract_interaction_text(&response).as_deref(),
            Some("[00:05.000 - 00:06.125] Speaker 1: hello again")
        );
        for invalid in [
            json!({"speaker":false}),
            json!({"speaker":"spk:bad"}),
            json!({"speaker":"Name: other"}),
            json!({"speaker":"A\nB"}),
            json!({"start_offset":"-0.0001s"}),
            json!({"start_offset":"NaN"}),
            json!({"start_offset":"bad","end_offset":"7s"}),
            json!({"start_offset":"8s","end_offset":"7s"}),
        ] {
            let mut word = invalid;
            word["text"] = json!("again");
            let response = json!({"outputs":[{"annotations":[last, word]}]});
            assert!(extract_interaction_text(&response).is_none(), "{word}");
        }
    }

    #[test]
    fn ordered_mixed_output_deduplicates_annotation_text_and_ignores_non_output() {
        let response = json!({"steps":[
            {"type":"user_input","content":[{"text":"ignore input"}]},
            {"type":"thought","content":[{"text":"ignore thought"}]},
            {"type":"model_output","content":[
                {"text":"First"},
                {"thought":true,"text":"ignore thought"},
                {"text":"Second","annotations":[{"text":"Second","speaker":"spk:1"}]},
                {"text":"Third","annotations":[]}
            ]}
        ]});
        assert_eq!(
            extract_interaction_text(&response).as_deref(),
            Some("First\n[00:00.000 - 00:00.000] Speaker 2: Second\nThird")
        );
    }

    #[test]
    fn bad_annotations_keep_the_complete_text_if_available() {
        let response = json!({"outputs":[{"text":"All words.", "annotations":[
            {"text":"All","speaker":"spk:0"}, {"text":"words","speaker":"spk:1"}, {}
        ]}]});
        assert_eq!(
            extract_interaction_text(&response).as_deref(),
            Some("All words.")
        );
    }

    #[test]
    fn captions_use_word_boundaries_after_a_pause() {
        let mut lines = Vec::new();
        append_word_turns(&[
            json!({"text":"First","speaker":"spk:0","start_offset":"0.25s","end_offset":"1s"}),
            json!({"text":"Second","speaker":"spk:0","start_offset":"7.82s","end_offset":"8.05s"}),
        ], &mut lines).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1], "[00:07.820 - 00:08.050] Speaker 1: Second");
    }

    #[test]
    fn word_turns_keep_fractional_boundaries_across_speakers() {
        let response = json!({"steps":[{"content":[{"annotations":[
            {"text":"Hi","speaker":"spk:0","start_offset":"0.015s","end_offset":"0.250s"},
            {"text":"there","speaker":"spk:0","start_offset":"0.420s","end_offset":"1.123456s"},
            {"text":"Hello","speaker":"spk:1","start_offset":"59.9999s","end_offset":"61.25s"}
        ]}]}]});
        let raw = extract_interaction_text(&response).unwrap();
        let turns = crate::format::parse_raw_turns(&raw);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].text, "Hi there");
        assert_eq!(turns[0].start.as_deref(), Some("00:00.015"));
        assert_eq!(turns[0].end.as_deref(), Some("00:01.123"));
        assert_eq!(turns[1].speaker, "Speaker 2");
        assert_eq!(turns[1].start.as_deref(), Some("01:00.000"));
        assert_eq!(turns[1].end.as_deref(), Some("01:01.250"));
    }

    #[test]
    fn parses_dict_nested_and_list_speaker_maps() {
        let m1 = parse_speaker_map_json(r#"{"Speaker 1": "Auny", "Speaker 2": "Guest"}"#).unwrap();
        assert_eq!(m1.get("Speaker 1").unwrap(), "Auny");

        let m2 = parse_speaker_map_json(r#"[{"speakers": {"Speaker 1": "Host"}}]"#).unwrap();
        assert_eq!(m2.get("Speaker 1").unwrap(), "Host");
    }

    #[test]
    fn truncate_at_char_boundary_never_splits_multibyte_chars() {
        // 'е' is 2 bytes in UTF-8; 6000 of them is 12000 bytes, so a 10000-byte
        // limit lands inside a character and used to panic.
        let russian = "е".repeat(6000);
        let cut = truncate_at_char_boundary(&russian, 10000);
        assert!(cut.len() <= 10000);
        assert!(cut.is_char_boundary(cut.len()));
        assert_eq!(cut, "е".repeat(5000));

        // Short strings pass through untouched.
        assert_eq!(truncate_at_char_boundary("hello", 10), "hello");
        // An exact boundary hit is kept.
        assert_eq!(truncate_at_char_boundary("абв", 4), "аб");
    }

    #[test]
    fn verbatim_mode_object_keeps_diarization_fields() {
        let m = transcription_mode_object("verbatim");
        assert_eq!(m["type"], "verbatim");
        assert_eq!(m["diarization_mode"], "speaker");
        assert_eq!(m["timestamp_granularities"], json!(["word"]));
    }

    #[test]
    fn smart_mode_object_omits_diarization_mode() {
        let m = transcription_mode_object("smart");
        assert_eq!(m["type"], "smart");
        assert!(m.get("diarization_mode").is_none());
        assert!(m.get("timestamp_granularities").is_none());
    }

    #[test]
    fn plain_text_smart_response_becomes_single_speaker_turn() {
        let v = json!({
            "steps": [{
                "content": [{ "text": "Hello world, no annotations here." }]
            }]
        });
        let out = extract_interaction_text(&v).unwrap();
        let turns = crate::format::parse_raw_turns(&out);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].speaker, "Speaker 1");
        assert!(turns[0].text.contains("Hello world, no annotations here."));
    }
}
