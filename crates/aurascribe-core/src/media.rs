use anyhow::{bail, ensure, Context, Result};
use reqwest::{Client, Url};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tempfile::{NamedTempFile, TempDir, TempPath};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};

use crate::format::single_line;

pub(crate) const MAX_INLINE_BYTES: u64 = 12 * 1024 * 1024;
pub(crate) const CHUNK_SECS: u64 = 840;
// Bound both direct responses and yt-dlp output, even without a Content-Length.
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const SNIFF_BYTES: usize = 4096;
const FEED_ERROR: &str =
    "RSS and Atom feeds contain multiple episodes. Pass a single episode's direct audio enclosure URL.";
const PLAYLIST_ERROR: &str =
    "Playlists are unsupported. Pass a single recording URL or a local audio/video file.";

/// Recordings are private, so close the working folder to other local users.
pub(crate) fn private_temp_dir() -> std::io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    builder.prefix("aurascribe-").tempdir()
}

/// A media program that stops with its job. Dropping it waits until the program
/// is gone, so it cannot add files to a folder that is being removed.
struct Tool(Child);

impl Drop for Tool {
    fn drop(&mut self) {
        // A finished program has nothing left to kill.
        if self.0.start_kill().is_err() {
            return;
        }
        for _ in 0..1_000 {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Run a media program to its end and return its exit status and output.
async fn run_tool(command: &mut Command) -> std::io::Result<(ExitStatus, Vec<u8>)> {
    let mut tool = Tool(command.stdout(Stdio::piped()).kill_on_drop(true).spawn()?);
    let mut output = Vec::new();
    if let Some(mut stdout) = tool.0.stdout.take() {
        stdout.read_to_end(&mut output).await?;
    }
    Ok((tool.0.wait().await?, output))
}

#[derive(Debug, Clone)]
pub struct ResolvedSource {
    pub local_audio_path: PathBuf,
    pub title: String,
    pub candidate_speakers: Vec<String>,
    pub mime_type: String,
    pub speaker_timeline: Option<crate::spaces::SpeakerTimeline>,
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn detect_mime(path: &Path) -> &'static str {
    match extension(path).as_str() {
        "mp3" => "audio/mp3",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "aiff" | "aif" => "audio/aiff",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

fn check_extension(path: &Path) -> Result<()> {
    match extension(path).as_str() {
        "rss" | "atom" | "xml" | "opml" => bail!(FEED_ERROR),
        "m3u" | "m3u8" | "pls" | "asx" | "xspf" | "mpd" | "ffconcat" | "smil" => {
            bail!(PLAYLIST_ERROR)
        }
        _ => Ok(()),
    }
}

fn is_platform(url: &Url) -> bool {
    let host = url.host_str().unwrap_or("").trim_end_matches('.');
    [
        "youtube.com",
        "youtube-nocookie.com",
        "youtu.be",
        "loom.com",
        "vimeo.com",
        "twitch.tv",
        "tiktok.com",
        "instagram.com",
        "x.com",
        "twitter.com",
    ]
    .iter()
    .any(|domain| {
        host.strip_suffix(domain)
            .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))
    })
}

fn check_url(url: &Url) -> Result<()> {
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.host().is_some(),
        "Expected an HTTP(S) media URL or local file"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Remove embedded credentials from the URL or download the recording locally"
    );
    let path = Path::new(url.path());
    check_extension(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match name.as_str() {
        "feed" | "rss" | "atom" => bail!(FEED_ERROR),
        "playlist" => bail!(PLAYLIST_ERROR),
        "watch"
            if is_platform(url)
                && url.query_pairs().any(|(k, _)| k == "list")
                && !url.query_pairs().any(|(k, v)| k == "v" && !v.is_empty()) =>
        {
            bail!(PLAYLIST_ERROR)
        }
        _ => Ok(()),
    }
}

/// Report whether an address is outside the local machine and its networks.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || a == 0
                || a >= 224 // Multicast, reserved and broadcast
                || (a == 100 && b & 0xc0 == 64) // Carrier-grade NAT
                || (a, b, c) == (192, 0, 0))
        }
        IpAddr::V6(v6) => {
            // Mapped, translated and tunnelled addresses reach an IPv4 host.
            let v4 = |high: u16, low: u16| {
                is_public(Ipv4Addr::from_bits(u32::from(high) << 16 | u32::from(low)).into())
            };
            match v6.segments() {
                [0, 0, 0, 0, 0, 0 | 0xffff, high, low] => v4(high, low),
                [0x64, 0xff9b, 0, 0, 0, 0, high, low] => v4(high, low),
                [0x2002, high, low, ..] => v4(high, low),
                // Ordinary global addresses. Excludes local, link-local and multicast.
                [first, ..] => first & 0xe000 == 0x2000,
            }
        }
    }
}

