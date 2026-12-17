use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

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
}

pub fn build_yt_dlp_args(req: &YtDlpDownloadRequest) -> Vec<String> {
    let default_fmt = if req.is_audio_only || req.audio_extract_format.is_some() {
        "bestaudio/best"
    } else {
        "bestvideo+bestaudio/best"
    };
    let effective_fmt = if req.format_id.trim().is_empty() {
        default_fmt.to_string()
    } else {
        req.format_id.trim().to_string()
    };

    let mut args = vec![
        "--newline".to_string(),
        "--no-playlist".to_string(),
        "-f".to_string(),
        effective_fmt,
        "-o".to_string(),
        req.output_template.clone(),
    ];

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

        let mut cmd = Command::new(&self.yt_dlp_path);
        cmd.args(["--dump-single-json", "--no-warnings", "--no-playlist"])
            .stdin(Stdio::null())
            .kill_on_drop(true);
        if let Some(cf) = &_cookie_guard {
            cmd.arg("--cookies").arg(cf.path());
        }
        cmd.arg("--").arg(url);

        let output = cmd.output().await?;
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            return YtDlpParser::parse_info_json(&stdout, url);
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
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

        Err(CoreError::Internal(format!(
            "yt-dlp probe failed ({}): {}",
            output.status,
            stderr.trim()
        )))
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
        };
        self.download_media_request(req, raw_cookies, on_progress)
            .await
    }

    pub async fn download_media_request<F>(
        &self,
        mut req: YtDlpDownloadRequest,
        raw_cookies: Option<&str>,
        mut on_progress: F,
    ) -> Result<()>
    where
        F: FnMut(MediaProgressUpdate),
    {
        if !self.is_available() {
            return Err(CoreError::NotFound(format!(
                "yt-dlp not found at {}",
                self.yt_dlp_path.display()
            )));
        }

        let cookie_guard = match raw_cookies.filter(|s| !s.trim().is_empty()) {
            Some(c) => Some(write_ephemeral_cookie_file(&self.temp_dir, &req.url, c)?),
            None => None,
        };
        if req.cookie_file.is_none() {
            req.cookie_file = cookie_guard.as_ref().map(|c| c.path().to_path_buf());
        }
        if req.ffmpeg_location.is_none() {
            req.ffmpeg_location = self.ffmpeg_path.clone().filter(|p| p.exists());
        }

        let first_err = match self.run_yt_dlp_once(&req, &mut on_progress).await {
            Ok(()) => {
                drop(cookie_guard);
                return Ok(());
            }
            Err(e) => e,
        };

        // v0.3.0 HLS HTTP 400 resilience: retry once using native HLS downloader & clean headers.
        let err_lower = first_err.to_string().to_ascii_lowercase();
        let looks_like_hls_400 = err_lower.contains("http error 400")
            || err_lower.contains("400 bad request")
            || (err_lower.contains("m3u8") && err_lower.contains("403"));
        if looks_like_hls_400 && !req.hls_resilient_fallback {
            let mut retry_req = req.clone();
            retry_req.hls_resilient_fallback = true;
            if self
                .run_yt_dlp_once(&retry_req, &mut on_progress)
                .await
                .is_ok()
            {
                drop(cookie_guard);
                return Ok(());
            }
        }

        drop(cookie_guard);
        Err(first_err)
    }

    async fn run_yt_dlp_once<F>(
        &self,
        req: &YtDlpDownloadRequest,
        on_progress: &mut F,
    ) -> Result<()>
    where
        F: FnMut(MediaProgressUpdate),
    {
        let args = build_yt_dlp_args(req);

        let mut child = Command::new(&self.yt_dlp_path)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;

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

        if let Some(stdout) = child.stdout.take() {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(upd) = YtDlpParser::parse_progress_line(&line) {
                    on_progress(upd);
                }
            }
        }

        let status = child.wait().await?;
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
        Ok(())
    }
}
