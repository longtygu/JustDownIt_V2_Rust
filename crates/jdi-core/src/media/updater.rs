use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::engine::hash_verifier::HashVerifier;
use crate::models::HashAlgorithmType;
use crate::updates::github_updater::parse_sha256_sums;
use crate::{CoreError, Result};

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

impl MediaToolUpdaterService {
    pub fn new(bin_dir: PathBuf) -> Self {
        let client = reqwest::Client::builder()
            .user_agent("JustDownIt/1.0.0")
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
        let mut svc = Self::new(bin_dir);
        svc.yt_dlp_base_override = Some(base_url.trim_end_matches('/').to_string());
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
        let sums_text = sums_resp.text().await.map_err(|e| CoreError::Http {
            status: None,
            message: e.to_string(),
        })?;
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
        let dl_res = self.stream_to_file(&binary_url, &temp).await;
        if let Err(e) = dl_res {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(e);
        }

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
        Ok(dest)
    }

    pub async fn update_ffmpeg(&self) -> Result<PathBuf> {
        let feed = resolve_tool_download_urls(TargetOs::current());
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
        if let Err(e) = self.stream_to_file(url, &archive_tmp).await {
            let _ = tokio::fs::remove_file(&archive_tmp).await;
            return Err(e);
        }

        let dest = self.bin_dir.join(feed.ffmpeg_filename);
        let temp_bin = self.bin_dir.join(format!(
            "{}.{}.tmp",
            feed.ffmpeg_filename,
            uuid::Uuid::new_v4().simple()
        ));

        let extract_res = if url.ends_with(".zip") {
            let arch = archive_tmp.clone();
            let out = temp_bin.clone();
            let target_name = feed.ffmpeg_filename.to_string();
            tokio::task::spawn_blocking(move || {
                extract_single_zip_binary(&arch, &target_name, &out)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("ffmpeg extract join error: {e}")))?
        } else {
            Err(CoreError::Platform(
                "non-ZIP FFmpeg archive requires external tar/xz extraction or system package manager"
                    .into(),
            ))
        };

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

    async fn stream_to_file(&self, url: &str, dest: &Path) -> Result<()> {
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

        let mut file = tokio::fs::File::create(dest).await?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let data = chunk.map_err(|e| CoreError::Http {
                status: None,
                message: e.to_string(),
            })?;
            file.write_all(&data).await?;
        }
        file.flush().await?;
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
            std::io::copy(&mut entry, &mut out)?;
            return Ok(());
        }
    }
    Err(CoreError::NotFound(format!(
        "'{target_filename}' not found in FFmpeg archive"
    )))
}
