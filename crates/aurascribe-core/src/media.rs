use anyhow::{anyhow, Context, Result};
use regex::Regex;
use reqwest::Client;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct ResolvedSource {
    pub local_audio_path: PathBuf,
    pub title: String,
    pub candidate_speakers: Vec<String>,
    pub mime_type: String,
}

pub fn detect_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "mp3" => "audio/mp3",
        "wav" => "audio/wav",
        "m4a" | "mp4" | "m4v" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "webm" => "audio/webm",
        "aiff" | "aif" => "audio/aiff",
        _ => "audio/mp3",
    }
}

pub async fn resolve_input(input: &str, work_dir: &Path) -> Result<ResolvedSource> {
    if input.starts_with("http://") || input.starts_with("https://") {
        let client = Client::builder().user_agent("aurascribe/0.1.0").build()?;

        // 1. X Space URL (supports both 13-char and 14-char Space IDs + auto roster)
        let space_re = Regex::new(r"(?:x\.com|twitter\.com)/i/spaces/([0-9a-zA-Z]{13,16})").unwrap();
        if let Some(caps) = space_re.captures(input) {
            return resolve_x_space(&client, &caps[1], work_dir).await;
        }

        // 2. YouTube / Loom / Vimeo / Zoom recording / X video / 1000+ sites via yt-dlp when available
        let is_platform_url = [
            "youtube.com", "youtu.be", "loom.com", "vimeo.com",
            "twitch.tv", "tiktok.com", "instagram.com", "x.com/", "twitter.com/",
        ]
        .iter()
        .any(|host| input.contains(host));

        if is_platform_url {
            return resolve_with_ytdlp(input, work_dir);
        }

        // 3. Direct audio/video URL (Podcast MP3 enclosure, CDN link, direct file)
        let resp = client.get(input).send().await?.error_for_status()?;
        let bytes = resp.bytes().await?;
        let ext = input
            .split('?')
            .next()
            .unwrap_or(input)
            .rsplit('.')
            .next()
            .filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("mp3");
        let dest = work_dir.join(format!("source.{ext}"));
        std::fs::write(&dest, &bytes)?;
        let title = input
            .rsplit('/')
            .next()
            .unwrap_or("Remote Audio")
            .split('?')
            .next()
            .unwrap_or("Remote Audio")
            .to_string();
        let mime = detect_mime(&dest).to_string();
        return Ok(ResolvedSource {
            local_audio_path: dest,
            title,
            candidate_speakers: Vec::new(),
            mime_type: mime,
        });
    }

    let path = PathBuf::from(input);
    if !path.exists() {
        return Err(anyhow!("Input file not found: {input}"));
    }
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Transcript")
        .to_string();
    let mime = detect_mime(&path).to_string();
    Ok(ResolvedSource {
        local_audio_path: path,
        title,
        candidate_speakers: Vec::new(),
        mime_type: mime,
    })
}

fn resolve_with_ytdlp(url: &str, work_dir: &Path) -> Result<ResolvedSource> {
    let title_out = Command::new("yt-dlp")
        .args(["--no-warnings", "--skip-download", "--print", "%(title)s", url])
        .output()
        .context("yt-dlp is required to ingest YouTube, Loom, Vimeo, and video platform URLs")?;
    let title = String::from_utf8_lossy(&title_out.stdout)
        .lines()
        .next()
        .unwrap_or("Video Transcript")
        .trim()
        .to_string();

    let out_path = work_dir.join("ytdlp_audio.m4a");
    let st = Command::new("yt-dlp")
        .args([
            "-q",
            "--no-warnings",
            "-f",
            "ba[ext=m4a]/ba",
            "--extract-audio",
            "--audio-format",
            "m4a",
            "-o",
        ])
        .arg(&out_path)
        .arg(url)
        .status()
        .context("Failed to execute yt-dlp")?;

    if !st.success() || !out_path.exists() {
        return Err(anyhow!(
            "yt-dlp could not download audio from {url}. For sign-in gated videos, download locally or pass cookies to yt-dlp."
        ));
    }

    Ok(ResolvedSource {
        local_audio_path: out_path,
        title: if title.is_empty() { "Video Transcript".into() } else { title },
        candidate_speakers: Vec::new(),
        mime_type: "audio/mp4".to_string(),
    })
}

