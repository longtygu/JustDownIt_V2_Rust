//! Resolves direct binary download URLs from intermediate landing pages on popular file hosts:
//! Google Drive (large-file virus-scan HTML form & `uuid` bypass), MediaFire (`data-scrambled-url`
//! Base64 & downloadButton), Gofile (guest token API), and Archive.org (largest original file).
//! Ported 1:1 from JustDownIt V1 `HostResolverService`.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine;
use futures_util::StreamExt;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// RFC 3986 unreserved-preserving percent-encoding set (`A-Z a-z 0-9 - _ . ~`).
const RFC3986_UNRESERVED_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');
use regex::Regex;
use reqwest::header;
use url::Url;

use crate::protocols::mirror_pool::{build_headers_for_url, DEFAULT_BROWSER_USER_AGENT};
use crate::text::parse_content_disposition_filename;

const MAX_INTERSTITIAL_HTML_BYTES: usize = 2 * 1024 * 1024; // 2 MiB cap
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REDIRECT_HOPS: usize = 8;

static GDRIVE_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)/file/d/([A-Za-z0-9_-]{10,})").expect("valid gdrive regex"));
static GDRIVE_FORM_ACTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<form[^>]+id=["']download-form["'][^>]+action=["']([^"']+)["']|<form[^>]+action=["']([^"']+)["'][^>]+id=["']download-form["']"#)
        .expect("valid gdrive form regex")
});
static HIDDEN_INPUT_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<input\b[^>]*type=["']hidden["'][^>]*>"#).expect("valid hidden input regex")
});
static HTML_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(?P<name>name|value)\s*=\s*(?:"(?P<dq>[^"]*)"|'(?P<sq>[^']*)')"#)
        .expect("valid html attr regex")
});
static GDRIVE_CONFIRM_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)confirm=([0-9A-Za-z_-]+)").expect("valid gdrive confirm regex")
});
static GDRIVE_FILENAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)class=["']uc-name-size["'][^>]*>\s*<a[^>]*>([^<]+)</a>"#)
        .expect("valid gdrive filename regex")
});
static MEDIAFIRE_SCRAMBLED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)data-scrambled-url=["']([A-Za-z0-9+/=]+)["']"#)
        .expect("valid mediafire scrambled regex")
});
static MEDIAFIRE_BUTTON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)id=["']downloadButton["'][^>]+href=["'](https?://[^"']+)["']"#)
        .expect("valid mediafire button regex")
});
static MEDIAFIRE_DL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)href=["'](https?://download\d+\.mediafire\.com/[^"']+)["']"#)
        .expect("valid mediafire direct regex")
});
static GOFILE_CONTENT_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)/d/([A-Za-z0-9]+)").expect("valid gofile regex"));
static ARCHIVE_DETAILS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^/details/([^/?#]+)").expect("valid archive details regex"));

#[derive(Debug, Clone)]
pub struct HostResolveResult {
    pub resolved_url: String,
    pub suggested_filename: Option<String>,
    pub additional_headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub resolver_name: &'static str,
}

pub struct HostResolverService;

impl HostResolverService {
    pub fn is_mediafire_host(host: &str) -> bool {
        let lower = host.trim().to_ascii_lowercase();
        lower == "mediafire.com" || lower.ends_with(".mediafire.com")
    }

    pub fn is_google_drive_host(host: &str) -> bool {
        let lower = host.trim().to_ascii_lowercase();
        lower == "drive.google.com"
            || lower == "docs.google.com"
            || lower == "drive.usercontent.google.com"
    }

    pub fn is_gofile_host(host: &str) -> bool {
        let lower = host.trim().to_ascii_lowercase();
        lower == "gofile.io" || lower.ends_with(".gofile.io")
    }

    pub fn is_archive_org_details(url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        (host == "archive.org" || host.ends_with(".archive.org"))
            && url.path().to_ascii_lowercase().starts_with("/details/")
    }

    pub fn can_resolve(raw_url: &str) -> bool {
        let Ok(parsed) = Url::parse(raw_url.trim()) else {
            return false;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return false;
        }
        let host = parsed.host_str().unwrap_or_default();
        (Self::is_google_drive_host(host) && extract_gdrive_file_id(&parsed).is_some())
            || (Self::is_mediafire_host(host)
                && (parsed.path().to_ascii_lowercase().contains("/file/")
                    || parsed.path().to_ascii_lowercase().contains("/download/")))
            || (Self::is_gofile_host(host) && GOFILE_CONTENT_ID_RE.is_match(parsed.path()))
            || Self::is_archive_org_details(&parsed)
    }

    /// Backwards-compatible wrapper returning only the resolved URL string.
    pub async fn resolve_url(client: &reqwest::Client, raw_url: &str) -> String {
        Self::resolve_detailed(client, raw_url, &HashMap::new(), None)
            .await
            .map(|r| r.resolved_url)
            .unwrap_or_else(|| raw_url.to_string())
    }

    /// Resolves known file-host landing pages into direct binary URLs along with suggested
    /// filenames, required `Referer` headers, and merged `Set-Cookie` tokens.
    pub async fn resolve_detailed(
        client: &reqwest::Client,
        raw_url: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
    ) -> Option<HostResolveResult> {
        let parsed = Url::parse(raw_url.trim()).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        let host = parsed.host_str()?.to_ascii_lowercase();

        if Self::is_google_drive_host(&host) {
            return resolve_google_drive(client, &parsed, headers, cookies).await;
        }
        if Self::is_mediafire_host(&host) {
            return resolve_mediafire(client, &parsed, headers, cookies).await;
        }
        if Self::is_gofile_host(&host) {
            return resolve_gofile(client, &parsed, headers, cookies).await;
        }
        if Self::is_archive_org_details(&parsed) {
            return resolve_archive_org(client, &parsed, headers, cookies).await;
        }

        None
    }

    /// Parses Google Drive's large-file (>100 MB) virus-scan HTML warning page to extract the
    /// confirmed download URL (preserving hidden `id`, `export`, `confirm`, `uuid`, `at` inputs)
    /// and optional suggested filename.
    pub fn parse_google_drive_confirm_url(
        html: &str,
        file_id: &str,
    ) -> (Option<String>, Option<String>) {
        if html.trim().is_empty() {
            return (None, None);
        }

        let suggested_name = GDRIVE_FILENAME_RE
            .captures(html)
            .and_then(|c| c.get(1))
            .map(|m| html_decode(m.as_str().trim()))
            .filter(|s| !s.is_empty());

        let action = GDRIVE_FORM_ACTION_RE
            .captures(html)
            .and_then(|c| c.get(1).or_else(|| c.get(2)))
            .map(|m| html_decode(m.as_str().trim()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://drive.usercontent.google.com/download".to_string());

        let mut inputs: Vec<(String, String)> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for tag_match in HIDDEN_INPUT_TAG_RE.find_iter(html) {
            let mut name: Option<String> = None;
            let mut val: Option<String> = None;
            for cap in HTML_ATTR_RE.captures_iter(tag_match.as_str()) {
                let attr_name = cap["name"].to_ascii_lowercase();
                let attr_val = cap
                    .name("dq")
                    .or_else(|| cap.name("sq"))
                    .map(|m| html_decode(m.as_str()))
                    .unwrap_or_default();
                if attr_name == "name" {
                    name = Some(attr_val);
                } else if attr_name == "value" {
                    val = Some(attr_val);
                }
            }
            if let Some(k) = name.filter(|s| !s.trim().is_empty()) {
                let lower = k.to_ascii_lowercase();
                if seen.insert(lower) {
                    inputs.push((k, val.unwrap_or_default()));
                }
            }
        }

        if !inputs.is_empty() {
            if !seen.contains("id") {
                inputs.push(("id".to_string(), file_id.to_string()));
            }
            if !seen.contains("export") {
                inputs.push(("export".to_string(), "download".to_string()));
            }
            if !seen.contains("confirm") {
                inputs.push(("confirm".to_string(), "t".to_string()));
            }
            let qs: String = inputs
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}={}",
                        utf8_percent_encode(k, RFC3986_UNRESERVED_ENCODE_SET),
                        utf8_percent_encode(v, RFC3986_UNRESERVED_ENCODE_SET)
                    )
                })
                .collect::<Vec<_>>()
                .join("&");
            let url = if action.contains('?') {
                format!("{action}&{qs}")
            } else {
                format!("{action}?{qs}")
            };
            return (Some(url), suggested_name);
        }

        if let Some(cap) = GDRIVE_CONFIRM_TOKEN_RE.captures(html) {
            if let Some(tok) = cap.get(1) {
                let url = format!(
                    "https://drive.usercontent.google.com/download?id={}&export=download&confirm={}",
                    utf8_percent_encode(file_id, RFC3986_UNRESERVED_ENCODE_SET),
                    utf8_percent_encode(tok.as_str(), RFC3986_UNRESERVED_ENCODE_SET)
                );
                return (Some(url), suggested_name);
            }
        }

        (None, suggested_name)
    }

    /// Extracts direct download URL from MediaFire HTML (decoding `data-scrambled-url` Base64
    /// first, then falling back to `id="downloadButton"` and direct `download*.mediafire.com` links).
    pub fn parse_mediafire_direct_url(html: &str) -> Option<String> {
        if html.trim().is_empty() {
            return None;
        }
        if let Some(cap) = MEDIAFIRE_SCRAMBLED_RE.captures(html) {
            if let Some(b64) = cap.get(1) {
                if let Ok(bytes) =
                    base64::engine::general_purpose::STANDARD.decode(b64.as_str().trim())
                {
                    if let Ok(decoded) = String::from_utf8(bytes) {
                        let trimmed = decoded.trim();
                        if Url::parse(trimmed).is_ok() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
            }
        }
        if let Some(cap) = MEDIAFIRE_BUTTON_RE.captures(html) {
            if let Some(m) = cap.get(1) {
                let decoded = html_decode(m.as_str().trim());
                if Url::parse(&decoded).is_ok() {
                    return Some(decoded);
                }
            }
        }
        if let Some(cap) = MEDIAFIRE_DL_RE.captures(html) {
            if let Some(m) = cap.get(1) {
                let decoded = html_decode(m.as_str().trim());
                if Url::parse(&decoded).is_ok() {
                    return Some(decoded);
                }
            }
        }
        None
    }

    /// Parses Gofile `/contents/{id}` JSON payload to extract the first downloadable file entry.
    pub fn parse_gofile_content_json(json: &str, token: &str) -> Option<HostResolveResult> {
        let root: serde_json::Value = serde_json::from_str(json).ok()?;
        let children = root.get("data")?.get("children")?.as_object()?;
        for (_k, obj) in children {
            let is_file = obj
                .get("type")
                .and_then(|v| v.as_str())
                .is_some_and(|t| t.eq_ignore_ascii_case("file"));
            if !is_file {
                continue;
            }
            let Some(link) = obj
                .get("link")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| crate::protocols::debrid::is_safe_public_http_url(s))
            else {
                continue;
            };
            let name = obj
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            return Some(HostResolveResult {
                resolved_url: link.to_string(),
                suggested_filename: name,
                additional_headers: HashMap::new(),
                cookies: Some(format!("accountToken={token}")),
                resolver_name: "Gofile",
            });
        }
        None
    }

    /// Parses Archive.org `/metadata/{identifier}` JSON to pick the largest original payload file
    /// (enabling full range-capable multi-segment downloads instead of `/compress/`).
    pub fn parse_archive_org_metadata_json(
        json: &str,
        identifier: &str,
    ) -> Option<HostResolveResult> {
        let root: serde_json::Value = serde_json::from_str(json).ok()?;
        let files = root.get("files")?.as_array()?;
        let mut best_name: Option<String> = None;
        let mut best_size: i64 = -1;

        for file in files {
            let is_original = file
                .get("source")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("original"));
            if !is_original {
                continue;
            }
            let Some(name) = file
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if lower.ends_with("_meta.xml")
                || lower.ends_with("_files.xml")
                || lower.ends_with("_meta.sqlite")
                || lower.ends_with(".torrent")
            {
                continue;
            }

            let size = file
                .get("size")
                .and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                })
                .unwrap_or(0);

            if size > best_size {
                best_size = size;
                best_name = Some(name.to_string());
            }
        }

        let chosen = best_name?;
        let escaped_path = chosen
            .split('/')
            .map(|seg| utf8_percent_encode(seg, RFC3986_UNRESERVED_ENCODE_SET).to_string())
            .collect::<Vec<_>>()
            .join("/");
        let escaped_id = utf8_percent_encode(identifier, RFC3986_UNRESERVED_ENCODE_SET);
        let url = format!("https://archive.org/download/{escaped_id}/{escaped_path}");
        let leaf = chosen
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        Some(HostResolveResult {
            resolved_url: url,
            suggested_filename: leaf,
            additional_headers: HashMap::new(),
            cookies: None,
            resolver_name: "ArchiveOrg",
        })
    }
}

