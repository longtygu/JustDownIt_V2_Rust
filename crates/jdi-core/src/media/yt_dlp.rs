use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex as AsyncMutex;
use url::Url;
use uuid::Uuid;

use crate::media::embedded_resolver::EmbeddedMediaStreamResolver;
use crate::media::parser::{MediaFormatOption, MediaInfo, MediaProgressUpdate, YtDlpParser};
use crate::media::sponsorblock::SponsorBlockMode;
use crate::media::updater::{ManagedToolId, MediaToolUpdaterService};
use crate::protocols::mirror_pool::{normalize_ascii_referer, DEFAULT_BROWSER_USER_AGENT};
use crate::{ActivityLog, CoreError, Result};

const ALLOWED_AUDIO_FORMATS: &[&str] = &["mp3", "flac", "m4a", "wav", "ogg", "opus", "aac"];

/// Ephemeral Netscape cookie file with `0600` Unix permissions and exclusive `create_new` creation
/// that securely zeroizes its full length in-place and removes itself on drop so session cookies
/// never leak into OS process CLI arguments or persist on disk.
pub struct EphemeralCookieFile {
    path: PathBuf,
}

impl EphemeralCookieFile {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for EphemeralCookieFile {
    fn drop(&mut self) {
        if let Ok(meta) = std::fs::metadata(&self.path) {
            let total = meta.len();
            if total > 0 {
                if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&self.path) {
                    if f.seek(SeekFrom::Start(0)).is_ok() {
                        let zeros = [0u8; 64 * 1024];
                        let mut remaining = total;
                        while remaining > 0 {
                            let chunk = remaining.min(zeros.len() as u64) as usize;
                            if f.write_all(&zeros[..chunk]).is_err() {
                                break;
                            }
                            remaining -= chunk as u64;
                        }
                        let _ = f.sync_all();
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn write_ephemeral_cookie_file(
    dir: &Path,
    page_url: &str,
    raw_cookie_header: &str,
) -> Result<EphemeralCookieFile> {
    let host = Url::parse(page_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_else(|| "localhost".to_string());
    let domain = if host.starts_with('.') {
        host
    } else {
        format!(".{host}")
    };
    let secure = page_url.to_ascii_lowercase().starts_with("https://");

    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }

    let path = dir.join(format!(".jdi_cookies_{}.txt", Uuid::new_v4().simple()));

    let mut content = String::from("# Netscape HTTP Cookie File\n");
    for pair in raw_cookie_header.split(';') {
        let trimmed = pair.trim();
        if let Some((name, value)) = trimmed.split_once('=') {
            let k = name.trim();
            let v = value.trim();
            if !k.is_empty() && !k.contains(['\r', '\n', '\t']) && !v.contains(['\r', '\n', '\t']) {
                content.push_str(&format!(
                    "{domain}\tTRUE\t/\t{}\t0\t{k}\t{v}\n",
                    if secure { "TRUE" } else { "FALSE" }
                ));
            }
        }
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&path)?;
    let write_res = f.write_all(content.as_bytes()).and_then(|_| f.sync_all());

    let mut raw_bytes = content.into_bytes();
    raw_bytes.fill(0);

    if let Err(e) = write_res {
        drop(f);
        let _ = std::fs::remove_file(&path);
        return Err(CoreError::Io(e));
    }

    Ok(EphemeralCookieFile { path })
}

#[derive(Debug, Clone, Default)]
pub struct YtDlpDownloadRequest {
    pub url: String,
    pub format_id: String,
    pub output_template: String,
    pub ffmpeg_location: Option<PathBuf>,
    pub cookie_file: Option<PathBuf>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    /// Native audio extraction format (`mp3`, `flac`, `m4a`, `opus`, `ogg`, `wav`).
    pub audio_extract_format: Option<String>,
    /// Target audio bitrate in kbps when extracting lossy audio (e.g. `128`, `192`, `320`).
    pub audio_bitrate_kbps: Option<u32>,
    pub is_audio_only: bool,
    pub embed_subtitles: bool,
    pub subtitle_languages: Option<String>,
    pub sponsorblock_mode: SponsorBlockMode,
    /// When enabled (e.g. after HLS HTTP 400 retry), uses native HLS downloader without strict headers.
    pub hls_resilient_fallback: bool,
    /// Optional yt-dlp `--extractor-args` override (e.g. `youtube:player_client=android_vr,tv_embedded,web`).
    pub extractor_args: Option<String>,
    /// Number of concurrent HLS/DASH fragments synced with the active 5 Performance Modes (`None` -> `8`).
    pub concurrent_fragments: Option<u8>,
}

/// Outcome returned after a `yt-dlp` download completes, capturing the real resolved file path
/// on disk (after merging / audio extraction) so DB `final_path` and `filename` always match disk.
#[derive(Debug, Clone, Default)]
pub struct MediaDownloadOutcome {
    pub final_path: Option<PathBuf>,
    pub total_bytes: i64,
}

/// Parses yt-dlp stdout lines to extract the real output file path on disk (V1 parity).
pub fn try_extract_destination_path(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    for prefix in [
        "[download] Destination:",
        "[ExtractAudio] Destination:",
        "[VideoConvertor] Converting video from ",
        "[FixupM3u8] Fixing MPEG-TS in MP4 container of ",
        "[FixupM4a] Correcting container of ",
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let clean = rest.trim().trim_matches('"').trim_matches('\'');
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("[Merger] Merging formats into ") {
        let clean = rest.trim().trim_matches('"').trim_matches('\'');
        if !clean.is_empty() {
            return Some(clean.to_string());
        }
    }
    if let Some(rest) = trimmed.strip_prefix("[VideoRemuxer] Remuxing video from ") {
        if let Some((_, dst)) = rest.rsplit_once(" to ") {
            let clean = dst.trim().trim_matches('"').trim_matches('\'');
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("[download] ") {
        if let Some(path_part) = rest.strip_suffix(" has already been downloaded") {
            let clean = path_part.trim().trim_matches('"').trim_matches('\'');
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    None
}

pub fn is_direct_playlist_url(url: &str) -> bool {
    let Ok(uri) = Url::parse(url.trim()) else {
        let lower = url.to_ascii_lowercase();
        return lower.contains(".m3u8") || lower.contains(".mpd");
    };
    let path = uri.path().to_ascii_lowercase();
    path.ends_with(".m3u8")
        || path.ends_with(".mpd")
        || path.contains(".m3u8")
        || path.contains(".mpd")
}

/// Returns true when a Media URL is a direct progressive video/audio file (e.g. `.mp4`, `.mkv`,
/// `.mp3`, `.flac`) without `yt-dlp`-only post-processing directives (audio transcode, SponsorBlock,
/// subtitles), making it eligible for Hybrid Rust multi-segment HTTP offload (up to 48 connections).
pub fn is_direct_progressive_media_candidate(url: &str, format_directive: &str) -> bool {
    let lower_dir = format_directive.to_ascii_lowercase();
    if lower_dir.contains("|audio=")
        || lower_dir.contains("|abr=")
        || lower_dir.contains("|sb=mark")
        || lower_dir.contains("|sb=remove")
        || lower_dir.contains("|subs=")
    {
        return false;
    }
    if is_direct_playlist_url(url) {
        return false;
    }
    let Ok(uri) = Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(uri.scheme(), "http" | "https") {
        return false;
    }
    let host = uri.host_str().unwrap_or_default().to_ascii_lowercase();
    // Never treat dedicated video platform watch pages as raw progressive files.
    if host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtu.be"
        || host.ends_with(".youtu.be")
        || host == "bilibili.com"
        || host.ends_with(".bilibili.com")
        || host == "tiktok.com"
        || host.ends_with(".tiktok.com")
        || host == "soundcloud.com"
        || host.ends_with(".soundcloud.com")
    {
        return false;
    }

    let path = uri.path().to_ascii_lowercase();
    const DIRECT_MEDIA_EXTS: &[&str] = &[
        ".mp4", ".mkv", ".webm", ".mov", ".avi", ".m4v", ".mp3", ".flac", ".m4a", ".wav", ".ogg",
        ".aac", ".opus",
    ];
    if DIRECT_MEDIA_EXTS.iter().any(|ext| path.ends_with(ext)) {
        return true;
    }

    let full_lower = url.to_ascii_lowercase();
    full_lower.contains("mime_type=video_mp4")
        || full_lower.contains("/video/tos/")
        || host.ends_with(".fbcdn.net")
        || host.ends_with(".cdninstagram.com")
}

pub fn is_audio_platform_or_file_url(url: &str) -> bool {
    let Ok(uri) = Url::parse(url.trim()) else {
        return false;
    };
    let path = uri.path().to_ascii_lowercase();
    if [
        ".mp3", ".m4a", ".flac", ".ogg", ".oga", ".opus", ".wav", ".aac", ".wma", ".aiff", ".alac",
        ".weba",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
    {
        return true;
    }
    if path.contains("/video-clip/") {
        return false;
    }
    let host = uri.host_str().unwrap_or_default().to_ascii_lowercase();
    const AUDIO_HOSTS: &[&str] = &[
        "soundcloud.com",
        "sndcdn.com",
        "spotify.com",
        "zingmp3.vn",
        "nhaccuatui.com",
        "bandcamp.com",
        "mixcloud.com",
        "audiomack.com",
        "chiasenhac.vn",
        "music.163.com",
        "y.qq.com",
        "podcasts.apple.com",
    ];
    AUDIO_HOSTS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

pub fn is_audio_only_format_id(format_id: &str) -> bool {
    let raw = format_id.trim().to_ascii_lowercase();
    if raw.is_empty() {
        return false;
    }
    if matches!(
        raw.as_str(),
        "bestaudio" | "audio" | "mp3" | "m4a" | "flac" | "opus" | "ogg" | "wav" | "aac"
    ) {
        return true;
    }
    raw.starts_with("hls_mp3")
        || raw.starts_with("http_mp3")
        || raw.starts_with("hls_aac")
        || raw.starts_with("http_aac")
        || raw.starts_with("hls_opus")
        || raw.starts_with("http_opus")
        || raw.starts_with("audio_")
        || raw.contains("audio_only")
        || (raw.contains("bestaudio") && !raw.contains("bestvideo") && !raw.contains('+'))
}

pub fn try_resolve_native_audio_extension(format_id: &str) -> Option<&'static str> {
    let raw = format_id.trim().to_ascii_lowercase();
    if raw.is_empty() {
        return None;
    }
    if raw.contains("flac") {
        Some("flac")
    } else if raw.contains("mp3") {
        Some("mp3")
    } else if raw.contains("opus") {
        Some("opus")
    } else if raw.contains("m4a") || raw.contains("aac") {
        Some("m4a")
    } else if raw.contains("ogg") || raw.contains("vorbis") {
        Some("ogg")
    } else if raw.contains("wav") {
        Some("wav")
    } else {
        None
    }
}

pub fn is_youtube_url(url: &str) -> bool {
    let Ok(uri) = Url::parse(url.trim()) else {
        let lower = url.to_ascii_lowercase();
        return lower.contains("youtube.com") || lower.contains("youtu.be");
    };
    let host = uri.host_str().unwrap_or_default().to_ascii_lowercase();
    host == "youtu.be"
        || host.ends_with(".youtu.be")
        || host == "youtube.com"
        || host.ends_with(".youtube.com")
}

/// Validates that a media URL is a well-formed `http://` or `https://` URL without control
/// characters or CLI-flag-like prefixes, and applies canonicalization.
pub fn validate_media_http_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 8192
        || trimmed.starts_with('-')
        || trimmed.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidArgument(
            "invalid media URL (empty, oversized, flag-like, or contains control characters)"
                .into(),
        ));
    }
    let canonical = canonicalize_media_url(trimmed);
    let parsed = Url::parse(&canonical)
        .map_err(|e| CoreError::InvalidArgument(format!("invalid media URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(CoreError::Security(format!(
            "media downloader only allows http/https URLs, got '{}'",
            parsed.scheme()
        )));
    }
    if parsed.host_str().is_none_or(|h| h.is_empty()) {
        return Err(CoreError::InvalidArgument(
            "media URL is missing a valid host".into(),
        ));
    }
    Ok(canonical)
}

/// Ported 1:1 from V1 `YtDlpMediaEngine.CanonicalizeMediaUrl`: cleans Bilibili tracking query
/// parameters (preserving `p=`) and normalizes Douyin `modal_id` URLs while preserving signed
/// CDN query strings verbatim.
pub fn canonicalize_media_url(url: &str) -> String {
    let trimmed = url.trim();
    let Ok(mut uri) = Url::parse(trimmed) else {
        return trimmed.to_string();
    };
    let host = uri.host_str().unwrap_or_default().to_ascii_lowercase();
    if (host == "bilibili.com" || host.ends_with(".bilibili.com"))
        && uri.path().to_ascii_lowercase().contains("/video/")
    {
        let part_val = uri
            .query_pairs()
            .find(|(k, _)| k.eq_ignore_ascii_case("p"))
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
        uri.set_query(part_val.as_deref().map(|p| format!("p={p}")).as_deref());
        uri.set_fragment(None);
        return uri.to_string();
    }
    if host == "douyin.com" || host.ends_with(".douyin.com") {
        let modal_id = uri
            .query_pairs()
            .find(|(k, _)| k.eq_ignore_ascii_case("modal_id"))
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| (15..=22).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit()));
        if let Some(id) = modal_id {
            return format!("https://www.douyin.com/video/{id}");
        }
    }
    // Preserve exact pre-signed ASCII query strings without re-encoding.
    if trimmed.bytes().all(|b| b > 0x20 && b < 0x7F) {
        trimmed.to_string()
    } else {
        uri.to_string()
    }
}

/// Ported 1:1 from V1 `YtDlpMediaEngine.ResolveDefaultReferer` (20+ platforms).
pub fn resolve_default_referer(url: &str) -> Option<&'static str> {
    let uri = Url::parse(url.trim()).ok()?;
    let host = uri.host_str()?.to_ascii_lowercase();
    let matches_dom = |dom: &str| host == dom || host.ends_with(&format!(".{dom}"));

    if matches_dom("bilibili.com") || host == "b23.tv" {
        Some("https://www.bilibili.com/")
    } else if matches_dom("bilibili.tv") {
        Some("https://www.bilibili.tv/")
    } else if matches_dom("iqiyi.com") {
        Some("https://www.iqiyi.com/")
    } else if matches_dom("iq.com") {
        Some("https://www.iq.com/")
    } else if matches_dom("youku.com") {
        Some("https://v.youku.com/")
    } else if matches_dom("v.qq.com") {
        Some("https://v.qq.com/")
    } else if matches_dom("wetv.vip") {
        Some("https://wetv.vip/")
    } else if matches_dom("mgtv.com") {
        Some("https://www.mgtv.com/")
    } else if matches_dom("acfun.cn") {
        Some("https://www.acfun.cn/")
    } else if matches_dom("sohu.com") {
        Some("https://tv.sohu.com/")
    } else if matches_dom("viki.com") {
        Some("https://www.viki.com/")
    } else if matches_dom("douyin.com") {
        Some("https://www.douyin.com/")
    } else if matches_dom("xiaohongshu.com") {
        Some("https://www.xiaohongshu.com/")
    } else if matches_dom("soundcloud.com") {
        Some("https://soundcloud.com/")
    } else if matches_dom("zingmp3.vn") {
        Some("https://zingmp3.vn/")
    } else if matches_dom("nhaccuatui.com") {
        Some("https://www.nhaccuatui.com/")
    } else if matches_dom("bandcamp.com") {
        Some("https://bandcamp.com/")
    } else if matches_dom("mixcloud.com") {
        Some("https://www.mixcloud.com/")
    } else if matches_dom("audiomack.com") {
        Some("https://audiomack.com/")
    } else if host == "music.163.com" {
        Some("https://music.163.com/")
    } else if host == "y.qq.com" {
        Some("https://y.qq.com/")
    } else {
        None
    }
}

pub fn try_get_origin_referer(url: &str) -> Option<String> {
    let uri = Url::parse(url.trim()).ok()?;
    if !matches!(uri.scheme(), "http" | "https") {
        return None;
    }
    let host = uri.host_str()?;
    match uri.port() {
        Some(p) => Some(format!("{}://{}:{p}/", uri.scheme(), host)),
        None => Some(format!("{}://{host}/", uri.scheme())),
    }
}

/// Backwards-compatible format normalizer for generic presets (`picker`, `auto`, empty, `embedded-*`).
pub fn normalize_yt_dlp_format_id(raw: &str, is_audio_only: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("picker")
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.to_ascii_lowercase().starts_with("embedded-")
    {
        if is_audio_only {
            "bestaudio/best".to_string()
        } else {
            "bestvideo*+bestaudio/best".to_string()
        }
    } else {
        trimmed.to_string()
    }
}

fn sanitize_format_token(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '-' | '_' | '.' | ',' | '+' | '/' | '*' | '[' | ']' | '=' | '<' | '>'
                )
        })
        .collect()
}

/// Smart FFmpeg-aware and audio-platform-aware `yt-dlp -f` selector (V1 parity + V2 presets):
/// - Audio platforms/formats never merge into video containers.
/// - Presets (`best`, `2160p`/`4k`, `1440p`/`2k`, `1080p`, `720p`, `480p`, `360p`, `embedded-*`)
///   adapt cleanly based on `has_ffmpeg` (progressive `best[ext=mp4]/best` fallback when FFmpeg is absent).
/// - Single DASH video format IDs (e.g. `137`, `313`) automatically merge `+bestaudio` when FFmpeg
///   is available so users never receive a mute video!
pub fn resolve_yt_dlp_format_selector(
    raw: &str,
    is_audio_only: bool,
    has_ffmpeg: bool,
    url: &str,
) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let is_audio_target =
        is_audio_only || is_audio_platform_or_file_url(url) || is_audio_only_format_id(trimmed);

