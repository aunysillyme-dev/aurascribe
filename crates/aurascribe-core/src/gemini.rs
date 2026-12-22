use anyhow::{anyhow, Context, Result};
use base64::Engine;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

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
    pub fn new(api_key: String) -> Result<Self> {
        if api_key.trim().is_empty() {
            return Err(anyhow!("GEMINI_API_KEY is empty. Export GEMINI_API_KEY or pass --api-key."));
        }
        let http = Client::builder()
            .timeout(Duration::from_secs(180))
            .user_agent("aurascribe/0.1.3")
            .build()?;
        Ok(Self {
            http,
            api_key,
            base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
        })
    }

    pub async fn transcribe_bytes(
        &self,
        audio_bytes: &[u8],
        mime_type: &str,
        opts: &TranscribeOptions,
    ) -> Result<(String, String)> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(audio_bytes);
        let mut last_err = String::new();

        for attempt in 0..6u32 {
            let model = if attempt < 4 {
                opts.model.as_str()
            } else {
                opts.fallback_model.as_deref().unwrap_or(opts.model.as_str())
            };

            let mode_obj = transcription_mode_object(&opts.mode);
            let mut tcfg = json!({ "mode": mode_obj });
            if !opts.custom_vocabulary.is_empty() {
                let vocab: Vec<&str> = opts.custom_vocabulary.iter().take(1000).map(|s| s.as_str()).collect();
                tcfg["custom_vocabulary"] = json!(vocab);
            }
            if !opts.language_codes.is_empty() {
                tcfg["language_codes"] = json!(opts.language_codes);
            }

            let body = json!({
                "model": model,
                "store": false,
                "stream": false,
                "generation_config": {
                    "transcription_config": tcfg
                },
                "input": [{
                    "type": "audio",
                    "mime_type": mime_type,
                    "data": b64,
                }]
            });

            let resp = self
                .http
                .post(format!("{}/interactions", self.base_url))
                .header("x-goog-api-key", &self.api_key)
                .json(&body)
                .send()
                .await;

            match resp {
                Ok(r) => {
                    let status = r.status();
                    let text = r.text().await.unwrap_or_default();
                    if status.is_success() {
                        let v: Value = serde_json::from_str(&text)
                            .context("Failed to parse Gemini Interactions response JSON")?;
                        let out = extract_interaction_text(&v)
                            .ok_or_else(|| anyhow!("No output text in Gemini response: {}", truncate_at_char_boundary(&text, 400)))?;
                        return Ok((out, model.to_string()));
                    }
                    last_err = format!("HTTP {}: {}", status.as_u16(), truncate_at_char_boundary(&text, 400));
                    if matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504) {
                        tokio::time::sleep(Duration::from_secs(3 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    return Err(anyhow!("Gemini transcribe error ({model}): {last_err}"));
                }
                Err(e) => {
                    last_err = e.to_string();
                    tokio::time::sleep(Duration::from_secs(3 * (attempt as u64 + 1))).await;
                }
            }
        }
        Err(anyhow!("Gemini transcribe exhausted retries: {last_err}"))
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
        if detected_speakers.len() == 1 && candidate_names.len() == 1 {
            let mut m = HashMap::new();
            m.insert(detected_speakers[0].clone(), candidate_names[0].clone());
            return Ok(m);
        }
        let prompt = format!(
            "Map speaker labels in this transcript segment to real names from the candidate list.\n\
             Context: {context_hint}\n\
             Candidate names: {}\n\
             Detected labels: {}\n\n\
             Transcript excerpt:\n{}\n\n\
             Return ONLY a single JSON object (NOT a JSON array) mapping every detected label to: the exact candidate name if high confidence, \"Likely <candidate name>\" if medium confidence, or \"<label> (unconfirmed)\" if unsure. Never invent names.",
            candidate_names.join(", "),
            detected_speakers.join(", "),
            truncate_at_char_boundary(transcript_excerpt, 10000)
        );

        let body = json!({
            "contents": [{"parts": [{"text": prompt}]}],
            "generationConfig": {
                "temperature": 0.0,
                "responseMimeType": "application/json"
            }
        });

        for model in ["gemini-3.5-flash-lite", "gemini-2.5-flash", "gemini-4-hydrogen"] {
            let resp = self
                .http
                .post(format!("{}/models/{model}:generateContent", self.base_url))
                .header("x-goog-api-key", &self.api_key)
                .json(&body)
                .send()
                .await;
            if let Ok(r) = resp {
                if r.status().is_success() {
                    if let Ok(v) = r.json::<Value>().await {
                        if let Some(txt) = v["candidates"][0]["content"]["parts"][0]["text"].as_str() {
                            if let Some(map) = parse_speaker_map_json(txt) {
                                return Ok(map);
                            }
                        }
                    }
                }
            }
        }
        Ok(HashMap::new())
    }

    pub async fn analyze_audio(
        &self,
        audio_bytes: &[u8],
        mime_type: &str,
        question: &str,
        model: &str,
    ) -> Result<String> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(audio_bytes);
        let body = json!({
            "contents": [{
                "parts": [
                    {"text": question},
                    {"inline_data": {"mime_type": mime_type, "data": b64}}
                ]
            }]
        });
        let mut candidates = vec![model];
        for fb in ["gemini-3.5-flash", "gemini-2.5-flash"] {
            if fb != model {
                candidates.push(fb);
            }
        }
        let mut last_err = String::new();
        for m in candidates {
            for attempt in 0..2u32 {
                let resp = self
                    .http
                    .post(format!("{}/models/{m}:generateContent", self.base_url))
                    .header("x-goog-api-key", &self.api_key)
                    .json(&body)
                    .send()
                    .await;
                match resp {
                    Ok(r) => {
                        let status = r.status();
                        let text = r.text().await.unwrap_or_default();
                        if status.is_success() {
                            let v: Value = serde_json::from_str(&text)?;
                            let out = v["candidates"][0]["content"]["parts"]
                                .as_array()
                                .map(|parts| {
                                    parts
                                        .iter()
                                        .filter_map(|p| p["text"].as_str())
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                })
                                .unwrap_or_default();
                            return Ok(out);
                        }
                        last_err = format!("HTTP {} ({m}): {}", status.as_u16(), truncate_at_char_boundary(&text, 300));
                        if matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504) {
                            if attempt == 0 {
                                tokio::time::sleep(Duration::from_secs(2)).await;
                                continue;
                            }
                            break;
                        }
                        return Err(anyhow!("Gemini analyze_audio {last_err}"));
                    }
                    Err(e) => {
                        last_err = format!("{m}: {e}");
                        break;
                    }
                }
            }
        }
        Err(anyhow!("Gemini analyze_audio failed across fallback models: {last_err}"))
    }

    pub async fn embed_texts(&self, texts: &[String], dim: usize) -> Result<Vec<Vec<f32>>> {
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
            let mut ok = false;
            let mut last_err = String::new();
            for attempt in 0..5u32 {
                let r = self
                    .http
                    .post(format!("{}/models/gemini-embedding-001:batchEmbedContents", self.base_url))
                    .header("x-goog-api-key", &self.api_key)
                    .json(&body)
                    .send()
                    .await;
                match r {
                    Ok(resp) if resp.status().is_success() => {
                        let v: Value = resp.json().await?;
                        if let Some(embs) = v["embeddings"].as_array() {
                            for e in embs {
                                let vec: Vec<f32> = e["values"]
                                    .as_array()
                                    .unwrap_or(&vec![])
                                    .iter()
                                    .filter_map(|x| x.as_f64().map(|f| f as f32))
                                    .collect();
                                all.push(vec);
                            }
                            ok = true;
                            break;
                        }
                    }
                    Ok(resp) => {
                        let code = resp.status().as_u16();
                        last_err = format!("HTTP {code}: {}", resp.text().await.unwrap_or_default());
                        if matches!(code, 429 | 500 | 503) {
                            tokio::time::sleep(Duration::from_secs(4 * (attempt as u64 + 1))).await;
                            continue;
                        }
                        return Err(anyhow!("Gemini embed error: {last_err}"));
                    }
                    Err(e) => {
                        last_err = e.to_string();
                        tokio::time::sleep(Duration::from_secs(4 * (attempt as u64 + 1))).await;
                    }
                }
            }
            if !ok {
                return Err(anyhow!("Gemini embed exhausted retries: {last_err}"));
            }
        }
        Ok(all)
    }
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

