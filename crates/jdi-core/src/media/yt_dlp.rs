use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use url::Url;
use uuid::Uuid;

use crate::media::embedded_resolver::EmbeddedMediaStreamResolver;
use crate::media::parser::{MediaFormatOption, MediaInfo, MediaProgressUpdate, YtDlpParser};
use crate::media::sponsorblock::SponsorBlockMode;
use crate::{CoreError, Result};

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

    // Zeroize plaintext cookie buffer in heap memory immediately after disk write.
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
    pub is_audio_only: bool,
    pub embed_subtitles: bool,
    pub subtitle_languages: Option<String>,
    pub sponsorblock_mode: SponsorBlockMode,
    /// When enabled (e.g. after HLS HTTP 400 retry), uses native HLS downloader without strict headers.
    pub hls_resilient_fallback: bool,
    /// Optional yt-dlp `--extractor-args` override (e.g. `youtube:player_client=android_vr,tv_embedded,web`).
    pub extractor_args: Option<String>,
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

fn is_direct_playlist_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains(".m3u8") || lower.contains(".mpd")
}

pub fn normalize_yt_dlp_format_id(raw: &str, is_audio_only: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("picker")
        || trimmed.eq_ignore_ascii_case("auto")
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

fn find_companion_deno(yt_dlp_path: &Path) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) { "deno.exe" } else { "deno" };
    if let Some(dir) = yt_dlp_path.parent() {
        let local = dir.join(bin_name);
        if local.is_file() {
            return Some(local);
        }
    }
    None
}

fn apply_yt_dlp_process_env(cmd: &mut Command, yt_dlp_path: &Path) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    if let Some(bin_dir) = yt_dlp_path.parent() {
        let cur_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![bin_dir.to_path_buf()];
        paths.extend(std::env::split_paths(&cur_path));
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }
}

fn is_youtube_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("youtube.com") || lower.contains("youtu.be")
}

pub fn build_yt_dlp_args(req: &YtDlpDownloadRequest) -> Vec<String> {
    let is_audio = req.is_audio_only || req.audio_extract_format.is_some();
    let effective_fmt = normalize_yt_dlp_format_id(&req.format_id, is_audio);

    let mut args = vec![
        "--encoding".to_string(),
        "utf-8".to_string(),
        "--newline".to_string(),
        "--no-playlist".to_string(),
        "--concurrent-fragments".to_string(),
        "8".to_string(),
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
        if !is_audio {
            args.push("--merge-output-format".to_string());
            args.push("mkv".to_string());
        }
        if let Some(parent) = ffmpeg.parent() {
            let deno_name = if cfg!(windows) { "deno.exe" } else { "deno" };
            let deno_path = parent.join(deno_name);
            if deno_path.is_file() {
                args.push("--js-runtimes".to_string());
                args.push(format!("deno:{}", deno_path.to_string_lossy()));
            }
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
        args.push("-x".to_string());
        args.push("--audio-format".to_string());
        args.push(audio_fmt.to_ascii_lowercase());
        args.push("--audio-quality".to_string());
        args.push("0".to_string());
    }

    if req.embed_subtitles {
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
        args.push("--fragment-retries".to_string());
        args.push("5".to_string());
    }

    if let Some(ffmpeg) = &req.ffmpeg_location {
        args.push("--ffmpeg-location".to_string());
        args.push(ffmpeg.to_string_lossy().into_owned());
    }
    if let Some(cookies) = &req.cookie_file {
        args.push("--cookies".to_string());
        args.push(cookies.to_string_lossy().into_owned());
    }
    if !req.hls_resilient_fallback {
        if let Some(referer) = req.referer.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--referer".to_string());
            args.push(referer.trim().to_string());
        }
        if let Some(ua) = req.user_agent.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--user-agent".to_string());
            args.push(ua.trim().to_string());
        }
    }

    args.push("--".to_string());
    args.push(req.url.clone());
    args
}

