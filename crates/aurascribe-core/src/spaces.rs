use anyhow::{bail, ensure, Context, Result};
use futures::stream::{self, StreamExt};
use reqwest::{Client, Url};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

use crate::format::{format_timestamp_secs, single_line, Turn};

// Public web bearer token used by X's web client for guest-token GraphQL calls.
const X_WEB_BEARER: &str = "AAAAAAAAAAAAAAAAAAAAANRILgAAAAAAnNwIzUejRCOuH5E6I8xnZz4puTs%3D1Zv7ttfk8LF81IUq16cHjhLTvJu4FA33AGWWjCpTnA";
const AUDIO_SPACE_BY_ID_QUERY: &str = "HPEisOmj1epUNLCWTYhUWw/AudioSpaceById";
const CHUNK_BATCH_SIZE: usize = 64;
const CHUNK_CONCURRENCY: usize = 16;

/// One timestamped snapshot of active microphone levels from X's HLS ID3 stream.
#[derive(Debug, Clone)]
pub struct MicSample {
    pub time_sec: f64,
    /// `(lowercase_handle, audio_level)` pairs with level > 0.
    pub active: Vec<(String, u16)>,
}

/// Complete active-microphone timeline and handle-to-display-name map for an X Space.
#[derive(Debug, Clone)]
pub struct SpeakerTimeline {
    pub samples: Vec<MicSample>,
    /// Lowercase Twitter handle -> clean display name.
    pub display_names: HashMap<String, String>,
    pub host_name: Option<String>,
    pub cohost_names: Vec<String>,
}

/// Result of matching a single turn against the active-microphone timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicMatch {
    /// One account clearly dominated the microphone during the turn.
    Confirmed(String),
    /// Multiple accounts overlapped or the mic signal was weak/ambiguous.
    Unsure {
        name: String,
        timestamp: String,
        candidates: Vec<String>,
    },
    /// No active microphone data overlapped the turn window.
    Unknown,
}

/// Metadata + downloaded audio + active-mic timeline returned by `resolve_x_space`.
pub struct ResolvedXSpace {
    pub local_audio_path: PathBuf,
    pub title: String,
    pub candidate_speakers: Vec<String>,
    pub timeline: SpeakerTimeline,
}

/// Extract the Space ID from an `x.com` or `twitter.com` Spaces URL.
/// Supports both 13-character and newer 14+ character Space IDs.
pub fn extract_space_id(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    let is_x = matches!(
        host.as_str(),
        "x.com" | "www.x.com" | "mobile.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com"
    );
    if !is_x {
        return None;
    }
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segments.len() >= 3 && segments[0] == "i" && segments[1] == "spaces" {
        let id = segments[2];
        if id.len() >= 10
            && id.len() <= 32
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Some(id.to_string());
        }
    }
    None
}

/// Clean an X display name for transcript speaker labels (single-line, trimmed,
/// falling back to the handle if the display name is empty after cleaning).
pub fn clean_display_name(display_name: &str, handle: &str) -> String {
    let cleaned = single_line(display_name)
        .replace('\u{2014}', " - ")
        .trim()
        .to_string();
    if cleaned.is_empty() {
        handle.to_string()
    } else {
        cleaned
    }
}

impl SpeakerTimeline {
    /// Look up the display name for a handle (case-insensitive).
    pub fn name_for(&self, handle: &str) -> String {
        self.display_names
            .get(&handle.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| handle.to_string())
    }

    fn window_energy(&self, lo: f64, hi: f64) -> (HashMap<&str, u64>, u64) {
        let start_idx = self.samples.partition_point(|s| s.time_sec < lo);
        let mut energy: HashMap<&str, u64> = HashMap::new();
        let mut total_energy: u64 = 0;

        for sample in &self.samples[start_idx..] {
            if sample.time_sec > hi {
                break;
            }
            for (handle, level) in &sample.active {
                if *level >= 5 {
                    *energy.entry(handle.as_str()).or_default() += *level as u64;
                    total_energy += *level as u64;
                }
            }
        }
        (energy, total_energy)
    }

