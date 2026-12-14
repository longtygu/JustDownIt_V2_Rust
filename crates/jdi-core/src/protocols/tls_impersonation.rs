use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::models::{PortableSettings, ProxyConfig, ProxyType};
use crate::{CoreError, Result};

#[cfg(windows)]
const CANDIDATE_BINARIES: &[&str] = &[
    "curl-impersonate.exe",
    "curl-impersonate-chrome.exe",
    "curl_chrome131.exe",
    "curl_chrome116.exe",
    "curl_ff117.exe",
];

#[cfg(not(windows))]
const CANDIDATE_BINARIES: &[&str] = &[
    "curl-impersonate",
    "curl-impersonate-chrome",
    "curl_chrome131",
    "curl_chrome116",
    "curl_ff117",
];

#[derive(Debug, Clone)]
pub struct TlsImpersonationResult {
    pub succeeded: bool,
    pub bytes_downloaded: u64,
    pub diagnostic_message: String,
}

fn escape_curl_config_value(val: &str) -> Result<String> {
    if val.contains(['\r', '\n', '\0']) {
        return Err(CoreError::Security(
            "header/cookie value contains forbidden control characters".into(),
        ));
    }
    Ok(val.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Builds a curl `--config -` stdin payload so URLs, Authorization headers, cookies, and proxy
/// credentials NEVER appear on OS process command lines.
pub fn build_curl_stdin_config(
    url: &str,
    dest_temp_path: &Path,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
    proxy: Option<&ProxyConfig>,
) -> Result<String> {
    let mut out = String::new();
    out.push_str("fail\n");
    out.push_str("location\n");
    out.push_str("silent\n");
    out.push_str("show-error\n");
    out.push_str("continue-at = \"-\"\n");
    out.push_str(&format!("url = \"{}\"\n", escape_curl_config_value(url)?));
    out.push_str(&format!(
        "output = \"{}\"\n",
        escape_curl_config_value(&dest_temp_path.to_string_lossy())?
    ));

    for (k, v) in headers {
        if !k.trim().is_empty() {
            let line = format!("{}: {}", k.trim(), v.trim());
            out.push_str(&format!(
                "header = \"{}\"\n",
                escape_curl_config_value(&line)?
            ));
        }
    }

    if let Some(c) = cookies.filter(|s| !s.trim().is_empty()) {
        out.push_str(&format!(
            "cookie = \"{}\"\n",
            escape_curl_config_value(c.trim())?
        ));
    }

    if let Some(p) = proxy {
        if p.proxy_type != ProxyType::None && !p.host.trim().is_empty() && p.port > 0 {
            let scheme = match p.proxy_type {
                ProxyType::Http => "http",
                ProxyType::Https => "https",
                ProxyType::Socks5 => "socks5h",
                ProxyType::None => "http",
            };
            let proxy_url = format!("{scheme}://{}:{}", p.host.trim(), p.port);
            out.push_str(&format!(
                "proxy = \"{}\"\n",
                escape_curl_config_value(&proxy_url)?
            ));
            if let (Some(u), Some(pw)) = (&p.username, &p.password) {
                let creds = format!("{u}:{pw}");
                out.push_str(&format!(
                    "proxy-user = \"{}\"\n",
                    escape_curl_config_value(&creds)?
                ));
            }
        }
    }

    Ok(out)
}

pub struct TlsImpersonationService {
    settings: PortableSettings,
}

impl TlsImpersonationService {
    pub fn new(settings: PortableSettings) -> Self {
        Self { settings }
    }

    pub fn is_available(&self) -> bool {
        self.resolve_executable_path().is_some()
    }

    pub fn resolve_executable_path(&self) -> Option<PathBuf> {
        let configured = self.settings.curl_impersonate_path.trim();
        if !configured.is_empty() {
            let p = PathBuf::from(configured);
            if p.is_file() {
                return Some(p);
            }
        }

        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in CANDIDATE_BINARIES {
                    let candidate = dir.join(name);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }

        None
    }

    pub async fn download(
        &self,
        url: &str,
        dest_temp_path: &Path,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
        proxy: Option<&ProxyConfig>,
    ) -> Result<TlsImpersonationResult> {
        let Some(binary) = self.resolve_executable_path() else {
            return Ok(TlsImpersonationResult {
                succeeded: false,
                bytes_downloaded: 0,
                diagnostic_message: "curl-impersonate binary not configured or found on PATH."
                    .to_string(),
            });
        };

        let config_payload =
            build_curl_stdin_config(url, dest_temp_path, headers, cookies, proxy)?;

        let mut child = Command::new(&binary)
            .args(["--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(config_payload.as_bytes()).await?;
            stdin.shutdown().await?;
        }

        let output = child.wait_with_output().await?;
        let bytes = tokio::fs::metadata(dest_temp_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);

        if output.status.success() {
            Ok(TlsImpersonationResult {
                succeeded: true,
                bytes_downloaded: bytes,
                diagnostic_message: "Downloaded via curl-impersonate fallback.".to_string(),
            })
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Ok(TlsImpersonationResult {
                succeeded: false,
                bytes_downloaded: bytes,
                diagnostic_message: format!(
                    "curl-impersonate failed ({}): {}",
                    output.status,
                    stderr.trim()
                ),
            })
        }
    }
}
