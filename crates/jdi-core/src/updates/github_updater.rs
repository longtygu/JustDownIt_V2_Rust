use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::engine::hash_verifier::HashVerifier;
use crate::media::updater::TargetOs;
use crate::models::HashAlgorithmType;
use crate::text::sanitize_filename;
use crate::{CoreError, Result};

pub const DEFAULT_OWNER: &str = "longtygu";
pub const DEFAULT_REPO: &str = "JustDownIt_V2_Rust";
pub const DEFAULT_REPO_URL: &str = "https://github.com/longtygu/JustDownIt_V2_Rust";
const DEFAULT_API_BASE: &str = "https://api.github.com";

const TRUSTED_GITHUB_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "codeload.github.com",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub is_update_available: bool,
    pub release_title: String,
    pub release_notes: String,
    #[serde(default)]
    pub published_at: String,
    pub release_page_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size_bytes: u64,
    pub expected_sha256: Option<String>,
    pub status_message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateTransferStage {
    Idle,
    Checking,
    Downloading,
    VerifyingSha256,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone)]
pub struct UpdateDownloadProgress {
    pub stage: UpdateTransferStage,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: f64,
    pub eta_seconds: Option<u64>,
    pub message: String,
}

pub fn parse_sha256_sums(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let (Some(hash), Some(rest)) = (parts.next(), parts.next()) else {
            continue;
        };
        let clean_hash = hash.trim().to_ascii_lowercase();
        let clean_name = rest
            .trim()
            .trim_start_matches('*')
            .trim()
            .trim_start_matches("./")
            .trim_start_matches(".\\");
        if clean_hash.len() == 64
            && clean_hash.chars().all(|c| c.is_ascii_hexdigit())
            && !clean_name.is_empty()
        {
            map.insert(clean_name.to_string(), clean_hash);
        }
    }
    map
}

pub fn select_release_asset(
    assets: &[ReleaseAsset],
    target: TargetOs,
    prefer_installer: bool,
) -> Option<&ReleaseAsset> {
    let patterns: &[&str] = match (target, prefer_installer) {
        (TargetOs::WindowsX64, true) => &[
            "win_x64-setup.exe",
            "win-x64-setup.exe",
            "win_x64-portable.zip",
            "win-x64-portable.zip",
        ],
        (TargetOs::WindowsX64, false) => &[
            "win_x64-portable.zip",
            "win-x64-portable.zip",
            "win_x64-setup.exe",
            "win-x64-setup.exe",
        ],
        (TargetOs::LinuxX64, true) => &[
            "ubuntu_x64.deb",
            "linux-x64.deb",
            "linux_x64.appimage",
            "linux-x64.appimage",
            "linux_x64-portable.tar.gz",
            "linux-x64.tar.gz",
        ],
        (TargetOs::LinuxX64, false) => &[
            "linux_x64.appimage",
            "linux-x64.appimage",
            "linux_x64-portable.tar.gz",
            "linux-x64.tar.gz",
            "ubuntu_x64.deb",
            "linux-x64.deb",
        ],
        (TargetOs::MacOsArm64, _) => &[
            "macos_applesilicon_arm64.dmg",
            "macos-arm64.dmg",
            "macos-arm64.tar.gz",
        ],
        (TargetOs::MacOsX64, _) => &["macos_intel_x64.dmg", "macos-x64.dmg", "macos-x64.tar.gz"],
    };

    for pat in patterns {
        if let Some(found) = assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().contains(pat))
        {
            return Some(found);
        }
    }
    None
}

pub struct GitHubAppUpdater {
    current_version: String,
    install_dir: PathBuf,
    api_base: String,
    allow_custom_origin: bool,
    client: reqwest::Client,
}

impl GitHubAppUpdater {
    pub fn new(current_version: &str, install_dir: PathBuf) -> Self {
        Self::build(
            current_version,
            install_dir,
            DEFAULT_API_BASE.to_string(),
            false,
        )
    }

    pub fn with_api_base(current_version: &str, install_dir: PathBuf, api_base: String) -> Self {
        let custom = !api_base
            .trim_end_matches('/')
            .eq_ignore_ascii_case(DEFAULT_API_BASE);
        Self::build(current_version, install_dir, api_base, custom)
    }

