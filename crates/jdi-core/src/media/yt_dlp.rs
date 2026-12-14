use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use url::Url;
use uuid::Uuid;

use crate::media::parser::{MediaInfo, MediaProgressUpdate, YtDlpParser};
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

#[derive(Debug, Clone)]
pub struct YtDlpDownloadRequest {
    pub url: String,
    pub format_id: String,
    pub output_template: String,
    pub ffmpeg_location: Option<PathBuf>,
    pub cookie_file: Option<PathBuf>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
}

pub fn build_yt_dlp_args(req: &YtDlpDownloadRequest) -> Vec<String> {
    let mut args = vec![
        "--newline".to_string(),
        "--no-playlist".to_string(),
        "-f".to_string(),
        if req.format_id.trim().is_empty() {
            "bestvideo+bestaudio/best".to_string()
        } else {
            req.format_id.trim().to_string()
        },
        "-o".to_string(),
        req.output_template.clone(),
    ];

    if let Some(ffmpeg) = &req.ffmpeg_location {
        args.push("--ffmpeg-location".to_string());
        args.push(ffmpeg.to_string_lossy().into_owned());
    }
    if let Some(cookies) = &req.cookie_file {
        args.push("--cookies".to_string());
        args.push(cookies.to_string_lossy().into_owned());
    }
    if let Some(referer) = req.referer.as_deref().filter(|s| !s.trim().is_empty()) {
        args.push("--referer".to_string());
        args.push(referer.trim().to_string());
    }
    if let Some(ua) = req.user_agent.as_deref().filter(|s| !s.trim().is_empty()) {
        args.push("--user-agent".to_string());
        args.push(ua.trim().to_string());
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
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(CoreError::Internal(format!(
                "yt-dlp probe failed ({}): {}",
                output.status,
                stderr.trim()
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        YtDlpParser::parse_info_json(&stdout, url)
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
            Some(c) => Some(write_ephemeral_cookie_file(&self.temp_dir, url, c)?),
            None => None,
        };

        let req = YtDlpDownloadRequest {
            url: url.to_string(),
            format_id: format_id.to_string(),
            output_template: output_template.to_string(),
            ffmpeg_location: self.ffmpeg_path.clone().filter(|p| p.exists()),
            cookie_file: cookie_guard.as_ref().map(|c| c.path().to_path_buf()),
            referer: referer.map(ToOwned::to_owned),
            user_agent: user_agent.map(ToOwned::to_owned),
        };
        let args = build_yt_dlp_args(&req);

        let mut child = Command::new(&self.yt_dlp_path)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;

        // Drain stderr concurrently so yt-dlp/ffmpeg never deadlocks on a full OS pipe buffer.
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
        drop(cookie_guard);

        if !status.success() {
            return Err(CoreError::Internal(format!(
                "yt-dlp download failed ({status}): {}",
                stderr_tail.trim()
            )));
        }
        Ok(())
    }
}