    /// Match a time window `[start_sec, end_sec]` against the active-mic samples.
    pub fn match_window(&self, start_sec: f64, end_sec: f64) -> MicMatch {
        if self.samples.is_empty() {
            return MicMatch::Unknown;
        }
        let lo = start_sec.max(0.0);
        let hi = end_sec.max(lo + 0.15);
        let (mut energy, mut total_energy) = self.window_energy(lo, hi);
        if total_energy == 0 {
            (energy, total_energy) = self.window_energy((lo - 0.3).max(0.0), hi + 0.3);
        }
        if total_energy == 0 {
            return MicMatch::Unknown;
        }

        let mut ranked: Vec<(&str, u64)> = energy.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1));
        let (top_handle, top_energy) = ranked[0];
        let second_energy = ranked.get(1).map_or(0, |(_, e)| *e);
        let top_share = top_energy as f64 / total_energy as f64;
        let name = self.name_for(top_handle);
        let candidates: Vec<String> = ranked
            .iter()
            .take(2)
            .map(|(h, _)| self.name_for(h))
            .collect();

        // Clear winner: >= 65% of total mic energy and meaningfully above second speaker.
        if top_share >= 0.65 && (second_energy == 0 || top_energy >= second_energy * 2) {
            MicMatch::Confirmed(name)
        } else {
            MicMatch::Unsure {
                name,
                timestamp: format_timestamp_secs(start_sec.max(0.0).round() as u64),
                candidates,
            }
        }
    }

    /// Assign real speaker names to a chunk's timed turns using X's active-mic timeline,
    /// using per-chunk `spk:N` cluster majority to disambiguate overlaps and fill brief gaps.
    /// Returns `(confirmed_turns, unsure_turns)`.
    pub fn assign_part_turns(&self, turns: &mut [Turn]) -> (usize, usize) {
        let mut raw_matches: Vec<(Option<f64>, MicMatch)> = Vec::with_capacity(turns.len());
        let mut cluster_votes: HashMap<String, HashMap<String, usize>> = HashMap::new();

        for turn in turns.iter() {
            let start_ms = turn.start.as_deref().and_then(crate::subrip::milliseconds);
            let end_ms = turn.end.as_deref().and_then(crate::subrip::milliseconds);
            let (start_sec, m) = match (start_ms, end_ms) {
                (Some(s), Some(e)) => {
                    let s_sec = s as f64 / 1000.0;
                    let e_sec = e as f64 / 1000.0;
                    (Some(s_sec), self.match_window(s_sec, e_sec))
                }
                (Some(s), None) => {
                    let s_sec = s as f64 / 1000.0;
                    (Some(s_sec), self.match_window(s_sec, s_sec + 1.0))
                }
                _ => (None, MicMatch::Unknown),
            };
            if let MicMatch::Confirmed(ref name) = m {
                *cluster_votes
                    .entry(turn.speaker.clone())
                    .or_default()
                    .entry(name.clone())
                    .or_default() += 1;
            }
            raw_matches.push((start_sec, m));
        }

        // Dominant confirmed name per Gemini diarization slot (`Speaker 1`, etc.) in this part.
        let cluster_best: HashMap<String, String> = cluster_votes
            .into_iter()
            .filter_map(|(slot, votes)| {
                let total: usize = votes.values().sum();
                let (best_name, best_count) = votes.into_iter().max_by_key(|(_, c)| *c)?;
                if best_count >= 2 && best_count * 10 >= total * 7 {
                    Some((slot, best_name))
                } else {
                    None
                }
            })
            .collect();

        let mut confirmed = 0usize;
        let mut unsure = 0usize;
        for (turn, (start_sec, m)) in turns.iter_mut().zip(raw_matches) {
            match m {
                MicMatch::Confirmed(name) => {
                    turn.speaker = name;
                    confirmed += 1;
                }
                MicMatch::Unsure {
                    name,
                    timestamp,
                    candidates,
                } => {
                    if let Some(best) = cluster_best.get(&turn.speaker) {
                        if candidates.iter().any(|c| c == best) {
                            turn.speaker = best.clone();
                            confirmed += 1;
                            continue;
                        }
                    }
                    turn.speaker = format!("{name} (unsure, {timestamp})");
                    unsure += 1;
                }
                MicMatch::Unknown => {
                    if let Some(best) = cluster_best.get(&turn.speaker) {
                        if let Some(s) = start_sec {
                            let ts = format_timestamp_secs(s.max(0.0).round() as u64);
                            turn.speaker = format!("{best} (unsure, {ts})");
                        } else {
                            turn.speaker = format!("{best} (unsure)");
                        }
                        unsure += 1;
                    }
                }
            }
        }
        (confirmed, unsure)
    }
}