    fn build(
        current_version: &str,
        install_dir: PathBuf,
        api_base: String,
        allow_custom_origin: bool,
    ) -> Self {
        let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 10 {
                return attempt.error("too many redirects");
            }
            if !allow_custom_origin && attempt.url().scheme() != "https" {
                return attempt.error("refused downgrade to non-HTTPS redirect");
            }
            attempt.follow()
        });
        let client = reqwest::Client::builder()
            .user_agent(format!("JustDownIt-V2-Updater/{current_version}"))
            .no_gzip()
            .no_deflate()
            .no_brotli()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45))
            .redirect(redirect_policy)
            .build()
            .expect("reqwest client");
        Self {
            current_version: normalize_version(current_version),
            install_dir,
            api_base: api_base.trim_end_matches('/').to_string(),
            allow_custom_origin,
            client,
        }
    }

    pub fn current_version(&self) -> &str {
        &self.current_version
    }

    /// Validates that a download/checksum URL uses HTTPS and points to a trusted GitHub release host
    /// (unless explicitly configured with a test `api_base`, in which case it must match that origin).
    pub fn validate_release_url(&self, raw_url: &str) -> Result<Url> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| CoreError::InvalidArgument(format!("invalid update URL: {e}")))?;
        if self.allow_custom_origin {
            let base = Url::parse(&self.api_base)
                .map_err(|e| CoreError::InvalidArgument(format!("invalid test api_base: {e}")))?;
            if parsed.scheme() == base.scheme()
                && parsed.host_str() == base.host_str()
                && parsed.port_or_known_default() == base.port_or_known_default()
            {
                return Ok(parsed);
            }
            return Err(CoreError::Security(format!(
                "update URL '{raw_url}' does not match configured test origin"
            )));
        }

        if parsed.scheme() != "https" {
            return Err(CoreError::Security(format!(
                "refusing non-HTTPS update URL: {raw_url}"
            )));
        }
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        let trusted = TRUSTED_GITHUB_HOSTS.contains(&host.as_str())
            || host.ends_with(".github.com")
            || host.ends_with(".githubusercontent.com");
        if !trusted {
            return Err(CoreError::Security(format!(
                "refusing untrusted update host '{host}'"
            )));
        }
        Ok(parsed)
    }

    pub async fn check_for_update(&self) -> Result<AppUpdateInfo> {
        let url = format!(
            "{}/repos/{DEFAULT_OWNER}/{DEFAULT_REPO}/releases/latest",
            self.api_base
        );
        let resp = self
            .client
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| CoreError::Http {
                status: e.status().map(|s| s.as_u16()),
                message: e.to_string(),
            })?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(AppUpdateInfo {
                current_version: self.current_version.clone(),
                latest_version: self.current_version.clone(),
                is_update_available: false,
                release_title: String::new(),
                release_notes: String::new(),
                published_at: String::new(),
                release_page_url: format!("{DEFAULT_REPO_URL}/releases"),
                download_url: None,
                asset_name: None,
                asset_size_bytes: 0,
                expected_sha256: None,
                status_message: "No GitHub releases published yet.".to_string(),
            });
        }

        if !resp.status().is_success() {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("GitHub release check failed: HTTP {}", resp.status()),
            });
        }

        let val: Value = resp.json().await.map_err(|e| CoreError::Http {
            status: None,
            message: e.to_string(),
        })?;

        let tag = val
            .get("tag_name")
            .and_then(Value::as_str)
            .unwrap_or(&self.current_version);
        let latest = normalize_version(tag);
        let is_newer = is_semver_newer(&self.current_version, &latest);

        let assets: Vec<ReleaseAsset> = val
            .get("assets")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| {
                        Some(ReleaseAsset {
                            name: a.get("name")?.as_str()?.to_string(),
                            download_url: a.get("browser_download_url")?.as_str()?.to_string(),
                            size_bytes: a.get("size").and_then(Value::as_u64).unwrap_or(0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let has_installer_marker = self.install_dir.join("installed.flag").is_file()
            || self.install_dir.join("unins000.exe").is_file()
            || self.install_dir.join("unins000.dat").is_file();
        let prefer_installer = has_installer_marker || !is_dir_writable(&self.install_dir);
        let selected = select_release_asset(&assets, TargetOs::current(), prefer_installer)
            .filter(|a| self.validate_release_url(&a.download_url).is_ok());

        let mut expected_sha256 = None;
        if let Some(asset) = selected {
            if let Some(sums_asset) = assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
            {
                if self.validate_release_url(&sums_asset.download_url).is_ok() {
                    if let Ok(sums_resp) = self.client.get(&sums_asset.download_url).send().await {
                        const MAX_SUMS_BYTES: usize = 1_048_576;
                        if sums_resp.status().is_success()
                            && !sums_resp
                                .content_length()
                                .is_some_and(|n| n > MAX_SUMS_BYTES as u64)
                        {
                            let mut buf = Vec::new();
                            let mut stream = sums_resp.bytes_stream();
                            let mut ok = true;
                            while let Some(chunk) = stream.next().await {
                                let Ok(data) = chunk else {
                                    ok = false;
                                    break;
                                };
                                if buf.len().saturating_add(data.len()) > MAX_SUMS_BYTES {
                                    ok = false;
                                    break;
                                }
                                buf.extend_from_slice(&data);
                            }
                            if ok {
                                let text = String::from_utf8_lossy(&buf);
                                let table = parse_sha256_sums(&text);
                                expected_sha256 = table.get(&asset.name).cloned();
                            }
                        }
                    }
                }
            }
        }

        let installable = is_newer && selected.is_some() && expected_sha256.is_some();

        Ok(AppUpdateInfo {
            current_version: self.current_version.clone(),
            latest_version: latest.clone(),
            is_update_available: installable,
            release_title: val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&latest)
                .to_string(),
            release_notes: val
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            published_at: val
                .get("published_at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            release_page_url: val
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_REPO_URL)
                .to_string(),
            download_url: selected.map(|a| a.download_url.clone()),
            asset_name: selected.map(|a| a.name.clone()),
            asset_size_bytes: selected.map(|a| a.size_bytes).unwrap_or(0),
            expected_sha256,
            status_message: if installable {
                format!("Update v{latest} available.")
            } else if is_newer {
                format!("Release v{latest} found, awaiting verified SHA256SUMS.txt artifact.")
            } else {
                "You are running the latest version.".to_string()
            },
        })
    }

    /// Streams the release artifact to disk over HTTPS and strictly verifies SHA-256 before
    /// returning the file path. Removes the temp file immediately on any error or mismatch.
    pub async fn download_and_verify(
        &self,
        info: &AppUpdateInfo,
        dest_dir: &Path,
    ) -> Result<PathBuf> {
        let cancel = Arc::new(AtomicBool::new(false));
        self.download_and_verify_with_progress(info, dest_dir, cancel, |_| {})
            .await
    }

    /// Streams the release artifact to disk with live progress, transfer speed (B/s), ETA,
    /// cancellation support, and strict SHA-256 verification.
    pub async fn download_and_verify_with_progress<F>(
        &self,
        info: &AppUpdateInfo,
        dest_dir: &Path,
        cancel: Arc<AtomicBool>,
        mut on_progress: F,
    ) -> Result<PathBuf>
    where
        F: FnMut(UpdateDownloadProgress) + Send,
    {
        let download_url = info
            .download_url
            .as_deref()
            .ok_or_else(|| CoreError::InvalidArgument("update missing download URL".into()))?;
        let validated_url = self.validate_release_url(download_url)?;
        let expected_sha = info.expected_sha256.as_deref().ok_or_else(|| {
            CoreError::Security("refusing to install update without SHA256SUMS.txt digest".into())
        })?;
        let filename = sanitize_filename(info.asset_name.as_deref().unwrap_or("update.bin"));

        tokio::fs::create_dir_all(dest_dir).await?;
        let dest = dest_dir.join(&filename);
        let temp = dest_dir.join(format!(
            "{filename}.{}.download",
            uuid::Uuid::new_v4().simple()
        ));

        let resp = self
            .client
            .get(validated_url)
            .header(reqwest::header::ACCEPT, "application/octet-stream")
            .send()
            .await
            .map_err(|e| CoreError::Http {
                status: e.status().map(|s| s.as_u16()),
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("update download failed: HTTP {}", resp.status()),
            });
        }

        const MAX_UPDATE_ASSET_BYTES: u64 = 512 * 1024 * 1024;
        let total_bytes = resp.content_length().unwrap_or(info.asset_size_bytes);
        if total_bytes > MAX_UPDATE_ASSET_BYTES {
            return Err(CoreError::Security(
                "update asset exceeds 512 MiB safety cap".into(),
            ));
        }
        on_progress(UpdateDownloadProgress {
            stage: UpdateTransferStage::Downloading,
            downloaded_bytes: 0,
            total_bytes,
            speed_bps: 0.0,
            eta_seconds: None,
            message: format!("Downloading {filename}..."),
        });

        let started = Instant::now();
        let mut last_report = Instant::now();
        let mut last_bytes = 0u64;
        let mut downloaded_bytes = 0u64;
        let mut smoothed_speed = 0.0f64;

        // Stream directly to disk instead of buffering entire binary in RAM.
        let write_result: Result<()> = async {
            let mut file = tokio::fs::File::create(&temp).await?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                if cancel.load(Ordering::Relaxed) {
                    return Err(CoreError::Canceled);
                }
                let data = chunk.map_err(|e| CoreError::Http {
                    status: None,
                    message: e.to_string(),
                })?;
                downloaded_bytes = downloaded_bytes.saturating_add(data.len() as u64);
                if downloaded_bytes > MAX_UPDATE_ASSET_BYTES {
                    return Err(CoreError::Security(
                        "update download exceeded 512 MiB safety cap".into(),
                    ));
                }
                file.write_all(&data).await?;

                let now = Instant::now();
                let dt = now.duration_since(last_report).as_secs_f64();
                if last_bytes == 0 || dt >= 0.12 {
                    let delta_b = downloaded_bytes.saturating_sub(last_bytes) as f64;
                    let inst_speed = delta_b / dt.max(0.005);
                    smoothed_speed = if smoothed_speed <= 0.0 {
                        inst_speed
                    } else {
                        smoothed_speed * 0.65 + inst_speed * 0.35
                    };
                    let eta_seconds = if total_bytes > downloaded_bytes && smoothed_speed > 1.0 {
                        Some(
                            ((total_bytes - downloaded_bytes) as f64 / smoothed_speed).ceil()
                                as u64,
                        )
                    } else {
                        None
                    };
                    on_progress(UpdateDownloadProgress {
                        stage: UpdateTransferStage::Downloading,
                        downloaded_bytes,
                        total_bytes,
                        speed_bps: smoothed_speed,
                        eta_seconds,
                        message: format!("Downloading {filename}..."),
                    });
                    last_report = now;
                    last_bytes = downloaded_bytes;
                }
            }
            file.flush().await?;
            Ok(())
        }
        .await;

        if let Err(e) = write_result {
            let _ = tokio::fs::remove_file(&temp).await;
            let stage = if matches!(e, CoreError::Canceled) {
                UpdateTransferStage::Cancelled
            } else {
                UpdateTransferStage::Failed
            };
            on_progress(UpdateDownloadProgress {
                stage,
                downloaded_bytes,
                total_bytes,
                speed_bps: 0.0,
                eta_seconds: None,
                message: e.to_string(),
            });
            return Err(e);
        }

        let avg_speed = downloaded_bytes as f64 / started.elapsed().as_secs_f64().max(0.05);
        on_progress(UpdateDownloadProgress {
            stage: UpdateTransferStage::VerifyingSha256,
            downloaded_bytes,
            total_bytes: total_bytes.max(downloaded_bytes),
            speed_bps: avg_speed,
            eta_seconds: Some(0),
            message: "Verifying SHA-256 checksum...".to_string(),
        });

        let check = match HashVerifier::verify(&temp, HashAlgorithmType::Sha256, expected_sha).await
        {
            Ok(c) => c,
            Err(e) => {
                let _ = tokio::fs::remove_file(&temp).await;
                return Err(e);
            }
        };
        if !check.is_match {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(CoreError::Security(format!(
                "update SHA-256 mismatch: expected {}, got {}",
                check.expected_hash, check.actual_hash
            )));
        }

        if tokio::fs::try_exists(&dest).await? {
            let _ = tokio::fs::remove_file(&dest).await;
        }
        if let Err(e) = tokio::fs::rename(&temp, &dest).await {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(CoreError::Io(e));
        }

        on_progress(UpdateDownloadProgress {
            stage: UpdateTransferStage::Completed,
            downloaded_bytes,
            total_bytes: total_bytes.max(downloaded_bytes),
            speed_bps: avg_speed,
            eta_seconds: Some(0),
            message: format!("Verified & ready: {}", dest.display()),
        });
        Ok(dest)
    }
}

