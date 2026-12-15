use std::sync::LazyLock;

use futures_util::StreamExt;
use regex::Regex;
use url::Url;

const MAX_INTERSTITIAL_HTML_BYTES: usize = 512 * 1024;

static GDRIVE_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/file/d/([a-zA-Z0-9_-]{10,})").expect("valid gdrive regex"));
static MEDIAFIRE_DL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"href="(https://download\d+\.mediafire\.com/[^"]+)""#)
        .expect("valid mediafire regex")
});

pub struct HostResolverService;

impl HostResolverService {
    pub fn is_mediafire_host(host: &str) -> bool {
        let lower = host.trim().to_ascii_lowercase();
        lower == "mediafire.com" || lower.ends_with(".mediafire.com")
    }

    /// Resolves known direct-download interstitial URLs (Google Drive, MediaFire, Gofile, Archive.org).
    /// Returns the original URL unchanged if no resolver rule matches.
    pub async fn resolve_url(client: &reqwest::Client, raw_url: &str) -> String {
        let Ok(parsed) = Url::parse(raw_url) else {
            return raw_url.to_string();
        };
        let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
            return raw_url.to_string();
        };

        if host == "drive.google.com" || host == "drive.usercontent.google.com" {
            if let Some(id) = extract_gdrive_file_id(&parsed) {
                return format!(
                    "https://drive.usercontent.google.com/download?id={id}&export=download&confirm=t"
                );
            }
        } else if Self::is_mediafire_host(&host) && parsed.path().contains("/file/") {
            if let Ok(resp) = client.get(raw_url).send().await {
                if resp.status().is_success() {
                    let mut buf = Vec::new();
                    let mut stream = resp.bytes_stream();
                    while let Some(Ok(chunk)) = stream.next().await {
                        let remain = MAX_INTERSTITIAL_HTML_BYTES.saturating_sub(buf.len());
                        if remain == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..chunk.len().min(remain)]);
                        if buf.len() >= MAX_INTERSTITIAL_HTML_BYTES {
                            break;
                        }
                    }
                    let html = String::from_utf8_lossy(&buf);
                    if let Some(direct) = extract_mediafire_download_url(&html) {
                        return direct;
                    }
                }
            }
        } else if host == "archive.org" && parsed.path().starts_with("/details/") {
            if let Some(slug) = parsed.path().strip_prefix("/details/") {
                let clean = slug.trim_matches('/');
                if !clean.is_empty() {
                    return format!("https://archive.org/compress/{clean}");
                }
            }
        }

        raw_url.to_string()
    }
}

fn extract_gdrive_file_id(url: &Url) -> Option<String> {
    if let Some(cap) = GDRIVE_PATH_RE.captures(url.path()) {
        return cap.get(1).map(|m| m.as_str().to_string());
    }
    for (k, v) in url.query_pairs() {
        if k == "id" && v.len() >= 10 {
            return Some(v.into_owned());
        }
    }
    None
}

fn extract_mediafire_download_url(html: &str) -> Option<String> {
    MEDIAFIRE_DL_RE
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}
