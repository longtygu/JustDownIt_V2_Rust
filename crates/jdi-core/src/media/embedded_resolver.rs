//! Universal embedded HLS (`.m3u8`), DASH (`.mpd`), and direct Video/Audio stream resolver
//! for generic streaming pages (OphimCMS, Motchill, KKPhim, JWPlayer, ArtPlayer, DPlayer,
//! Video.js, Howler, JSON-LD, OpenGraph, and 2-hop iframe embeds) when `yt-dlp`'s built-in
//! generic extractor cannot discover custom `data-*` attributes or inline JS player configs.
//! Ported 1:1 from JustDownIt v0.2.8 / v0.3.0 `EmbeddedMediaStreamResolver`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use futures_util::StreamExt;
use regex::Regex;
use reqwest::header;
use serde::{Deserialize, Serialize};
use url::Url;

const MAX_HTML_BYTES: usize = 2 * 1024 * 1024; // 2 MiB safety cap
const MAX_IFRAME_HOPS: usize = 2;
const PAGE_FETCH_TIMEOUT: Duration = Duration::from_secs(12);
const IFRAME_FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const DEDICATED_YT_DLP_DOMAINS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "tiktok.com",
    "facebook.com",
    "fb.watch",
    "instagram.com",
    "x.com",
    "twitter.com",
    "reddit.com",
    "twitch.tv",
    "vimeo.com",
    "bilibili.com",
    "bilibili.tv",
    "b23.tv",
    "iqiyi.com",
    "iq.com",
    "youku.com",
    "v.qq.com",
    "wetv.vip",
    "mgtv.com",
    "acfun.cn",
    "sohu.com",
    "viki.com",
    "nicovideo.jp",
    "dailymotion.com",
    "soundcloud.com",
    "douyin.com",
    "xiaohongshu.com",
];

const IGNORED_PLACEHOLDERS: &[&str] = &[
    "1s_blank.mp4",
    "blank.mp4",
    "empty.mp4",
    "spacer.mp4",
    "doubleclick.net",
    "googlesyndication.com",
    "googletagmanager.com",
    "google-analytics.com",
    "facebook.com/plugins",
    "connect.facebook.net",
    "disqus.com",
    "recaptcha",
    "challenges.cloudflare.com",
    "/vast",
    "vast.xml",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedStreamCandidate {
    pub stream_url: String,
    pub referer: String,
    pub stream_kind: String, // "hls", "dash", "video", "audio", "embed"
    pub priority: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedMediaResolution {
    pub page_url: String,
    pub title: Option<String>,
    pub thumbnail_url: Option<String>,
    pub candidates: Vec<EmbeddedStreamCandidate>,
}

fn meta_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?is)<meta\b[^>]*>"#).expect("valid meta regex"))
}

fn html_title_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?is)<title\b[^>]*>(?P<title>.*?)</title>"#).expect("title re"))
}

fn media_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<(?P<tag>a|button|li|div|span|source|video|audio|iframe|enclosure|link)\b(?P<attrs>[^>]{0,2000})>"#)
            .expect("media tag re")
    })
}

fn html_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\b(?P<name>property|name|content|href|url|data-link|data-src|data-url|data-file|data-video|data-audio|data-mp3|data-wav|data-flac|data-source|data-m3u8|data-stream|data-embed|data-type|class|src|poster)\s*=\s*(?:"(?P<dq>[^"]*)"|'(?P<sq>[^']*)')"#)
            .expect("attr re")
    })
}

fn inline_playlist_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)(?P<url>(?:https?:)?(?:\\/\\/|//)[^\s"'<>\\\]\)]+?\.(?:m3u8|mpd)(?:[^\s"'<>\\\]\)]*)?)"#)
            .expect("inline playlist re")
    })
}

fn inline_audio_url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)(?P<url>(?:https?:)?(?:\\/\\/|//)[^\s"'<>\\\]\)]+?\.(?:mp3|m4a|flac|wav|aac|ogg|oga|opus|wma|aiff|weba)(?:\?[^\s"'<>\\\]\)]*)?)"#)
            .expect("inline audio url re")
    })
}

fn inline_js_player_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)(?:file|source|src|url|video_url|audio_url|audio|mp3|m4a|flac|wav|stream_url|contentUrl|link_m3u8|link_mp4|link_mp3)\s*[:=]\s*["'](?P<url>(?:https?:)?(?:\\/\\/|//)[^"'<>]+?\.(?:m3u8|mpd|mp4|m4v|webm|mp3|m4a|flac|ogg|oga|opus|wav|aac|wma|aiff|weba)(?:[^"'<>]*)?)["']"#)
            .expect("inline js player re")
    })
}