/// Parse all ID3v2.4 `TXXX` frames from a raw HLS `.aac` segment.
/// Returns `(byte_offset, frames_map)` pairs in stream order.
pub fn parse_id3_txxx_tags(data: &[u8]) -> Vec<(usize, HashMap<String, String>)> {
    let mut tags = Vec::new();
    let mut pos = 0usize;
    let n = data.len();

    while pos + 10 <= n {
        let Some(rel) = data[pos..].windows(5).position(|w| w == b"ID3\x04\x00") else {
            break;
        };
        let idx = pos + rel;
        if idx + 10 > n {
            break;
        }
        let sb = &data[idx + 6..idx + 10];
        let tag_size = (((sb[0] & 0x7f) as usize) << 21)
            | (((sb[1] & 0x7f) as usize) << 14)
            | (((sb[2] & 0x7f) as usize) << 7)
            | ((sb[3] & 0x7f) as usize);
        let end = idx.saturating_add(10).saturating_add(tag_size);
        if end > n {
            break;
        }
        let tag = &data[idx + 10..end];
        let mut p = 0usize;
        let mut frames = HashMap::new();
        while p + 10 <= tag.len() {
            let fid = &tag[p..p + 4];
            if !fid.iter().all(|b| b.is_ascii_alphanumeric()) {
                break;
            }
            let fsz = (((tag[p + 4] & 0x7f) as usize) << 21)
                | (((tag[p + 5] & 0x7f) as usize) << 14)
                | (((tag[p + 6] & 0x7f) as usize) << 7)
                | ((tag[p + 7] & 0x7f) as usize);
            let f_end = p.saturating_add(10).saturating_add(fsz);
            if f_end > tag.len() {
                break;
            }
            let body = &tag[p + 10..f_end];
            p = f_end;
            if fid == b"TXXX" && body.len() > 1 {
                let txt = String::from_utf8_lossy(&body[1..]);
                if let Some((desc, val)) = txt.split_once('\0') {
                    frames.insert(desc.to_string(), val.trim_end_matches('\0').to_string());
                }
            }
        }
        if !frames.is_empty() {
            tags.push((idx, frames));
        }
        pos = end;
    }
    tags
}

#[derive(Deserialize)]
struct HydraParticipant {
    #[serde(rename = "UserName", default)]
    user_name: String,
}

fn parse_m3u8_segments(manifest: &str) -> Vec<(String, f64)> {
    let mut segments = Vec::new();
    let mut cur_dur = 3.0f64;
    for line in manifest.lines() {
        let s = line.trim();
        if let Some(rest) = s.strip_prefix("#EXTINF:") {
            if let Some(num) = rest.split(',').next() {
                if let Ok(d) = num.trim().parse::<f64>() {
                    if d.is_finite() && d > 0.0 {
                        cur_dur = d;
                    }
                }
            }
        } else if !s.is_empty() && !s.starts_with('#') {
            segments.push((s.to_string(), cur_dur));
        }
    }
    segments
}

fn x_api_client() -> Result<Client> {
    Client::builder()
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(60))
        .build()
        .context("Failed to create HTTP client for X Space")
}

