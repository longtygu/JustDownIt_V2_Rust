use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use url::Url;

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
    if val.chars().any(char::is_control) {
        return Err(CoreError::Security(
            "curl config value contains forbidden control characters".into(),
        ));
    }
    Ok(val.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Builds a curl `--config -` stdin payload so URLs, Authorization headers, cookies, and proxy
/// credentials NEVER appear on OS process command lines.
/// Enforces `http`/`https`-only protocol allowlists and prevents curl from forwarding sensitive
/// cookies/headers across cross-origin redirects.
pub fn build_curl_stdin_config(
    url: &str,
    dest_temp_path: &Path,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
    proxy: Option<&ProxyConfig>,
) -> Result<String> {
    build_curl_stdin_config_with_options(url, dest_temp_path, headers, cookies, proxy, false)
}

pub fn build_curl_stdin_config_with_options(
    url: &str,
    dest_temp_path: &Path,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
    proxy: Option<&ProxyConfig>,
    allow_resume: bool,
) -> Result<String> {
    let parsed = Url::parse(url.trim())
        .map_err(|e| CoreError::InvalidArgument(format!("invalid TLS impersonation URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(CoreError::Security(format!(
            "TLS impersonation only permits http/https URLs, got '{}'",
            parsed.scheme()
        )));
    }

    let has_sensitive_creds = cookies.is_some_and(|c| !c.trim().is_empty())
        || headers.keys().any(|k| {
            matches!(
                k.trim().to_ascii_lowercase().as_str(),
                "authorization" | "cookie" | "referer"
            )
        });

    let mut out = String::new();
    out.push_str("fail\n");
    out.push_str("proto = \"=http,https\"\n");
    out.push_str("proto-redir = \"=http,https\"\n");
    if !has_sensitive_creds {
        out.push_str("location\n");
        out.push_str("max-redirs = 10\n");
    }
    out.push_str("silent\n");
    out.push_str("show-error\n");
    if allow_resume {
        out.push_str("continue-at = \"-\"\n");
    }
    out.push_str(&format!(
        "url = \"{}\"\n",
        escape_curl_config_value(parsed.as_str())?
    ));
    out.push_str(&format!(
        "output = \"{}\"\n",
        escape_curl_config_value(&dest_temp_path.to_string_lossy())?
    ));

    for (k, v) in headers {
        let kt = k.trim();
        if kt.is_empty() {
            continue;
        }
        if !kt.bytes().all(|b| (0x21..=0x7E).contains(&b) && b != b':') {
            return Err(CoreError::Security(
                "curl header name contains invalid characters".into(),
            ));
        }
        if matches!(
            kt.to_ascii_lowercase().as_str(),
            "host" | "content-length" | "transfer-encoding"
        ) {
            continue;
        }
        let line = format!("{kt}: {}", v.trim());
        out.push_str(&format!(
            "header = \"{}\"\n",
            escape_curl_config_value(&line)?
        ));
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
            if let Some(u) = p.username.as_deref().filter(|s| !s.is_empty()) {
                let creds = match p.password.as_deref() {
                    Some(pw) => format!("{u}:{pw}"),
                    None => format!("{u}:"),
                };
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

        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for sub in [dir.join("bin"), dir.to_path_buf()] {
                    for name in CANDIDATE_BINARIES {
                        let candidate = sub.join(name);
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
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

        let mut config_payload = build_curl_stdin_config_with_options(
            url,
            dest_temp_path,
            headers,
            cookies,
            proxy,
            false,
        )?;

        let mut cmd = Command::new(&binary);
        cmd.args(["--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            let write_res = stdin.write_all(config_payload.as_bytes()).await;
            let _ = stdin.shutdown().await;
            // Zeroize credentials in memory right after streaming to child stdin.
            // SAFETY-free zeroization via mutable byte slice fill.
            let mut bytes = std::mem::take(&mut config_payload).into_bytes();
            bytes.fill(0);
            write_res?;
        }

        let output = tokio::time::timeout(
            std::time::Duration::from_secs(600),
            child.wait_with_output(),
        )
        .await
        .map_err(|_| CoreError::Internal("curl-impersonate timed out after 600s".into()))??;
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
            Ok(TlsImpersonationResult {
                succeeded: false,
                bytes_downloaded: bytes,
                diagnostic_message: format!("curl-impersonate failed ({})", output.status),
            })
        }
    }
}