fn json_ld_media_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)"(?:contentUrl|embedUrl)"\s*:\s*"(?P<url>(?:https?:)?(?:\\/\\/|//)[^"<>]+)""#,
        )
        .expect("json-ld media re")
    })
}

pub struct EmbeddedMediaStreamResolver;

impl EmbeddedMediaStreamResolver {
    /// Returns true when `url` is a generic web page (not a direct media file and not a
    /// dedicated `yt-dlp` platform like YouTube/TikTok/Facebook/Bilibili).
    pub fn should_attempt_fallback(url: &str) -> bool {
        let Ok(uri) = Url::parse(url.trim()) else {
            return false;
        };
        if !matches!(uri.scheme(), "http" | "https") {
            return false;
        }
        let path = uri.path().to_ascii_lowercase();
        const DIRECT_EXTS: &[&str] = &[
            ".m3u8", ".mpd", ".mp4", ".m4v", ".mkv", ".webm", ".mp3", ".m4a", ".flac", ".ogg",
            ".opus", ".wav", ".aac", ".ts",
        ];
        if DIRECT_EXTS.iter().any(|ext| path.ends_with(ext)) {
            return false;
        }
        let host = uri.host_str().unwrap_or_default().to_ascii_lowercase();
        for domain in DEDICATED_YT_DLP_DOMAINS {
            if host == *domain || host.ends_with(&format!(".{domain}")) {
                return false;
            }
        }
        true
    }

    pub async fn resolve(
        page_url: &str,
        cookies: Option<&str>,
        referer: Option<&str>,
        user_agent: Option<&str>,
    ) -> Option<EmbeddedMediaResolution> {
        if !Self::should_attempt_fallback(page_url) {
            return None;
        }
        let base_uri = Url::parse(page_url.trim()).ok()?;
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?;

        let html = fetch_html_bounded(
            &client,
            &base_uri,
            cookies,
            referer,
            user_agent,
            PAGE_FETCH_TIMEOUT,
        )
        .await?;
        let parsed = Self::extract_from_html(&html, &base_uri);

        let mut direct: Vec<EmbeddedStreamCandidate> = parsed
            .candidates
            .iter()
            .filter(|c| !c.stream_kind.eq_ignore_ascii_case("embed"))
            .cloned()
            .collect();
        let embeds: Vec<EmbeddedStreamCandidate> = parsed
            .candidates
            .iter()
            .filter(|c| c.stream_kind.eq_ignore_ascii_case("embed"))
            .take(MAX_IFRAME_HOPS)
            .cloned()
            .collect();

        let has_direct_playlist = direct
            .iter()
            .any(|c| c.stream_kind == "hls" || c.stream_kind == "dash");

        if !has_direct_playlist && !embeds.is_empty() {
            let mut seen: HashSet<String> = direct
                .iter()
                .map(|c| c.stream_url.to_ascii_lowercase())
                .collect();
            for embed in embeds {
                let Ok(embed_uri) = Url::parse(&embed.stream_url) else {
                    continue;
                };
                let Some(iframe_html) = fetch_html_bounded(
                    &client,
                    &embed_uri,
                    None,
                    Some(base_uri.as_str()),
                    user_agent,
                    IFRAME_FETCH_TIMEOUT,
                )
                .await
                else {
                    continue;
                };
                let inner = Self::extract_from_html(&iframe_html, &embed_uri);
                let iframe_referer = origin_referer(&embed_uri);
                for mut cand in inner.candidates {
                    if cand.stream_kind.eq_ignore_ascii_case("embed") {
                        continue;
                    }
                    if seen.insert(cand.stream_url.to_ascii_lowercase()) {
                        cand.referer = iframe_referer.clone();
                        cand.priority -= 5;
                        direct.push(cand);
                    }
                }
            }
        }

        direct.retain(|c| crate::protocols::debrid::is_safe_public_http_url(&c.stream_url));
        if direct.is_empty() {
            return None;
        }
        direct.sort_by_key(|a| std::cmp::Reverse(a.priority));

        Some(EmbeddedMediaResolution {
            page_url: base_uri.to_string(),
            title: parsed.title,
            thumbnail_url: parsed.thumbnail_url,
            candidates: direct,
        })
    }