async fn send_get_following_redirects(
    client: &reqwest::Client,
    origin: &Url,
    start_url: &Url,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
) -> Option<(Url, reqwest::Response, Option<String>)> {
    if !matches!(start_url.scheme(), "http" | "https") {
        return None;
    }
    let started_public = crate::protocols::debrid::is_safe_public_http_url(start_url.as_str());
    let mut current = start_url.clone();
    let mut merged_cookies = cookies.map(ToOwned::to_owned);

    for _ in 0..=MAX_REDIRECT_HOPS {
        let h = build_headers_for_url(origin, &current, headers, merged_cookies.as_deref());
        let resp = tokio::time::timeout(
            RESOLVE_TIMEOUT,
            client.get(current.clone()).headers(h).send(),
        )
        .await
        .ok()?
        .ok()?;

        merged_cookies = merge_set_cookies(merged_cookies.as_deref(), resp.headers());

        if resp.status().is_redirection() {
            if let Some(loc) = resp
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
            {
                let next = current.join(loc).ok()?;
                if !matches!(next.scheme(), "http" | "https") {
                    return None;
                }
                if started_public
                    && !crate::protocols::debrid::is_safe_public_http_url_async(&next).await
                {
                    return None;
                }
                current = next;
                continue;
            }
        }

        return Some((current, resp, merged_cookies));
    }
    None
}