/// Extracts a downloaded update ZIP archive with strict Zip-Slip, entry-count (5,000),
/// and uncompressed byte-size (2 GiB) caps matching v0.2.8+ hardening.
pub fn extract_update_zip_safely(zip_path: &Path, destination_dir: &Path) -> Result<()> {
    const MAX_ENTRIES: usize = 5_000;
    const MAX_TOTAL_UNCOMPRESSED: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB

    std::fs::create_dir_all(destination_dir)?;
    let canonical_root = std::fs::canonicalize(destination_dir)?;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("invalid update zip archive: {e}")))?;

    if archive.len() > MAX_ENTRIES {
        return Err(CoreError::Security(format!(
            "update archive contains too many entries ({})",
            archive.len()
        )));
    }

    let mut total_bytes = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CoreError::Internal(format!("failed to read zip entry {i}: {e}")))?;
        let raw_name = entry.name().replace('\\', "/");
        if raw_name.is_empty() || raw_name.starts_with('/') || raw_name.contains("..") {
            return Err(CoreError::Security(format!(
                "unsafe path in update archive: '{raw_name}'"
            )));
        }
        let Some(rel_path) = entry.enclosed_name() else {
            return Err(CoreError::Security(format!(
                "zip-slip traversal blocked in update archive: '{raw_name}'"
            )));
        };
        let target_path = canonical_root.join(rel_path);
        if !target_path.starts_with(&canonical_root) {
            return Err(CoreError::Security(format!(
                "zip-slip target escaped destination root: '{raw_name}'"
            )));
        }
        if entry.is_symlink() {
            return Err(CoreError::Security(format!(
                "symlink entry blocked in update archive: '{raw_name}'"
            )));
        }
        if entry.is_dir() {
            std::fs::create_dir_all(&target_path)?;
            continue;
        }
        if let Some(parent) = target_path.parent() {
            std::fs::create_dir_all(parent)?;
            let canon_parent = std::fs::canonicalize(parent)?;
            if !canon_parent.starts_with(&canonical_root) {
                return Err(CoreError::Security(format!(
                    "zip-slip parent symlink escape blocked: '{raw_name}'"
                )));
            }
        }
        let mut out = std::fs::File::create(&target_path)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = std::io::Read::read(&mut entry, &mut buf)?;
            if n == 0 {
                break;
            }
            total_bytes = total_bytes.saturating_add(n as u64);
            if total_bytes > MAX_TOTAL_UNCOMPRESSED {
                return Err(CoreError::Security(
                    "update archive exceeds 2 GiB uncompressed safety cap".into(),
                ));
            }
            std::io::Write::write_all(&mut out, &buf[..n])?;
        }
    }
    Ok(())
}

fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

fn is_semver_newer(current: &str, candidate: &str) -> bool {
    match (Version::parse(current), Version::parse(candidate)) {
        (Ok(cur), Ok(cand)) => cand > cur,
        _ => candidate != current,
    }
}

fn is_dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(
        ".jdi_upd_probe_{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    match std::fs::File::create(&probe) {
        Ok(f) => {
            drop(f);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}