    if is_audio_target {
        let fallback_audio =
            "bestaudio[ext=mp3]/bestaudio[ext=m4a]/bestaudio[ext=opus]/bestaudio/best";
        let is_generic = trimmed.is_empty()
            || matches!(
                lower.as_str(),
                "best"
                    | "picker"
                    | "auto"
                    | "bestaudio"
                    | "bestaudio/best"
                    | "audio"
                    | "mp3"
                    | "m4a"
                    | "flac"
                    | "opus"
                    | "ogg"
                    | "wav"
                    | "aac"
                    | "2160p"
                    | "4k"
                    | "1440p"
                    | "2k"
                    | "1080p"
                    | "720p"
                    | "480p"
                    | "360p"
            )
            || lower.starts_with("embedded-")
            || lower.starts_with("direct-");
        if is_generic {
            return fallback_audio.to_string();
        }
        if trimmed.contains('/') || trimmed.contains('+') {
            return sanitize_format_token(trimmed);
        }
        let tok = sanitize_format_token(trimmed);
        return if tok.is_empty() {
            fallback_audio.to_string()
        } else {
            format!("{tok}/{fallback_audio}")
        };
    }

    if trimmed.is_empty()
        || matches!(lower.as_str(), "best" | "picker" | "auto")
        || lower.starts_with("embedded-")
        || lower.starts_with("direct-")
    {
        return if has_ffmpeg {
            "bestvideo*+bestaudio/best".to_string()
        } else {
            "best[ext=mp4]/best".to_string()
        };
    }

