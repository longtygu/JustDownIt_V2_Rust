use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::engine::hash_verifier::HashVerifier;
use crate::models::HashAlgorithmType;
use crate::updates::github_updater::parse_sha256_sums;
use crate::{ActivityLog, CoreError, Result};

/// Stage reported during managed tool download/repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolTransferStage {
    Idle,
    Resolving,
    Downloading,
    Verifying,
    Extracting,
    Completed,
    Failed,
}

/// Live telemetry snapshot emitted while downloading/repairing a companion tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDownloadProgress {
    pub tool_id: ManagedToolId,
    pub stage: ToolTransferStage,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: f64,
    pub percent: f32,
    pub message: String,
}

impl ToolDownloadProgress {
    pub fn initial(tool_id: ManagedToolId, stage: ToolTransferStage, message: &str) -> Self {
        Self {
            tool_id,
            stage,
            downloaded_bytes: 0,
            total_bytes: 0,
            speed_bps: 0.0,
            percent: 0.0,
            message: message.to_string(),
        }
    }
}

type ToolProgressCb = Arc<dyn Fn(ToolDownloadProgress) + Send + Sync>;

fn emit_tool_progress(
    cb: &Option<ToolProgressCb>,
    tool_id: ManagedToolId,
    stage: ToolTransferStage,
    downloaded_bytes: u64,
    total_bytes: u64,
    speed_bps: f64,
    message: impl Into<String>,
) {
    if let Some(f) = cb {
        let percent = if matches!(stage, ToolTransferStage::Completed) {
            100.0
        } else if total_bytes > 0 {
            ((downloaded_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        f(ToolDownloadProgress {
            tool_id,
            stage,
            downloaded_bytes,
            total_bytes,
            speed_bps,
            percent,
            message: message.into(),
        });
    }
}

const YT_DLP_SHA256_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    WindowsX64,
    LinuxX64,
    MacOsArm64,
    MacOsX64,
}

impl TargetOs {
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::WindowsX64
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Self::MacOsArm64
        }
        #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
        {
            Self::MacOsX64
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self::LinuxX64
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolFeedUrls {
    pub yt_dlp_url: &'static str,
    pub yt_dlp_asset_name: &'static str,
    pub yt_dlp_filename: &'static str,
    pub yt_dlp_sha256_url: &'static str,
    pub ffmpeg_url: Option<&'static str>,
    pub ffmpeg_filename: &'static str,
}

pub const fn resolve_tool_download_urls(target: TargetOs) -> ToolFeedUrls {
    match target {
        TargetOs::WindowsX64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
            yt_dlp_asset_name: "yt-dlp.exe",
            yt_dlp_filename: "yt-dlp.exe",
            yt_dlp_sha256_url: YT_DLP_SHA256_URL,
            ffmpeg_url: Some(
                "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip",
            ),
            ffmpeg_filename: "ffmpeg.exe",
        },
        TargetOs::LinuxX64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux",
            yt_dlp_asset_name: "yt-dlp_linux",
            yt_dlp_filename: "yt-dlp",
            yt_dlp_sha256_url: YT_DLP_SHA256_URL,
            ffmpeg_url: Some(
                "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-linux64-gpl.tar.xz",
            ),
            ffmpeg_filename: "ffmpeg",
        },
        TargetOs::MacOsArm64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
            yt_dlp_asset_name: "yt-dlp_macos",
            yt_dlp_filename: "yt-dlp",
            yt_dlp_sha256_url: YT_DLP_SHA256_URL,
            ffmpeg_url: Some("https://ffmpeg.martin-riedl.de/redirect/latest/macos/arm64/release/ffmpeg.zip"),
            ffmpeg_filename: "ffmpeg",
        },
        TargetOs::MacOsX64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
            yt_dlp_asset_name: "yt-dlp_macos",
            yt_dlp_filename: "yt-dlp",
            yt_dlp_sha256_url: YT_DLP_SHA256_URL,
            ffmpeg_url: Some("https://evermeet.cx/ffmpeg/getrelease/zip"),
            ffmpeg_filename: "ffmpeg",
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ManagedToolId {
    YtDlp,
    Ffmpeg,
    Ffprobe,
    Deno,
    Aria2c,
    CurlImpersonate,
}

impl ManagedToolId {
    pub const ALL: &'static [Self] = &[
        Self::YtDlp,
        Self::Ffmpeg,
        Self::Ffprobe,
        Self::Deno,
        Self::Aria2c,
        Self::CurlImpersonate,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::YtDlp => "yt-dlp",
            Self::Ffmpeg => "FFmpeg",
            Self::Ffprobe => "FFprobe",
            Self::Deno => "Deno JS Runtime",
            Self::Aria2c => "aria2c",
            Self::CurlImpersonate => "curl-impersonate",
        }
    }

    pub const fn role_key(self) -> &'static str {
        match self {
            Self::YtDlp => "Tool_Role_YtDlp",
            Self::Ffmpeg => "Tool_Role_Ffmpeg",
            Self::Ffprobe => "Tool_Role_Ffprobe",
            Self::Deno => "Tool_Role_Deno",
            Self::Aria2c => "Tool_Role_Aria2c",
            Self::CurlImpersonate => "Tool_Role_CurlImpersonate",
        }
    }

    pub const fn binary_filename(self, target: TargetOs) -> &'static str {
        let is_win = matches!(target, TargetOs::WindowsX64);
        match (self, is_win) {
            (Self::YtDlp, true) => "yt-dlp.exe",
            (Self::YtDlp, false) => "yt-dlp",
            (Self::Ffmpeg, true) => "ffmpeg.exe",
            (Self::Ffmpeg, false) => "ffmpeg",
            (Self::Ffprobe, true) => "ffprobe.exe",
            (Self::Ffprobe, false) => "ffprobe",
            (Self::Deno, true) => "deno.exe",
            (Self::Deno, false) => "deno",
            (Self::Aria2c, true) => "aria2c.exe",
            (Self::Aria2c, false) => "aria2c",
            (Self::CurlImpersonate, true) => "curl-impersonate.exe",
            (Self::CurlImpersonate, false) => "curl-impersonate",
        }
    }

    pub const fn version_args(self) -> &'static [&'static str] {
        match self {
            Self::YtDlp => &["--version"],
            Self::Ffmpeg | Self::Ffprobe => &["-version"],
            Self::Deno => &["--version"],
            Self::Aria2c => &["--version"],
            Self::CurlImpersonate => &["--version"],
        }
    }

    pub const fn official_url(self) -> &'static str {
        match self {
            Self::YtDlp => "https://github.com/yt-dlp/yt-dlp/releases",
            Self::Ffmpeg | Self::Ffprobe => "https://github.com/yt-dlp/FFmpeg-Builds/releases",
            Self::Deno => "https://github.com/denoland/deno/releases",
            Self::Aria2c => "https://github.com/aria2/aria2/releases",
            Self::CurlImpersonate => "https://github.com/lexiforest/curl-impersonate/releases",
        }
    }

    pub const fn supports_direct_download(self, target: TargetOs) -> bool {
        matches!(
            (self, target),
            (
                Self::YtDlp | Self::Ffmpeg | Self::Ffprobe | Self::Deno | Self::CurlImpersonate,
                _,
            ) | (Self::Aria2c, TargetOs::WindowsX64)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolCompatibility {
    Healthy,
    Warning,
    Incompatible,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedToolInfo {
    pub id: ManagedToolId,
    pub display_name: String,
    pub is_installed: bool,
    pub is_managed: bool,
    pub executable_path: Option<PathBuf>,
    pub size_bytes: u64,
    pub version: Option<String>,
    pub compatibility: ToolCompatibility,
    pub compatibility_note: String,
    pub arch_label: String,
    pub can_download: bool,
    pub can_delete: bool,
}

#[derive(Debug, Clone)]
pub struct MediaToolStatus {
    pub tool_name: String,
    pub is_installed: bool,
    pub executable_path: PathBuf,
}

pub struct MediaToolUpdaterService {
    bin_dir: PathBuf,
    client: reqwest::Client,
    yt_dlp_base_override: Option<String>,
}

const MAX_SUMS_TEXT_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
const MAX_TOOL_DOWNLOAD_BYTES: u64 = 350 * 1024 * 1024; // 350 MiB
const MAX_TOOL_BINARY_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB

impl MediaToolUpdaterService {
    pub fn new(bin_dir: PathBuf) -> Self {
        let https_only = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() != "https" {
                attempt.error("HTTPS downgrade redirect blocked")
            } else {
                attempt.follow()
            }
        });
        let client = reqwest::Client::builder()
            .user_agent("JustDownIt/1.0.6")
            .redirect(https_only)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .expect("reqwest client");
        Self {
            bin_dir,
            client,
            yt_dlp_base_override: None,
        }
    }

    pub fn with_yt_dlp_base_override(bin_dir: PathBuf, base_url: String) -> Self {
        let trimmed = base_url.trim_end_matches('/').to_string();
        let mut svc = Self::new(bin_dir);
        if trimmed.starts_with("http://") {
            svc.client = reqwest::Client::builder()
                .user_agent("JustDownIt/1.0.6")
                .redirect(reqwest::redirect::Policy::limited(5))
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(Duration::from_secs(30))
                .build()
                .expect("reqwest test client");
        }
        svc.yt_dlp_base_override = Some(trimmed);
        svc
    }

    pub fn yt_dlp_status(&self) -> MediaToolStatus {
        let feed = resolve_tool_download_urls(TargetOs::current());
        let path = self.bin_dir.join(feed.yt_dlp_filename);
        MediaToolStatus {
            tool_name: "yt-dlp".to_string(),
            is_installed: path.is_file(),
            executable_path: path,
        }
    }

    pub fn ffmpeg_status(&self) -> MediaToolStatus {
        let feed = resolve_tool_download_urls(TargetOs::current());
        let path = self.bin_dir.join(feed.ffmpeg_filename);
        MediaToolStatus {
            tool_name: "ffmpeg".to_string(),
            is_installed: path.is_file(),
            executable_path: path,
        }
    }

    /// Downloads `yt-dlp` over HTTPS, fetches `SHA2-256SUMS`, verifies SHA-256 of the streamed
    /// temp binary before marking executable and atomically replacing the installed binary.
    pub async fn update_yt_dlp(&self) -> Result<PathBuf> {
        self.update_yt_dlp_internal(None, None).await
    }

    async fn update_yt_dlp_internal(
        &self,
        cb: Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<PathBuf> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(CoreError::Canceled);
        }
        let feed = resolve_tool_download_urls(TargetOs::current());
        let (binary_url, sums_url) = match &self.yt_dlp_base_override {
            Some(base) => (
                format!("{base}/{}", feed.yt_dlp_asset_name),
                format!("{base}/SHA2-256SUMS"),
            ),
            None => (
                feed.yt_dlp_url.to_string(),
                feed.yt_dlp_sha256_url.to_string(),
            ),
        };

        if self.yt_dlp_base_override.is_none() {
            validate_trusted_github_https_url(&binary_url)?;
            validate_trusted_github_https_url(&sums_url)?;
        }

        emit_tool_progress(
            &cb,
            ManagedToolId::YtDlp,
            ToolTransferStage::Resolving,
            0,
            0,
            0.0,
            "Fetching SHA2-256SUMS...",
        );

        // 1. Fetch official SHA2-256SUMS first.
        let sums_resp = self
            .client
            .get(&sums_url)
            .send()
            .await
            .map_err(|e| CoreError::Http {
                status: e.status().map(|s| s.as_u16()),
                message: e.to_string(),
            })?;
        if !sums_resp.status().is_success() {
            return Err(CoreError::Security(format!(
                "refusing yt-dlp install: SHA2-256SUMS fetch returned HTTP {}",
                sums_resp.status()
            )));
        }
        if sums_resp
            .content_length()
            .is_some_and(|n| n > MAX_SUMS_TEXT_BYTES as u64)
        {
            return Err(CoreError::Security(
                "SHA2-256SUMS response exceeds 2 MiB safety cap".into(),
            ));
        }
        let mut sums_buf = Vec::new();
        let mut sums_stream = sums_resp.bytes_stream();
        while let Some(chunk) = sums_stream.next().await {
            let data = chunk.map_err(|e| CoreError::Http {
                status: None,
                message: e.to_string(),
            })?;
            if sums_buf.len().saturating_add(data.len()) > MAX_SUMS_TEXT_BYTES {
                return Err(CoreError::Security(
                    "SHA2-256SUMS response exceeds 2 MiB safety cap".into(),
                ));
            }
            sums_buf.extend_from_slice(&data);
        }
        let sums_text = String::from_utf8_lossy(&sums_buf).into_owned();
        let table = parse_sha256_sums(&sums_text);
        let expected_sha = table.get(feed.yt_dlp_asset_name).ok_or_else(|| {
            CoreError::Security(format!(
                "SHA2-256SUMS missing entry for {}",
                feed.yt_dlp_asset_name
            ))
        })?;

        tokio::fs::create_dir_all(&self.bin_dir).await?;
        let dest = self.bin_dir.join(feed.yt_dlp_filename);
        let temp = self.bin_dir.join(format!(
            "{}.{}.tmp",
            feed.yt_dlp_filename,
            uuid::Uuid::new_v4().simple()
        ));

        // 2. Stream binary to temporary file without buffering entire payload in RAM.
        let dl_res = self
            .stream_to_file_with_progress(&binary_url, &temp, ManagedToolId::YtDlp, &cb, cancel)
            .await;
        if let Err(e) = dl_res {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(e);
        }

        emit_tool_progress(
            &cb,
            ManagedToolId::YtDlp,
            ToolTransferStage::Verifying,
            0,
            0,
            0.0,
            "Verifying SHA-256...",
        );

        // 3. Strictly verify SHA-256 BEFORE chmod +x or replacing dest.
        let verify = HashVerifier::verify(&temp, HashAlgorithmType::Sha256, expected_sha).await;
        match verify {
            Ok(res) if res.is_match => {}
            Ok(res) => {
                let _ = tokio::fs::remove_file(&temp).await;
                return Err(CoreError::Security(format!(
                    "yt-dlp SHA-256 mismatch: expected {}, got {}",
                    res.expected_hash, res.actual_hash
                )));
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&temp).await;
                return Err(e);
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755));
        }

        if let Err(e) = replace_file_safely(&temp, &dest).await {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(e);
        }
        emit_tool_progress(
            &cb,
            ManagedToolId::YtDlp,
            ToolTransferStage::Completed,
            0,
            0,
            0.0,
            "Installed",
        );
        Ok(dest)
    }

    pub fn find_binary_anywhere(
        &self,
        id: ManagedToolId,
        install_dir: Option<&Path>,
    ) -> Option<PathBuf> {
        let bin_name = id.binary_filename(TargetOs::current());
        let managed = self.bin_dir.join(bin_name);
        if managed.is_file() {
            return Some(managed);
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

    pub async fn update_ffmpeg(&self) -> Result<PathBuf> {
        self.update_ffmpeg_suite_internal(false, None, None).await
    }

    async fn stream_to_file_with_progress(
        &self,
        url: &str,
        dest: &Path,
        tool_id: ManagedToolId,
        cb: &Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<()> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(CoreError::Canceled);
        }
        ActivityLog::record(
            "INFO",
            "Tools",
            &format!("Downloading {} from {url}", tool_id.display_name()),
        );
        let resp = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| CoreError::Http {
                status: e.status().map(|s| s.as_u16()),
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("tool download failed: HTTP {}", resp.status()),
            });
        }

        let total_bytes = resp.content_length().unwrap_or(0);
        if total_bytes > MAX_TOOL_DOWNLOAD_BYTES {
            return Err(CoreError::Security(format!(
                "tool archive exceeds {} MiB safety cap",
                MAX_TOOL_DOWNLOAD_BYTES / (1024 * 1024)
            )));
        }
        let mut downloaded_bytes: u64 = 0;
        let mut last_tick = Instant::now();
        let mut last_bytes: u64 = 0;
        let mut smoothed_bps: f64 = 0.0;

        emit_tool_progress(
            cb,
            tool_id,
            ToolTransferStage::Downloading,
            0,
            total_bytes,
            0.0,
            "Downloading...",
        );

        let mut file = tokio::fs::File::create(dest).await?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                return Err(CoreError::Canceled);
            }
            let data = chunk.map_err(|e| CoreError::Http {
                status: None,
                message: e.to_string(),
            })?;
            downloaded_bytes = downloaded_bytes.saturating_add(data.len() as u64);
            if downloaded_bytes > MAX_TOOL_DOWNLOAD_BYTES {
                return Err(CoreError::Security(format!(
                    "tool download exceeded {} MiB safety cap",
                    MAX_TOOL_DOWNLOAD_BYTES / (1024 * 1024)
                )));
            }
            file.write_all(&data).await?;

            let elapsed = last_tick.elapsed().as_secs_f64();
            if elapsed >= 0.12 {
                let delta = downloaded_bytes.saturating_sub(last_bytes) as f64;
                let instant_bps = delta / elapsed.max(0.001);
                smoothed_bps = if smoothed_bps <= 1.0 {
                    instant_bps
                } else {
                    smoothed_bps * 0.55 + instant_bps * 0.45
                };
                last_bytes = downloaded_bytes;
                last_tick = Instant::now();
                emit_tool_progress(
                    cb,
                    tool_id,
                    ToolTransferStage::Downloading,
                    downloaded_bytes,
                    total_bytes,
                    smoothed_bps,
                    "Downloading...",
                );
            }
        }
        file.flush().await?;
        emit_tool_progress(
            cb,
            tool_id,
            ToolTransferStage::Downloading,
            downloaded_bytes,
            total_bytes.max(downloaded_bytes),
            smoothed_bps,
            "Download complete",
        );
        Ok(())
    }

    pub async fn uninstall_yt_dlp(&self) -> Result<()> {
        let path = self.yt_dlp_status().executable_path;
        if tokio::fs::try_exists(&path).await? {
            tokio::fs::remove_file(&path).await?;
        }
        Ok(())
    }

    pub async fn uninstall_ffmpeg(&self) -> Result<()> {
        let path = self.ffmpeg_status().executable_path;
        if tokio::fs::try_exists(&path).await? {
            tokio::fs::remove_file(&path).await?;
        }
        Ok(())
    }

    /// Inspects all 6 companion tools concurrently (disk size, live `--version` execution test,
    /// architecture & compatibility verification).
    pub async fn inspect_all_tools(&self, custom_curl_path: Option<&str>) -> Vec<ManagedToolInfo> {
        let mut results = Vec::with_capacity(ManagedToolId::ALL.len());
        for &id in ManagedToolId::ALL {
            let custom = if id == ManagedToolId::CurlImpersonate {
                custom_curl_path
            } else {
                None
            };
            results.push(self.inspect_tool(id, custom).await);
        }
        results
    }

    /// Inspects a single tool: resolves managed `bin/` path or system `PATH`, measures exact
    /// binary size on disk, runs a 3-second bounded `--version` probe to verify it executes
    /// cleanly on the current OS/architecture, and classifies compatibility.
    pub async fn inspect_tool(
        &self,
        id: ManagedToolId,
        custom_override_path: Option<&str>,
    ) -> ManagedToolInfo {
        let target = TargetOs::current();
        let arch_label = format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH);
        let bin_name = id.binary_filename(target);
        let managed_path = self.bin_dir.join(bin_name);
        let can_download = id.supports_direct_download(target);

        let (resolved, is_managed) = if managed_path.is_file() {
            (Some(managed_path), true)
        } else if let Some(custom) = custom_override_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_file())
        {
            (Some(custom), false)
        } else if let Some(sys_path) = find_binary_in_path(bin_name) {
            (Some(sys_path), false)
        } else {
            (None, false)
        };

        let Some(exe_path) = resolved else {
            return ManagedToolInfo {
                id,
                display_name: id.display_name().to_string(),
                is_installed: false,
                is_managed: false,
                executable_path: None,
                size_bytes: 0,
                version: None,
                compatibility: ToolCompatibility::Missing,
                compatibility_note: "Not installed".to_string(),
                arch_label,
                can_download,
                can_delete: false,
            };
        };

        let size_bytes = tokio::fs::metadata(&exe_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);

        if size_bytes < 1024 {
            return ManagedToolInfo {
                id,
                display_name: id.display_name().to_string(),
                is_installed: true,
                is_managed,
                executable_path: Some(exe_path),
                size_bytes,
                version: None,
                compatibility: ToolCompatibility::Incompatible,
                compatibility_note: "Corrupted / empty binary (click Repair)".to_string(),
                arch_label,
                can_download,
                can_delete: is_managed,
            };
        }

        let probe = probe_tool_version(&exe_path, id.version_args()).await;
        match probe {
            Ok(ver) => {
                let source_tag = if is_managed { "Managed" } else { "System PATH" };
                ManagedToolInfo {
                    id,
                    display_name: id.display_name().to_string(),
                    is_installed: true,
                    is_managed,
                    executable_path: Some(exe_path),
                    size_bytes,
                    version: Some(ver),
                    compatibility: ToolCompatibility::Healthy,
                    compatibility_note: format!("Compatible · Active ({source_tag})"),
                    arch_label,
                    can_download,
                    can_delete: is_managed,
                }
            }
            Err(err) => ManagedToolInfo {
                id,
                display_name: id.display_name().to_string(),
                is_installed: true,
                is_managed,
                executable_path: Some(exe_path),
                size_bytes,
                version: None,
                compatibility: ToolCompatibility::Incompatible,
                compatibility_note: format!("Execution check failed: {err}"),
                arch_label,
                can_download,
                can_delete: is_managed,
            },
        }
    }

    /// Downloads/installs a managed companion tool into `bin/`.
    pub async fn install_tool(&self, id: ManagedToolId) -> Result<PathBuf> {
        self.install_tool_internal(id, None, None).await
    }

    /// Downloads/installs a managed companion tool while emitting live transfer progress.
    pub async fn install_tool_with_progress<F>(
        &self,
        id: ManagedToolId,
        on_progress: F,
    ) -> Result<PathBuf>
    where
        F: Fn(ToolDownloadProgress) + Send + Sync + 'static,
    {
        self.install_tool_with_progress_cancellable(id, None, on_progress)
            .await
    }

    /// Downloads/installs a managed companion tool with live progress and independent cancellation.
    pub async fn install_tool_with_progress_cancellable<F>(
        &self,
        id: ManagedToolId,
        cancel: Option<Arc<AtomicBool>>,
        on_progress: F,
    ) -> Result<PathBuf>
    where
        F: Fn(ToolDownloadProgress) + Send + Sync + 'static,
    {
        let cb: ToolProgressCb = Arc::new(on_progress);
        let res = self
            .install_tool_internal(id, Some(Arc::clone(&cb)), cancel.as_ref())
            .await;
        match &res {
            Ok(p) => {
                ActivityLog::record(
                    "INFO",
                    "Tools",
                    &format!("Installed {} at {}", id.display_name(), p.display()),
                );
                emit_tool_progress(
                    &Some(cb),
                    id,
                    ToolTransferStage::Completed,
                    0,
                    0,
                    0.0,
                    "Installed",
                );
            }
            Err(e) => {
                ActivityLog::record(
                    "ERROR",
                    "Tools",
                    &format!("Install {} failed: {e}", id.display_name()),
                );
                emit_tool_progress(
                    &Some(cb),
                    id,
                    ToolTransferStage::Failed,
                    0,
                    0,
                    0.0,
                    e.to_string(),
                );
            }
        }
        res
    }

    async fn install_tool_internal(
        &self,
        id: ManagedToolId,
        cb: Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<PathBuf> {
        match id {
            ManagedToolId::YtDlp => self.update_yt_dlp_internal(cb, cancel).await,
            ManagedToolId::Ffmpeg => {
                // Also extract ffprobe alongside ffmpeg when present in the same archive.
                self.update_ffmpeg_suite_internal(false, cb, cancel).await
            }
            ManagedToolId::Ffprobe => self.update_ffmpeg_suite_internal(true, cb, cancel).await,
            ManagedToolId::Deno => self.install_deno_internal(cb, cancel).await,
            ManagedToolId::Aria2c => self.install_aria2c_internal(cb, cancel).await,
            ManagedToolId::CurlImpersonate => {
                self.install_curl_impersonate_internal(cb, cancel).await
            }
        }
    }

    /// Repairs a managed tool by removing any corrupted local copy, re-downloading cleanly,
    /// and running a live `--version` verification check.
    pub async fn repair_tool(&self, id: ManagedToolId) -> Result<ManagedToolInfo> {
        let _ = self.delete_tool(id).await;
        let path = self.install_tool(id).await?;
        let info = self.inspect_tool(id, None).await;
        if info.compatibility != ToolCompatibility::Healthy {
            return Err(CoreError::Platform(format!(
                "{} installed at {} but failed health check: {}",
                id.display_name(),
                path.display(),
                info.compatibility_note
            )));
        }
        Ok(info)
    }

    /// Repairs a managed tool while emitting live transfer progress.
    pub async fn repair_tool_with_progress<F>(
        &self,
        id: ManagedToolId,
        on_progress: F,
    ) -> Result<ManagedToolInfo>
    where
        F: Fn(ToolDownloadProgress) + Send + Sync + 'static,
    {
        self.repair_tool_with_progress_cancellable(id, None, on_progress)
            .await
    }

    /// Repairs a managed tool with live progress and independent cancellation.
    pub async fn repair_tool_with_progress_cancellable<F>(
        &self,
        id: ManagedToolId,
        cancel: Option<Arc<AtomicBool>>,
        on_progress: F,
    ) -> Result<ManagedToolInfo>
    where
        F: Fn(ToolDownloadProgress) + Send + Sync + 'static,
    {
        ActivityLog::record("INFO", "Tools", &format!("Repairing {}", id.display_name()));
        let _ = self.delete_tool(id).await;
        let path = self
            .install_tool_with_progress_cancellable(id, cancel, on_progress)
            .await?;
        let info = self.inspect_tool(id, None).await;
        if info.compatibility != ToolCompatibility::Healthy {
            return Err(CoreError::Platform(format!(
                "{} installed at {} but failed health check: {}",
                id.display_name(),
                path.display(),
                info.compatibility_note
            )));
        }
        Ok(info)
    }

    /// Safely deletes only the JustDownIt-managed binary inside `bin/`.
    pub async fn delete_tool(&self, id: ManagedToolId) -> Result<()> {
        let target = TargetOs::current();
        let path = self.bin_dir.join(id.binary_filename(target));
        if tokio::fs::try_exists(&path).await? {
            tokio::fs::remove_file(&path).await?;
        }
        ActivityLog::record(
            "INFO",
            "Tools",
            &format!("Deleted managed {}", id.display_name()),
        );
        Ok(())
    }

    async fn update_ffmpeg_suite_internal(
        &self,
        return_ffprobe: bool,
        cb: Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<PathBuf> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(CoreError::Canceled);
        }
        let tool_id = if return_ffprobe {
            ManagedToolId::Ffprobe
        } else {
            ManagedToolId::Ffmpeg
        };
        let target = TargetOs::current();
        let feed = resolve_tool_download_urls(target);
        let url = feed
            .ffmpeg_url
            .ok_or_else(|| CoreError::Platform("no FFmpeg feed configured for this OS".into()))?;
        let parsed = Url::parse(url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid FFmpeg URL: {e}")))?;
        if parsed.scheme() != "https" {
            return Err(CoreError::Security(
                "FFmpeg download URL must use HTTPS".into(),
            ));
        }

        tokio::fs::create_dir_all(&self.bin_dir).await?;
        let archive_tmp = self
            .bin_dir
            .join(format!("ffmpeg_pkg_{}.tmp", uuid::Uuid::new_v4().simple()));
        if let Err(e) = self
            .stream_to_file_with_progress(url, &archive_tmp, tool_id, &cb, cancel)
            .await
        {
            let _ = tokio::fs::remove_file(&archive_tmp).await;
            return Err(e);
        }

        emit_tool_progress(
            &cb,
            tool_id,
            ToolTransferStage::Extracting,
            0,
            0,
            0.0,
            "Extracting archive...",
        );

        let ffmpeg_name = ManagedToolId::Ffmpeg.binary_filename(target);
        let ffprobe_name = ManagedToolId::Ffprobe.binary_filename(target);
        let dest_ffmpeg = self.bin_dir.join(ffmpeg_name);
        let dest_ffprobe = self.bin_dir.join(ffprobe_name);
        let tmp_ffmpeg = self.bin_dir.join(format!(
            "{ffmpeg_name}.{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        let tmp_ffprobe = self.bin_dir.join(format!(
            "{ffprobe_name}.{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));

        let extract_res = if url.ends_with(".zip") {
            let arch = archive_tmp.clone();
            let out_ff = tmp_ffmpeg.clone();
            let out_fp = tmp_ffprobe.clone();
            let name_ff = ffmpeg_name.to_string();
            let name_fp = ffprobe_name.to_string();
            tokio::task::spawn_blocking(move || -> Result<bool> {
                extract_single_zip_binary(&arch, &name_ff, &out_ff)?;
                let has_probe = extract_single_zip_binary(&arch, &name_fp, &out_fp).is_ok();
                Ok(has_probe)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("ffmpeg extract join error: {e}")))?
        } else if url.ends_with(".tar.xz") {
            let arch = archive_tmp.clone();
            let out_ff = tmp_ffmpeg.clone();
            let out_fp = tmp_ffprobe.clone();
            let staging = self
                .bin_dir
                .join(format!("ffmpeg_stage_{}", uuid::Uuid::new_v4().simple()));
            let name_ff = ffmpeg_name.to_string();
            let name_fp = ffprobe_name.to_string();
            let stage_c = staging.clone();
            let res = tokio::task::spawn_blocking(move || -> Result<bool> {
                std::fs::create_dir_all(&stage_c)?;
                let status = std::process::Command::new("tar")
                    .args(["--no-same-owner", "--no-same-permissions", "-xJf"])
                    .arg(&arch)
                    .arg("-C")
                    .arg(&stage_c)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map_err(|e| {
                        CoreError::Platform(format!(
                            "tar/xz unavailable to extract Linux FFmpeg archive: {e}"
                        ))
                    })?;
                if !status.success() {
                    return Err(CoreError::Platform(format!(
                        "tar -xJf failed with exit code {:?}",
                        status.code()
                    )));
                }
                let canon_stage = std::fs::canonicalize(&stage_c)?;
                let found_ff = find_file_recursive(&stage_c, &name_ff).ok_or_else(|| {
                    CoreError::NotFound(format!("'{name_ff}' not found inside tar.xz archive"))
                })?;
                if !std::fs::canonicalize(&found_ff)?.starts_with(&canon_stage) {
                    return Err(CoreError::Security(
                        "extracted ffmpeg binary escaped staging directory".into(),
                    ));
                }
                std::fs::copy(&found_ff, &out_ff)?;
                let has_probe = if let Some(found_fp) = find_file_recursive(&stage_c, &name_fp) {
                    std::fs::canonicalize(&found_fp)
                        .ok()
                        .is_some_and(|p| p.starts_with(&canon_stage))
                        && std::fs::copy(&found_fp, &out_fp).is_ok()
                } else {
                    false
                };
                Ok(has_probe)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("ffmpeg tar.xz extract join error: {e}")))?;
            let _ = tokio::fs::remove_dir_all(&staging).await;
            res
        } else {
            Err(CoreError::Platform(
                "unsupported FFmpeg archive format for this OS".into(),
            ))
        };

        let _ = tokio::fs::remove_file(&archive_tmp).await;
        let has_probe = match extract_res {
            Ok(v) => v,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp_ffmpeg).await;
                let _ = tokio::fs::remove_file(&tmp_ffprobe).await;
                return Err(e);
            }
        };

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp_ffmpeg, std::fs::Permissions::from_mode(0o755));
            if has_probe {
                let _ =
                    std::fs::set_permissions(&tmp_ffprobe, std::fs::Permissions::from_mode(0o755));
            }
        }
        replace_file_safely(&tmp_ffmpeg, &dest_ffmpeg).await?;
        if has_probe {
            let _ = replace_file_safely(&tmp_ffprobe, &dest_ffprobe).await;
        } else {
            let _ = tokio::fs::remove_file(&tmp_ffprobe).await;
            if return_ffprobe {
                return Err(CoreError::NotFound(
                    "ffprobe was not bundled in this platform's FFmpeg ZIP archive".into(),
                ));
            }
        }
        Ok(if return_ffprobe {
            dest_ffprobe
        } else {
            dest_ffmpeg
        })
    }

    async fn install_deno_internal(
        &self,
        cb: Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<PathBuf> {
        let target = TargetOs::current();
        let url = match target {
            TargetOs::WindowsX64 => {
                "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip"
            }
            TargetOs::LinuxX64 => {
                "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-unknown-linux-gnu.zip"
            }
            TargetOs::MacOsArm64 => {
                "https://github.com/denoland/deno/releases/latest/download/deno-aarch64-apple-darwin.zip"
            }
            TargetOs::MacOsX64 => {
                "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-apple-darwin.zip"
            }
        };
        validate_trusted_github_https_url(url)?;
        self.download_and_extract_zip_tool_internal(
            url,
            ManagedToolId::Deno.binary_filename(target),
            ManagedToolId::Deno,
            cb,
            cancel,
        )
        .await
    }

    async fn install_aria2c_internal(
        &self,
        cb: Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<PathBuf> {
        let target = TargetOs::current();
        if target != TargetOs::WindowsX64 {
            return Err(CoreError::Platform(
                "Please install aria2 via your OS package manager (apt/brew install aria2).".into(),
            ));
        }
        emit_tool_progress(
            &cb,
            ManagedToolId::Aria2c,
            ToolTransferStage::Resolving,
            0,
            0,
            0.0,
            "Querying latest release...",
        );
        let api_url = "https://api.github.com/repos/aria2/aria2/releases/latest";
        let asset_url = self
            .resolve_github_release_asset_url(api_url, &["win-64bit", ".zip"])
            .await?;
        validate_trusted_github_https_url(&asset_url)?;
        self.download_and_extract_zip_tool_internal(
            &asset_url,
            ManagedToolId::Aria2c.binary_filename(target),
            ManagedToolId::Aria2c,
            cb,
            cancel,
        )
        .await
    }

    async fn install_curl_impersonate_internal(
        &self,
        cb: Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<PathBuf> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(CoreError::Canceled);
        }
        let target = TargetOs::current();
        emit_tool_progress(
            &cb,
            ManagedToolId::CurlImpersonate,
            ToolTransferStage::Resolving,
            0,
            0,
            0.0,
            "Querying latest release...",
        );
        let api_url = "https://api.github.com/repos/lexiforest/curl-impersonate/releases/latest";
        let filters: &[&str] = match target {
            TargetOs::WindowsX64 => &["win64", ".tar.gz"],
            TargetOs::LinuxX64 => &["x86_64-linux-gnu", ".tar.gz"],
            TargetOs::MacOsArm64 => &["arm64-macos", ".tar.gz"],
            TargetOs::MacOsX64 => &["x86_64-macos", ".tar.gz"],
        };
        let asset_url = self
            .resolve_github_release_asset_url(api_url, filters)
            .await?;
        validate_trusted_github_https_url(&asset_url)?;

        tokio::fs::create_dir_all(&self.bin_dir).await?;
        let archive_tmp = self
            .bin_dir
            .join(format!("curlimp_{}.tar.gz", uuid::Uuid::new_v4().simple()));
        if let Err(e) = self
            .stream_to_file_with_progress(
                &asset_url,
                &archive_tmp,
                ManagedToolId::CurlImpersonate,
                &cb,
                cancel,
            )
            .await
        {
            let _ = tokio::fs::remove_file(&archive_tmp).await;
            return Err(e);
        }

        emit_tool_progress(
            &cb,
            ManagedToolId::CurlImpersonate,
            ToolTransferStage::Extracting,
            0,
            0,
            0.0,
            "Extracting archive...",
        );

        let target_name = ManagedToolId::CurlImpersonate.binary_filename(target);
        let dest = self.bin_dir.join(target_name);
        let temp_bin = self.bin_dir.join(format!(
            "{target_name}.{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));

        let arch = archive_tmp.clone();
        let out = temp_bin.clone();
        let is_win = target == TargetOs::WindowsX64;
        let extract_res =
            tokio::task::spawn_blocking(move || extract_tar_gz_curl_binary(&arch, &out, is_win))
                .await
                .map_err(|e| {
                    CoreError::Internal(format!("curl-impersonate extract join error: {e}"))
                })?;

        let _ = tokio::fs::remove_file(&archive_tmp).await;
        if let Err(e) = extract_res {
            let _ = tokio::fs::remove_file(&temp_bin).await;
            return Err(e);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temp_bin, std::fs::Permissions::from_mode(0o755));
        }
        replace_file_safely(&temp_bin, &dest).await?;
        Ok(dest)
    }

    async fn resolve_github_release_asset_url(
        &self,
        api_url: &str,
        required_substrings: &[&str],
    ) -> Result<String> {
        let resp = self
            .client
            .get(api_url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| CoreError::Http {
                status: e.status().map(|s| s.as_u16()),
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("GitHub release lookup failed: HTTP {}", resp.status()),
            });
        }
        let json: serde_json::Value = resp.json().await.map_err(|e| CoreError::Http {
            status: None,
            message: e.to_string(),
        })?;
        let assets = json
            .get("assets")
            .and_then(|v| v.as_array())
            .ok_or_else(|| CoreError::NotFound("release contains no assets".into()))?;
        for asset in assets {
            let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if required_substrings
                .iter()
                .all(|needle| lower.contains(&needle.to_ascii_lowercase()))
            {
                if let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) {
                    return Ok(url.to_string());
                }
            }
        }
        Err(CoreError::NotFound(format!(
            "no compatible release asset found matching {:?}",
            required_substrings
        )))
    }

    async fn download_and_extract_zip_tool_internal(
        &self,
        url: &str,
        target_filename: &str,
        tool_id: ManagedToolId,
        cb: Option<ToolProgressCb>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<PathBuf> {
        tokio::fs::create_dir_all(&self.bin_dir).await?;
        let archive_tmp = self
            .bin_dir
            .join(format!("tool_zip_{}.tmp", uuid::Uuid::new_v4().simple()));
        if let Err(e) = self
            .stream_to_file_with_progress(url, &archive_tmp, tool_id, &cb, cancel)
            .await
        {
            let _ = tokio::fs::remove_file(&archive_tmp).await;
            return Err(e);
        }

        emit_tool_progress(
            &cb,
            tool_id,
            ToolTransferStage::Extracting,
            0,
            0,
            0.0,
            "Extracting archive...",
        );

        let dest = self.bin_dir.join(target_filename);
        let temp_bin = self.bin_dir.join(format!(
            "{target_filename}.{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));

        let arch = archive_tmp.clone();
        let out = temp_bin.clone();
        let fname = target_filename.to_string();
        let extract_res =
            tokio::task::spawn_blocking(move || extract_single_zip_binary(&arch, &fname, &out))
                .await
                .map_err(|e| CoreError::Internal(format!("tool extract join error: {e}")))?;

        let _ = tokio::fs::remove_file(&archive_tmp).await;
        if let Err(e) = extract_res {
            let _ = tokio::fs::remove_file(&temp_bin).await;
            return Err(e);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temp_bin, std::fs::Permissions::from_mode(0o755));
        }
        replace_file_safely(&temp_bin, &dest).await?;
        Ok(dest)
    }
}

fn find_binary_in_path(filename: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(filename);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

async fn probe_tool_version(exe: &Path, args: &[&str]) -> std::result::Result<String, String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(Duration::from_secs(3), cmd.output())
        .await
        .map_err(|_| "timed out (3s)".to_string())?
        .map_err(|e| e.to_string())?;

    if !output.status.success() {
        return Err(format!("exit code {:?}", output.status.code()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let raw = if !stdout.trim().is_empty() {
        stdout.as_ref()
    } else {
        stderr.as_ref()
    };
    let first_line = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or("OK");
    Ok(parse_clean_version(first_line))
}

fn parse_clean_version(line: &str) -> String {
    let trimmed = line.trim();
    // Extract concise version token from common outputs:
    // "ffmpeg version N-118000-g... Copyright ..." -> "N-118000-g..."
    // "deno 2.1.4 (stable, release, ...)" -> "2.1.4"
    // "aria2 version 1.37.0" -> "1.37.0"
    // "curl 8.10.1 (...)" -> "8.10.1"
    // "2025.01.15" -> "2025.01.15"
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() >= 3 && tokens[1].eq_ignore_ascii_case("version") {
        return tokens[2].chars().take(32).collect();
    }
    if tokens.len() >= 2
        && (tokens[0].eq_ignore_ascii_case("deno")
            || tokens[0].eq_ignore_ascii_case("curl")
            || tokens[0].eq_ignore_ascii_case("aria2c"))
    {
        return tokens[1].chars().take(32).collect();
    }
    trimmed.chars().take(36).collect()
}

fn extract_tar_gz_curl_binary(archive_path: &Path, out_path: &Path, is_win: bool) -> Result<()> {
    let f = std::fs::File::open(archive_path)?;
    let gz = flate2::read::GzDecoder::new(f);
    let mut tar = tar::Archive::new(gz);
    let preferred: &[&str] = if is_win {
        &["curl-impersonate.exe", "curl.exe"]
    } else {
        &["curl-impersonate", "curl-impersonate-chrome", "curl"]
    };
    let entries = tar
        .entries()
        .map_err(|e| CoreError::InvalidArgument(format!("invalid tar.gz: {e}")))?;
    for entry_res in entries {
        let mut entry =
            entry_res.map_err(|e| CoreError::InvalidArgument(format!("tar entry error: {e}")))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|e| CoreError::InvalidArgument(format!("tar path error: {e}")))?;
        let leaf = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if preferred.iter().any(|p| leaf.eq_ignore_ascii_case(p)) {
            let mut out = std::fs::File::create(out_path)?;
            let mut limited = std::io::Read::take(&mut entry, MAX_TOOL_BINARY_BYTES + 1);
            let copied = std::io::copy(&mut limited, &mut out)?;
            if copied > MAX_TOOL_BINARY_BYTES {
                drop(out);
                let _ = std::fs::remove_file(out_path);
                return Err(CoreError::Security(
                    "extracted curl-impersonate binary exceeds 256 MiB safety cap".into(),
                ));
            }
            return Ok(());
        }
    }
    Err(CoreError::NotFound(
        "curl-impersonate binary not found in archive".into(),
    ))
}

fn validate_trusted_github_https_url(raw: &str) -> Result<()> {
    let url = Url::parse(raw)
        .map_err(|e| CoreError::InvalidArgument(format!("invalid tool URL: {e}")))?;
    if url.scheme() != "https" {
        return Err(CoreError::Security("tool URL must use https://".into()));
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let trusted = host == "github.com"
        || host == "objects.githubusercontent.com"
        || host == "release-assets.githubusercontent.com";
    if !trusted {
        return Err(CoreError::Security(format!("untrusted tool host '{host}'")));
    }
    Ok(())
}

async fn replace_file_safely(temp: &Path, dest: &Path) -> Result<()> {
    if tokio::fs::rename(temp, dest).await.is_ok() {
        return Ok(());
    }
    // Windows cannot rename over an existing file; swap via backup so dest is never lost on error.
    let backup = dest.with_extension(format!("bak.{}", uuid::Uuid::new_v4().simple()));
    let moved_old = tokio::fs::try_exists(dest).await.unwrap_or(false)
        && tokio::fs::rename(dest, &backup).await.is_ok();
    match tokio::fs::rename(temp, dest).await {
        Ok(()) => {
            if moved_old {
                let _ = tokio::fs::remove_file(&backup).await;
            }
            Ok(())
        }
        Err(e) => {
            if moved_old {
                let _ = tokio::fs::rename(&backup, dest).await;
            }
            Err(CoreError::Io(e))
        }
    }
}

fn find_file_recursive(root: &Path, filename: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            if p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(filename))
            {
                return Some(p);
            }
        } else if meta.is_dir() {
            if let Some(found) = find_file_recursive(&p, filename) {
                return Some(found);
            }
        }
    }
    None
}

fn extract_single_zip_binary(archive: &Path, target_filename: &str, out_path: &Path) -> Result<()> {
    let f = std::fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(f)
        .map_err(|e| CoreError::InvalidArgument(format!("invalid FFmpeg zip: {e}")))?;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| CoreError::InvalidArgument(format!("zip entry error: {e}")))?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let leaf = Path::new(entry.name())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if leaf.eq_ignore_ascii_case(target_filename) {
            let mut out = std::fs::File::create(out_path)?;
            let mut limited = std::io::Read::take(&mut entry, MAX_TOOL_BINARY_BYTES + 1);
            let copied = std::io::copy(&mut limited, &mut out)?;
            if copied > MAX_TOOL_BINARY_BYTES {
                drop(out);
                let _ = std::fs::remove_file(out_path);
                return Err(CoreError::Security(format!(
                    "extracted '{target_filename}' binary exceeds 256 MiB safety cap"
                )));
            }
            return Ok(());
        }
    }
    Err(CoreError::NotFound(format!(
        "'{target_filename}' not found in FFmpeg archive"
    )))
}