async fn read_bounded_text(resp: reqwest::Response) -> String {
    let mut buf = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Ok(Some(Ok(chunk))) = tokio::time::timeout(RESOLVE_TIMEOUT, stream.next()).await {
        let remain = MAX_INTERSTITIAL_HTML_BYTES.saturating_sub(buf.len());
        if remain == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..chunk.len().min(remain)]);
        if buf.len() >= MAX_INTERSTITIAL_HTML_BYTES {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn resolve_google_drive(
    client: &reqwest::Client,
    uri: &Url,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
) -> Option<HostResolveResult> {
    let file_id = extract_gdrive_file_id(uri)?;
    let direct_url_str = format!(
        "https://drive.usercontent.google.com/download?id={}&export=download&confirm=t",
        utf8_percent_encode(&file_id, RFC3986_UNRESERVED_ENCODE_SET)
    );
    let direct_uri = Url::parse(&direct_url_str).ok()?;

    let Some((final_url, resp, merged_cookies)) =
        send_get_following_redirects(client, uri, &direct_uri, headers, cookies).await
    else {
        return Some(HostResolveResult {
            resolved_url: direct_url_str,
            suggested_filename: None,
            additional_headers: HashMap::new(),
            cookies: cookies.map(ToOwned::to_owned),
            resolver_name: "GoogleDrive",
        });
    };

    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if resp.status().is_success() && !content_type.contains("text/html") {
        let suggested = resp
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_disposition_filename);
        return Some(HostResolveResult {
            resolved_url: final_url.to_string(),
            suggested_filename: suggested,
            additional_headers: HashMap::new(),
            cookies: merged_cookies,
            resolver_name: "GoogleDrive",
        });
    }

    if !resp.status().is_success() {
        return Some(HostResolveResult {
            resolved_url: direct_url_str,
            suggested_filename: None,
            additional_headers: HashMap::new(),
            cookies: merged_cookies,
            resolver_name: "GoogleDrive",
        });
    }

    let html = read_bounded_text(resp).await;
    let (confirmed_url, suggested_name) =
        HostResolverService::parse_google_drive_confirm_url(&html, &file_id);
    let safe_confirmed = confirmed_url
        .filter(|u| crate::protocols::debrid::is_safe_public_http_url(u))
        .unwrap_or(direct_url_str);
    Some(HostResolveResult {
        resolved_url: safe_confirmed,
        suggested_filename: suggested_name,
        additional_headers: HashMap::new(),
        cookies: merged_cookies,
        resolver_name: "GoogleDrive",
    })
}