    let height_preset = match lower.as_str() {
        "2160p" | "4k" => Some(2160),
        "1440p" | "2k" => Some(1440),
        "1080p" => Some(1080),
        "720p" => Some(720),
        "480p" => Some(480),
        "360p" => Some(360),
        _ => None,
    };
    if let Some(h) = height_preset {
        return if has_ffmpeg {
            format!("bestvideo*[height<={h}]+bestaudio/best[height<={h}]/best")
        } else {
            format!("best[height<={h}][ext=mp4]/best[height<={h}]/best")
        };
    }

    // Already an explicit compound selector (e.g. `137+140` or `bestvideo+bestaudio/best`).
    if trimmed.contains('+') || trimmed.contains('/') {
        if !has_ffmpeg && trimmed.contains('+') {
            // Avoid guaranteed yt-dlp abort when FFmpeg is absent.
            return "best[ext=mp4]/best".to_string();
        }
        return sanitize_format_token(trimmed);
    }

    // Single specific stream ID picked from Inspect list (e.g. YouTube `137` 1080p video-only):
    // auto-merge with `bestaudio` when FFmpeg is present so video is never mute.
    let tok = sanitize_format_token(trimmed);
    if tok.is_empty() {
        if has_ffmpeg {
            "bestvideo*+bestaudio/best".to_string()
        } else {
            "best[ext=mp4]/best".to_string()
        }
    } else if has_ffmpeg {
        format!("{tok}+bestaudio/{tok}/best")
    } else {
        format!("{tok}/best[ext=mp4]/best")
    }
}

/// Ported 1:1 from V1 `YtDlpMediaEngine.ExtractCleanErrorMessage`.
pub fn extract_clean_yt_dlp_error(stderr: &str, status_desc: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let error_lines: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.len() >= 6 && l[..6].eq_ignore_ascii_case("ERROR:"))
        .collect();

    if !error_lines.is_empty() {
        let combined = error_lines
            .into_iter()
            .take(2)
            .collect::<Vec<_>>()
            .join(" | ");
        let lower = combined.to_ascii_lowercase();
        if lower.contains("drm") {
            return format!(
                "{combined} — Nội dung này được bảo vệ bản quyền DRM (Widevine/PlayReady) nên không thể trích xuất trực tiếp."
            );
        }
        if lower.contains("facebook.com/login.php") {
            return format!(
                "{combined} — Gợi ý: Facebook yêu cầu phiên đăng nhập cho Story/video riêng tư. Hãy dùng Extension JustDownIt để bắt luồng MP4 trực tiếp."
            );
        }
        return combined;
    }

    if let Some(last) = lines.last() {
        format!("{last} ({status_desc})")
    } else {
        format!("yt-dlp exited with {status_desc}")
    }
}

fn find_binary_in_path(bin_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(bin_name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn find_companion_deno(yt_dlp_path: &Path, install_dir: Option<&Path>) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) { "deno.exe" } else { "deno" };
    if let Some(dir) = yt_dlp_path.parent() {
        let local = dir.join(bin_name);
        if local.is_file() {
            return Some(local);
        }
    }
    if let Some(idir) = install_dir {
        let sub = idir.join("bin").join(bin_name);
        if sub.is_file() {
            return Some(sub);
        }
        let root = idir.join(bin_name);
        if root.is_file() {
            return Some(root);
        }
    }
    find_binary_in_path(bin_name)
}

fn apply_yt_dlp_process_env(cmd: &mut Command, yt_dlp_path: &Path, ffmpeg_path: Option<&Path>) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");

    let cur_path = std::env::var_os("PATH").unwrap_or_default();
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(bin_dir) = yt_dlp_path.parent() {
        paths.push(bin_dir.to_path_buf());
    }
    if let Some(ff_dir) = ffmpeg_path.and_then(|p| if p.is_file() { p.parent() } else { Some(p) }) {
        if !paths.iter().any(|p| p == ff_dir) {
            paths.push(ff_dir.to_path_buf());
        }
    }
    paths.extend(std::env::split_paths(&cur_path));
    if let Ok(joined) = std::env::join_paths(paths) {
        cmd.env("PATH", joined);
    }
}