/// Accepts or refuses an address before a connection. `None` skips the lookup.
type AddressCheck<'a> = Option<&'a (dyn Fn(SocketAddr) -> bool + Send + Sync)>;

/// Build a client that connects only to the addresses checked here, so a
/// second DNS answer cannot redirect the request.
async fn checked_client(url: &Url, check: AddressCheck<'_>) -> Result<Client> {
    let mut builder = media_client();
    if let Some(allowed) = check {
        let host = url.host_str().context("Missing media host")?;
        let port = url.port_or_known_default().context("Missing media port")?;
        let private = || {
            format!("{host} is a private or local network address. Set AURASCRIBE_ALLOW_PRIVATE_HOSTS=1 to allow it.")
        };
        // Refuse these names even when only a proxy could resolve them.
        let name = host.trim_end_matches('.');
        ensure!(
            name != "localhost" && !name.ends_with(".localhost"),
            private()
        );
        let addresses: Vec<_> = tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
            .await
            .with_context(|| {
                format!("Cannot resolve {host}. Check the link. If only your HTTP proxy can resolve it, set AURASCRIBE_ALLOW_PRIVATE_HOSTS=1.")
            })?
            .collect();
        ensure!(
            !addresses.is_empty() && addresses.iter().all(|&address| allowed(address)),
            private()
        );
        builder = builder.resolve_to_addrs(host, &addresses);
    }
    Ok(builder.build()?)
}

// Sniff a bounded prefix too, since some CDNs return generic or incorrect types.
fn is_html(content_type: &str, prefix: &[u8]) -> Result<bool> {
    let text = String::from_utf8_lossy(prefix);
    let text = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .to_ascii_lowercase();
    if matches!(
        content_type,
        "application/rss+xml"
            | "application/atom+xml"
            | "application/rdf+xml"
            | "application/feed+json"
            | "text/xml"
            | "application/xml"
    ) || text.starts_with("<rss")
        || text.starts_with("<feed")
        || text.starts_with("<rdf:rdf")
        || (text.starts_with('<') && (text.contains("<rss") || text.contains("<feed")))
    {
        bail!(FEED_ERROR);
    }
    if matches!(
        content_type,
        "application/vnd.apple.mpegurl"
            | "application/x-mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl"
            | "application/dash+xml"
            | "audio/x-scpls"
    ) || text.starts_with("#extm3u")
        || text.starts_with("[playlist]")
        || text.starts_with("ffconcat version")
        || (text.starts_with('<') && (text.contains("<mpd") || text.contains("<playlist")))
    {
        bail!(PLAYLIST_ERROR);
    }
    Ok(
        matches!(content_type, "text/html" | "application/xhtml+xml")
            || text.starts_with("<!doctype html")
            || text.starts_with("<html")
            || (text.starts_with('<') && text.contains("<html")),
    )
}

fn check_local(path: &Path) -> Result<()> {
    use std::io::Read;
    check_extension(path)?;
    ensure!(
        path.is_file(),
        "Input file not found or not a regular file: {}",
        path.display()
    );
    let mut prefix = Vec::new();
    std::fs::File::open(path)?
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut prefix)?;
    ensure!(!prefix.is_empty(), "Expected a nonempty media file");
    ensure!(
        !is_html("", &prefix)?,
        "Pass the web page URL or a downloaded media file instead of local HTML"
    );
    Ok(())
}

/// Confirm that a local file is audio by name and content. Return its MIME type.
pub async fn check_audio(path: &Path) -> Result<&'static str> {
    let mime = detect_mime(path);
    ensure!(
        mime.starts_with("audio/"),
        "Analysis requires an audio file ending in .mp3, .wav, .m4a, .aac, .flac, .ogg, .opus or .aiff"
    );
    check_local(path)?;
    ensure!(
        probe_media(path).await?.has_audio,
        "ffprobe found no audio in {}. Install FFmpeg with ffprobe and choose an audio recording.",
        path.display()
    );
    Ok(mime)
}

pub async fn resolve_input(input: &str, work_dir: &Path) -> Result<ResolvedSource> {
    if input.contains("://") {
        let url = Url::parse(input.trim()).context("Invalid media URL")?;
        let private = std::env::var_os("AURASCRIBE_ALLOW_PRIVATE_HOSTS").is_some_and(|v| v == "1");
        let public_only = |address: SocketAddr| is_public(address.ip());
        let check: AddressCheck = if private { None } else { Some(&public_only) };
        // One deadline for the full chain, including any handoff to yt-dlp.
        return tokio::time::timeout(DOWNLOAD_TIMEOUT, resolve_remote(&url, work_dir, check))
            .await
            .context("Timed out downloading media")?;
    }

    let path = PathBuf::from(input);
    check_local(&path)?;
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map_or("Transcript".into(), single_line);
    Ok(ResolvedSource {
        mime_type: detect_mime(&path).into(),
        local_audio_path: path,
        title,
        candidate_speakers: Vec::new(),
        speaker_timeline: None,
    })
}