async fn resolve_mediafire(
    client: &reqwest::Client,
    uri: &Url,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
) -> Option<HostResolveResult> {
    let lower_path = uri.path().to_ascii_lowercase();
    if !lower_path.contains("/file/") && !lower_path.contains("/download/") {
        return None;
    }

    let (_, resp, merged_cookies) =
        send_get_following_redirects(client, uri, uri, headers, cookies).await?;
    if !resp.status().is_success() {
        return None;
    }

    let html = read_bounded_text(resp).await;
    let direct = HostResolverService::parse_mediafire_direct_url(&html)?;
    let direct_uri = Url::parse(&direct).ok()?;
    if !matches!(direct_uri.scheme(), "http" | "https") {
        return None;
    }
    if crate::protocols::debrid::is_safe_public_http_url(uri.as_str())
        && !crate::protocols::debrid::is_safe_public_http_url(direct_uri.as_str())
    {
        return None;
    }
    let suggested = direct_uri
        .path_segments()
        .and_then(|mut s| s.next_back())
        .filter(|s| !s.is_empty())
        .map(|s| {
            percent_encoding::percent_decode_str(s)
                .decode_utf8_lossy()
                .into_owned()
        });
    let mut extra = HashMap::new();
    extra.insert("Referer".to_string(), uri.to_string());

    Some(HostResolveResult {
        resolved_url: direct_uri.to_string(),
        suggested_filename: suggested,
        additional_headers: extra,
        cookies: merged_cookies,
        resolver_name: "MediaFire",
    })
}