async fn kill_process_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    {
        if let Some(pid) = child.id() {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut tk = Command::new("taskkill");
            tk.args(["/F", "/T", "/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = tokio::time::timeout(Duration::from_secs(3), tk.output()).await;
        }
    }
    let _ = child.kill().await;
}

pub fn build_yt_dlp_args(req: &YtDlpDownloadRequest) -> Vec<String> {
    let has_ffmpeg = req.ffmpeg_location.is_some();
    let is_audio_platform = is_audio_platform_or_file_url(&req.url);
    let is_audio_id = is_audio_only_format_id(&req.format_id);
    let is_audio =
        req.is_audio_only || req.audio_extract_format.is_some() || is_audio_platform || is_audio_id;

    let effective_fmt =
        resolve_yt_dlp_format_selector(&req.format_id, is_audio, has_ffmpeg, &req.url);
    let fragments = req
        .concurrent_fragments
        .unwrap_or(8)
        .clamp(1, 32)
        .to_string();

    let mut args = vec![
        "--encoding".to_string(),
        "utf-8".to_string(),
        "--newline".to_string(),
        "--no-playlist".to_string(),
        "--continue".to_string(),
        "--part".to_string(),
        "--concurrent-fragments".to_string(),
        fragments,
        "--fragment-retries".to_string(),
        "10".to_string(),
        "--retries".to_string(),
        "10".to_string(),
        "-f".to_string(),
        effective_fmt,
        "-o".to_string(),
        req.output_template.clone(),
    ];

    if let Some(ffmpeg) = &req.ffmpeg_location {
        // Pass directory when ffmpeg is a file path so yt-dlp finds both ffmpeg and ffprobe.
        let ffmpeg_loc = if ffmpeg.is_file() {
            ffmpeg.parent().unwrap_or(ffmpeg)
        } else {
            ffmpeg.as_path()
        };
        args.push("--ffmpeg-location".to_string());
        args.push(ffmpeg_loc.to_string_lossy().into_owned());

        if !is_audio {
            // Lossless compatible muxing: writes .mp4 whenever codecs fit, falls back cleanly to .mkv.
            args.push("--merge-output-format".to_string());
            args.push("mp4/mkv".to_string());
        }

        let deno_name = if cfg!(windows) { "deno.exe" } else { "deno" };
        let deno_path = ffmpeg_loc.join(deno_name);
        if deno_path.is_file() {
            args.push("--js-runtimes".to_string());
            args.push(format!("deno:{}", deno_path.to_string_lossy()));
        }
    }

    if let Some(ext_args) = req
        .extractor_args
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("--extractor-args".to_string());
        args.push(ext_args.to_string());
    }

    if let Some(audio_fmt) = req
        .audio_extract_format
        .as_deref()
        .map(str::trim)
        .map(|s| s.trim_start_matches('.'))
        .filter(|s| !s.is_empty())
    {
        let fmt_lower = audio_fmt.to_ascii_lowercase();
        if ALLOWED_AUDIO_FORMATS.contains(&fmt_lower.as_str()) {
            let quality_arg = match req.audio_bitrate_kbps {
                Some(kbps) if !matches!(fmt_lower.as_str(), "flac" | "wav") => {
                    format!("{}K", kbps.clamp(32, 1411))
                }
                _ => "0".to_string(),
            };
            args.push("-x".to_string());
            args.push("--audio-format".to_string());
            args.push(fmt_lower);
            args.push("--audio-quality".to_string());
            args.push(quality_arg);
        }
    } else if is_audio && has_ffmpeg {
        let target_ext = try_resolve_native_audio_extension(&req.format_id).unwrap_or("mp3");
        let quality_arg = match req.audio_bitrate_kbps {
            Some(kbps) if !matches!(target_ext, "flac" | "wav") => {
                format!("{}K", kbps.clamp(32, 1411))
            }
            _ => "0".to_string(),
        };
        args.push("-x".to_string());
        args.push("--audio-format".to_string());
        args.push(target_ext.to_string());
        args.push("--audio-quality".to_string());
        args.push(quality_arg);
    }

    if req.embed_subtitles {
        args.push("--write-subs".to_string());
        args.push("--embed-subs".to_string());
        if let Some(langs) = req
            .subtitle_languages
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            args.push("--sub-langs".to_string());
            args.push(langs.to_string());
        }
    }

    args.extend(req.sponsorblock_mode.yt_dlp_args());

    if req.hls_resilient_fallback {
        args.push("--hls-prefer-native".to_string());
        args.push("--add-header".to_string());
        args.push("Accept:*/*".to_string());
    }

    if let Some(cookies) = &req.cookie_file {
        args.push("--cookies".to_string());
        args.push(cookies.to_string_lossy().into_owned());
    }
    if !req.hls_resilient_fallback {
        if let Some(referer) = req
            .referer
            .as_deref()
            .and_then(normalize_ascii_referer)
            .or_else(|| resolve_default_referer(&req.url).map(ToOwned::to_owned))
        {
            args.push("--referer".to_string());
            args.push(referer);
        }
        let ua = req
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .unwrap_or(DEFAULT_BROWSER_USER_AGENT);
        args.push("--user-agent".to_string());
        args.push(ua.to_string());
    }

    args.push("--".to_string());
    args.push(req.url.clone());
    args
}

#[derive(Clone, PartialEq, Eq)]
struct ProbeProfile {
    use_cookies: bool,
    referer: Option<String>,
    user_agent: Option<String>,
    extractor_args: Option<String>,
    accept_any_media: bool,
}

fn build_probe_profiles(
    validated_url: &str,
    has_cookies: bool,
    referer: Option<&str>,
    user_agent: Option<&str>,
) -> Vec<ProbeProfile> {
    let mut profiles: Vec<ProbeProfile> = Vec::new();
    let is_yt = is_youtube_url(validated_url);
    let is_playlist = is_direct_playlist_url(validated_url);

    let norm_ref = referer
        .and_then(normalize_ascii_referer)
        .or_else(|| resolve_default_referer(validated_url).map(ToOwned::to_owned));
    let origin_ref = norm_ref.as_deref().and_then(try_get_origin_referer);
    let stream_origin = try_get_origin_referer(validated_url);
    let effective_ua = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .unwrap_or(DEFAULT_BROWSER_USER_AGENT)
        .to_string();

    let mut push_unique = |p: ProbeProfile| {
        if !profiles.contains(&p) {
            profiles.push(p);
        }
    };

    if is_yt {
        push_unique(ProbeProfile {
            use_cookies: false,
            referer: norm_ref.clone(),
            user_agent: Some(effective_ua.clone()),
            extractor_args: None,
            accept_any_media: false,
        });
        push_unique(ProbeProfile {
            use_cookies: false,
            referer: norm_ref.clone(),
            user_agent: Some(effective_ua.clone()),
            extractor_args: Some("youtube:player_client=android_vr,tv_embedded,web".to_string()),
            accept_any_media: false,
        });
        if has_cookies {
            push_unique(ProbeProfile {
                use_cookies: true,
                referer: norm_ref,
                user_agent: Some(effective_ua),
                extractor_args: None,
                accept_any_media: false,
            });
        }
        return profiles;
    }

    if is_playlist {
        push_unique(ProbeProfile {
            use_cookies: false,
            referer: origin_ref.clone(),
            user_agent: Some(effective_ua.clone()),
            extractor_args: None,
            accept_any_media: true,
        });
        if norm_ref != origin_ref || has_cookies {
            push_unique(ProbeProfile {
                use_cookies: has_cookies,
                referer: norm_ref,
                user_agent: Some(effective_ua.clone()),
                extractor_args: None,
                accept_any_media: true,
            });
        }
        push_unique(ProbeProfile {
            use_cookies: false,
            referer: None,
            user_agent: None,
            extractor_args: None,
            accept_any_media: false,
        });
        if stream_origin.is_some() && stream_origin != origin_ref {
            push_unique(ProbeProfile {
                use_cookies: false,
                referer: stream_origin,
                user_agent: Some(effective_ua),
                extractor_args: None,
                accept_any_media: true,
            });
        }
        return profiles;
    }

    if has_cookies {
        push_unique(ProbeProfile {
            use_cookies: true,
            referer: norm_ref.clone(),
            user_agent: Some(effective_ua.clone()),
            extractor_args: None,
            accept_any_media: false,
        });
    }
    push_unique(ProbeProfile {
        use_cookies: false,
        referer: norm_ref.clone(),
        user_agent: Some(effective_ua.clone()),
        extractor_args: None,
        accept_any_media: false,
    });
    if origin_ref != norm_ref {
        push_unique(ProbeProfile {
            use_cookies: false,
            referer: origin_ref,
            user_agent: Some(effective_ua),
            extractor_args: None,
            accept_any_media: false,
        });
    }
    push_unique(ProbeProfile {
        use_cookies: false,
        referer: None,
        user_agent: None,
        extractor_args: None,
        accept_any_media: false,
    });

    profiles
}

pub struct YtDlpMediaEngine {
    yt_dlp_path: PathBuf,
    ffmpeg_path: Option<PathBuf>,
    install_dir: Option<PathBuf>,
    temp_dir: PathBuf,
    tool_updater: Option<Arc<MediaToolUpdaterService>>,
    bootstrap_lock: AsyncMutex<()>,
}

impl YtDlpMediaEngine {
    pub fn new(yt_dlp_path: PathBuf, ffmpeg_path: Option<PathBuf>, temp_dir: PathBuf) -> Self {
        Self {
            yt_dlp_path,
            ffmpeg_path,
            install_dir: None,
            temp_dir,
            tool_updater: None,
            bootstrap_lock: AsyncMutex::new(()),
        }
    }

    pub fn with_updater(
        yt_dlp_path: PathBuf,
        ffmpeg_path: Option<PathBuf>,
        install_dir: Option<PathBuf>,
        temp_dir: PathBuf,
        tool_updater: Arc<MediaToolUpdaterService>,
    ) -> Self {
        Self {
            yt_dlp_path,
            ffmpeg_path,
            install_dir,
            temp_dir,
            tool_updater: Some(tool_updater),
            bootstrap_lock: AsyncMutex::new(()),
        }
    }

    /// Resolves `yt-dlp` across managed `bin/`, `install_dir/bin`, `install_dir`, and system `PATH`.
    pub fn resolve_yt_dlp_executable(&self) -> Option<PathBuf> {
        if self.yt_dlp_path.is_file() {
            return Some(self.yt_dlp_path.clone());
        }
        let bin_name = if cfg!(windows) {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        };
        if let Some(idir) = &self.install_dir {
            let sub = idir.join("bin").join(bin_name);
            if sub.is_file() {
                return Some(sub);
            }
            let root = idir.join(bin_name);
            if root.is_file() {
                return Some(root);
            }
        }
        find_binary_in_path(bin_name)
    }

