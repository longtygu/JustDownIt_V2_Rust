use std::collections::HashMap;
use std::path::{Path, PathBuf};

use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::hash_verifier::HashVerifier;
use crate::media::updater::TargetOs;
use crate::models::HashAlgorithmType;
use crate::text::sanitize_filename;
use crate::{CoreError, Result};

pub const DEFAULT_OWNER: &str = "longtygu";
pub const DEFAULT_REPO: &str = "JustDownIt_V2_Rust";
pub const DEFAULT_REPO_URL: &str = "https://github.com/longtygu/JustDownIt_V2_Rust";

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
    pub release_page_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size_bytes: u64,
    pub expected_sha256: Option<String>,
    pub status_message: String,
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
        let clean_name = rest.trim().trim_start_matches('*').trim();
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
        (TargetOs::WindowsX64, true) => &["win-x64-setup.exe", "win-x64-portable.zip", ".exe"],
        (TargetOs::WindowsX64, false) => &["win-x64-portable.zip", "win-x64-setup.exe", ".zip"],
        (TargetOs::LinuxX64, true) => &["linux-x64.deb", "linux-x64.appimage", "linux-x64.tar.gz"],
        (TargetOs::LinuxX64, false) => &["linux-x64.appimage", "linux-x64.tar.gz", "linux-x64.deb"],
        (TargetOs::MacOsArm64, _) => &["macos-arm64.dmg", "macos-arm64.tar.gz"],
        (TargetOs::MacOsX64, _) => &["macos-x64.dmg", "macos-x64.tar.gz"],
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
    client: reqwest::Client,
}

impl GitHubAppUpdater {
    pub fn new(current_version: &str, install_dir: PathBuf) -> Self {
        Self::with_api_base(
            current_version,
            install_dir,
            "https://api.github.com".to_string(),
        )
    }

    pub fn with_api_base(current_version: &str, install_dir: PathBuf, api_base: String) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(format!("JustDownIt-V2-Updater/{current_version}"))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("reqwest client");
        Self {
            current_version: normalize_version(current_version),
            install_dir,
            api_base: api_base.trim_end_matches('/').to_string(),
            client,
        }
    }

    pub fn current_version(&self) -> &str {
        &self.current_version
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

        let prefer_installer = !is_dir_writable(&self.install_dir);
        let selected = select_release_asset(&assets, TargetOs::current(), prefer_installer);

        let mut expected_sha256 = None;
        if let Some(asset) = selected {
            if let Some(sums_asset) = assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
            {
                if let Ok(sums_resp) = self.client.get(&sums_asset.download_url).send().await {
                    if let Ok(text) = sums_resp.text().await {
                        let table = parse_sha256_sums(&text);
                        expected_sha256 = table.get(&asset.name).cloned();
                    }
                }
            }
        }

        Ok(AppUpdateInfo {
            current_version: self.current_version.clone(),
            latest_version: latest.clone(),
            is_update_available: is_newer && selected.is_some(),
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
            release_page_url: val
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_REPO_URL)
                .to_string(),
            download_url: selected.map(|a| a.download_url.clone()),
            asset_name: selected.map(|a| a.name.clone()),
            asset_size_bytes: selected.map(|a| a.size_bytes).unwrap_or(0),
            expected_sha256,
            status_message: if is_newer {
                format!("Update v{latest} available.")
            } else {
                "You are running the latest version.".to_string()
            },
        })
    }

    /// Downloads the release artifact and strictly verifies SHA-256 before returning the file path.
    /// Removes the downloaded file immediately if verification fails or SHA-256 is missing.
    pub async fn download_and_verify(
        &self,
        info: &AppUpdateInfo,
        dest_dir: &Path,
    ) -> Result<PathBuf> {
        let download_url = info
            .download_url
            .as_deref()
            .ok_or_else(|| CoreError::InvalidArgument("update missing download URL".into()))?;
        let expected_sha = info.expected_sha256.as_deref().ok_or_else(|| {
            CoreError::Security("refusing to install update without SHA256SUMS.txt digest".into())
        })?;
        let filename = sanitize_filename(info.asset_name.as_deref().unwrap_or("update.bin"));

        tokio::fs::create_dir_all(dest_dir).await?;
        let dest = dest_dir.join(&filename);
        let temp = dest_dir.join(format!("{filename}.download"));

        let resp = self
            .client
            .get(download_url)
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
        let bytes = resp.bytes().await.map_err(|e| CoreError::Http {
            status: None,
            message: e.to_string(),
        })?;
        tokio::fs::write(&temp, &bytes).await?;

        let check = HashVerifier::verify(&temp, HashAlgorithmType::Sha256, expected_sha).await?;
        if !check.is_match {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(CoreError::Security(format!(
                "update SHA-256 mismatch: expected {}, got {}",
                check.expected_hash, check.actual_hash
            )));
        }

        if tokio::fs::try_exists(&dest).await? {
            tokio::fs::remove_file(&dest).await?;
        }
        tokio::fs::rename(&temp, &dest).await?;
        Ok(dest)
    }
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