fn format_speaker_tag(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("spk:") {
        if let Ok(n) = rest.parse::<usize>() {
            return format!("Speaker {}", n + 1);
        }
    }
    if raw.trim().is_empty() {
        "Speaker 1".to_string()
    } else {
        raw.trim().to_string()
    }
}

fn format_offset_mmss(offset: &str) -> String {
    let secs = offset.trim_end_matches('s').parse::<f64>().unwrap_or(0.0).max(0.0) as u64;
    let m = secs / 60;
    let s = secs % 60;
    format!("{m:02}:{s:02}")
}

fn extract_interaction_text(v: &Value) -> Option<String> {
    if let Some(steps) = v["steps"].as_array() {
        let mut lines: Vec<String> = Vec::new();
        let mut plain_parts: Vec<String> = Vec::new();

        for step in steps {
            if let Some(contents) = step["content"].as_array() {
                for item in contents {
                    if let Some(anns) = item["annotations"].as_array() {
                        let mut cur_spk: Option<String> = None;
                        let mut cur_start = String::new();
                        let mut cur_end = String::new();
                        let mut cur_words: Vec<String> = Vec::new();

                        for ann in anns {
                            let Some(word) = ann["text"].as_str() else { continue };
                            let word = word.trim();
                            if word.is_empty() {
                                continue;
                            }
                            let spk = format_speaker_tag(ann["speaker"].as_str().unwrap_or(""));
                            let start_ts = format_offset_mmss(ann["start_offset"].as_str().unwrap_or("0s"));
                            let end_ts = format_offset_mmss(ann["end_offset"].as_str().unwrap_or(ann["start_offset"].as_str().unwrap_or("0s")));
                            if cur_spk.as_deref() != Some(spk.as_str()) {
                                if let Some(prev) = cur_spk.take() {
                                    if !cur_words.is_empty() {
                                        lines.push(format!("[{cur_start} - {cur_end}] {prev}: {}", cur_words.join(" ")));
                                    }
                                }
                                cur_spk = Some(spk);
                                cur_start = start_ts;
                                cur_end = end_ts.clone();
                                cur_words.clear();
                            } else {
                                cur_end = end_ts;
                            }
                            cur_words.push(word.to_string());
                        }
                        if let Some(prev) = cur_spk {
                            if !cur_words.is_empty() {
                                lines.push(format!("[{cur_start} - {cur_end}] {prev}: {}", cur_words.join(" ")));
                            }
                        }
                    }
                    if let Some(t) = item["text"].as_str() {
                        if !t.trim().is_empty() {
                            plain_parts.push(t.trim().to_string());
                        }
                    }
                }
            }
        }

        if !lines.is_empty() {
            return Some(lines.join("\n"));
        }
        if !plain_parts.is_empty() {
            return Some(plain_parts.join("\n"));
        }
    }
    if let Some(s) = v["output_text"].as_str() {
        if !s.trim().is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(outputs) = v["outputs"].as_array() {
        let joined: String = outputs
            .iter()
            .filter_map(|o| o["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !joined.trim().is_empty() {
            return Some(joined);
        }
    }
    None
}

pub fn parse_speaker_map_json(raw: &str) -> Option<HashMap<String, String>> {
    let mut v: Value = serde_json::from_str(raw).ok()?;
    if let Some(arr) = v.as_array() {
        v = arr.first()?.clone();
    }
    if let Some(inner) = v.get("speakers") {
        if inner.is_object() {
            v = inner.clone();
        }
    }
    let obj = v.as_object()?;
    let mut map = HashMap::new();
    for (k, val) in obj {
        if let Some(s) = val.as_str() {
            map.insert(k.clone(), s.to_string());
        }
    }
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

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