    /// Resolves `ffmpeg` across managed `bin/`, `yt-dlp` sibling dir, `install_dir`, and system `PATH`.
    pub fn resolve_ffmpeg_executable(&self) -> Option<PathBuf> {
        if let Some(p) = &self.ffmpeg_path {
            if p.is_file() {
                return Some(p.clone());
            }
        }
        let bin_name = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        if let Some(dir) = self.yt_dlp_path.parent() {
            let cand = dir.join(bin_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
        if let Some(idir) = &self.install_dir {
            let sub = idir.join("bin").join(bin_name);
            if sub.is_file() {
                return Some(sub);
            }
            let root = idir.join(bin_name);
            if root.is_file() {
                return Some(root);
            }
        }
        find_binary_in_path(bin_name)
    }

    pub fn is_available(&self) -> bool {
        self.resolve_yt_dlp_executable().is_some()
    }

    pub fn is_ffmpeg_available(&self) -> bool {
        self.resolve_ffmpeg_executable().is_some()
    }

    /// Ensures `yt-dlp` is available, silently auto-bootstrapping with SHA-256 verification
    /// when missing and a `MediaToolUpdaterService` is attached.
    pub async fn ensure_yt_dlp_ready(&self) -> Result<PathBuf> {
        if let Some(path) = self.resolve_yt_dlp_executable() {
            return Ok(path);
        }
        let _guard = self.bootstrap_lock.lock().await;
        if let Some(path) = self.resolve_yt_dlp_executable() {
            return Ok(path);
        }
        if let Some(updater) = &self.tool_updater {
            ActivityLog::record(
                "INFO",
                "Media",
                "yt-dlp not found locally; auto-bootstrapping official SHA-256 verified yt-dlp...",
            );
            let installed = updater.update_yt_dlp().await?;
            ActivityLog::record(
                "INFO",
                "Media",
                &format!("Auto-bootstrapped yt-dlp at {}", installed.display()),
            );
            return Ok(installed);
        }
        Err(CoreError::NotFound(format!(
            "yt-dlp not found at {} (and not found in PATH)",
            self.yt_dlp_path.display()
        )))
    }

    /// Ensures `FFmpeg` is available when required (1080p+/4K merge or audio extraction).
    /// Returns `None` gracefully if auto-bootstrap fails so callers can fall back to progressive MP4.
    pub async fn ensure_ffmpeg_if_needed(&self, needs_ffmpeg: bool) -> Option<PathBuf> {
        if let Some(path) = self.resolve_ffmpeg_executable() {
            return Some(path);
        }
        if !needs_ffmpeg {
            return None;
        }
        let _guard = self.bootstrap_lock.lock().await;
        if let Some(path) = self.resolve_ffmpeg_executable() {
            return Some(path);
        }
        if let Some(updater) = &self.tool_updater {
            ActivityLog::record(
                "INFO",
                "Media",
                "FFmpeg needed for high-res merge/audio extraction; auto-bootstrapping FFmpeg...",
            );
            match updater.install_tool(ManagedToolId::Ffmpeg).await {
                Ok(path) => {
                    ActivityLog::record(
                        "INFO",
                        "Media",
                        &format!("Auto-bootstrapped FFmpeg at {}", path.display()),
                    );
                    return Some(path);
                }
                Err(e) => {
                    ActivityLog::record(
                        "WARN",
                        "Media",
                        &format!("Auto-bootstrap FFmpeg failed ({e}); falling back to progressive MP4 mode"),
                    );
                }
            }
        }
        None
    }

    pub async fn probe_formats(&self, url: &str, raw_cookies: Option<&str>) -> Result<MediaInfo> {
        self.probe_formats_with_context(url, raw_cookies, None, None)
            .await
    }

    pub async fn probe_formats_with_context(
        &self,
        url: &str,
        raw_cookies: Option<&str>,
        referer: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<MediaInfo> {
        let validated_url = validate_media_http_url(url)?;

        // Fast-path direct audio file URLs (.mp3, .flac, .wav, .m4a, .aac, .ogg, .opus, .wma, .weba)
        // so users can inspect & download audio files even without yt-dlp or on custom audio hosts.
        if let Some(direct_audio_info) =
            try_probe_direct_audio_url(&validated_url, raw_cookies, referer, user_agent).await
        {
            return Ok(direct_audio_info);
        }

        let yt_dlp_bin = self.ensure_yt_dlp_ready().await?;
        let ffmpeg_bin = self.resolve_ffmpeg_executable();

        let cookie_guard = match raw_cookies.filter(|s| !s.trim().is_empty()) {
            Some(c) => Some(write_ephemeral_cookie_file(
                &self.temp_dir,
                &validated_url,
                c,
            )?),
            None => None,
        };

        let deno_path = find_companion_deno(&yt_dlp_bin, self.install_dir.as_deref());
        let profiles =
            build_probe_profiles(&validated_url, cookie_guard.is_some(), referer, user_agent);

        let mut last_err_msg = String::new();
        for (idx, profile) in profiles.iter().enumerate() {
            let (ok, stdout, stderr, status_desc) = run_yt_dlp_probe_once(
                &yt_dlp_bin,
                ffmpeg_bin.as_deref(),
                deno_path.as_deref(),
                &validated_url,
                if profile.use_cookies {
                    cookie_guard.as_ref().map(|c| c.path())
                } else {
                    None
                },
                profile.referer.as_deref(),
                profile.user_agent.as_deref(),
                profile.extractor_args.as_deref(),
                profile.accept_any_media,
            )
            .await?;

            if ok && !stdout.trim().is_empty() {
                if let Ok(mut info) = YtDlpParser::parse_info_json(&stdout, &validated_url) {
                    if !info.formats.is_empty() || idx + 1 == profiles.len() {
                        info.resolved_referer = profile.referer.clone();
                        return Ok(info);
                    }
                    last_err_msg =
                        "No downloadable formats found in this client profile.".to_string();
                    continue;
                }
            }
            last_err_msg = extract_clean_yt_dlp_error(&stderr, &status_desc);
        }

        // V1 fallback: resolve embedded HLS/DASH/video/audio streams from generic streaming pages
        // AND probe the resolved stream with yt-dlp so users get real quality options (never fake "embedded-0").
        if EmbeddedMediaStreamResolver::should_attempt_fallback(&validated_url) {
            if let Some(resolved) = EmbeddedMediaStreamResolver::resolve(
                &validated_url,
                raw_cookies,
                referer,
                user_agent,
            )
            .await
            {
                let effective_ua = user_agent
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                    .unwrap_or(DEFAULT_BROWSER_USER_AGENT);

                // If the page exposes multiple direct audio/video tracks (e.g. podcast/music album)
                // and the top candidate isn't HLS/DASH, return ALL discovered tracks right away so
                // probing track #1 with yt-dlp doesn't hide tracks #2..N!
                let top_is_playlist = resolved
                    .candidates
                    .first()
                    .is_some_and(|c| matches!(c.stream_kind.as_str(), "hls" | "dash"));
                let direct_tracks: Vec<_> = resolved
                    .candidates
                    .iter()
                    .filter(|x| matches!(x.stream_kind.as_str(), "audio" | "video"))
                    .take(25)
                    .collect();
                if !top_is_playlist && direct_tracks.len() >= 2 {
                    let mut formats = Vec::new();
                    for (i, c) in direct_tracks.iter().enumerate() {
                        let ext = extract_media_ext_from_url(&c.stream_url).unwrap_or_else(|| {
                            if c.stream_kind == "audio" {
                                "mp3".to_string()
                            } else {
                                "mp4".to_string()
                            }
                        });
                        let leaf = extract_leaf_name_from_url(&c.stream_url)
                            .unwrap_or_else(|| format!("track_{}", i + 1));
                        let is_aud = c.stream_kind == "audio";
                        formats.push(MediaFormatOption {
                            format_id: if is_aud {
                                format!("direct-audio-{}", i + 1)
                            } else {
                                format!("direct-video-{}", i + 1)
                            },
                            ext: ext.clone(),
                            height: None,
                            width: None,
                            fps: None,
                            vcodec: if is_aud {
                                None
                            } else {
                                Some("video".to_string())
                            },
                            acodec: Some(ext.clone()),
                            dynamic_range: None,
                            filesize_bytes: None,
                            display_label: format!(
                                "[{}] {} · {}",
                                if is_aud { "AUDIO" } else { "VIDEO" },
                                ext.to_ascii_uppercase(),
                                leaf
                            ),
                            direct_url: Some(c.stream_url.clone()),
                            audio_bitrate_kbps: None,
                        });
                    }
                    let extractor = Url::parse(&validated_url)
                        .ok()
                        .and_then(|u| u.host_str().map(str::to_string));
                    return Ok(MediaInfo {
                        source_url: validated_url,
                        title: resolved
                            .title
                            .clone()
                            .unwrap_or_else(|| "Embedded Media / Audio Tracks".to_string()),
                        uploader: None,
                        duration: None,
                        thumbnail_url: resolved.thumbnail_url.clone(),
                        formats,
                        subtitles: Vec::new(),
                        resolved_stream_url: direct_tracks.first().map(|c| c.stream_url.clone()),
                        resolved_referer: direct_tracks.first().map(|c| c.referer.clone()),
                        extractor,
                    });
                }

                for cand in resolved.candidates.iter().take(3) {
                    let cand_refs: Vec<Option<String>> = {
                        let mut v = Vec::new();
                        if let Some(r) = normalize_ascii_referer(&cand.referer) {
                            v.push(Some(r));
                        }
                        v.push(None);
                        if let Some(so) = try_get_origin_referer(&cand.stream_url) {
                            if !v.iter().any(|x| x.as_deref() == Some(so.as_str())) {
                                v.push(Some(so));
                            }
                        }
                        v
                    };

                    for cand_ref in cand_refs {
                        let (ok, stdout, stderr, status_desc) = run_yt_dlp_probe_once(
                            &yt_dlp_bin,
                            ffmpeg_bin.as_deref(),
                            deno_path.as_deref(),
                            &cand.stream_url,
                            None,
                            cand_ref.as_deref(),
                            cand_ref.as_ref().map(|_| effective_ua),
                            None,
                            cand_ref.is_some(),
                        )
                        .await?;

                        if ok && !stdout.trim().is_empty() {
                            if let Ok(mut info) =
                                YtDlpParser::parse_info_json(&stdout, &validated_url)
                            {
                                if is_generic_stream_title(&info.title) {
                                    if let Some(page_title) = &resolved.title {
                                        info.title = page_title.clone();
                                    }
                                }
                                if info.thumbnail_url.is_none() {
                                    info.thumbnail_url = resolved.thumbnail_url.clone();
                                }
                                info.resolved_stream_url = Some(cand.stream_url.clone());
                                info.resolved_referer = cand_ref;
                                return Ok(info);
                            }
                        } else {
                            last_err_msg = extract_clean_yt_dlp_error(&stderr, &status_desc);
                        }
                    }

                    // If candidate is a direct progressive MP4/MP3/WAV/FLAC stream that yt-dlp probe
                    // couldn't JSON-dump, return ALL discovered direct audio & video tracks on the page
                    // so users can pick and download any scanned audio/video file via multi-segment HTTP!
                    if matches!(cand.stream_kind.as_str(), "video" | "audio") {
                        let mut formats = Vec::new();
                        for (i, c) in resolved
                            .candidates
                            .iter()
                            .filter(|x| matches!(x.stream_kind.as_str(), "audio" | "video"))
                            .take(25)
                            .enumerate()
                        {
                            let ext =
                                extract_media_ext_from_url(&c.stream_url).unwrap_or_else(|| {
                                    if c.stream_kind == "audio" {
                                        "mp3".to_string()
                                    } else {
                                        "mp4".to_string()
                                    }
                                });
                            let leaf = extract_leaf_name_from_url(&c.stream_url)
                                .unwrap_or_else(|| format!("track_{}", i + 1));
                            let is_aud = c.stream_kind == "audio";
                            formats.push(MediaFormatOption {
                                format_id: if is_aud {
                                    format!("direct-audio-{}", i + 1)
                                } else {
                                    format!("direct-video-{}", i + 1)
                                },
                                ext: ext.clone(),
                                height: None,
                                width: None,
                                fps: None,
                                vcodec: if is_aud {
                                    None
                                } else {
                                    Some("video".to_string())
                                },
                                acodec: Some(ext.clone()),
                                dynamic_range: None,
                                filesize_bytes: None,
                                display_label: format!(
                                    "[{}] {} · {}",
                                    if is_aud { "AUDIO" } else { "VIDEO" },
                                    ext.to_ascii_uppercase(),
                                    leaf
                                ),
                                direct_url: Some(c.stream_url.clone()),
                                audio_bitrate_kbps: None,
                            });
                        }
                        let extractor = Url::parse(&validated_url)
                            .ok()
                            .and_then(|u| u.host_str().map(str::to_string));
                        return Ok(MediaInfo {
                            source_url: validated_url,
                            title: resolved
                                .title
                                .clone()
                                .unwrap_or_else(|| "Embedded Media / Audio Stream".to_string()),
                            uploader: None,
                            duration: None,
                            thumbnail_url: resolved.thumbnail_url.clone(),
                            formats,
                            subtitles: Vec::new(),
                            resolved_stream_url: Some(cand.stream_url.clone()),
                            resolved_referer: Some(cand.referer.clone()),
                            extractor,
                        });
                    }
                }
            }
        }

        Err(CoreError::Internal(if last_err_msg.is_empty() {
            "yt-dlp probe failed".to_string()
        } else {
            last_err_msg
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_media<F>(
        &self,
        url: &str,
        format_id: &str,
        output_template: &str,
        raw_cookies: Option<&str>,
        referer: Option<&str>,
        user_agent: Option<&str>,
        on_progress: F,
    ) -> Result<()>
    where
        F: FnMut(MediaProgressUpdate),
    {
        self.download_media_cancellable(
            url,
            format_id,
            output_template,
            raw_cookies,
            referer,
            user_agent,
            None,
            on_progress,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_media_cancellable<F>(
        &self,
        url: &str,
        format_id: &str,
        output_template: &str,
        raw_cookies: Option<&str>,
        referer: Option<&str>,
        user_agent: Option<&str>,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_progress: F,
    ) -> Result<()>
    where
        F: FnMut(MediaProgressUpdate),
    {
        self.download_media_detailed(
            url,
            format_id,
            output_template,
            raw_cookies,
            referer,
            user_agent,
            cancel_flag,
            on_progress,
            |_| {},
        )
        .await
        .map(|_| ())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_media_detailed<F, D>(
        &self,
        url: &str,
        format_id: &str,
        output_template: &str,
        raw_cookies: Option<&str>,
        referer: Option<&str>,
        user_agent: Option<&str>,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_progress: F,
        on_destination: D,
    ) -> Result<MediaDownloadOutcome>
    where
        F: FnMut(MediaProgressUpdate),
        D: FnMut(PathBuf),
    {
        self.download_media_detailed_with_fragments(
            url,
            format_id,
            output_template,
            raw_cookies,
            referer,
            user_agent,
            None,
            cancel_flag,
            on_progress,
            on_destination,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_media_detailed_with_fragments<F, D>(
        &self,
        url: &str,
        format_id: &str,
        output_template: &str,
        raw_cookies: Option<&str>,
        referer: Option<&str>,
        user_agent: Option<&str>,
        concurrent_fragments: Option<u8>,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_progress: F,
        on_destination: D,
    ) -> Result<MediaDownloadOutcome>
    where
        F: FnMut(MediaProgressUpdate),
        D: FnMut(PathBuf),
    {
        let mut audio_extract_format = None;
        let mut audio_bitrate_kbps = None;
        let mut is_audio_only = false;
        let mut clean_format = format_id.trim().to_string();
        let mut sponsorblock_mode = SponsorBlockMode::Off;
        let mut embed_subtitles = false;
        let mut subtitle_languages = None;

        if clean_format.contains('|') {
            let mut parts = clean_format.split('|');
            let base = parts.next().unwrap_or_default().trim().to_string();
            for opt in parts {
                if let Some(af) = opt.strip_prefix("audio=") {
                    if !af.trim().is_empty() {
                        audio_extract_format = Some(af.trim().to_string());
                        is_audio_only = true;
                    }
                } else if let Some(abr) = opt.strip_prefix("abr=") {
                    if let Ok(kbps) = abr.trim().parse::<u32>() {
                        audio_bitrate_kbps = Some(kbps.clamp(32, 1411));
                    }
                } else if let Some(sb) = opt.strip_prefix("sb=") {
                    sponsorblock_mode = match sb.trim() {
                        "mark" => SponsorBlockMode::MarkChapters,
                        "remove" => SponsorBlockMode::Remove,
                        _ => SponsorBlockMode::Off,
                    };
                } else if let Some(subs) = opt.strip_prefix("subs=") {
                    embed_subtitles = true;
                    if !subs.trim().is_empty() {
                        subtitle_languages = Some(subs.trim().to_string());
                    }
                }
            }
            clean_format = base;
        } else if is_audio_only_format_id(&clean_format) || is_audio_platform_or_file_url(url) {
            is_audio_only = true;
        }

        let req = YtDlpDownloadRequest {
            url: canonicalize_media_url(url),
            format_id: clean_format,
            output_template: output_template.to_string(),
            ffmpeg_location: None,
            cookie_file: None,
            referer: referer.map(ToOwned::to_owned),
            user_agent: user_agent.map(ToOwned::to_owned),
            audio_extract_format,
            audio_bitrate_kbps,
            is_audio_only,
            embed_subtitles,
            subtitle_languages,
            sponsorblock_mode,
            hls_resilient_fallback: false,
            extractor_args: None,
            concurrent_fragments,
        };
        self.download_media_request_detailed(
            req,
            raw_cookies,
            cancel_flag,
            on_progress,
            on_destination,
        )
        .await
    }

    pub async fn download_media_request<F>(
        &self,
        req: YtDlpDownloadRequest,
        raw_cookies: Option<&str>,
        on_progress: F,
    ) -> Result<()>
    where
        F: FnMut(MediaProgressUpdate),
    {
        self.download_media_request_cancellable(req, raw_cookies, None, on_progress)
            .await
    }

    pub async fn download_media_request_cancellable<F>(
        &self,
        req: YtDlpDownloadRequest,
        raw_cookies: Option<&str>,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_progress: F,
    ) -> Result<()>
    where
        F: FnMut(MediaProgressUpdate),
    {
        self.download_media_request_detailed(req, raw_cookies, cancel_flag, on_progress, |_| {})
            .await
            .map(|_| ())
    }

    pub async fn download_media_request_detailed<F, D>(
        &self,
        mut req: YtDlpDownloadRequest,
        raw_cookies: Option<&str>,
        cancel_flag: Option<Arc<AtomicBool>>,
        mut on_progress: F,
        mut on_destination: D,
    ) -> Result<MediaDownloadOutcome>
    where
        F: FnMut(MediaProgressUpdate),
        D: FnMut(PathBuf),
    {
        if cancel_flag
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Acquire))
        {
            return Err(CoreError::Canceled);
        }

        req.url = validate_media_http_url(&req.url)?;
        let yt_dlp_bin = self.ensure_yt_dlp_ready().await?;

        let needs_ffmpeg = req.audio_extract_format.is_some()
            || req.is_audio_only
            || is_youtube_url(&req.url)
            || is_direct_playlist_url(&req.url)
            || !req.format_id.trim().eq_ignore_ascii_case("480p");

        if req.ffmpeg_location.is_none() {
            req.ffmpeg_location = self.ensure_ffmpeg_if_needed(needs_ffmpeg).await;
        }
        if let Some(af) = &req.audio_extract_format {
            if req.ffmpeg_location.is_none() {
                return Err(CoreError::Platform(format!(
                    "Chuyển đổi âm thanh ({af}) cần có FFmpeg. Vui lòng cài FFmpeg trong Cài đặt > Cập nhật & Công cụ."
                )));
            }
        }

        let cookie_guard = match raw_cookies.filter(|s| !s.trim().is_empty()) {
            Some(c) => Some(write_ephemeral_cookie_file(&self.temp_dir, &req.url, c)?),
            None => None,
        };

        let is_yt = is_youtube_url(&req.url);
        let is_playlist = is_direct_playlist_url(&req.url);
        let has_ffmpeg = req.ffmpeg_location.is_some();
        let is_audio = req.is_audio_only
            || req.audio_extract_format.is_some()
            || is_audio_platform_or_file_url(&req.url)
            || is_audio_only_format_id(&req.format_id);

        let relaxed_fmt = if is_audio {
            "bestaudio[ext=mp3]/bestaudio[ext=m4a]/bestaudio/best".to_string()
        } else if has_ffmpeg {
            "bv*+ba/b".to_string()
        } else {
            "b[ext=mp4]/b".to_string()
        };

        let norm_ref = req
            .referer
            .as_deref()
            .and_then(normalize_ascii_referer)
            .or_else(|| resolve_default_referer(&req.url).map(ToOwned::to_owned));
        let origin_ref = norm_ref.as_deref().and_then(try_get_origin_referer);
        let stream_origin = try_get_origin_referer(&req.url);
        let has_cookies = req.cookie_file.is_some() || cookie_guard.is_some();

        let make_attempt = |use_cookies: bool,
                            ref_override: Option<String>,
                            ext_args: Option<&str>,
                            relaxed: bool,
                            hls_fallback: bool|
         -> YtDlpDownloadRequest {
            let mut r = req.clone();
            r.cookie_file = if use_cookies {
                req.cookie_file
                    .clone()
                    .or_else(|| cookie_guard.as_ref().map(|c| c.path().to_path_buf()))
            } else {
                None
            };
            r.referer = ref_override;
            r.extractor_args = ext_args.map(ToOwned::to_owned);
            if relaxed && r.audio_extract_format.is_none() {
                r.format_id = relaxed_fmt.clone();
            }
            if hls_fallback {
                r.hls_resilient_fallback = true;
            }
            r
        };

        let mut attempts: Vec<YtDlpDownloadRequest> = Vec::new();
        if is_yt {
            attempts.push(make_attempt(false, norm_ref.clone(), None, false, false));
            attempts.push(make_attempt(
                false,
                norm_ref.clone(),
                Some("youtube:player_client=android_vr,tv_embedded,web"),
                true,
                false,
            ));
            if has_cookies {
                attempts.push(make_attempt(true, norm_ref.clone(), None, true, false));
            }
        } else if is_playlist {
            attempts.push(make_attempt(false, origin_ref.clone(), None, false, false));
            if norm_ref != origin_ref || has_cookies {
                attempts.push(make_attempt(
                    has_cookies,
                    norm_ref.clone(),
                    None,
                    false,
                    false,
                ));
            }
            attempts.push(make_attempt(false, None, None, true, true));
            if stream_origin.is_some() && stream_origin != origin_ref {
                attempts.push(make_attempt(false, stream_origin, None, true, false));
            }
        } else {
            if has_cookies {
                attempts.push(make_attempt(true, norm_ref.clone(), None, false, false));
            }
            attempts.push(make_attempt(false, norm_ref.clone(), None, false, false));
            if origin_ref != norm_ref {
                attempts.push(make_attempt(false, origin_ref, None, true, false));
            }
            attempts.push(make_attempt(false, None, None, true, true));
        }

        let mut last_err: Option<CoreError> = None;
        for (idx, attempt_req) in attempts.into_iter().enumerate() {
            if idx > 0 {
                ActivityLog::record(
                    "WARN",
                    "Media",
                    &format!(
                        "yt-dlp retrying attempt #{} for {} (cookies={}, ext={:?})",
                        idx + 1,
                        attempt_req.url,
                        attempt_req.cookie_file.is_some(),
                        attempt_req.extractor_args
                    ),
                );
            }
            match self
                .run_yt_dlp_once(
                    &yt_dlp_bin,
                    &attempt_req,
                    cancel_flag.as_ref(),
                    &mut on_progress,
                    &mut on_destination,
                )
                .await
            {
                Ok(outcome) => {
                    drop(cookie_guard);
                    return Ok(outcome);
                }
                Err(CoreError::Canceled) => {
                    drop(cookie_guard);
                    return Err(CoreError::Canceled);
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        // V1 parity: if direct yt-dlp download failed on a generic streaming page (user clicked
        // Download without clicking Inspect first), run EmbeddedMediaStreamResolver automatically!
        if EmbeddedMediaStreamResolver::should_attempt_fallback(&req.url) {
            if let Some(resolved) = EmbeddedMediaStreamResolver::resolve(
                &req.url,
                raw_cookies,
                req.referer.as_deref(),
                req.user_agent.as_deref(),
            )
            .await
            {
                for cand in resolved.candidates.iter().take(3) {
                    ActivityLog::record(
                        "INFO",
                        "Media",
                        &format!(
                            "Fallback downloading embedded {} stream: {}",
                            cand.stream_kind.to_ascii_uppercase(),
                            cand.stream_url
                        ),
                    );
                    let mut fallback_req = req.clone();
                    fallback_req.url = cand.stream_url.clone();
                    fallback_req.referer = Some(cand.referer.clone());
                    fallback_req.cookie_file = None;
                    if fallback_req
                        .format_id
                        .to_ascii_lowercase()
                        .starts_with("embedded-")
                    {
                        fallback_req.format_id = relaxed_fmt.clone();
                    }
                    match self
                        .run_yt_dlp_once(
                            &yt_dlp_bin,
                            &fallback_req,
                            cancel_flag.as_ref(),
                            &mut on_progress,
                            &mut on_destination,
                        )
                        .await
                    {
                        Ok(outcome) => {
                            drop(cookie_guard);
                            return Ok(outcome);
                        }
                        Err(CoreError::Canceled) => {
                            drop(cookie_guard);
                            return Err(CoreError::Canceled);
                        }
                        Err(e) => {
                            last_err = Some(e);
                        }
                    }
                }
            }
        }

        drop(cookie_guard);
        Err(last_err.unwrap_or_else(|| CoreError::Internal("yt-dlp download failed".into())))
    }

    async fn run_yt_dlp_once<F, D>(
        &self,
        yt_dlp_bin: &Path,
        req: &YtDlpDownloadRequest,
        cancel_flag: Option<&Arc<AtomicBool>>,
        on_progress: &mut F,
        on_destination: &mut D,
    ) -> Result<MediaDownloadOutcome>
    where
        F: FnMut(MediaProgressUpdate),
        D: FnMut(PathBuf),
    {
        if cancel_flag.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(CoreError::Canceled);
        }

        let mut args = build_yt_dlp_args(req);
        if !args.iter().any(|a| a == "--js-runtimes") {
            if let Some(deno) = find_companion_deno(yt_dlp_bin, self.install_dir.as_deref()) {
                let pos = args.iter().position(|a| a == "--").unwrap_or(args.len());
                args.insert(pos, format!("deno:{}", deno.to_string_lossy()));
                args.insert(pos, "--js-runtimes".to_string());
            }
        }

        let mut cmd = Command::new(yt_dlp_bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        apply_yt_dlp_process_env(&mut cmd, yt_dlp_bin, req.ffmpeg_location.as_deref());
        let mut child = cmd.spawn()?;

        let stderr_handle = child.stderr.take().map(|mut stderr| {
            tokio::spawn(async move {
                let mut tail = Vec::new();
                let mut buf = [0u8; 4096];
                while let Ok(n) = stderr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    tail.extend_from_slice(&buf[..n]);
                    if tail.len() > 16_384 {
                        let excess = tail.len() - 8192;
                        tail.drain(..excess);
                    }
                }
                String::from_utf8_lossy(&tail).into_owned()
            })
        });

        let mut resolved_path: Option<PathBuf> = None;
        let mut last_total_bytes: i64 = -1;

        if let Some(stdout) = child.stdout.take() {
            let mut lines = BufReader::new(stdout).lines();
            loop {
                if cancel_flag.is_some_and(|c| c.load(Ordering::Acquire)) {
                    kill_process_tree(&mut child).await;
                    if let Some(h) = stderr_handle {
                        h.abort();
                    }
                    return Err(CoreError::Canceled);
                }
                tokio::select! {
                    res = lines.next_line() => {
                        match res {
                            Ok(Some(line)) => {
                                if let Some(dst) = try_extract_destination_path(&line) {
                                    let p = PathBuf::from(&dst);
                                    resolved_path = Some(p.clone());
                                    on_destination(p);
                                }
                                if let Some(upd) = YtDlpParser::parse_progress_line(&line) {
                                    if upd.total_bytes > 0 {
                                        last_total_bytes = upd.total_bytes;
                                    }
                                    on_progress(upd);
                                }
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_millis(150)), if cancel_flag.is_some() => {}
                }
            }
        }

        let status = loop {
            if cancel_flag.is_some_and(|c| c.load(Ordering::Acquire)) {
                kill_process_tree(&mut child).await;
                if let Some(h) = stderr_handle {
                    h.abort();
                }
                return Err(CoreError::Canceled);
            }
            if let Some(s) = child.try_wait()? {
                break s;
            }
            if cancel_flag.is_some() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            } else {
                break child.wait().await?;
            }
        };
        let stderr_tail = match stderr_handle {
            Some(h) => h.await.unwrap_or_default(),
            None => String::new(),
        };

        if !status.success() {
            return Err(CoreError::Internal(extract_clean_yt_dlp_error(
                &stderr_tail,
                &status.to_string(),
            )));
        }
        Ok(MediaDownloadOutcome {
            final_path: resolved_path,
            total_bytes: last_total_bytes,
        })
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_yt_dlp_probe_once(
    yt_dlp_bin: &Path,
    ffmpeg_bin: Option<&Path>,
    deno_path: Option<&Path>,
    url: &str,
    cookie_file: Option<&Path>,
    referer: Option<&str>,
    user_agent: Option<&str>,
    extractor_args: Option<&str>,
    accept_any_media: bool,
) -> Result<(bool, String, String, String)> {
    let mut cmd = Command::new(yt_dlp_bin);
    cmd.args([
        "-J",
        "--encoding",
        "utf-8",
        "--no-playlist",
        "--skip-download",
        "--ignore-no-formats-error",
        "--no-warnings",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    apply_yt_dlp_process_env(&mut cmd, yt_dlp_bin, ffmpeg_bin);

    if accept_any_media {
        cmd.args(["--add-header", "Accept:*/*"]);
    }
    if let Some(deno) = deno_path {
        cmd.arg("--js-runtimes")
            .arg(format!("deno:{}", deno.to_string_lossy()));
    }
    if let Some(ext) = extractor_args.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.arg("--extractor-args").arg(ext);
    }
    if let Some(rf) = referer.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.arg("--referer").arg(rf);
    }
    if let Some(ua) = user_agent.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.arg("--user-agent").arg(ua);
    }
    if let Some(cf) = cookie_file {
        cmd.arg("--cookies").arg(cf);
    }
    cmd.arg("--").arg(url);

    let output = tokio::time::timeout(Duration::from_secs(45), cmd.output())
        .await
        .map_err(|_| {
            CoreError::Internal("yt-dlp media probe timed out after 45 seconds".to_string())
        })??;

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((
        output.status.success(),
        stdout,
        stderr,
        output.status.to_string(),
    ))
}

fn is_generic_stream_title(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "" | "index"
            | "master"
            | "playlist"
            | "manifest"
            | "chunklist"
            | "video"
            | "stream"
            | "media"
            | "untitled media"
            | "hls"
    )
}

fn extract_media_ext_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let leaf = parsed.path_segments()?.next_back()?;
    let (_, ext) = leaf.rsplit_once('.')?;
    let lower = ext.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "mp3"
            | "m4a"
            | "flac"
            | "wav"
            | "aac"
            | "ogg"
            | "oga"
            | "opus"
            | "wma"
            | "aiff"
            | "alac"
            | "weba"
            | "mp4"
            | "m4v"
            | "webm"
            | "mkv"
            | "mov"
    ) {
        Some(lower)
    } else {
        None
    }
}

fn extract_leaf_name_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let leaf = parsed.path_segments()?.next_back()?.trim();
    if leaf.is_empty() {
        return None;
    }
    Some(percent_decode_utf8(leaf))
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn try_probe_direct_audio_url(
    url: &str,
    raw_cookies: Option<&str>,
    referer: Option<&str>,
    user_agent: Option<&str>,
) -> Option<MediaInfo> {
    let ext = extract_media_ext_from_url(url)?;
    let is_audio = matches!(
        ext.as_str(),
        "mp3"
            | "m4a"
            | "flac"
            | "wav"
            | "aac"
            | "ogg"
            | "oga"
            | "opus"
            | "wma"
            | "aiff"
            | "alac"
            | "weba"
    );
    if !is_audio {
        return None;
    }

    let mut filesize: Option<i64> = None;
    if let Ok(client) = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(10))
        .build()
    {
        let mut req = client.head(url).header(
            reqwest::header::USER_AGENT,
            user_agent
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_BROWSER_USER_AGENT),
        );
        if let Some(rf) = referer.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header(reqwest::header::REFERER, rf);
        }
        if let Some(ck) = raw_cookies.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header(reqwest::header::COOKIE, ck);
        }
        if let Ok(resp) = req.send().await {
            if let Some(ct) = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
            {
                let ct_lower = ct.to_ascii_lowercase();
                if ct_lower.contains("text/html") || ct_lower.contains("application/xhtml") {
                    return None;
                }
            }
            if let Some(cl) = resp
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|&n| n > 0)
            {
                filesize = Some(cl);
            }
        }
    }

    let leaf = extract_leaf_name_from_url(url).unwrap_or_else(|| format!("audio.{ext}"));
    let title = leaf
        .strip_suffix(&format!(".{ext}"))
        .unwrap_or(&leaf)
        .to_string();

    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string));

    Some(MediaInfo {
        source_url: url.to_string(),
        title: if title.is_empty() {
            leaf.clone()
        } else {
            title
        },
        uploader: host.clone(),
        duration: None,
        thumbnail_url: None,
        formats: vec![MediaFormatOption {
            format_id: "direct-audio-1".to_string(),
            ext: ext.clone(),
            height: None,
            width: None,
            fps: None,
            vcodec: None,
            acodec: Some(ext.clone()),
            dynamic_range: None,
            filesize_bytes: filesize,
            display_label: format!("[AUDIO] {} · {}", ext.to_ascii_uppercase(), leaf),
            direct_url: Some(url.to_string()),
            audio_bitrate_kbps: None,
        }],
        subtitles: Vec::new(),
        resolved_stream_url: Some(url.to_string()),
        resolved_referer: referer.map(str::to_string),
        extractor: host,
    })
}