    pub fn extract_from_html(html: &str, base_uri: &Url) -> EmbeddedMediaResolution {
        if html.trim().is_empty() {
            return EmbeddedMediaResolution {
                page_url: base_uri.to_string(),
                title: None,
                thumbnail_url: None,
                candidates: Vec::new(),
            };
        }

        let mut og_title: Option<String> = None;
        let mut twitter_title: Option<String> = None;
        let mut og_image: Option<String> = None;
        let mut twitter_image: Option<String> = None;
        let mut og_media: Vec<(String, &'static str, i32)> = Vec::new();

        for m in meta_tag_re().find_iter(html) {
            let mut key = None;
            let mut content = None;
            for cap in html_attr_re().captures_iter(m.as_str()) {
                let attr_name = cap["name"].to_ascii_lowercase();
                let val = cap
                    .name("dq")
                    .or_else(|| cap.name("sq"))
                    .map(|v| html_unescape(v.as_str().trim()))
                    .unwrap_or_default();
                if val.is_empty() {
                    continue;
                }
                if attr_name == "property" || attr_name == "name" {
                    key = Some(val.to_ascii_lowercase());
                } else if attr_name == "content" {
                    content = Some(val);
                }
            }
            if let (Some(k), Some(v)) = (key, content) {
                match k.as_str() {
                    "og:title" if og_title.is_none() => og_title = Some(v),
                    "twitter:title" if twitter_title.is_none() => twitter_title = Some(v),
                    "og:image" if og_image.is_none() => {
                        og_image = normalize_media_url(&v, base_uri);
                    }
                    "twitter:image" if twitter_image.is_none() => {
                        twitter_image = normalize_media_url(&v, base_uri);
                    }
                    "og:video" | "og:video:url" | "og:video:secure_url" => {
                        if looks_like_playlist(&v, ".m3u8") {
                            og_media.push((v, "hls", 102));
                        } else if looks_like_direct_video(&v) {
                            og_media.push((v, "video", 84));
                        }
                    }
                    "og:audio" | "og:audio:url" | "og:audio:secure_url"
                        if looks_like_direct_audio(&v)
                            || v.to_ascii_lowercase().starts_with("http") =>
                    {
                        og_media.push((v, "audio", 86));
                    }
                    _ => {}
                }
            }
        }

        let html_title = html_title_re()
            .captures(html)
            .and_then(|c| c.name("title"))
            .map(|m| html_unescape(m.as_str().trim()));
        let title = clean_title(og_title.or(twitter_title).or(html_title));
        let mut thumbnail = og_image.or(twitter_image);

        let page_referer = origin_referer(base_uri);
        let mut by_url: HashMap<String, EmbeddedStreamCandidate> = HashMap::new();

        let mut add_candidate = |raw: &str, kind: &str, priority: i32| {
            let Some(normalized) = normalize_media_url(raw, base_uri) else {
                return;
            };
            if is_ignored_placeholder(&normalized) {
                return;
            }
            let key = normalized.to_ascii_lowercase();
            match by_url.get_mut(&key) {
                Some(existing) if priority > existing.priority => {
                    existing.priority = priority;
                    existing.stream_kind = kind.to_string();
                }
                None => {
                    by_url.insert(
                        key,
                        EmbeddedStreamCandidate {
                            stream_url: normalized,
                            referer: page_referer.clone(),
                            stream_kind: kind.to_string(),
                            priority,
                        },
                    );
                }
                _ => {}
            }
        };

        for (u, kind, prio) in og_media {
            add_candidate(&u, kind, prio);
        }

        // 1. Structured HTML tags (<video>, <audio>, <source>, <iframe>, streaming server buttons)
        for tag_cap in media_tag_re().captures_iter(html) {
            let tag_name = tag_cap["tag"].to_ascii_lowercase();
            let attrs = &tag_cap["attrs"];
            let mut data_type: Option<String> = None;
            let mut class_name: Option<String> = None;
            let mut link_attrs: Vec<(String, String)> = Vec::new();

            for cap in html_attr_re().captures_iter(attrs) {
                let name = cap["name"].to_ascii_lowercase();
                let val = cap
                    .name("dq")
                    .or_else(|| cap.name("sq"))
                    .map(|v| html_unescape(v.as_str().trim()))
                    .unwrap_or_default();
                if val.is_empty() {
                    continue;
                }
                match name.as_str() {
                    "data-type" => data_type = Some(val.to_ascii_lowercase()),
                    "class" => class_name = Some(val.to_ascii_lowercase()),
                    "poster" => {
                        if thumbnail.is_none() {
                            thumbnail = normalize_media_url(&val, base_uri);
                        }
                    }
                    "property" | "name" | "content" => {}
                    _ => link_attrs.push((name, val)),
                }
            }

            let is_active = class_name.as_deref().is_some_and(|c| {
                c.contains("btn-active") || c.contains("current") || c.contains("streaming-server")
            });

            for (attr_name, attr_val) in link_attrs {
                if data_type.as_deref() == Some("m3u8")
                    || attr_name == "data-m3u8"
                    || looks_like_playlist(&attr_val, ".m3u8")
                {
                    add_candidate(&attr_val, "hls", if is_active { 120 } else { 105 });
                } else if data_type.as_deref() == Some("mpd")
                    || looks_like_playlist(&attr_val, ".mpd")
                {
                    add_candidate(&attr_val, "dash", if is_active { 115 } else { 100 });
                } else if looks_like_direct_video(&attr_val) {
                    add_candidate(
                        &attr_val,
                        "video",
                        if tag_name == "source" || tag_name == "video" {
                            85
                        } else {
                            80
                        },
                    );
                } else if looks_like_direct_audio(&attr_val)
                    || (tag_name == "audio" && attr_name == "src")
                    || (tag_name == "enclosure"
                        && attr_name == "url"
                        && looks_like_direct_audio(&attr_val))
                    || attr_name == "data-audio"
                    || attr_name == "data-mp3"
                    || attr_name == "data-wav"
                    || attr_name == "data-flac"
                {
                    add_candidate(
                        &attr_val,
                        "audio",
                        if tag_name == "audio" || tag_name == "source" || tag_name == "enclosure" {
                            90
                        } else {
                            84
                        },
                    );
                } else if data_type.as_deref() == Some("embed")
                    || attr_name == "data-embed"
                    || (tag_name == "iframe" && attr_name == "src")
                {
                    add_candidate(&attr_val, "embed", if is_active { 60 } else { 50 });
                }
            }
        }

        // 2. Inline JS player configs (JWPlayer, ArtPlayer, DPlayer, Video.js, Howler, JSON)
        for cap in inline_js_player_re().captures_iter(html) {
            let raw = unescape_json_slashes(&cap["url"]);
            if looks_like_playlist(&raw, ".m3u8") {
                add_candidate(&raw, "hls", 100);
            } else if looks_like_playlist(&raw, ".mpd") {
                add_candidate(&raw, "dash", 96);
            } else if looks_like_direct_video(&raw) {
                add_candidate(&raw, "video", 82);
            } else if looks_like_direct_audio(&raw) {
                add_candidate(&raw, "audio", 84);
            }
        }

        // 3. JSON-LD structured media (`contentUrl` / `embedUrl`)
        for cap in json_ld_media_re().captures_iter(html) {
            let raw = unescape_json_slashes(&cap["url"]);
            if looks_like_playlist(&raw, ".m3u8") {
                add_candidate(&raw, "hls", 98);
            } else if looks_like_playlist(&raw, ".mpd") {
                add_candidate(&raw, "dash", 94);
            } else if looks_like_direct_video(&raw) {
                add_candidate(&raw, "video", 80);
            } else if looks_like_direct_audio(&raw) {
                add_candidate(&raw, "audio", 82);
            }
        }

        // 4. Bare inline `.m3u8` / `.mpd` playlist URLs anywhere in page script blocks
        for cap in inline_playlist_re().captures_iter(html) {
            let raw = unescape_json_slashes(&cap["url"]);
            if looks_like_playlist(&raw, ".m3u8") {
                add_candidate(&raw, "hls", 92);
            } else if looks_like_playlist(&raw, ".mpd") {
                add_candidate(&raw, "dash", 90);
            }
        }

        // 5. Bare inline audio file URLs (.mp3/.flac/.wav/.m4a/.ogg/.opus/.aac/.wma/.weba)
        for cap in inline_audio_url_re().captures_iter(html) {
            let raw = unescape_json_slashes(&cap["url"]);
            if looks_like_direct_audio(&raw) {
                add_candidate(&raw, "audio", 83);
            }
        }

        let mut candidates: Vec<EmbeddedStreamCandidate> = by_url.into_values().collect();
        candidates.sort_by_key(|a| std::cmp::Reverse(a.priority));

        EmbeddedMediaResolution {
            page_url: base_uri.to_string(),
            title,
            thumbnail_url: thumbnail,
            candidates,
        }
    }
}

async fn fetch_html_bounded(
    client: &reqwest::Client,
    uri: &Url,
    cookies: Option<&str>,
    referer: Option<&str>,
    user_agent: Option<&str>,
    timeout: Duration,
) -> Option<String> {
    const MAX_REDIRECTS: usize = 5;
    let origin_key = (
        uri.scheme().to_ascii_lowercase(),
        uri.host_str().map(str::to_ascii_lowercase),
        uri.port_or_known_default(),
    );
    let mut current = uri.clone();
    let mut active_cookies = cookies.filter(|s| !s.trim().is_empty());

    let mut resp = None;
    for _ in 0..=MAX_REDIRECTS {
        if !crate::protocols::debrid::is_safe_public_http_url_async(&current).await {
            return None;
        }
        let mut req = client.get(current.clone()).header(
            header::USER_AGENT,
            user_agent
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(DEFAULT_UA),
        );
        if let Some(c) = active_cookies {
            req = req.header(header::COOKIE, c);
        }
        if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
            req = req.header(header::REFERER, r);
        }

        let r = tokio::time::timeout(timeout, req.send()).await.ok()?.ok()?;
        if r.status().is_redirection() {
            if let Some(loc) = r
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
            {
                let next = current.join(loc).ok()?;
                if !matches!(next.scheme(), "http" | "https") {
                    return None;
                }
                let next_key = (
                    next.scheme().to_ascii_lowercase(),
                    next.host_str().map(str::to_ascii_lowercase),
                    next.port_or_known_default(),
                );
                if next_key != origin_key {
                    active_cookies = None;
                }
                current = next;
                continue;
            }
        }
        resp = Some(r);
        break;
    }

