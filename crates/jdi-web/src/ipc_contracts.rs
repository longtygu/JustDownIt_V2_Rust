use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use url::Url;

pub const DEFAULT_LOOPBACK_PORT: u16 = 17891;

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

/// Validates HTTP `Origin` headers for the `127.0.0.1:17891` loopback browser extension bridge.
/// Blocks all web origins (`http://`, `https://`, `null`, etc.) while allowing browser extension
/// origins (`chrome-extension://`, `moz-extension://`, `edge-extension://`, `extension://`) and
/// requests without an `Origin` header (local CLI/tests).
pub fn is_allowed_extension_origin(origin: Option<&str>) -> bool {
    let Some(raw) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let lower = raw.to_ascii_lowercase();
    lower.starts_with("chrome-extension://")
        || lower.starts_with("moz-extension://")
        || lower.starts_with("edge-extension://")
        || lower.starts_with("extension://")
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
