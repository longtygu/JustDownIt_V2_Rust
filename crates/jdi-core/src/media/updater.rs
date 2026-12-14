use std::path::PathBuf;

use crate::{CoreError, Result};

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
        #[cfg(target_os = "linux")]
        {
            Self::LinuxX64
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Self::MacOsArm64
        }
        #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
        {
            Self::MacOsX64
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolFeedUrls {
    pub yt_dlp_url: &'static str,
    pub yt_dlp_filename: &'static str,
    pub ffmpeg_url: Option<&'static str>,
    pub ffmpeg_filename: &'static str,
}

pub const fn resolve_tool_download_urls(target: TargetOs) -> ToolFeedUrls {
    match target {
        TargetOs::WindowsX64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
            yt_dlp_filename: "yt-dlp.exe",
            ffmpeg_url: Some(
                "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip",
            ),
            ffmpeg_filename: "ffmpeg.exe",
        },
        TargetOs::LinuxX64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux",
            yt_dlp_filename: "yt-dlp",
            ffmpeg_url: Some(
                "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-linux64-gpl.tar.xz",
            ),
            ffmpeg_filename: "ffmpeg",
        },
        TargetOs::MacOsArm64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
            yt_dlp_filename: "yt-dlp",
            ffmpeg_url: Some("https://ffmpeg.martin-riedl.de/redirect/latest/macos/arm64/release/ffmpeg.zip"),
            ffmpeg_filename: "ffmpeg",
        },
        TargetOs::MacOsX64 => ToolFeedUrls {
            yt_dlp_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
            yt_dlp_filename: "yt-dlp",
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
}

impl MediaToolUpdaterService {
    pub fn new(bin_dir: PathBuf) -> Self {
        let client = reqwest::Client::builder()
            .user_agent("JustDownIt/1.0.0")
            .build()
            .expect("reqwest client");
        Self { bin_dir, client }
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

    pub async fn update_yt_dlp(&self) -> Result<PathBuf> {
        let feed = resolve_tool_download_urls(TargetOs::current());
        tokio::fs::create_dir_all(&self.bin_dir).await?;
        let dest = self.bin_dir.join(feed.yt_dlp_filename);
        let temp = self.bin_dir.join(format!("{}.tmp", feed.yt_dlp_filename));

        let resp = self
            .client
            .get(feed.yt_dlp_url)
            .send()
            .await
            .map_err(|e| CoreError::Http {
                status: e.status().map(|s| s.as_u16()),
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("yt-dlp download failed: HTTP {}", resp.status()),
            });
        }
        let bytes = resp.bytes().await.map_err(|e| CoreError::Http {
            status: None,
            message: e.to_string(),
        })?;
        tokio::fs::write(&temp, &bytes).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755));
        }
        if tokio::fs::try_exists(&dest).await? {
            tokio::fs::remove_file(&dest).await?;
        }
        tokio::fs::rename(&temp, &dest).await?;
        Ok(dest)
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