    let resp = resp?;
    if !resp.status().is_success() {
        return None;
    }

    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Ok(Some(chunk)) = tokio::time::timeout(timeout, stream.next()).await {
        let Ok(data) = chunk else {
            break;
        };
        let remaining = MAX_HTML_BYTES.saturating_sub(bytes.len());
        if remaining == 0 {
            break;
        }
        bytes.extend_from_slice(&data[..data.len().min(remaining)]);
        if bytes.len() >= MAX_HTML_BYTES {
            break;
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn origin_referer(uri: &Url) -> String {
    match uri.port() {
        Some(p) => format!("{}://{}:{p}/", uri.scheme(), uri.host_str().unwrap_or("")),
        None => format!("{}://{}/", uri.scheme(), uri.host_str().unwrap_or("")),
    }
}

fn unescape_json_slashes(raw: &str) -> String {
    raw.replace("\\/", "/").replace("\\u0026", "&")
}

fn html_unescape(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn clean_title(raw: Option<String>) -> Option<String> {
    let cleaned = raw?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn normalize_media_url(raw: &str, base_uri: &Url) -> Option<String> {
    let trimmed = raw.trim().trim_matches(['"', '\'']);
    if trimmed.is_empty()
        || trimmed.starts_with("javascript:")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("blob:")
        || trimmed.starts_with('#')
    {
        return None;
    }
    let resolved = if trimmed.starts_with("//") {
        Url::parse(&format!("{}:{trimmed}", base_uri.scheme())).ok()?
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Url::parse(trimmed).ok()?
    } else {
        base_uri.join(trimmed).ok()?
    };
    if !matches!(resolved.scheme(), "http" | "https") {
        return None;
    }
    Some(resolved.to_string())
}

fn is_ignored_placeholder(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    IGNORED_PLACEHOLDERS.iter().any(|p| lower.contains(p))
}

fn url_path_lower(raw: &str) -> String {
    raw.split(['?', '#'])
        .next()
        .unwrap_or(raw)
        .to_ascii_lowercase()
}

fn looks_like_playlist(raw: &str, suffix: &str) -> bool {
    url_path_lower(raw).ends_with(suffix)
}

fn looks_like_direct_video(raw: &str) -> bool {
    let p = url_path_lower(raw);
    [".mp4", ".m4v", ".webm", ".mkv", ".mov"]
        .iter()
        .any(|ext| p.ends_with(ext))
}

fn looks_like_direct_audio(raw: &str) -> bool {
    let p = url_path_lower(raw);
    [
        ".mp3", ".m4a", ".flac", ".ogg", ".oga", ".opus", ".wav", ".aac", ".wma", ".aiff", ".alac",
        ".weba",
    ]
    .iter()
    .any(|ext| p.ends_with(ext))
}