// A partial download is removed on failure or cancellation. Only persist a
// complete, nonempty file, using a generated name unrelated to the source URL.
struct Download {
    file: tokio::fs::File,
    path: TempPath,
    bytes: u64,
    limit: u64,
}

impl Download {
    fn new(work_dir: &Path, limit: u64) -> Result<Self> {
        let (file, path) = NamedTempFile::new_in(work_dir)?.into_parts();
        Ok(Self {
            file: file.into(),
            path,
            bytes: 0,
            limit,
        })
    }

    async fn write(&mut self, data: &[u8]) -> Result<()> {
        ensure!(
            data.len() as u64 <= self.limit - self.bytes,
            "Media download exceeds the {} byte limit. Download the file locally.",
            self.limit
        );
        self.file.write_all(data).await?;
        self.bytes += data.len() as u64;
        Ok(())
    }

    async fn finish(mut self, title: String, ext: &str) -> Result<ResolvedSource> {
        ensure!(self.bytes > 0, "Media download was empty");
        self.file.flush().await?;
        drop(self.file);
        let ext = if ext.len() <= 5
            && !ext.is_empty()
            && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            ext
        } else {
            "media"
        };
        let path = self.path.with_extension(ext);
        self.path.persist_noclobber(&path)?;
        Ok(ResolvedSource {
            mime_type: detect_mime(&path).into(),
            local_audio_path: path,
            title,
            candidate_speakers: Vec::new(),
            speaker_timeline: None,
        })
    }
}

fn download_extension(path: &Path, content_type: &str) -> String {
    match content_type {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/aac" => "aac",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/flac" => "flac",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/aiff" | "audio/x-aiff" => "aiff",
        "video/mp4" => "mp4",
        "video/webm" | "audio/webm" => "webm",
        _ if content_type.starts_with("video/") => "video",
        _ if detect_mime(path) != "application/octet-stream" => return extension(path),
        _ => "media",
    }
    .into()
}

fn media_client() -> reqwest::ClientBuilder {
    Client::builder()
        .user_agent(concat!("aurascribe/", env!("CARGO_PKG_VERSION")))
        .referer(false)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(IDLE_TIMEOUT)
        .timeout(DOWNLOAD_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
}

async fn resolve_remote(
    original: &Url,
    work_dir: &Path,
    check: AddressCheck<'_>,
) -> Result<ResolvedSource> {
    let mut url = original.clone();
    let mut redirects = 0;
    let mut response = loop {
        // Check the actual destination at every hop, before sending a request.
        check_url(&url)?;
        let client = checked_client(&url, check).await?;
        if let Some(space_id) = crate::spaces::extract_space_id(&url) {
            if let Ok(space) =
                crate::spaces::resolve_x_space(&space_id, work_dir, MAX_DOWNLOAD_BYTES).await
            {
                return Ok(ResolvedSource {
                    mime_type: detect_mime(&space.local_audio_path).into(),
                    local_audio_path: space.local_audio_path,
                    title: space.title,
                    candidate_speakers: space.candidate_speakers,
                    speaker_timeline: Some(space.timeline),
                });
            }
        }
        if is_platform(&url) {
            return resolve_with_ytdlp(&url, work_dir).await;
        }
        let response = client
            .get(url.clone())
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            break response;
        }
        ensure!(redirects < 10, "Too many media download redirects");
        redirects += 1;
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .context("Missing or invalid media redirect location")?;
        url = url.join(location).context("Invalid media redirect URL")?;
    };
    ensure!(
        response.status().is_success(),
        "Media download returned HTTP {}",
        response.status()
    );
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if is_html(&content_type, &[])? {
        drop(response);
        return resolve_with_ytdlp(&url, work_dir).await;
    }
    ensure!(
        response.content_length().unwrap_or(0) <= MAX_DOWNLOAD_BYTES,
        "Media download exceeds the {MAX_DOWNLOAD_BYTES} byte limit. Download the file locally."
    );
    let ext = download_extension(Path::new(response.url().path()), &content_type);
    let mut download = Download::new(work_dir, MAX_DOWNLOAD_BYTES)?;
    let mut prefix = Vec::with_capacity(SNIFF_BYTES);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        if prefix.len() < SNIFF_BYTES {
            prefix.extend_from_slice(&chunk[..chunk.len().min(SNIFF_BYTES - prefix.len())]);
            if is_html("", &prefix)? {
                drop(response);
                drop(download);
                return resolve_with_ytdlp(&url, work_dir).await;
            }
        }
        download.write(&chunk).await?;
    }
    let title = original
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .filter(|s| !s.is_empty())
        .unwrap_or("Remote Audio");
    download.finish(title.to_owned(), &ext).await
}