async fn resolve_x_space(client: &Client, space_id: &str, work_dir: &Path) -> Result<ResolvedSource> {
    const BEARER: &str = "Bearer AAAAAAAAAAAAAAAAAAAAANRILgAAAAAAnNwIzUejRCOuH5E6I8xnZz4puTs%3D1Zv7ttfk8LF81IUq16cHjhLTvJu4FA33AGWWjCpTnA";
    let guest: Value = client
        .post("https://api.x.com/1.1/guest/activate.json")
        .header("Authorization", BEARER)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let guest_token = guest["guest_token"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing X guest token"))?;

    let variables = serde_json::json!({
        "id": space_id,
        "isMetatagsQuery": false,
        "withDownvotePerspective": false,
        "withReactionsMetadata": false,
        "withReactionsPerspective": false,
        "withReplays": true,
        "withSuperFollowsUserFields": true,
        "withSuperFollowsTweetFields": true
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
        "vibe_api_enabled": true
    });

    let space_data: Value = client
        .get("https://x.com/i/api/graphql/HPEisOmj1epUNLCWTYhUWw/AudioSpaceById")
        .header("Authorization", BEARER)
        .header("x-guest-token", guest_token)
        .header("Referer", "https://x.com/")
        .query(&[
            ("variables", variables.to_string()),
            ("features", features.to_string()),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let audio_space = &space_data["data"]["audioSpace"];
    let title = audio_space["metadata"]["title"]
        .as_str()
        .unwrap_or("X Space")
        .to_string();
    let media_key = audio_space["metadata"]["media_key"]
        .as_str()
        .ok_or_else(|| anyhow!("X Space {space_id} has no replay media_key"))?;

    let mut speakers = Vec::new();
    for role in ["admins", "speakers"] {
        if let Some(arr) = audio_space["participants"][role].as_array() {
            for p in arr {
                if let Some(name) = p["display_name"].as_str() {
                    if let Some(handle) = p["twitter_screen_name"].as_str() {
                        speakers.push(format!("{name} (@{handle})"));
                    } else {
                        speakers.push(name.to_string());
                    }
                }
            }
        }
    }

    let stream: Value = client
        .get(format!(
            "https://x.com/i/api/1.1/live_video_stream/status/{media_key}?client=web&use_syndication_guest_id=false&cookie_set_host=x.com"
        ))
        .header("Authorization", BEARER)
        .header("x-guest-token", guest_token)
        .header("Referer", "https://x.com/")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let m3u8 = stream["source"]["location"]
        .as_str()
        .ok_or_else(|| anyhow!("No HLS replay URL returned for X Space {space_id}"))?;

    let out_m4a = work_dir.join("space.m4a");
    let st = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i", m3u8, "-vn", "-c:a", "copy"])
        .arg(&out_m4a)
        .status()
        .context("ffmpeg is required to download X Space HLS audio")?;
    if !st.success() {
        return Err(anyhow!("ffmpeg failed to capture X Space stream"));
    }

    Ok(ResolvedSource {
        local_audio_path: out_m4a,
        title,
        candidate_speakers: speakers,
        mime_type: "audio/mp4".to_string(),
    })
}

pub fn prepare_chunks(input: &Path, work_dir: &Path) -> Result<Vec<(PathBuf, String)>> {
    let meta = std::fs::metadata(input)?;
    let ext = input
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let is_video = matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v");

    if !is_video && meta.len() <= 12 * 1024 * 1024 {
        return Ok(vec![(input.to_path_buf(), detect_mime(input).to_string())]);
    }

    let chunk_dir = work_dir.join("chunks");
    std::fs::create_dir_all(&chunk_dir)?;
    let pattern = chunk_dir.join("chunk_%03d.mp3");
    let st = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args([
            "-vn", "-ac", "1", "-ar", "16000", "-b:a", "48k",
            "-f", "segment", "-segment_time", "840",
            "-reset_timestamps", "1",
        ])
        .arg(&pattern)
        .status()
        .context("ffmpeg is required for video audio extraction or >14m chunking")?;

    if !st.success() {
        return Err(anyhow!("ffmpeg failed while chunking {}", input.display()));
    }

    let mut chunks: Vec<PathBuf> = std::fs::read_dir(&chunk_dir)?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("mp3"))
        .collect();
    chunks.sort();
    Ok(chunks.into_iter().map(|p| (p, "audio/mp3".to_string())).collect())
}


pub fn export_audio_mp3(source_path: &Path, dest_path: &Path) -> Result<()> {
    let canonical_source = source_path
        .canonicalize()
        .unwrap_or_else(|_| source_path.to_path_buf());
    let canonical_dest = if dest_path.exists() {
        dest_path
            .canonicalize()
            .unwrap_or_else(|_| dest_path.to_path_buf())
    } else {
        let file_name = dest_path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| std::ffi::OsString::from("aurascribe-audio.mp3"));
        let parent = dest_path.parent().filter(|p| !p.as_os_str().is_empty());
        match parent {
            Some(p) => p
                .canonicalize()
                .unwrap_or_else(|_| p.to_path_buf())
                .join(file_name),
            None => file_name.into(),
        }
    };
    if canonical_source == canonical_dest {
        return Err(anyhow!(
            "--save-audio path is the input file; choose a different path ({})",
            dest_path.display()
        ));
    }

    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    // Write to a temporary file in the destination directory, then rename into
    // place so a failed encode or copy never leaves a truncated destination.
    let mut temp_name = dest_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("aurascribe-audio.mp3"));
    temp_name.push(".part");
    let temp_path = dest_path.with_file_name(temp_name);
    let is_mp3 = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("mp3"))
        .unwrap_or(false);
    if is_mp3 {
        if let Err(e) = std::fs::copy(source_path, &temp_path) {
            let _ = std::fs::remove_file(&temp_path);
            return Err(e).with_context(|| format!("Failed to copy MP3 audio to {}", dest_path.display()));
        }
    } else {
        let status = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "warning",
                "-y",
                "-i",
            ])
            .arg(source_path)
            .args([
                "-map",
                "0:a:0",
                "-map_metadata",
                "-1",
                "-vn",
                "-c:a",
                "libmp3lame",
                "-b:a",
                "128k",
                // The temporary name ends in .part, so name the container explicitly.
                "-f",
                "mp3",
            ])
            .arg(&temp_path)
            .status()
            .context("ffmpeg is required to export --save-audio as MP3")?;
        if !status.success() {
            let _ = std::fs::remove_file(&temp_path);
            return Err(anyhow!("ffmpeg failed to export MP3 audio to {}", dest_path.display()));
        }
    }
    std::fs::rename(&temp_path, dest_path)
        .with_context(|| format!("Failed to move MP3 audio to {}", dest_path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_overwrite_input_file_with_save_audio() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("orig.mp3");
        let original = b"fake mp3 bytes that must survive".to_vec();
        std::fs::write(&src, &original).unwrap();

        // Same path directly.
        let err = export_audio_mp3(&src, &src);
        assert!(err.is_err(), "expected refusal when dest is the input file");
        assert!(err.unwrap_err().to_string().contains("--save-audio"));
        assert_eq!(std::fs::read(&src).unwrap(), original);

        // Same file reached through a non-canonical path.
        let alias = dir.path().join("./orig.mp3");
        let err = export_audio_mp3(&src, &alias);
        assert!(err.is_err(), "expected refusal for aliased input path");
        assert_eq!(std::fs::read(&src).unwrap(), original);
    }

    #[test]
    fn save_audio_still_copies_to_a_different_path() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("orig.mp3");
        std::fs::write(&src, b"audio").unwrap();
        let dest = dir.path().join("copy.mp3");
        export_audio_mp3(&src, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"audio");
    }
}