async fn resolve_gofile(
    client: &reqwest::Client,
    uri: &Url,
    _headers: &HashMap<String, String>,
    _cookies: Option<&str>,
) -> Option<HostResolveResult> {
    let content_id = GOFILE_CONTENT_ID_RE
        .captures(uri.path())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())?;

    let acc_resp = tokio::time::timeout(
        RESOLVE_TIMEOUT,
        client
            .post("https://api.gofile.io/accounts")
            .header(header::USER_AGENT, DEFAULT_BROWSER_USER_AGENT)
            .send(),
    )
    .await
    .ok()?
    .ok()?;
    if !acc_resp.status().is_success() {
        return None;
    }
    let acc_text = read_bounded_text(acc_resp).await;
    let acc_json: serde_json::Value = serde_json::from_str(&acc_text).ok()?;
    let token = acc_json
        .get("data")?
        .get("token")?
        .as_str()?
        .trim()
        .to_string();
    if token.is_empty() {
        return None;
    }

    let api_url = format!(
        "https://api.gofile.io/contents/{}?wt=4fd6sg89d7s6",
        utf8_percent_encode(&content_id, RFC3986_UNRESERVED_ENCODE_SET)
    );
    let content_resp = tokio::time::timeout(
        RESOLVE_TIMEOUT,
        client
            .get(&api_url)
            .header(header::USER_AGENT, DEFAULT_BROWSER_USER_AGENT)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .send(),
    )
    .await
    .ok()?
    .ok()?;
    if !content_resp.status().is_success() {
        return None;
    }
    let json = read_bounded_text(content_resp).await;
    HostResolverService::parse_gofile_content_json(&json, &token)
}

async fn resolve_archive_org(
    client: &reqwest::Client,
    uri: &Url,
    _headers: &HashMap<String, String>,
    _cookies: Option<&str>,
) -> Option<HostResolveResult> {
    let identifier = ARCHIVE_DETAILS_RE
        .captures(uri.path())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())?;
    let meta_url = format!(
        "https://archive.org/metadata/{}",
        utf8_percent_encode(&identifier, RFC3986_UNRESERVED_ENCODE_SET)
    );
    let resp = tokio::time::timeout(
        RESOLVE_TIMEOUT,
        client
            .get(&meta_url)
            .header(header::USER_AGENT, DEFAULT_BROWSER_USER_AGENT)
            .send(),
    )
    .await
    .ok()?
    .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json = read_bounded_text(resp).await;
    HostResolverService::parse_archive_org_metadata_json(&json, &identifier)
}

fn extract_gdrive_file_id(url: &Url) -> Option<String> {
    if let Some(cap) = GDRIVE_PATH_RE.captures(url.path()) {
        return cap.get(1).map(|m| m.as_str().to_string());
    }
    for (k, v) in url.query_pairs() {
        if k.eq_ignore_ascii_case("id") && v.len() >= 10 {
            return Some(v.into_owned());
        }
    }
    None
}

fn merge_set_cookies(existing: Option<&str>, headers: &header::HeaderMap) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(ex) = existing.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(ex.trim_end_matches(';').to_string());
    }
    let mut added = false;
    for val in headers.get_all(header::SET_COOKIE) {
        if let Ok(raw) = val.to_str() {
            let kv = raw.split(';').next().unwrap_or(raw).trim();
            if !kv.is_empty() && kv.contains('=') {
                parts.push(kv.to_string());
                added = true;
            }
        }
    }
    if parts.is_empty() {
        None
    } else if added {
        Some(parts.join("; "))
    } else {
        existing.map(ToOwned::to_owned)
    }
}

fn html_decode(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}