/// Resolve an X Space directly via X's public GraphQL + HLS replay stream,
/// downloading the `.aac` audio and extracting the active-microphone ID3 timeline.
pub async fn resolve_x_space(
    space_id: &str,
    work_dir: &Path,
    max_download_bytes: u64,
) -> Result<ResolvedXSpace> {
    let client = x_api_client()?;

    // 1. Activate guest token
    let guest_resp: serde_json::Value = client
        .post("https://api.x.com/1.1/guest/activate.json")
        .header("Authorization", format!("Bearer {X_WEB_BEARER}"))
        .send()
        .await
        .context("Failed to request X guest token")?
        .error_for_status()
        .context("X guest token request rejected")?
        .json()
        .await
        .context("Invalid X guest token JSON")?;
    let guest_token = guest_resp["guest_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Missing guest_token from X")?;

    // 2. Fetch AudioSpaceById GraphQL metadata
    let variables = serde_json::json!({
        "id": space_id,
        "isMetatagsQuery": true,
        "withDownvotePerspective": false,
        "withReactionsMetadata": false,
        "withReactionsPerspective": false,
        "withReplays": true,
        "withSuperFollowsUserFields": true,
        "withSuperFollowsTweetFields": true,
    });
    let features = serde_json::json!({
        "dont_mention_me_view_api_enabled": true,
        "interactive_text_enabled": true,
        "responsive_web_edit_tweet_api_enabled": true,
        "responsive_web_enhance_cards_enabled": true,
        "responsive_web_uc_gql_enabled": true,
        "spaces_2022_h2_clipping": true,
        "spaces_2022_h2_spaces_communities": false,
        "standardized_nudges_misinfo": true,
        "tweet_with_visibility_results_prefer_gql_limited_actions_policy_enabled": false,
        "vibe_api_enabled": true,
    });
    let gql_url = Url::parse_with_params(
        &format!("https://api.x.com/graphql/{AUDIO_SPACE_BY_ID_QUERY}"),
        &[
            ("variables", variables.to_string()),
            ("features", features.to_string()),
        ],
    )?;
    let gql_json: serde_json::Value = client
        .get(gql_url)
        .header("Authorization", format!("Bearer {X_WEB_BEARER}"))
        .header("x-guest-token", guest_token)
        .send()
        .await
        .context("Failed to fetch AudioSpaceById")?
        .error_for_status()
        .context("AudioSpaceById returned an error")?
        .json()
        .await
        .context("Invalid AudioSpaceById JSON")?;

    let space = &gql_json["data"]["audioSpace"];
    let meta = &space["metadata"];
    if meta.is_null() {
        bail!("X Space {space_id} not found");
    }

    let state = meta["state"].as_str().unwrap_or("").to_ascii_lowercase();
    if state == "notstarted" {
        bail!("X Space has not started yet");
    }
    let replay_ok = meta["is_space_available_for_replay"]
        .as_bool()
        .unwrap_or(false);
    if state != "running" && !replay_ok {
        bail!("X Space ended and replay is not available");
    }

    let title = meta["title"]
        .as_str()
        .map(single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("X Space {space_id}"));
    let media_key = meta["media_key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("X Space metadata is missing media_key")?;

    // Extract host handle + participant display names
    let mut host_handle = meta["creator_results"]["result"]["legacy"]["screen_name"]
        .as_str()
        .map(str::to_string);
    let mut display_names: HashMap<String, String> = HashMap::new();
    let mut candidate_speakers: Vec<String> = Vec::new();
    let mut cohost_names: Vec<String> = Vec::new();

    if let Some(creator_legacy) = meta["creator_results"]["result"]["legacy"].as_object() {
        if let Some(h) = creator_legacy.get("screen_name").and_then(|v| v.as_str()) {
            let d = creator_legacy
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(h);
            display_names.insert(h.to_ascii_lowercase(), clean_display_name(d, h));
        }
    }

    let participants = &space["participants"];
    for group in ["admins", "speakers", "listeners"] {
        if let Some(arr) = participants[group].as_array() {
            for (idx, p) in arr.iter().enumerate() {
                let Some(handle) = p["twitter_screen_name"].as_str().filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if group == "admins" && idx == 0 && host_handle.is_none() {
                    host_handle = Some(handle.to_string());
                }
                let raw_name = p["display_name"].as_str().unwrap_or(handle);
                let clean = clean_display_name(raw_name, handle);
                display_names.insert(handle.to_ascii_lowercase(), clean.clone());
                if matches!(group, "admins" | "speakers") && !candidate_speakers.contains(&clean) {
                    candidate_speakers.push(clean.clone());
                }
                if group == "admins"
                    && host_handle
                        .as_deref()
                        .is_some_and(|h| !h.eq_ignore_ascii_case(handle))
                    && !cohost_names.contains(&clean)
                {
                    cohost_names.push(clean);
                }
            }
        }
    }
    let host_handle = host_handle.unwrap_or_else(|| "host".to_string());
    let host_name = display_names.get(&host_handle.to_ascii_lowercase()).cloned();

    // 3. Fetch live_video_stream/status/<media_key> for HLS manifest URL
    let stream_status: serde_json::Value = client
        .get(format!(
            "https://api.x.com/1.1/live_video_stream/status/{media_key}"
        ))
        .header("Authorization", format!("Bearer {X_WEB_BEARER}"))
        .header("x-guest-token", guest_token)
        .send()
        .await
        .context("Failed to fetch X Space stream status")?
        .error_for_status()
        .context("X Space stream status returned an error")?
        .json()
        .await
        .context("Invalid X Space stream status JSON")?;

    let m3u8_str = stream_status["source"]["location"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("X Space stream status is missing HLS playlist URL")?;
    let m3u8_url = Url::parse(m3u8_str).context("Invalid X Space HLS URL")?;
    ensure!(
        m3u8_url.scheme() == "https",
        "Refusing non-HTTPS X Space HLS URL"
    );

    let manifest = client
        .get(m3u8_url.clone())
        .send()
        .await
        .context("Failed to fetch X Space HLS playlist")?
        .error_for_status()
        .context("X Space HLS playlist returned an error")?
        .text()
        .await
        .context("Invalid X Space HLS playlist")?;

    let segments = parse_m3u8_segments(&manifest);
    ensure!(!segments.is_empty(), "X Space HLS playlist has no segments");

    // 4. Download HLS .aac chunks in ordered concurrent batches while extracting ID3 mic timeline
    let audio_path = work_dir.join(format!("space_{space_id}.aac"));
    let mut out_file = tokio::fs::File::create(&audio_path).await?;
    let mut total_bytes: u64 = 0;
    let mut t_cursor = 0.0f64;
    let mut last_participants: Vec<String> = Vec::new();
    let mut samples: Vec<MicSample> = Vec::new();
    let host_lower = host_handle.to_ascii_lowercase();

    for batch in segments.chunks(CHUNK_BATCH_SIZE) {
        let mut fetched: Vec<(usize, Vec<u8>, f64)> = stream::iter(batch.to_vec().into_iter().enumerate())
            .map(|(i, (seg_path, dur))| {
                let client = client.clone();
                let base = m3u8_url.clone();
                async move {
                    let seg_url = base.join(&seg_path).context("Invalid HLS segment URL")?;
                    ensure!(
                        seg_url.scheme() == "https",
                        "Refusing non-HTTPS HLS segment"
                    );
                    let mut last_err = None;
                    for _ in 0..3 {
                        match client.get(seg_url.clone()).send().await {
                            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                                Ok(bytes) => return Ok((i, bytes.to_vec(), dur)),
                                Err(e) => last_err = Some(anyhow::Error::from(e)),
                            },
                            Ok(resp) => {
                                last_err = Some(anyhow::anyhow!("HTTP {}", resp.status()));
                            }
                            Err(e) => last_err = Some(anyhow::Error::from(e)),
                        }
                    }
                    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Failed to download HLS chunk")))
                }
            })
            .buffer_unordered(CHUNK_CONCURRENCY)
            .collect::<Vec<Result<(usize, Vec<u8>, f64)>>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>>>()?;

        fetched.sort_by_key(|(i, _, _)| *i);

        for (_, bytes, dur) in fetched {
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            ensure!(
                total_bytes <= max_download_bytes,
                "X Space audio exceeds the {max_download_bytes} byte download limit"
            );
            out_file.write_all(&bytes).await?;

            let n_bytes = bytes.len().max(1) as f64;
            for (off, frames) in parse_id3_txxx_tags(&bytes) {
                if let Some(p_json) = frames.get("HydraParticipants") {
                    if let Ok(plist) = serde_json::from_str::<Vec<HydraParticipant>>(p_json) {
                        last_participants = plist
                            .into_iter()
                            .map(|p| p.user_name.to_ascii_lowercase())
                            .collect();
                    }
                }
                if let Some(lvl_json) = frames.get("HydraAudioLevel") {
                    if let Ok(levels) = serde_json::from_str::<Vec<u16>>(lvl_json) {
                        let t_est = t_cursor + (off as f64 / n_bytes) * dur;
                        let mut active = Vec::new();
                        for (k, &lv) in levels.iter().enumerate() {
                            if lv == 0 {
                                continue;
                            }
                            if k == 0 {
                                active.push((host_lower.clone(), lv));
                            } else if let Some(handle) = last_participants.get(k - 1) {
                                if !handle.is_empty() {
                                    active.push((handle.clone(), lv));
                                }
                            }
                        }
                        samples.push(MicSample {
                            time_sec: t_est,
                            active,
                        });
                    }
                }
            }
            t_cursor += dur;
        }
    }
    out_file.flush().await?;

    Ok(ResolvedXSpace {
        local_audio_path: audio_path,
        title,
        candidate_speakers,
        timeline: SpeakerTimeline {
            samples,
            display_names,
            host_name,
            cohost_names,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_13_and_14_char_space_ids() {
        let u13 = Url::parse("https://x.com/i/spaces/1nQkLOjJqdkmY").unwrap();
        assert_eq!(extract_space_id(&u13).as_deref(), Some("1nQkLOjJqdkmY"));

        let u14 = Url::parse("https://x.com/i/spaces/1evreXQJRlRKyg").unwrap();
        assert_eq!(extract_space_id(&u14).as_deref(), Some("1evreXQJRlRKyg"));

        let mob = Url::parse("https://mobile.twitter.com/i/spaces/1evreXQJRlRKyg/peek").unwrap();
        assert_eq!(extract_space_id(&mob).as_deref(), Some("1evreXQJRlRKyg"));

        let other = Url::parse("https://x.com/AunySillyMe/status/123456").unwrap();
        assert_eq!(extract_space_id(&other), None);
    }

    fn make_id3_txxx(frames: &[(&str, &str)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (desc, val) in frames {
            let mut payload = vec![0x03]; // UTF-8
            payload.extend_from_slice(desc.as_bytes());
            payload.push(0);
            payload.extend_from_slice(val.as_bytes());
            let sz = payload.len();
            body.extend_from_slice(b"TXXX");
            body.extend_from_slice(&[
                ((sz >> 21) & 0x7f) as u8,
                ((sz >> 14) & 0x7f) as u8,
                ((sz >> 7) & 0x7f) as u8,
                (sz & 0x7f) as u8,
            ]);
            body.extend_from_slice(&[0, 0]);
            body.extend_from_slice(&payload);
        }
        let tsz = body.len();
        let mut tag = Vec::new();
        tag.extend_from_slice(b"ID3\x04\x00\x00");
        tag.extend_from_slice(&[
            ((tsz >> 21) & 0x7f) as u8,
            ((tsz >> 14) & 0x7f) as u8,
            ((tsz >> 7) & 0x7f) as u8,
            (tsz & 0x7f) as u8,
        ]);
        tag.extend_from_slice(&body);
        tag
    }

    #[test]
    fn parses_hydra_id3_frames() {
        let mut chunk = vec![0u8; 12];
        chunk.extend_from_slice(&make_id3_txxx(&[
            (
                "HydraParticipants",
                r#"[{"UserName":"suavecito585"},{"UserName":"controlla93"}]"#,
            ),
            ("HydraAudioLevel", "[0,65,0]"),
        ]));
        let tags = parse_id3_txxx_tags(&chunk);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].0, 12);
        assert_eq!(tags[0].1.get("HydraAudioLevel").map(String::as_str), Some("[0,65,0]"));
        assert!(tags[0].1.contains_key("HydraParticipants"));
    }

    #[test]
    fn matches_confirmed_and_overlapped_turns() {
        let mut names = HashMap::new();
        names.insert("aunysillyme".into(), "Auny".into());
        names.insert("suavecito585".into(), "Suavecito".into());
        let tl = SpeakerTimeline {
            samples: vec![
                MicSample {
                    time_sec: 1.0,
                    active: vec![("aunysillyme".into(), 70)],
                },
                MicSample {
                    time_sec: 2.0,
                    active: vec![("aunysillyme".into(), 65)],
                },
                MicSample {
                    time_sec: 10.0,
                    active: vec![
                        ("aunysillyme".into(), 50),
                        ("suavecito585".into(), 48),
                    ],
                },
            ],
            display_names: names,
            host_name: Some("Auny".into()),
            cohost_names: vec!["Suavecito".into()],
        };

        assert_eq!(
            tl.match_window(0.8, 2.2),
            MicMatch::Confirmed("Auny".into())
        );
        assert_eq!(
            tl.match_window(9.8, 10.5),
            MicMatch::Unsure {
                name: "Auny".into(),
                timestamp: "00:10".into(),
                candidates: vec!["Auny".into(), "Suavecito".into()],
            }
        );
        assert_eq!(tl.match_window(50.0, 52.0), MicMatch::Unknown);
    }
}