pub struct YtDlpMediaEngine {
    yt_dlp_path: PathBuf,
    ffmpeg_path: Option<PathBuf>,
    temp_dir: PathBuf,
}

impl YtDlpMediaEngine {
    pub fn new(yt_dlp_path: PathBuf, ffmpeg_path: Option<PathBuf>, temp_dir: PathBuf) -> Self {
        Self {
            yt_dlp_path,
            ffmpeg_path,
            temp_dir,
        }
    }

    pub fn is_available(&self) -> bool {
        self.yt_dlp_path.is_file()
    }

    pub async fn probe_formats(&self, url: &str, raw_cookies: Option<&str>) -> Result<MediaInfo> {
        if !self.is_available() {
            return Err(CoreError::NotFound(format!(
                "yt-dlp not found at {}",
                self.yt_dlp_path.display()
            )));
        }

        let _cookie_guard = match raw_cookies.filter(|s| !s.trim().is_empty()) {
            Some(c) => Some(write_ephemeral_cookie_file(&self.temp_dir, url, c)?),
            None => None,
        };

        let deno_path = find_companion_deno(&self.yt_dlp_path);
        let is_yt = is_youtube_url(url);

        // V1-parity multi-profile probe attempts (solves YouTube 2026 JS challenges & cookie issues).
        let mut attempts: Vec<(bool, Option<&str>)> = Vec::new();
        if is_yt {
            attempts.push((false, None));
            attempts.push((
                false,
                Some("youtube:player_client=android_vr,tv_embedded,web"),
            ));
            if _cookie_guard.is_some() {
                attempts.push((true, None));
            }
        } else {
            attempts.push((_cookie_guard.is_some(), None));
            if _cookie_guard.is_some() {
                attempts.push((false, None));
            }
        }

        let mut last_err_msg = String::new();
        for (use_cookies, extractor_args) in attempts {
            let mut cmd = Command::new(&self.yt_dlp_path);
            cmd.args(["--dump-single-json", "--no-warnings", "--no-playlist"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            apply_yt_dlp_process_env(&mut cmd, &self.yt_dlp_path);
            if let Some(deno) = &deno_path {
                cmd.arg("--js-runtimes")
                    .arg(format!("deno:{}", deno.to_string_lossy()));
            }
            if let Some(ext) = extractor_args {
                cmd.arg("--extractor-args").arg(ext);
            }
            if use_cookies {
                if let Some(cf) = &_cookie_guard {
                    cmd.arg("--cookies").arg(cf.path());
                }
            }
            cmd.arg("--").arg(url);

            let output = tokio::time::timeout(Duration::from_secs(45), cmd.output())
                .await
                .map_err(|_| {
                    CoreError::Internal("yt-dlp media probe timed out after 45 seconds".to_string())
                })??;
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                return YtDlpParser::parse_info_json(&stdout, url);
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            last_err_msg = format!("yt-dlp probe failed ({}): {}", output.status, stderr.trim());
        }

        // v0.2.8 / v0.3.0 fallback: resolve embedded HLS/DASH/video/audio streams from generic pages.
        if let Some(resolved) =
            EmbeddedMediaStreamResolver::resolve(url, raw_cookies, None, None).await
        {
            if let Some(best) = resolved.candidates.first() {
                let formats = resolved
                    .candidates
                    .iter()
                    .enumerate()
                    .map(|(idx, c)| MediaFormatOption {
                        format_id: format!("embedded-{idx}"),
                        ext: match c.stream_kind.as_str() {
                            "audio" => "mp3".to_string(),
                            _ => "mp4".to_string(),
                        },
                        height: None,
                        width: None,
                        fps: None,
                        vcodec: None,
                        acodec: None,
                        dynamic_range: None,
                        filesize_bytes: None,
                        display_label: format!(
                            "{} · Embedded Stream #{}",
                            c.stream_kind.to_ascii_uppercase(),
                            idx + 1
                        ),
                    })
                    .collect();
                return Ok(MediaInfo {
                    source_url: url.to_string(),
                    title: resolved
                        .title
                        .unwrap_or_else(|| "Embedded Media Stream".to_string()),
                    uploader: None,
                    duration: None,
                    thumbnail_url: resolved.thumbnail_url,
                    formats,
                    subtitles: Vec::new(),
                    resolved_stream_url: Some(best.stream_url.clone()),
                    resolved_referer: Some(best.referer.clone()),
                });
            }
        }

        Err(CoreError::Internal(last_err_msg))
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
        let mut audio_extract_format = None;
        let mut is_audio_only = false;
        let mut clean_format = format_id.trim().to_string();
        let mut sponsorblock_mode = SponsorBlockMode::Off;

        // Parse optional pipe directives embedded by UI (e.g. `bestaudio/best|audio=mp3|sb=remove`).
        if clean_format.contains('|') {
            let mut parts = clean_format.split('|');
            let base = parts.next().unwrap_or_default().trim().to_string();
            for opt in parts {
                if let Some(af) = opt.strip_prefix("audio=") {
                    if !af.trim().is_empty() {
                        audio_extract_format = Some(af.trim().to_string());
                        is_audio_only = true;
                    }
                } else if let Some(sb) = opt.strip_prefix("sb=") {
                    sponsorblock_mode = match sb.trim() {
                        "mark" => SponsorBlockMode::MarkChapters,
                        "remove" => SponsorBlockMode::Remove,
                        _ => SponsorBlockMode::Off,
                    };
                }
            }
            clean_format = base;
        } else if clean_format.contains("bestaudio") && !clean_format.contains("bestvideo") {
            is_audio_only = true;
        }

        let req = YtDlpDownloadRequest {
            url: url.to_string(),
            format_id: clean_format,
            output_template: output_template.to_string(),
            ffmpeg_location: self.ffmpeg_path.clone().filter(|p| p.exists()),
            cookie_file: None,
            referer: referer.map(ToOwned::to_owned),
            user_agent: user_agent.map(ToOwned::to_owned),
            audio_extract_format,
            is_audio_only,
            embed_subtitles: false,
            subtitle_languages: None,
            sponsorblock_mode,
            hls_resilient_fallback: false,
            extractor_args: None,
        };
        self.download_media_request_cancellable(req, raw_cookies, cancel_flag, on_progress)
            .await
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
        let mut audio_extract_format = None;
        let mut is_audio_only = false;
        let mut clean_format = format_id.trim().to_string();
        let mut sponsorblock_mode = SponsorBlockMode::Off;

        if clean_format.contains('|') {
            let mut parts = clean_format.split('|');
            let base = parts.next().unwrap_or_default().trim().to_string();
            for opt in parts {
                if let Some(af) = opt.strip_prefix("audio=") {
                    if !af.trim().is_empty() {
                        audio_extract_format = Some(af.trim().to_string());
                        is_audio_only = true;
                    }
                } else if let Some(sb) = opt.strip_prefix("sb=") {
                    sponsorblock_mode = match sb.trim() {
                        "mark" => SponsorBlockMode::MarkChapters,
                        "remove" => SponsorBlockMode::Remove,
                        _ => SponsorBlockMode::Off,
                    };
                }
            }
            clean_format = base;
        } else if clean_format.contains("bestaudio") && !clean_format.contains("bestvideo") {
            is_audio_only = true;
        }

        let req = YtDlpDownloadRequest {
            url: url.to_string(),
            format_id: clean_format,
            output_template: output_template.to_string(),
            ffmpeg_location: self.ffmpeg_path.clone().filter(|p| p.exists()),
            cookie_file: None,
            referer: referer.map(ToOwned::to_owned),
            user_agent: user_agent.map(ToOwned::to_owned),
            audio_extract_format,
            is_audio_only,
            embed_subtitles: false,
            subtitle_languages: None,
            sponsorblock_mode,
            hls_resilient_fallback: false,
            extractor_args: None,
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
        if !self.is_available() {
            return Err(CoreError::NotFound(format!(
                "yt-dlp not found at {}",
                self.yt_dlp_path.display()
            )));
        }
        if cancel_flag
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Acquire))
        {
            return Err(CoreError::Canceled);
        }

        let cookie_guard = match raw_cookies.filter(|s| !s.trim().is_empty()) {
            Some(c) => Some(write_ephemeral_cookie_file(&self.temp_dir, &req.url, c)?),
            None => None,
        };
        if req.ffmpeg_location.is_none() {
            req.ffmpeg_location = self.ffmpeg_path.clone().filter(|p| p.exists());
        }

        let is_yt = is_youtube_url(&req.url);
        let is_playlist = is_direct_playlist_url(&req.url);
        let is_audio = req.is_audio_only || req.audio_extract_format.is_some();
        let relaxed_fmt = if is_audio {
            "bestaudio/best".to_string()
        } else {
            "bv*+ba/b".to_string()
        };

        // V1-parity multi-attempt strategy ladder:
        // - YouTube tries WITHOUT cookies first (avoids PO-token / format-unavailable errors),
        //   then android_vr/tv_embedded client, then with cookies as final fallback.
        // - HLS/DASH tries clean referer first, then cookies, then headerless native HLS.
        // - Other sites try with cookies first, then without cookies, then minimal relaxed.
        let mut attempts: Vec<YtDlpDownloadRequest> = Vec::new();
        let make_attempt = |use_cookies: bool,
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
            r.extractor_args = ext_args.map(ToOwned::to_owned);
            if relaxed {
                r.format_id = relaxed_fmt.clone();
            }
            if hls_fallback {
                r.hls_resilient_fallback = true;
            }
            r
        };

        let has_cookies = req.cookie_file.is_some() || cookie_guard.is_some();
        if is_yt {
            attempts.push(make_attempt(false, None, false, false));
            attempts.push(make_attempt(
                false,
                Some("youtube:player_client=android_vr,tv_embedded,web"),
                true,
                false,
            ));
            if has_cookies {
                attempts.push(make_attempt(true, None, true, false));
            }
        } else if is_playlist {
            attempts.push(make_attempt(false, None, false, false));
            if has_cookies {
                attempts.push(make_attempt(true, None, false, false));
            }
            attempts.push(make_attempt(false, None, true, true));
        } else {
            if has_cookies {
                attempts.push(make_attempt(true, None, false, false));
            }
            attempts.push(make_attempt(false, None, false, false));
            attempts.push(make_attempt(false, None, true, true));
        }

        let mut last_err: Option<CoreError> = None;
        for (idx, attempt_req) in attempts.into_iter().enumerate() {
            if idx > 0 {
                crate::ActivityLog::record(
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

        drop(cookie_guard);
        Err(last_err.unwrap_or_else(|| CoreError::Internal("yt-dlp download failed".into())))
    }

    async fn run_yt_dlp_once<F, D>(
        &self,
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
            if let Some(deno) = find_companion_deno(&self.yt_dlp_path) {
                let pos = args.iter().position(|a| a == "--").unwrap_or(args.len());
                args.insert(pos, format!("deno:{}", deno.to_string_lossy()));
                args.insert(pos, "--js-runtimes".to_string());
            }
        }

        let mut cmd = Command::new(&self.yt_dlp_path);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        apply_yt_dlp_process_env(&mut cmd, &self.yt_dlp_path);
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
                    if tail.len() > 8192 {
                        let excess = tail.len() - 4096;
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
                    let _ = child.kill().await;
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
                let _ = child.kill().await;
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
            return Err(CoreError::Internal(format!(
                "yt-dlp download failed ({status}): {}",
                stderr_tail.trim()
            )));
        }
        Ok(MediaDownloadOutcome {
            final_path: resolved_path,
            total_bytes: last_total_bytes,
        })
    }
}
