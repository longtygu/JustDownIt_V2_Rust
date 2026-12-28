use std::collections::{HashMap, HashSet};

use jdi_platform::browser_installer::DEFAULT_DETERMINISTIC_EXTENSION_ID;
use serde::{Deserialize, Serialize};
use url::Url;

pub const DEFAULT_LOOPBACK_PORT: u16 = 17892;
pub const EXT_CLIENT_HEADER: &str = "x-jdi-client";
pub const EXT_CLIENT_HEADER_VALUE: &str = "justdownit-v2-extension";
pub const BUNDLED_EXTENSION_VERSION: &str = "2.0.0";

pub const DEFAULT_MONITORED_EXTENSIONS: &[&str] = &[
    ".zip", ".rar", ".7z", ".tar", ".gz", ".iso", ".exe", ".msi", ".mp4", ".mkv", ".webm", ".mp3",
    ".flac", ".m4a", ".pdf",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcEnvelope {
    #[serde(rename = "type", default)]
    pub msg_type: String,
    pub request_id: Option<String>,
    pub url: Option<String>,
    pub filename: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    pub mime_type: Option<String>,
    pub file_size: Option<i64>,
    pub headers: Option<HashMap<String, String>>,
    pub page_url: Option<String>,
    pub page_title: Option<String>,
    pub stream_url: Option<String>,
    pub stream_type: Option<String>,
    pub format_preset: Option<String>,
    // Local IPC CLI / Stdio-MCP control fields (rejected on HTTP loopback bridge)
    pub id: Option<String>,
    pub ids: Option<Vec<String>>,
    pub status: Option<String>,
    pub search: Option<String>,
    pub limit: Option<usize>,
    pub save_directory: Option<String>,
    pub queue_id: Option<String>,
    pub auto_start: Option<bool>,
    pub bytes_per_sec: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SniffedMediaIpcPayload {
    pub page_url: String,
    pub page_title: String,
    pub stream_url: String,
    pub stream_type: String,
    pub headers: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserConfigSyncPayload {
    #[serde(rename = "type")]
    pub msg_type: String,
    pub request_id: Option<String>,
    pub intercept_enabled: bool,
    pub min_file_size_bytes: i64,
    pub monitored_extensions: Vec<String>,
    pub ignored_domains: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcAckPayload {
    #[serde(rename = "type")]
    pub msg_type: String,
    pub request_id: Option<String>,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BrowserDownloadInterceptedEvent {
    pub url: String,
    pub filename: String,
    pub save_directory: String,
    pub category: String,
    pub reported_file_size: i64,
    pub headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BrowserMediaDownloadRequestedEvent {
    pub url: String,
    pub title: Option<String>,
    pub cookies: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub stream_type: Option<String>,
    pub format_preset: Option<String>,
}

/// Strictly validates HTTP `Origin` headers for the `127.0.0.1:17892` loopback browser extension
/// bridge. Rejects missing/blank origins, web origins (`http://`, `https://`, `null`), malformed
/// paths/queries, and unregistered Chromium/Edge extension IDs.
pub fn is_allowed_extension_origin(origin: Option<&str>) -> bool {
    is_allowed_extension_origin_with_ids(origin, &[DEFAULT_DETERMINISTIC_EXTENSION_ID])
}

pub fn is_allowed_extension_origin_with_ids(origin: Option<&str>, allowed_ids: &[&str]) -> bool {
    let Some(raw) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if raw.chars().any(char::is_control) {
        return false;
    }
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !(parsed.path().is_empty() || parsed.path() == "/")
    {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };

    match parsed.scheme().to_ascii_lowercase().as_str() {
        "chrome-extension" | "edge-extension" => {
            host.len() == 32
                && host.bytes().all(|b| matches!(b, b'a'..=b'p' | b'A'..=b'P'))
                && allowed_ids.iter().any(|id| id.eq_ignore_ascii_case(host))
        }
        "moz-extension" | "extension" => {
            // Firefox assigns per-install UUIDs to moz-extension://<uuid>.
            host.len() == 36 && host.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        }
        _ => false,
    }
}

/// Validates that the HTTP `Host` header targets loopback only (mitigating DNS rebinding).
pub fn is_loopback_host_header(host: Option<&str>) -> bool {
    let Some(raw) = host.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    let host_only = if let Some(rest) = lower.strip_prefix("[::1]") {
        if rest.is_empty() || rest.starts_with(':') {
            "[::1]"
        } else {
            return false;
        }
    } else if let Some((h, port)) = lower.rsplit_once(':') {
        if port.parse::<u16>().is_err() {
            return false;
        }
        h
    } else {
        lower.as_str()
    };
    matches!(host_only, "127.0.0.1" | "localhost" | "[::1]")
}

/// Filters dangerous hop-by-hop and framing headers from untrusted user/extension header maps.
pub fn sanitize_user_headers(headers: HashMap<String, String>) -> HashMap<String, String> {
    headers
        .into_iter()
        .filter(|(k, v)| {
            let kt = k.trim();
            if kt.is_empty() || kt.chars().any(char::is_control) || v.chars().any(char::is_control)
            {
                return false;
            }
            !matches!(
                kt.to_ascii_lowercase().as_str(),
                "host"
                    | "content-length"
                    | "transfer-encoding"
                    | "connection"
                    | "keep-alive"
                    | "proxy-connection"
                    | "te"
                    | "trailer"
                    | "upgrade"
            )
        })
        .collect()
}

pub struct ExtensionFilterRules;

impl ExtensionFilterRules {
    pub fn parse_domains(raw: &str) -> Vec<String> {
        if raw.trim().is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        for token in raw.split([',', ';', '\r', '\n', '\t', ' ']) {
            let mut norm = token.trim().to_string();
            if norm.is_empty() {
                continue;
            }
            if norm.contains("://") {
                if let Ok(u) = Url::parse(&norm) {
                    if let Some(h) = u.host_str() {
                        norm = h.to_string();
                    }
                }
            } else if let Some((head, _)) = norm.split_once('/') {
                norm = head.to_string();
            }
            let cleaned = norm.trim_start_matches(['*', '.']).trim_end_matches('.');
            if !cleaned.is_empty() && seen.insert(cleaned.to_ascii_lowercase()) {
                out.push(cleaned.to_string());
            }
        }
        out
    }

    pub fn parse_extensions(raw: &str, fallback: &[&str]) -> Vec<String> {
        if raw.trim().is_empty() {
            return fallback.iter().map(|s| (*s).to_string()).collect();
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        for token in raw.split([',', ';', '\r', '\n', '\t', ' ']) {
            let cleaned = token.trim().trim_start_matches('*');
            if cleaned.is_empty() {
                continue;
            }
            let normalized = if cleaned.starts_with('.') {
                cleaned.to_string()
            } else {
                format!(".{cleaned}")
            };
            if normalized.len() > 1 && seen.insert(normalized.to_ascii_lowercase()) {
                out.push(normalized);
            }
        }
        if out.is_empty() {
            fallback.iter().map(|s| (*s).to_string()).collect()
        } else {
            out
        }
    }
}

/// 1:1 port of v0.2.7 `NamedPipeIpcServer.IsMediaPlatformOrStreamUrl`.
pub fn is_media_platform_or_stream_url(
    url: &Url,
    stream_type: Option<&str>,
    mime_type: Option<&str>,
) -> bool {
    if let Some(st) = stream_type.map(str::trim) {
        if matches!(
            st.to_ascii_lowercase().as_str(),
            "youtube" | "hls" | "dash" | "media"
        ) {
            return true;
        }
    }

    let path_lower = url.path().to_ascii_lowercase();
    if path_lower.ends_with(".m3u8") || path_lower.ends_with(".mpd") {
        return true;
    }

    if let Some(mime) = mime_type.map(|m| m.to_ascii_lowercase()) {
        if mime.contains("mpegurl") || mime.contains("dash+xml") {
            return true;
        }
    }

    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let full_lower = url.as_str().to_ascii_lowercase();

    let is_direct_cdn_video = full_lower.contains("/video/tos/")
        || full_lower.contains("mime_type=video_mp4")
        || host.ends_with(".fbcdn.net")
        || host.ends_with(".cdninstagram.com");
    if is_direct_cdn_video {
        return false;
    }

    host.contains("youtube.com")
        || host == "youtu.be"
        || host.ends_with(".youtu.be")
        || host.contains("tiktok.com")
        || host.contains("vimeo.com")
        || host.contains("bilibili.com")
        || host.contains("dailymotion.com")
        || host.contains("soundcloud.com")
        || host.contains("rumble.com")
        || host.contains("odysee.com")
        || host.contains("streamable.com")
        || host.contains("douyin.com")
        || host == "fb.watch"
        || (host.contains("facebook.com")
            && (full_lower.contains("/videos/")
                || full_lower.contains("/reel/")
                || full_lower.contains("/watch")))
        || (host.contains("instagram.com")
            && (full_lower.contains("/reel/")
                || full_lower.contains("/p/")
                || full_lower.contains("/tv/")))
        || ((host == "x.com"
            || host.ends_with(".x.com")
            || host == "twitter.com"
            || host.ends_with(".twitter.com"))
            && full_lower.contains("/status/"))
        || (host.contains("reddit.com") && full_lower.contains("/comments/"))
        || (host.contains("twitch.tv") && full_lower.contains("/videos/"))
}
