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
            .user_agent("aurascribe/0.1.0")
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

            let mut mode_obj = json!({
                "type": opts.mode,
                "diarization_mode": "speaker",
                "timestamp_granularities": ["word"],
            });
            if !opts.custom_vocabulary.is_empty() {
                let vocab: Vec<&str> = opts.custom_vocabulary.iter().take(1000).map(|s| s.as_str()).collect();
                mode_obj["custom_vocabulary"] = json!(vocab);
            }
            let mut tcfg = json!({ "mode": mode_obj });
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
                            .ok_or_else(|| anyhow!("No output text in Gemini response: {}", &text[..text.len().min(400)]))?;
                        return Ok((out, model.to_string()));
                    }
                    last_err = format!("HTTP {}: {}", status.as_u16(), &text[..text.len().min(400)]);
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
        let prompt = format!(
            "Map speaker labels in this transcript segment to real names from the candidate list.\n\
             Context: {context_hint}\n\
             Candidate names: {}\n\
             Detected labels: {}\n\n\
             Transcript excerpt:\n{}\n\n\
             Return ONLY a single JSON object (NOT a JSON array) mapping every detected label to a name from the candidate list or \"<label> (unconfirmed)\" if unsure. Never guess.",
            candidate_names.join(", "),
            detected_speakers.join(", "),
            &transcript_excerpt[..transcript_excerpt.len().min(10000)]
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
        let r = self
            .http
            .post(format!("{}/models/{model}:generateContent", self.base_url))
            .header("x-goog-api-key", &self.api_key)
            .json(&body)
            .send()
            .await?;
        let status = r.status();
        let text = r.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(anyhow!("Gemini analyze_audio HTTP {}: {}", status.as_u16(), text));
        }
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
        Ok(out)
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

fn extract_interaction_text(v: &Value) -> Option<String> {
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
}