fn ytdlp_command(work_dir: &Path) -> Command {
    let mut command = Command::new("yt-dlp");
    command
        .current_dir(work_dir)
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_API_KEY")
        .args([
            "--ignore-config",
            "--no-cache-dir",
            "--no-playlist",
            "--playlist-items",
            "1",
            "--quiet",
            "--no-warnings",
            "--no-simulate",
            "--socket-timeout",
            &IDLE_TIMEOUT.as_secs().to_string(),
            "--max-filesize",
            &MAX_DOWNLOAD_BYTES.to_string(),
            "--format",
            "ba[ext=m4a]/ba/b",
            "--print-to-file",
            r#"before_dl:{"title":%(title)j,"ext":%(ext)j}"#,
            "item.json",
            "--output",
            "-",
            "--batch-file",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Extractor diagnostics can contain signed URLs or cookies.
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

fn remote_title(title: &str) -> String {
    let title = single_line(title);
    if title.is_empty() || title.contains("://") {
        "Video Transcript".into()
    } else {
        title
    }
}

// yt-dlp makes its own connections. Callers check the address of the page,
// but not the media addresses that the page or an extractor supplies.
async fn resolve_with_ytdlp(url: &Url, work_dir: &Path) -> Result<ResolvedSource> {
    let metadata = tempfile::tempdir_in(work_dir)?;
    let mut tool = Tool(
        ytdlp_command(metadata.path())
            .spawn()
            .context("yt-dlp is required for web pages, X Spaces and video platform URLs")?,
    );
    let child = &mut tool.0;
    // Pass the URL via stdin so signed links do not appear in the process list.
    let mut stdin = child.stdin.take().context("Missing yt-dlp stdin")?;
    stdin.write_all(url.as_str().as_bytes()).await?;
    stdin.write_all(b"\n").await?;
    drop(stdin);

    let mut download = Download::new(work_dir, MAX_DOWNLOAD_BYTES)?;
    let mut stdout = child.stdout.take().context("Missing yt-dlp stdout")?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = stdout.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        download.write(&buffer[..count]).await?;
    }
    let status = child.wait().await?;
    ensure!(
        status.success(),
        "yt-dlp failed ({status}). Update yt-dlp (X Spaces need 2026.12.12 or newer), check replay access, or download a single recording locally."
    );

    // One JSON object from the very same selection as the streamed bytes.
    // Multiple items, skipped downloads and malformed metadata must fail.
    let item = tokio::fs::read(metadata.path().join("item.json"))
        .await
        .context("yt-dlp did not select a recording within the download limit")?;
    #[derive(serde::Deserialize)]
    struct Item {
        title: String,
        ext: String,
    }
    let item: Item = serde_json::from_slice(&item).context("Expected one recording from yt-dlp")?;
    download.finish(remote_title(&item.title), &item.ext).await
}

// Only open local files with self-contained media demuxers. A renamed HLS,
// DASH, concat or image sequence must not be able to open additional inputs.
const LOCAL_FORMATS: &str = concat!(
    "aac,ac3,aiff,amr,amrnb,amrwb,ape,asf,au,avi,caf,dsf,dts,dv,eac3,flac,flv,",
    "matroska,webm,mov,mp4,m4a,3gp,3g2,mj2,mp3,mpeg,mpegts,mxf,ogg,tta,w64,wav,wtv,wv"
);

fn local_command(tool: &str, path: &Path) -> Result<Command> {
    let mut cmd = Command::new(tool);
    cmd.env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_API_KEY")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .args(["-hide_banner", "-loglevel", "error"]);
    if tool == "ffmpeg" {
        cmd.args(["-nostdin", "-y"]);
    }
    cmd.args([
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        LOCAL_FORMATS,
        "-i",
    ])
    .arg(path.canonicalize()?);
    Ok(cmd)
}

#[derive(Default)]
struct Probe {
    duration: Option<f64>,
    has_audio: bool,
    audio_only: bool,
    matches_extension: Option<bool>,
}

async fn probe_media(input: &Path) -> Result<Probe> {
    let result = run_tool(local_command("ffprobe", input)?.args([
        "-show_entries",
        "format=duration,format_name:stream=codec_type",
        "-of",
        "json",
    ]))
    .await;
    let output = match result {
        Ok((status, output)) if status.success() => output,
        // Missing/unknown duration must take the segmenting path too.
        Ok(_) => return Ok(Probe::default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Probe::default()),
        Err(e) => return Err(e).context("Failed to run ffprobe"),
    };
    let probe: serde_json::Value =
        serde_json::from_slice(&output).context("Invalid ffprobe response")?;
    let duration = probe["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0);
    let streams = probe["streams"].as_array().map_or(&[][..], Vec::as_slice);
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let audio_only = has_audio && streams.iter().all(|s| s["codec_type"] == "audio");
    // A server's Content-Type or a local filename can disagree with the
    // container. ffprobe reports all aliases for the detected demuxer.
    let ext = extension(input);
    let expected = match ext.as_str() {
        "opus" => "ogg",
        "aif" => "aiff",
        other => other,
    };
    let matches_extension = probe["format"]["format_name"]
        .as_str()
        .map(|formats| formats.split(',').any(|name| name == expected));
    Ok(Probe {
        duration,
        has_audio,
        audio_only,
        matches_extension,
    })
}

fn chunk_output(command: &mut Command, duration: Option<f64>) {
    let count = duration.map(|s| (s / CHUNK_SECS as f64).ceil() as u64);
    if count == Some(1) {
        command.arg("chunk_000000.mp3");
        return;
    }

    command.args(["-f", "segment", "-reset_timestamps", "1"]);
    // Cut strictly inside the recording. A cut at the duration itself can
    // produce an extra MP3 containing just the encoder delay. Bound the size
    // of the argument even when the file reports a wildly inaccurate length.
    if let Some(n @ 2..=1024) = count {
        let cuts = (1..n)
            .map(|i| (i * CHUNK_SECS).to_string())
            .collect::<Vec<_>>()
            .join(",");
        command.args(["-segment_times", &cuts]);
    } else {
        command.args(["-segment_time", &CHUNK_SECS.to_string()]);
    }
    command.arg("chunk_%06d.mp3");
}

pub async fn prepare_chunks(input: &Path, work_dir: &Path) -> Result<Vec<(PathBuf, String)>> {
    check_local(input)?;
    let probe = probe_media(input).await?;
    let short = probe.duration.is_some_and(|s| s <= CHUNK_SECS as f64);
    let mime = detect_mime(input);
    if short
        && probe.audio_only
        && probe.matches_extension == Some(true)
        && mime.starts_with("audio/")
        && input.metadata()?.len() <= MAX_INLINE_BYTES
    {
        return Ok(vec![(input.to_path_buf(), mime.into())]);
    }

    // Isolate each invocation so leftover files cannot become extra chunks.
    let chunk_dir = tempfile::Builder::new()
        .prefix("chunks-")
        .tempdir_in(work_dir)?;
    let mut command = local_command("ffmpeg", input)?;
    command.current_dir(chunk_dir.path()).args([
        "-map",
        "0:a:0",
        "-map_metadata",
        "-1",
        "-vn",
        "-ac",
        "1",
        "-ar",
        "16000",
        "-b:a",
        "48k",
    ]);
    chunk_output(&mut command, probe.duration);
    let (status, _) = run_tool(&mut command).await
        .context("ffmpeg is required for video, unknown formats, long recordings or unavailable ffprobe duration")?;
    ensure!(
        status.success(),
        "ffmpeg failed to extract audio ({status}). Supply one supported local recording."
    );
    let mut chunks = Vec::new();
    for entry in std::fs::read_dir(chunk_dir.path())? {
        let path = entry?.path();
        if extension(&path) == "mp3" {
            let size = path.metadata()?.len();
            ensure!(
                size > 0 && size <= MAX_INLINE_BYTES,
                "Invalid audio chunk size: {size} bytes"
            );
            chunks.push((path, "audio/mp3".to_string()));
        }
    }
    ensure!(!chunks.is_empty(), "ffmpeg produced no audio chunks");
    chunks.sort();
    let _ = chunk_dir.keep();
    Ok(chunks)
}

pub async fn export_audio_mp3(source_path: &Path, dest_path: &Path) -> Result<()> {
    encode_mp3(source_path, dest_path, true)
        .await?
        .persist(dest_path)?;
    Ok(())
}

pub(crate) struct PreparedMp3 {
    temp: TempPath,
    dest: PathBuf,
    automatic: bool,
    overwrite: bool,
}

impl PreparedMp3 {
    pub(crate) async fn new(
        source: &Path,
        requested: &Path,
        name: &str,
        allow_copy: bool,
        overwrite: bool,
    ) -> Result<Self> {
        let automatic = requested.as_os_str().is_empty() || requested.is_dir();
        let dest = if automatic {
            requested.join(name)
        } else {
            requested.to_owned()
        };
        let temp = encode_mp3(source, &dest, allow_copy).await?;
        Ok(Self {
            temp,
            dest,
            automatic,
            overwrite,
        })
    }

    pub(crate) fn persist(self) -> Result<PathBuf> {
        let Self {
            mut temp,
            dest,
            automatic,
            overwrite,
        } = self;
        if !automatic {
            if overwrite {
                temp.persist(&dest)
            } else {
                temp.persist_noclobber(&dest)
            }
            .with_context(|| format!("Failed to save MP3 to {}", dest.display()))?;
            return Ok(dest);
        }
        let stem = dest
            .file_stem()
            .context("Missing MP3 filename")?
            .to_string_lossy();
        for n in 1..=10_000 {
            let path = if n == 1 {
                dest.clone()
            } else {
                dest.with_file_name(format!("{stem} ({n}).mp3"))
            };
            match temp.persist_noclobber(&path) {
                Ok(()) => return Ok(path),
                Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => {
                    temp = err.path
                }
                Err(err) => {
                    return Err(err)
                        .with_context(|| format!("Failed to save MP3 to {}", path.display()))
                }
            }
        }
        bail!("No unused MP3 filename. Choose an explicit --save-audio path.")
    }
}

async fn encode_mp3(source_path: &Path, dest_path: &Path, allow_copy: bool) -> Result<TempPath> {
    check_local(source_path)?;
    let source = source_path.canonicalize()?;
    ensure!(
        dest_path.canonicalize().ok().as_ref() != Some(&source),
        "--save-audio path is the input file; choose a different path ({})",
        dest_path.display()
    );

    let parent = dest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    // A unique sibling avoids clobbering another user's .part file on failure.
    let (file, temp_path) = NamedTempFile::new_in(parent)?.into_parts();
    if allow_copy
        && extension(source_path) == "mp3"
        && probe_media(source_path).await?.matches_extension != Some(false)
    {
        // Write through the open file, so a cancelled copy cannot recreate its path.
        let source = tokio::fs::File::open(source_path).await?;
        file.set_permissions(source.metadata().await?.permissions())?;
        let mut file = tokio::fs::File::from_std(file);
        let mut source = tokio::io::BufReader::with_capacity(1024 * 1024, source);
        tokio::io::copy_buf(&mut source, &mut file)
            .await
            .with_context(|| format!("Failed to copy MP3 audio to {}", dest_path.display()))?;
        file.flush().await?;
    } else {
        drop(file);
        let mut command = local_command("ffmpeg", source_path)?;
        command
            .args([
                "-map",
                "0:a:0",
                "-map_metadata",
                "-1",
                "-vn",
                "-c:a",
                "libmp3lame",
                "-ar",
                "44100",
                "-b:a",
                "128k",
                "-f",
                "mp3",
            ])
            .arg(temp_path.canonicalize()?);
        let (status, _) = run_tool(&mut command)
            .await
            .context("ffmpeg is required to export --save-audio as MP3")?;
        ensure!(
            status.success(),
            "ffmpeg failed to export MP3 audio ({status})"
        );
    }
    Ok(temp_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn only_platform_hosts_and_their_subdomains_use_extractors() {
        for s in [
            "HTTPS://M.YouTube.COM:443/watch?v=clip&list=collection",
            "https://youtu.be/clip",
            "https://player.vimeo.com./video/1",
            "https://x.com/i/spaces/12345678901234",
            "https://mobile.twitter.com/i/spaces/1234567890123",
        ] {
            let url = Url::parse(s).unwrap();
            check_url(&url).unwrap();
            assert!(is_platform(&url));
        }
        for s in [
            "https://notyoutube.com/file.mp3",
            "https://youtube.com.example.org/file.mp3",
            "https://example.org/x.com/i/spaces/1234567890123",
            "https://example.org/file.mp3?ref=loom.com#twitter.com/",
            "https://example.org/file.mp3#youtu.be/clip",
        ] {
            assert!(!is_platform(&Url::parse(s).unwrap()));
        }
    }

    #[tokio::test]
    async fn rejects_collections_and_userinfo_without_echoing_url() {
        let dir = tempfile::tempdir().unwrap();
        for (s, guidance) in [
            ("https://example.org/Feed.XML", "enclosure"),
            ("https://example.org/rss/", "enclosure"),
            ("https://example.org/stream.m3u8", "single recording"),
            (
                "https://youtube.com/playlist?list=collection",
                "single recording",
            ),
            (
                "https://youtube.com/watch?list=collection",
                "single recording",
            ),
            ("https://user@example.org/file.mp3", "credentials"),
        ] {
            let input = format!("{s}#private-fragment");
            let error = resolve_input(&input, dir.path()).await.unwrap_err();
            assert!(error.to_string().contains(guidance));
            assert!(!format!("{error:#}").contains("private-fragment"));
        }
    }

    #[test]
    fn remote_titles_are_one_clean_line() {
        assert_eq!(remote_title(" A\u{1b}]0;x\u{7}\nB <img> "), "A]0;x B <img>");
        for title in ["\u{1b}\n", "https://example.org/a"] {
            assert_eq!(remote_title(title), "Video Transcript");
        }
    }

    #[tokio::test]
    async fn private_and_local_addresses_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let public_only = |address: SocketAddr| is_public(address.ip());
        for host in [
            "127.0.0.1",
            "[::1]",
            "[::ffff:10.0.0.1]",
            "169.254.169.254",
            "2130706433",
            "localhost",
            "localhost.",
            "media.localhost",
            "0.0.0.0",
            "100.64.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "224.0.0.1",
            "[::]",
            "[fd00::1]",
            "[fe80::1]",
            "[ff02::1]",
            "[64:ff9b::a00:1]",
            "[2002:a00:1::]",
        ] {
            let url = Url::parse(&format!("http://{host}/a.mp3")).unwrap();
            let error = resolve_remote(&url, dir.path(), Some(&public_only))
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains("AURASCRIBE_ALLOW_PRIVATE_HOSTS"), "{error}");
        }
        for ip in [
            "1.1.1.1",
            "100.128.0.1",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[tokio::test]
    async fn every_redirect_is_checked_before_connecting() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for reply in [
                "302 Found\r\nLocation: http://127.0.0.1:1/a.mp3\r\nContent-Length: 0",
                "302 Found\r\nLocation: /b.mp3\r\nContent-Length: 0",
                "200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 3",
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 2048];
                assert!(stream.read(&mut request).await.unwrap() > 0);
                let body = if reply.starts_with("200") { "abc" } else { "" };
                let reply = format!("HTTP/1.1 {reply}\r\nConnection: close\r\n\r\n{body}");
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        // Allow only the fixture server on loopback.
        let check = |address: SocketAddr| address.port() == port || is_public(address.ip());
        let url = Url::parse(&format!("http://127.0.0.1:{port}/a.mp3")).unwrap();
        let error = resolve_remote(&url, dir.path(), Some(&check))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("127.0.0.1 is a private"), "{error}");
        let source = resolve_remote(&url, dir.path(), Some(&check))
            .await
            .unwrap();
        assert_eq!(std::fs::read(source.local_audio_path).unwrap(), b"abc");
        server.await.unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn working_folders_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_temp_dir().unwrap();
        let mode = dir.path().metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn recognizes_content_even_without_useful_file_extensions() {
        assert!(is_html("text/html", b"").unwrap());
        assert!(is_html("application/xhtml+xml", b"").unwrap());
        assert!(is_html("", b"\xef\xbb\xbf  <!DOCTYPE HTML>").unwrap());
        assert!(is_html("application/octet-stream", b"<!-- note --><HTML>").unwrap());
        assert!(!is_html("audio/mpeg", b"ID3").unwrap());
        for (mime, prefix) in [
            ("application/atom+xml", "".as_bytes()),
            ("application/rss+xml", b""),
            ("", b"<?xml version='1.0'?>\n<rss version='2.0'>"),
            ("", b"\n<feed xmlns='atom'>"),
        ] {
            assert!(is_html(mime, prefix)
                .unwrap_err()
                .to_string()
                .contains("enclosure"));
        }
        assert!(is_html("application/vnd.apple.mpegurl", &[]).is_err());
        assert!(is_html("", b"#EXTM3U").is_err());
        let path = Path::new("download");
        assert_eq!(download_extension(path, "audio/mpeg"), "mp3");
        assert_eq!(
            download_extension(path, "application/octet-stream"),
            "media"
        );
        assert_eq!(detect_mime(path), "application/octet-stream");
        assert_eq!(detect_mime(Path::new("video.MP4")), "video/mp4");
        assert_eq!(detect_mime(Path::new("audio.m4a")), "audio/mp4");
    }

    #[tokio::test]
    async fn streamed_limit_is_cumulative_and_incomplete_files_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let mut partial = Download::new(dir.path(), 4).unwrap();
        partial.write(b"abc").await.unwrap();
        assert!(partial.write(b"de").await.is_err());
        drop(partial);
        let empty = Download::new(dir.path(), 4).unwrap();
        assert!(empty.finish("Empty".into(), "mp3").await.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        let mut download = Download::new(dir.path(), 4).unwrap();
        download.write(b"ab").await.unwrap();
        download.write(b"cd").await.unwrap();
        let source = download.finish("Sample".into(), "m4a").await.unwrap();
        assert_eq!(source.mime_type, "audio/mp4");
        assert_eq!(std::fs::read(source.local_audio_path).unwrap(), b"abcd");
    }

    #[test]
    fn downloader_reads_one_url_on_stdin_and_streams_one_item() {
        let cmd = ytdlp_command(Path::new("."));
        let args: Vec<_> = cmd
            .as_std()
            .get_args()
            .map(|s| s.to_str().unwrap())
            .collect();
        for flag in [
            "--ignore-config",
            "--no-playlist",
            "--no-simulate",
            "--max-filesize",
        ] {
            assert!(args.contains(&flag));
        }
        for pair in [
            ["--playlist-items", "1"],
            ["--batch-file", "-"],
            ["--output", "-"],
        ] {
            assert!(args.windows(2).any(|p| p == pair));
        }
    }

    #[tokio::test]
    async fn rejects_disguised_playlists_and_limits_both_local_tools() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recording.mp3");
        std::fs::write(&path, "ffconcat version 1.0\nfile 'other.wav'").unwrap();
        assert!(prepare_chunks(&path, dir.path()).await.is_err());
        assert!(export_audio_mp3(&path, &dir.path().join("out.mp3"))
            .await
            .is_err());
        for tool in ["ffprobe", "ffmpeg"] {
            let cmd = local_command(tool, &path).unwrap();
            let args: Vec<_> = cmd
                .as_std()
                .get_args()
                .map(|s| s.to_str().unwrap())
                .collect();
            let input = args.iter().position(|&s| s == "-i").unwrap();
            for pair in [
                ["-protocol_whitelist", "file"],
                ["-format_whitelist", LOCAL_FORMATS],
            ] {
                assert!(args[..input].windows(2).any(|p| p == pair));
            }
        }
        for blocked in ["hls", "dash", "concat", "image2"] {
            assert!(!LOCAL_FORMATS.split(',').any(|fmt| fmt == blocked));
        }
    }

    #[tokio::test]
    async fn real_media_normalizes_unknown_and_large_files_and_splits_long_small_audio() {
        if ["ffmpeg", "ffprobe"]
            .iter()
            .any(|tool| Command::new(tool).arg("-version").output().is_err())
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let wav = |name: &str, rate: u32, seconds: u32| {
            let path = dir.path().join(name);
            let result = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("anullsrc=r={rate}:cl=mono:d={seconds}"),
                    "-c:a",
                    "pcm_u8",
                    "-f",
                    "wav",
                ])
                .arg(&path)
                .status()
                .unwrap();
            assert!(result.success());
            path
        };
        let short = wav("short.wav", 8000, 840);
        assert_eq!(
            prepare_chunks(&short, dir.path()).await.unwrap(),
            [(short, "audio/wav".into())]
        );
        let long = wav("long.wav", 8000, 841);
        assert!(long.metadata().unwrap().len() < MAX_INLINE_BYTES);
        let parts = prepare_chunks(&long, dir.path()).await.unwrap();
        assert_eq!(parts.len(), 2);
        assert!((probe_media(&parts[0].0).await.unwrap().duration.unwrap() - 840.0).abs() < 0.1);
        let large = wav("large.wav", 16000, 840);
        assert!(large.metadata().unwrap().len() > MAX_INLINE_BYTES);
        for path in [large, wav("unknown", 8000, 1)] {
            let parts = prepare_chunks(&path, dir.path()).await.unwrap();
            assert_eq!(parts.len(), 1);
            assert_ne!(parts[0].0, path);
            assert_eq!(parts[0].1, "audio/mp3");
        }
    }

    #[tokio::test]
    async fn refuses_to_overwrite_input_file_with_save_audio() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("orig.mp3");
        let original = b"fake mp3 bytes that must survive".to_vec();
        std::fs::write(&src, &original).unwrap();

        // Same path directly.
        let err = export_audio_mp3(&src, &src).await;
        assert!(err.is_err(), "expected refusal when dest is the input file");
        assert!(err.unwrap_err().to_string().contains("--save-audio"));
        assert_eq!(std::fs::read(&src).unwrap(), original);

        // Same file reached through a non-canonical path.
        let alias = dir.path().join("./orig.mp3");
        let err = export_audio_mp3(&src, &alias).await;
        assert!(err.is_err(), "expected refusal for aliased input path");
        assert_eq!(std::fs::read(&src).unwrap(), original);
    }

    #[tokio::test]
    async fn automatic_audio_names_are_reserved_only_at_commit() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Song.mp3");
        std::fs::write(&source, b"audio").unwrap();
        let name = "Song Audio.mp3";
        let prepare = || PreparedMp3::new(&source, dir.path(), name, true, true);
        let first = prepare().await.unwrap();
        let second = prepare().await.unwrap();
        let prior = dir.path().join(name);
        std::fs::write(&prior, b"keep").unwrap();
        assert_eq!(
            first.persist().unwrap(),
            dir.path().join("Song Audio (2).mp3")
        );
        assert_eq!(
            second.persist().unwrap(),
            dir.path().join("Song Audio (3).mp3")
        );
        assert_eq!(std::fs::read(&prior).unwrap(), b"keep");
        assert!(PreparedMp3::new(&source, &prior, name, true, false)
            .await
            .unwrap()
            .persist()
            .is_err());
        assert_eq!(std::fs::read(&prior).unwrap(), b"keep");
        PreparedMp3::new(&source, &prior, name, true, true)
            .await
            .unwrap()
            .persist()
            .unwrap();
        assert_eq!(std::fs::read(&prior).unwrap(), b"audio");
    }

    #[tokio::test]
    async fn save_audio_still_copies_to_a_different_path() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("orig.mp3");
        std::fs::write(&src, b"audio").unwrap();
        let dest = dir.path().join("copy.mp3");
        export_audio_mp3(&src, &dest).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"audio");
    }
}
