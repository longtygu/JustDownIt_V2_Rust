use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use parking_lot::RwLock;
use rand::Rng;
use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::Method;
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio::task::JoinSet;
use url::Url;

use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::segment_coordinator::SegmentCoordinator;
use crate::engine::speed_tracker::SpeedTracker;
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::models::{ProbeResult, ProxyConfig, ProxyType};
use crate::protocols::host_cap_tracker::HostCapTracker;
use crate::protocols::host_resolvers::HostResolverService;
use crate::protocols::mirror_pool::{
    build_headers_for_url, is_same_google_drive_family, same_origin, MirrorPool,
};
use crate::protocols::multi_ip_dns::MultiIpDnsResolver;
use crate::text::{parse_content_disposition_filename, sanitize_filename};
use crate::{CoreError, Result};

pub const OVERLAP_VERIFY_BYTES: i64 = 64;
const MAX_REDIRECTS: usize = 10;
const PROBE_HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_RANGE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RATE_LIMIT_RETRIES: u32 = 10;
const MAX_AUTO_URL_REFRESHES: u32 = 3;
const AUTO_REFRESH_COOLDOWN: Duration = Duration::from_secs(15);

/// Metadata returned after a completed single-stream HTTP download.
#[derive(Debug, Clone)]
pub struct SingleStreamOutcome {
    pub bytes_written: i64,
    pub total_bytes: Option<i64>,
    pub suggested_filename: Option<String>,
    pub mime_type: Option<String>,
    pub final_url: String,
}

/// Shared mutable download source supporting both manual `refresh_url` updates mid-transfer
/// and automatic self-healing when redirected/resolved CDN signed URLs expire (`401/403/410`).
pub struct LiveSource {
    state: RwLock<LiveSourceState>,
    refresh_mutex: AsyncMutex<()>,
}

struct LiveSourceState {
    original_url: String,
    current_url: String,
    credential_origin: Url,
    headers: HashMap<String, String>,
    cookies: Option<String>,
    expected_total_bytes: i64,
    expected_etag: Option<String>,
    expected_last_modified: Option<String>,
    auto_refresh_count: u32,
    last_refresh_at: Option<Instant>,
}

#[derive(Clone)]
pub struct LiveSourceSnapshot {
    pub credential_origin: Url,
    pub current_url: String,
    pub headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub expected_total_bytes: i64,
    pub expected_etag: Option<String>,
    pub expected_last_modified: Option<String>,
}

impl LiveSource {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        original_url: String,
        current_url: String,
        headers: HashMap<String, String>,
        cookies: Option<String>,
        expected_total_bytes: i64,
        expected_etag: Option<String>,
        expected_last_modified: Option<String>,
    ) -> Result<Self> {
        let credential_origin = Url::parse(&current_url)
            .or_else(|_| Url::parse(&original_url))
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;

        Ok(Self {
            state: RwLock::new(LiveSourceState {
                original_url,
                current_url,
                credential_origin,
                headers,
                cookies,
                expected_total_bytes,
                expected_etag,
                expected_last_modified,
                auto_refresh_count: 0,
                last_refresh_at: None,
            }),
            refresh_mutex: AsyncMutex::new(()),
        })
    }

    pub fn snapshot(&self) -> LiveSourceSnapshot {
        let st = self.state.read();
        LiveSourceSnapshot {
            credential_origin: st.credential_origin.clone(),
            current_url: st.current_url.clone(),
            headers: st.headers.clone(),
            cookies: st.cookies.clone(),
            expected_total_bytes: st.expected_total_bytes,
            expected_etag: st.expected_etag.clone(),
            expected_last_modified: st.expected_last_modified.clone(),
        }
    }

    pub fn current_host(&self) -> String {
        let st = self.state.read();
        Url::parse(&st.current_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .unwrap_or_default()
    }

    pub fn update_external(
        &self,
        new_url: String,
        new_headers: Option<HashMap<String, String>>,
        new_cookies: Option<String>,
    ) {
        let mut st = self.state.write();
        if let Ok(parsed) = Url::parse(&new_url) {
            st.credential_origin = parsed;
        }
        st.current_url = new_url;
        if let Some(h) = new_headers {
            st.headers = h;
        }
        if let Some(c) = new_cookies {
            st.cookies = Some(c);
        }
        st.last_refresh_at = Some(Instant::now());
    }

    /// Attempts to re-resolve a fresh signed CDN URL from `original_url` when all active workers
    /// encounter HTTP `401/403/410` mid-download. Returns `true` if the live URL was refreshed
    /// (or just refreshed by a sibling worker within the last 5 seconds).
    pub async fn try_self_heal_expired_url(
        &self,
        handler: &HttpProtocolHandler,
        enable_host_resolvers: bool,
    ) -> bool {
        let _guard = self.refresh_mutex.lock().await;

        let (orig_url, cur_url, headers, cookies, expected_total, expected_etag) = {
            let st = self.state.read();
            if let Some(last) = st.last_refresh_at {
                if last.elapsed() < Duration::from_secs(5) {
                    return true;
                }
                if last.elapsed() < AUTO_REFRESH_COOLDOWN {
                    return false;
                }
            }
            if st.auto_refresh_count >= MAX_AUTO_URL_REFRESHES {
                return false;
            }
            let can_resolve_host =
                enable_host_resolvers && HostResolverService::can_resolve(&st.original_url);
            if st.original_url == st.current_url && !can_resolve_host {
                // Static non-redirecting URL (e.g. direct /expired.bin): fail deterministically
                // so user/caller can supply a refreshed URL.
                return false;
            }
            (
                st.original_url.clone(),
                st.current_url.clone(),
                st.headers.clone(),
                st.cookies.clone(),
                st.expected_total_bytes,
                st.expected_etag.clone(),
            )
        };

        let mut candidate_url = orig_url.clone();
        let mut candidate_headers = headers.clone();
        let mut candidate_cookies = cookies.clone();

        if enable_host_resolvers && HostResolverService::can_resolve(&orig_url) {
            if let Some(resolved) = HostResolverService::resolve_detailed(
                handler.client(),
                &orig_url,
                &candidate_headers,
                candidate_cookies.as_deref(),
            )
            .await
            {
                candidate_url = resolved.resolved_url;
                for (k, v) in resolved.additional_headers {
                    candidate_headers.insert(k, v);
                }
                if resolved.cookies.is_some() {
                    candidate_cookies = resolved.cookies;
                }
            }
        }

        let Ok(probe) = handler
            .probe(
                &candidate_url,
                &candidate_headers,
                candidate_cookies.as_deref(),
            )
            .await
        else {
            return false;
        };

        if probe.final_url == cur_url {
            return false;
        }
        if let Some(probed_total) = probe.total_bytes {
            if expected_total > 0 && probed_total != expected_total {
                return false;
            }
        }
        if let (Some(stored_e), Some(probed_e)) = (expected_etag.as_deref(), probe.etag.as_deref())
        {
            if !stored_e.starts_with("W/") && !probed_e.starts_with("W/") && stored_e != probed_e {
                return false;
            }
        }

        let mut st = self.state.write();
        if let (Ok(orig_u), Ok(final_u)) =
            (Url::parse(&candidate_url), Url::parse(&probe.final_url))
        {
            if !same_origin(&orig_u, &final_u) && !is_same_google_drive_family(&orig_u, &final_u) {
                candidate_headers.retain(|k, _| {
                    !matches!(
                        k.to_ascii_lowercase().as_str(),
                        "authorization" | "cookie" | "referer"
                    )
                });
                candidate_cookies = None;
            }
            st.credential_origin = final_u;
        }
        st.current_url = probe.final_url.clone();
        st.headers = candidate_headers;
        st.cookies = candidate_cookies;
        st.auto_refresh_count += 1;
        st.last_refresh_at = Some(Instant::now());

        crate::ActivityLog::record(
            "INFO",
            "HTTP",
            &format!(
                "Self-healed expired CDN URL (refresh #{}/{}): {}",
                st.auto_refresh_count, MAX_AUTO_URL_REFRESHES, probe.final_url
            ),
        );
        true
    }
}

/// Full configuration bundle for `HttpProtocolHandler::execute_segmented`.
pub struct SegmentedDownloadParams {
    pub download_id: String,
    pub live_source: Arc<LiveSource>,
    pub mirrors: Option<Arc<MirrorPool>>,
    pub dynamic_max_conns: Arc<AtomicUsize>,
    pub initial_workers: usize,
    pub max_retries: u32,
    pub base_retry_delay_ms: u64,
    pub read_stall_timeout: Duration,
    pub auto_reconnect: bool,
    pub heavy_marathon_mode: bool,
    pub enable_host_resolvers: bool,
    pub enable_overlap_verify: bool,
    pub coordinator: Arc<SegmentCoordinator>,
    pub writer: Arc<ZeroMergeFileWriter>,
    pub limiter: Arc<TokenBucketBandwidthLimiter>,
    pub speed_tracker: Arc<SpeedTracker>,
    pub cancel_flag: Arc<AtomicBool>,
}

struct HealthyStreamGuard {
    counter: Arc<AtomicUsize>,
}

impl HealthyStreamGuard {
    fn enter(counter: &Arc<AtomicUsize>, proven: &Arc<AtomicBool>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        proven.store(true, Ordering::Release);
        Self {
            counter: Arc::clone(counter),
        }
    }
}

impl Drop for HealthyStreamGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Detects one-shot / live on-the-fly relay hosts (e.g. Send Anywhere dynamic ZIP transfers and
/// Google Drive Takeout on-the-fly folder ZIP jobs) that stall on `HEAD` or invalidate single-use
/// download tokens when probed with `Range: bytes=0-0`.
pub fn is_one_shot_or_live_relay_host(uri: &Url) -> bool {
    let host = uri.host_str().unwrap_or_default().to_ascii_lowercase();
    let path = uri.path().to_ascii_lowercase();
    if host == "send-anywhere.com"
        || host.ends_with(".send-anywhere.com")
        || host == "sendanywhe.re"
        || host.ends_with(".sendanywhe.re")
        || host == "send-anywhere.net"
        || host.ends_with(".send-anywhere.net")
        || host == "estmob.com"
        || host.ends_with(".estmob.com")
    {
        return true;
    }
    if (host.starts_with("takeout-download") && host.ends_with(".usercontent.google.com"))
        || (host == "takeout.google.com" && path.contains("/takeout/download"))
    {
        return true;
    }
    path.contains("/web/v1/key/")
}

/// Returns true if a filename is generic or lacks an extension (matching V1 `IsGenericOrExtensionlessName`).
pub fn is_generic_or_extensionless_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return true;
    }
    let leaf = std::path::Path::new(trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(trimmed);
    let Some((stem, ext)) = leaf.rsplit_once('.') else {
        return true;
    };
    if stem.is_empty() || ext.is_empty() {
        return true;
    }
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "download"
            | "file"
            | "get"
            | "uc"
            | "index"
            | "media"
            | "videoplayback"
            | "stream"
            | "attachment"
            | "blob"
            | "untitled"
            | "object"
            | "watch"
    )
}

/// Maps common HTTP `Content-Type` values to canonical file extensions (V1 parity).
pub fn extension_for_mime_type(mime_type: &str) -> Option<&'static str> {
    let normalized = mime_type
        .split(';')
        .next()
        .unwrap_or(mime_type)
        .trim()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "video/mp4" => Some(".mp4"),
        "video/x-matroska" => Some(".mkv"),
        "video/webm" => Some(".webm"),
        "video/quicktime" => Some(".mov"),
        "video/x-msvideo" => Some(".avi"),
        "video/x-flv" => Some(".flv"),
        "video/mpeg" => Some(".mpeg"),
        "audio/mpeg" => Some(".mp3"),
        "audio/mp4" | "audio/x-m4a" => Some(".m4a"),
        "audio/flac" => Some(".flac"),
        "audio/wav" | "audio/x-wav" => Some(".wav"),
        "audio/ogg" => Some(".ogg"),
        "audio/webm" => Some(".weba"),
        "application/pdf" => Some(".pdf"),
        "application/zip" | "application/x-zip-compressed" => Some(".zip"),
        "application/x-7z-compressed" => Some(".7z"),
        "application/vnd.rar" | "application/x-rar-compressed" => Some(".rar"),
        "application/gzip" | "application/x-gzip" => Some(".gz"),
        "application/x-tar" => Some(".tar"),
        "application/x-iso9660-image" => Some(".iso"),
        "application/x-msdownload" | "application/vnd.microsoft.portable-executable" => {
            Some(".exe")
        }
        "application/x-msi" => Some(".msi"),
        "application/vnd.android.package-archive" => Some(".apk"),
        "application/x-bittorrent" => Some(".torrent"),
        "application/json" => Some(".json"),
        "text/plain" => Some(".txt"),
        "text/csv" => Some(".csv"),
        "image/png" => Some(".png"),
        "image/jpeg" => Some(".jpg"),
        "image/webp" => Some(".webp"),
        "image/gif" => Some(".gif"),
        _ => None,
    }
}

pub fn ensure_extension_from_mime_type(filename: &str, mime_type: Option<&str>) -> String {
    let sanitized = sanitize_filename(filename);
    let Some(mapped) = mime_type.and_then(extension_for_mime_type) else {
        return sanitized;
    };
    if !sanitized.contains('.') {
        return format!("{sanitized}{mapped}");
    }
    if sanitized.eq_ignore_ascii_case("download.bin") && !mapped.eq_ignore_ascii_case(".bin") {
        return format!("download{mapped}");
    }
    sanitized
}

/// Extracts only core Google session auth cookies for fallback retries when a bloated browser
/// `Cookie` header triggers HTTP 400 Bad Request on Google Front End.
pub fn filter_google_auth_cookies(raw: &str) -> Option<String> {
    const AUTH_NAMES: &[&str] = &[
        "SID",
        "HSID",
        "SSID",
        "APISID",
        "SAPISID",
        "OSID",
        "NID",
        "ACCOUNT_CHOOSER",
        "__Secure-1PSID",
        "__Secure-3PSID",
        "__Secure-1PAPISID",
        "__Secure-3PAPISID",
        "__Secure-1PSIDTS",
        "__Secure-3PSIDTS",
        "__Secure-1PSIDCC",
        "__Secure-3PSIDCC",
        "__Secure-OSID",
        "__Host-GAPS",
        "LSID",
    ];
    let mut kept = Vec::new();
    for part in raw.split(';') {
        let trimmed = part.trim();
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if AUTH_NAMES
            .iter()
            .any(|allowed| key.eq_ignore_ascii_case(allowed))
            && key.bytes().all(|b| (0x21..=0x7E).contains(&b))
            && val.bytes().all(|b| (0x20..=0x7E).contains(&b))
        {
            kept.push(format!("{key}={val}"));
        }
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join("; "))
    }
}

pub struct HttpProtocolHandler {
    /// Default ALPN client (HTTP/2 + HTTP/1.1) used for probes, host resolvers, and single-stream downloads.
    client: reqwest::Client,
    /// Dedicated HTTP/1.1 multi-socket pool for segmented range workers so each worker opens
    /// an independent TCP connection instead of multiplexing all ranges onto a single HTTP/2 stream.
    segment_client: reqwest::Client,
    host_caps: Arc<HostCapTracker>,
}

impl HttpProtocolHandler {
    pub fn new(
        dns: Arc<MultiIpDnsResolver>,
        host_caps: Arc<HostCapTracker>,
        proxy: Option<&ProxyConfig>,
        read_timeout: Duration,
    ) -> Result<Self> {
        let configure_proxy =
            |mut builder: reqwest::ClientBuilder| -> Result<reqwest::ClientBuilder> {
                if let Some(p) = proxy {
                    if p.proxy_type != ProxyType::None && !p.host.trim().is_empty() && p.port > 0 {
                        let scheme = match p.proxy_type {
                            ProxyType::Http => "http",
                            ProxyType::Https => "https",
                            ProxyType::Socks5 => "socks5h",
                            ProxyType::None => "http",
                        };
                        let url = format!("{scheme}://{}:{}", p.host.trim(), p.port);
                        let mut rp = reqwest::Proxy::all(&url).map_err(|e| CoreError::Http {
                            status: None,
                            message: format!("invalid proxy config: {e}"),
                        })?;
                        if let (Some(u), Some(pw)) = (&p.username, &p.password) {
                            rp = rp.basic_auth(u, pw);
                        }
                        builder = builder.proxy(rp);
                    }
                }
                Ok(builder)
            };

        let base_builder = configure_proxy(
            reqwest::Client::builder()
                .dns_resolver(Arc::clone(&dns))
                .redirect(reqwest::redirect::Policy::none())
                .no_gzip()
                .no_deflate()
                .no_brotli()
                .tcp_nodelay(true)
                .pool_max_idle_per_host(64)
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(read_timeout)
                .user_agent(crate::protocols::mirror_pool::DEFAULT_BROWSER_USER_AGENT),
        )?;

        let client = base_builder.build().map_err(|e| CoreError::Http {
            status: None,
            message: format!("failed to build HTTP client: {e}"),
        })?;

        let seg_builder = configure_proxy(
            reqwest::Client::builder()
                .dns_resolver(dns)
                .redirect(reqwest::redirect::Policy::none())
                .http1_only()
                .no_gzip()
                .no_deflate()
                .no_brotli()
                .tcp_nodelay(true)
                .pool_max_idle_per_host(64)
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(read_timeout)
                .user_agent(crate::protocols::mirror_pool::DEFAULT_BROWSER_USER_AGENT),
        )?;

        let segment_client = seg_builder.build().map_err(|e| CoreError::Http {
            status: None,
            message: format!("failed to build segmented HTTP/1.1 client: {e}"),
        })?;

        Ok(Self {
            client,
            segment_client,
            host_caps,
        })
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub async fn send_following_safe_redirects(
        &self,
        method: Method,
        initial_url: &str,
        base_headers: &HashMap<String, String>,
        cookies: Option<&str>,
        extra_headers: &[(header::HeaderName, HeaderValue)],
    ) -> Result<(Url, reqwest::Response)> {
        let origin = Url::parse(initial_url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;
        self.send_with_client(
            &self.client,
            method,
            &origin,
            initial_url,
            base_headers,
            cookies,
            extra_headers,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_segment_request(
        &self,
        credential_origin: &Url,
        initial_url: &str,
        base_headers: &HashMap<String, String>,
        cookies: Option<&str>,
        extra_headers: &[(header::HeaderName, HeaderValue)],
    ) -> Result<(Url, reqwest::Response)> {
        match self
            .send_with_client(
                &self.segment_client,
                Method::GET,
                credential_origin,
                initial_url,
                base_headers,
                cookies,
                extra_headers,
            )
            .await
        {
            Ok(ok) => Ok(ok),
            Err(CoreError::Http { status: None, .. }) => {
                self.send_with_client(
                    &self.client,
                    Method::GET,
                    credential_origin,
                    initial_url,
                    base_headers,
                    cookies,
                    extra_headers,
                )
                .await
            }
            Err(e) => Err(e),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_with_client(
        &self,
        client: &reqwest::Client,
        method: Method,
        credential_origin: &Url,
        initial_url: &str,
        base_headers: &HashMap<String, String>,
        cookies: Option<&str>,
        extra_headers: &[(header::HeaderName, HeaderValue)],
    ) -> Result<(Url, reqwest::Response)> {
        let mut current = Url::parse(initial_url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;
        if !matches!(current.scheme(), "http" | "https") {
            return Err(CoreError::Security(format!(
                "unsupported HTTP scheme '{}'",
                current.scheme()
            )));
        }
        if let Some(host) = current.host_str() {
            let clean = host.trim_matches(['[', ']']);
            if let Ok(ip) = clean.parse::<std::net::IpAddr>() {
                if crate::protocols::debrid::is_blocked_always_ip(ip) {
                    return Err(CoreError::Security(
                        "link-local, metadata, or unspecified IP address blocked".into(),
                    ));
                }
            }
        }
        let started_public = crate::protocols::debrid::is_safe_public_http_url(current.as_str());

        for _ in 0..=MAX_REDIRECTS {
            let mut h: HeaderMap =
                build_headers_for_url(credential_origin, &current, base_headers, cookies);
            for (k, v) in extra_headers {
                h.insert(k.clone(), v.clone());
            }

            let resp = client
                .request(method.clone(), current.clone())
                .headers(h)
                .send()
                .await
                .map_err(|e| CoreError::Http {
                    status: e.status().map(|s| s.as_u16()),
                    message: e.to_string(),
                })?;

            if resp.status().is_redirection() {
                if let Some(loc) = resp
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                {
                    let next = current.join(loc).map_err(|e| CoreError::Http {
                        status: Some(resp.status().as_u16()),
                        message: format!("invalid redirect location '{loc}': {e}"),
                    })?;
                    if !matches!(next.scheme(), "http" | "https") {
                        return Err(CoreError::Security(
                            "redirect to non-HTTP(S) scheme blocked".into(),
                        ));
                    }
                    if let Some(host) = next.host_str() {
                        let clean = host.trim_matches(['[', ']']);
                        let lower = clean.to_ascii_lowercase();
                        if lower == "metadata.google.internal" || lower == "instance-data" {
                            return Err(CoreError::Security(
                                "redirect to internal metadata host blocked".into(),
                            ));
                        }
                        if let Ok(ip) = clean.parse::<std::net::IpAddr>() {
                            if crate::protocols::debrid::is_blocked_always_ip(ip) {
                                return Err(CoreError::Security(
                                    "redirect to link-local/metadata/unspecified address blocked"
                                        .into(),
                                ));
                            }
                        }
                    }
                    if started_public
                        && !crate::protocols::debrid::is_safe_public_http_url_async(&next).await
                    {
                        return Err(CoreError::Security(
                            "redirect from public URL to private/loopback address blocked".into(),
                        ));
                    }
                    current = next;
                    continue;
                }
            }

            return Ok((current, resp));
        }

        Err(CoreError::Http {
            status: None,
            message: "too many redirects".to_string(),
        })
    }

    pub async fn probe(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
    ) -> Result<ProbeResult> {
        let parsed =
            Url::parse(url).map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;

        if is_one_shot_or_live_relay_host(&parsed) {
            let suggested = parsed
                .path_segments()
                .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
                .map(sanitize_filename)
                .filter(|s| !s.is_empty());
            return Ok(ProbeResult {
                total_bytes: None,
                supports_ranges: false,
                suggested_filename: suggested,
                etag: None,
                last_modified: None,
                mime_type: None,
                final_url: parsed.to_string(),
            });
        }

        let head_extra = [(header::CONNECTION, HeaderValue::from_static("close"))];
        let mut head_probe: Option<ProbeResult> = None;
        if let Ok(Ok((final_url, resp))) = tokio::time::timeout(
            PROBE_HEAD_TIMEOUT,
            self.send_following_safe_redirects(Method::HEAD, url, headers, cookies, &head_extra),
        )
        .await
        {
            if resp.status().is_success() {
                let mut probe = parse_probe_headers(&final_url, resp.headers(), false);
                let has_cd = resp.headers().contains_key(header::CONTENT_DISPOSITION);
                let needs_name_hint = !has_cd
                    && probe
                        .suggested_filename
                        .as_deref()
                        .is_none_or(is_generic_or_extensionless_name);

                // Many CDNs (including Google Drive) omit Content-Disposition on HEAD and emit it on GET.
                if needs_name_hint {
                    let hint_extra = [
                        (header::RANGE, HeaderValue::from_static("bytes=0-0")),
                        (header::CONNECTION, HeaderValue::from_static("close")),
                    ];
                    if let Ok(Ok((rfu, rresp))) = tokio::time::timeout(
                        PROBE_HEAD_TIMEOUT,
                        self.send_following_safe_redirects(
                            Method::GET,
                            probe.final_url.as_str(),
                            headers,
                            cookies,
                            &hint_extra,
                        ),
                    )
                    .await
                    {
                        if rresp.status().is_success() {
                            let rp = parse_probe_headers(
                                &rfu,
                                rresp.headers(),
                                rresp.status() == reqwest::StatusCode::PARTIAL_CONTENT,
                            );
                            if let Some(rn) = rp.suggested_filename {
                                if !is_generic_or_extensionless_name(&rn)
                                    || rresp.headers().contains_key(header::CONTENT_DISPOSITION)
                                {
                                    probe.suggested_filename = Some(rn);
                                }
                            }
                            if rp.mime_type.is_some() {
                                probe.mime_type = rp.mime_type;
                            }
                            if rp.supports_ranges {
                                probe.supports_ranges = true;
                            }
                            if probe.total_bytes.is_none() {
                                probe.total_bytes = rp.total_bytes;
                            }
                            probe.final_url = rp.final_url;
                        }
                    }
                }
                if probe.total_bytes.is_some() && probe.supports_ranges {
                    return Ok(probe);
                }
                head_probe = Some(probe);
            }
        }

        let range_extra = [
            (header::RANGE, HeaderValue::from_static("bytes=0-0")),
            (header::CONNECTION, HeaderValue::from_static("close")),
        ];
        match tokio::time::timeout(
            PROBE_RANGE_TIMEOUT,
            self.send_following_safe_redirects(Method::GET, url, headers, cookies, &range_extra),
        )
        .await
        {
            Ok(Ok((final_url, resp))) => {
                if !resp.status().is_success() {
                    if let Some(fallback) = head_probe {
                        return Ok(fallback);
                    }
                    let code = resp.status().as_u16();
                    if matches!(code, 400 | 405 | 416 | 501) {
                        return Ok(ProbeResult {
                            total_bytes: None,
                            supports_ranges: false,
                            suggested_filename: final_url
                                .path_segments()
                                .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
                                .map(sanitize_filename)
                                .filter(|s| !s.is_empty()),
                            etag: None,
                            last_modified: None,
                            mime_type: None,
                            final_url: final_url.to_string(),
                        });
                    }
                    return Err(CoreError::Http {
                        status: Some(code),
                        message: format!("probe returned HTTP {}", resp.status()),
                    });
                }
                let is_partial = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
                let mut parsed_range = parse_probe_headers(&final_url, resp.headers(), is_partial);
                if parsed_range.total_bytes.is_none() {
                    if let Some(hp) = &head_probe {
                        parsed_range.total_bytes = hp.total_bytes;
                    }
                }
                if parsed_range.suggested_filename.is_none() {
                    if let Some(hp) = &head_probe {
                        parsed_range.suggested_filename = hp.suggested_filename.clone();
                    }
                }
                Ok(parsed_range)
            }
            Ok(Err(e)) => {
                if let Some(fallback) = head_probe {
                    return Ok(fallback);
                }
                Err(e)
            }
            Err(_) => Ok(head_probe.unwrap_or(ProbeResult {
                total_bytes: None,
                supports_ranges: false,
                suggested_filename: parsed
                    .path_segments()
                    .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
                    .map(sanitize_filename)
                    .filter(|s| !s.is_empty()),
                etag: None,
                last_modified: None,
                mime_type: None,
                final_url: parsed.to_string(),
            })),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_segmented(
        self: &Arc<Self>,
        download_id: String,
        url: String,
        headers: HashMap<String, String>,
        cookies: Option<String>,
        mirrors: Option<Arc<MirrorPool>>,
        max_connections: usize,
        enable_overlap_verify: bool,
        coordinator: Arc<SegmentCoordinator>,
        writer: Arc<ZeroMergeFileWriter>,
        limiter: Arc<TokenBucketBandwidthLimiter>,
        cancel_flag: Arc<AtomicBool>,
        checkpoint_notify: Arc<Notify>,
    ) -> Result<()> {
        let clamped = max_connections.clamp(1, 48);
        let dynamic_max = Arc::new(AtomicUsize::new(clamped));
        let initial = clamped.clamp(1, 8);
        self.download_segmented_with_options(
            download_id,
            url,
            headers,
            cookies,
            mirrors,
            dynamic_max,
            initial,
            5,
            enable_overlap_verify,
            coordinator,
            writer,
            limiter,
            cancel_flag,
            checkpoint_notify,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_segmented_with_options(
        self: &Arc<Self>,
        download_id: String,
        url: String,
        headers: HashMap<String, String>,
        cookies: Option<String>,
        mirrors: Option<Arc<MirrorPool>>,
        dynamic_max_conns: Arc<AtomicUsize>,
        initial_workers: usize,
        max_retries: u32,
        enable_overlap_verify: bool,
        coordinator: Arc<SegmentCoordinator>,
        writer: Arc<ZeroMergeFileWriter>,
        limiter: Arc<TokenBucketBandwidthLimiter>,
        cancel_flag: Arc<AtomicBool>,
        _checkpoint_notify: Arc<Notify>,
    ) -> Result<()> {
        let live_source = Arc::new(LiveSource::new(
            url.clone(),
            url,
            headers,
            cookies,
            -1,
            None,
            None,
        )?);
        self.execute_segmented(SegmentedDownloadParams {
            download_id,
            live_source,
            mirrors,
            dynamic_max_conns,
            initial_workers,
            max_retries,
            base_retry_delay_ms: 500,
            read_stall_timeout: Duration::from_secs(30),
            auto_reconnect: true,
            heavy_marathon_mode: false,
            enable_host_resolvers: false,
            enable_overlap_verify,
            coordinator,
            writer,
            limiter,
            speed_tracker: Arc::new(SpeedTracker::new()),
            cancel_flag,
        })
        .await
    }

    pub async fn execute_segmented(
        self: &Arc<Self>,
        params: SegmentedDownloadParams,
    ) -> Result<()> {
        let params = Arc::new(params);
        let initial_host = params.live_source.current_host();
        let initial_cap = params
            .dynamic_max_conns
            .load(Ordering::Acquire)
            .clamp(1, 48);
        let host_initial_cap = self.host_caps.effective_cap(&initial_host, initial_cap);
        let start_workers = params.initial_workers.clamp(1, host_initial_cap);

        let active_workers = Arc::new(AtomicUsize::new(0));
        let healthy_streaming_workers = Arc::new(AtomicUsize::new(0));
        let has_proven_healthy_traffic = Arc::new(AtomicBool::new(false));
        let target_workers = Arc::new(AtomicUsize::new(start_workers));
        let ack_count = Arc::new(AtomicUsize::new(0));
        let ramp_notify = Arc::new(Notify::new());
        let fatal_error: Arc<parking_lot::Mutex<Option<CoreError>>> =
            Arc::new(parking_lot::Mutex::new(None));

        let mut join_set: JoinSet<()> = JoinSet::new();
        let mut next_worker_id = 0usize;

        loop {
            if params.cancel_flag.load(Ordering::Acquire) {
                join_set.abort_all();
                return Err(CoreError::Canceled);
            }
            if let Some(err) = fatal_error.lock().take() {
                join_set.abort_all();
                return Err(err);
            }
            if params.coordinator.is_all_completed() {
                break;
            }

            let cur_host = params.live_source.current_host();
            let live_requested = params
                .dynamic_max_conns
                .load(Ordering::Acquire)
                .clamp(1, 48);
            let host_cap = self.host_caps.effective_cap(&cur_host, live_requested);
            let desired = target_workers
                .load(Ordering::Acquire)
                .min(host_cap)
                .min(live_requested)
                .max(1);
            let running = active_workers.load(Ordering::Acquire);

            if running < desired {
                let lease = params
                    .coordinator
                    .try_acquire_next(next_worker_id)
                    .or_else(|| params.coordinator.try_steal_work(next_worker_id));

                if let Some(lease) = lease {
                    let worker_id = next_worker_id;
                    next_worker_id += 1;
                    active_workers.fetch_add(1, Ordering::AcqRel);

                    let handler = Arc::clone(self);
                    let p = Arc::clone(&params);
                    let active_c = Arc::clone(&active_workers);
                    let healthy_c = Arc::clone(&healthy_streaming_workers);
                    let proven_c = Arc::clone(&has_proven_healthy_traffic);
                    let target_c = Arc::clone(&target_workers);
                    let acks_c = Arc::clone(&ack_count);
                    let ramp_c = Arc::clone(&ramp_notify);
                    let fatal_c = Arc::clone(&fatal_error);

                    join_set.spawn(async move {
                        let res = handler
                            .run_worker_loop(
                                worker_id, lease, &p, &active_c, &healthy_c, &proven_c, &target_c,
                                &acks_c, &ramp_c,
                            )
                            .await;
                        active_c.fetch_sub(1, Ordering::AcqRel);
                        ramp_c.notify_one();
                        if let Err(err) = res {
                            if !matches!(err, CoreError::Canceled) {
                                let mut slot = fatal_c.lock();
                                if slot.is_none() {
                                    *slot = Some(err);
                                }
                            }
                        }
                    });
                    continue;
                }
            }

            if join_set.is_empty() {
                if params.coordinator.is_all_completed() {
                    break;
                }
                if let Some(err) = fatal_error.lock().take() {
                    return Err(err);
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
                let snap = params.coordinator.snapshot();
                if snap
                    .iter()
                    .all(|c| matches!(c.state, crate::models::ChunkState::Completed))
                {
                    break;
                }
                // Requeue any leftover Pending/Active segments once before declaring stall.
                let mut had_recoverable = false;
                for c in &snap {
                    if matches!(
                        c.state,
                        crate::models::ChunkState::Pending | crate::models::ChunkState::Active
                    ) {
                        params.coordinator.release_to_pending(c.chunk_index);
                        had_recoverable = true;
                    }
                }
                if !had_recoverable {
                    if let Some(err) = fatal_error.lock().take() {
                        return Err(err);
                    }
                    return Err(CoreError::Http {
                        status: None,
                        message: "download stalled with unfinished segments".to_string(),
                    });
                }
            } else {
                tokio::select! {
                    _ = join_set.join_next() => {}
                    _ = ramp_notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                }
            }
        }

        while join_set.join_next().await.is_some() {}
        if let Some(err) = fatal_error.lock().take() {
            return Err(err);
        }
        params.writer.flush_all().await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_worker_loop(
        &self,
        worker_id: usize,
        mut lease: crate::engine::segment_coordinator::SegmentLease,
        params: &SegmentedDownloadParams,
        active_workers: &Arc<AtomicUsize>,
        healthy_streaming_workers: &Arc<AtomicUsize>,
        has_proven_healthy_traffic: &Arc<AtomicBool>,
        target_workers: &Arc<AtomicUsize>,
        ack_count: &Arc<AtomicUsize>,
        ramp_notify: &Arc<Notify>,
    ) -> Result<()> {
        let mut retries = 0u32;
        let mut rate_limit_retries = 0u32;
        let retries_limit = params.max_retries.max(3);
        let coordinator = &params.coordinator;
        let cancel_flag = &params.cancel_flag;

        // Reusable ping-pong double-buffered writer owned by this worker across retries & segments.
        let mut buffered_writer = params
            .writer
            .create_buffered_writer(params.writer.flush_buffer_size());

        loop {
            if cancel_flag.load(Ordering::Acquire) {
                coordinator.reset_unflushed(lease.chunk_index);
                coordinator.release_to_pending(lease.chunk_index);
                return Err(CoreError::Canceled);
            }

            let Some((start_from, cur_end)) = coordinator.current_range(lease.chunk_index) else {
                return Ok(());
            };
            lease.current_offset = start_from;

            if cur_end >= 0 && start_from > cur_end {
                coordinator.mark_completed(lease.chunk_index);

                let host = params.live_source.current_host();
                let live_cap = self.host_caps.effective_cap(
                    &host,
                    params
                        .dynamic_max_conns
                        .load(Ordering::Acquire)
                        .clamp(1, 48),
                );
                if active_workers.load(Ordering::Acquire) > live_cap {
                    return Ok(());
                }

                match coordinator
                    .try_acquire_next(worker_id)
                    .or_else(|| coordinator.try_steal_work(worker_id))
                {
                    Some(next) => {
                        lease = next;
                        retries = 0;
                        rate_limit_retries = 0;
                        continue;
                    }
                    None => return Ok(()),
                }
            }

            let src = params.live_source.snapshot();
            let host = Url::parse(&src.current_url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                .unwrap_or_default();

            let overlap = if params.enable_overlap_verify && start_from > lease.start_offset {
                (start_from - lease.start_offset).min(OVERLAP_VERIFY_BYTES)
            } else {
                0
            };
            let request_start = start_from - overlap;
            let range_header = HeaderValue::from_str(&format!("bytes={request_start}-{cur_end}"))
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

            let req_url = params
                .mirrors
                .as_deref()
                .and_then(|m| m.next_mirror())
                .unwrap_or_else(|| src.current_url.clone());
            let is_mirror_target = req_url != src.current_url;

            let mut extra_headers: Vec<(header::HeaderName, HeaderValue)> =
                vec![(header::RANGE, range_header)];
            let mut sent_if_range = false;
            if !is_mirror_target {
                if let Some(etag) = src.expected_etag.as_deref() {
                    let trimmed = etag.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with("W/") {
                        if let Ok(hv) = HeaderValue::from_str(trimmed) {
                            extra_headers.push((header::IF_RANGE, hv));
                            sent_if_range = true;
                        }
                    }
                } else if let Some(lm) = src.expected_last_modified.as_deref() {
                    if let Ok(hv) = HeaderValue::from_str(lm.trim()) {
                        extra_headers.push((header::IF_RANGE, hv));
                        sent_if_range = true;
                    }
                }
            }

            let resp = match tokio::time::timeout(
                params.read_stall_timeout.max(Duration::from_secs(20)),
                self.send_segment_request(
                    &src.credential_origin,
                    &req_url,
                    &src.headers,
                    src.cookies.as_deref(),
                    &extra_headers,
                ),
            )
            .await
            {
                Ok(Ok((_, r))) => r,
                Ok(Err(e)) => {
                    if is_mirror_target {
                        if let Some(m) = params.mirrors.as_deref() {
                            m.evict(&req_url);
                        }
                        retries += 1;
                        if retries < retries_limit {
                            continue;
                        }
                    }
                    // Yield excess worker cleanly if host drops extra sockets while healthy streams run.
                    if healthy_streaming_workers.load(Ordering::Acquire) > 0 {
                        self.yield_excess_worker(
                            worker_id,
                            lease.chunk_index,
                            &host,
                            "socket rejection",
                            healthy_streaming_workers,
                            target_workers,
                            coordinator,
                        );
                        return Ok(());
                    }
                    retries += 1;
                    if params.auto_reconnect
                        && !is_loopback_host(&host)
                        && retries >= 2
                        && retries < retries_limit
                    {
                        wait_for_host_connectivity(&host, params.heavy_marathon_mode, cancel_flag)
                            .await;
                    }
                    if retries >= retries_limit {
                        coordinator.reset_unflushed(lease.chunk_index);
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(e);
                    }
                    let delay = compute_backoff_delay(params.base_retry_delay_ms, retries);
                    if !sleep_cancellable(delay, cancel_flag).await {
                        coordinator.reset_unflushed(lease.chunk_index);
                        coordinator.release_to_pending(lease.chunk_index);
                        return Err(CoreError::Canceled);
                    }
                    continue;
                }
                Err(_) => {
                    if healthy_streaming_workers.load(Ordering::Acquire) > 0 {
                        self.yield_excess_worker(
                            worker_id,
                            lease.chunk_index,
                            &host,
                            "header timeout",
                            healthy_streaming_workers,
                            target_workers,
                            coordinator,
                        );
                        return Ok(());
                    }
                    retries += 1;
                    if retries >= retries_limit {
                        coordinator.reset_unflushed(lease.chunk_index);
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(CoreError::Http {
                            status: None,
                            message: format!(
                                "server did not send HTTP response headers within {}s",
                                params.read_stall_timeout.as_secs().max(20)
                            ),
                        });
                    }
                    let delay = compute_backoff_delay(params.base_retry_delay_ms, retries);
                    if !sleep_cancellable(delay, cancel_flag).await {
                        coordinator.reset_unflushed(lease.chunk_index);
                        coordinator.release_to_pending(lease.chunk_index);
                        return Err(CoreError::Canceled);
                    }
                    continue;
                }
            };

            let status = resp.status();
            let code = status.as_u16();

            // Precondition / Range Not Satisfiable -> remote file changed.
            if status == reqwest::StatusCode::PRECONDITION_FAILED
                || status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
            {
                coordinator.reset_unflushed(lease.chunk_index);
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::RemoteResourceChanged(format!(
                    "server returned HTTP {code} for range {request_start}-{cur_end}"
                )));
            }

            // Rate-limit / transient upstream overload (429 / 503 / 502 / 504 / 509).
            if matches!(code, 429 | 502 | 503 | 504 | 509) {
                if is_mirror_target {
                    if let Some(m) = params.mirrors.as_deref() {
                        m.evict(&req_url);
                    }
                    retries += 1;
                    if retries < retries_limit {
                        continue;
                    }
                }

                // If another worker is actively streaming, yield this excess worker immediately
                // and lock the host concurrency ceiling (V1 YieldExcessWorker parity).
                let healthy_now = healthy_streaming_workers.load(Ordering::Acquire);
                if healthy_now > 0
                    || (worker_id > 0
                        && (has_proven_healthy_traffic.load(Ordering::Acquire)
                            || rate_limit_retries >= 1))
                {
                    self.yield_excess_worker(
                        worker_id,
                        lease.chunk_index,
                        &host,
                        &format!("HTTP {code}"),
                        healthy_streaming_workers,
                        target_workers,
                        coordinator,
                    );
                    return Ok(());
                }

                let cur_active = active_workers.load(Ordering::Acquire);
                let new_cap = self.host_caps.record_rate_limit(&host, cur_active);
                target_workers.store(new_cap, Ordering::Release);

                rate_limit_retries += 1;
                if rate_limit_retries > MAX_RATE_LIMIT_RETRIES {
                    coordinator.reset_unflushed(lease.chunk_index);
                    coordinator.mark_failed(lease.chunk_index);
                    return Err(CoreError::Http {
                        status: Some(code),
                        message: format!(
                            "rate limited (HTTP {status}) after {MAX_RATE_LIMIT_RETRIES} retries"
                        ),
                    });
                }

                let retry_after_secs = resp
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .map(|s| s.clamp(1, 20));
                let backoff = match retry_after_secs {
                    Some(s) => Duration::from_secs(s),
                    None => Duration::from_millis(
                        500u64
                            .saturating_mul(1u64 << (rate_limit_retries - 1).min(5))
                            .min(20_000),
                    ),
                };

                if cur_active > new_cap {
                    coordinator.reset_unflushed(lease.chunk_index);
                    coordinator.release_to_pending(lease.chunk_index);
                    let _ =
                        sleep_cancellable(backoff.min(Duration::from_secs(2)), cancel_flag).await;
                    return Ok(());
                }
                if !sleep_cancellable(backoff, cancel_flag).await {
                    coordinator.reset_unflushed(lease.chunk_index);
                    coordinator.release_to_pending(lease.chunk_index);
                    return Err(CoreError::Canceled);
                }
                continue;
            }

            // Auth / Forbidden / Gone (401 / 403 / 410):
            // 1. On strict limit_conn hosts (e.g. Fshare / Nginx WAF), excess parallel sockets
            //    often receive 403 while healthy workers stream fine -> yield excess worker cleanly!
            // 2. If all workers lost access because a redirected/resolved CDN token expired ->
            //    self-heal transparently from `original_url`!
            if matches!(code, 401 | 403 | 410) {
                if is_mirror_target {
                    if let Some(m) = params.mirrors.as_deref() {
                        m.evict(&req_url);
                    }
                    retries += 1;
                    if retries < retries_limit {
                        continue;
                    }
                }

                if code == 403 {
                    // Brief settle check when multiple workers race at t=0 so a fast 403 on
                    // worker #3+ doesn't abort before workers #0..1 finish receiving 206 headers.
                    if healthy_streaming_workers.load(Ordering::Acquire) == 0
                        && worker_id > 0
                        && active_workers.load(Ordering::Acquire) > 1
                    {
                        let _ = sleep_cancellable(Duration::from_millis(120), cancel_flag).await;
                    }
                    if healthy_streaming_workers.load(Ordering::Acquire) > 0
                        || (worker_id > 0 && has_proven_healthy_traffic.load(Ordering::Acquire))
                    {
                        self.yield_excess_worker(
                            worker_id,
                            lease.chunk_index,
                            &host,
                            "HTTP 403",
                            healthy_streaming_workers,
                            target_workers,
                            coordinator,
                        );
                        return Ok(());
                    }
                }

                if params
                    .live_source
                    .try_self_heal_expired_url(self, params.enable_host_resolvers)
                    .await
                {
                    retries = 0;
                    rate_limit_retries = 0;
                    continue;
                }

                coordinator.reset_unflushed(lease.chunk_index);
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::Http {
                    status: Some(code),
                    message: format!("segment HTTP {status}"),
                });
            }

            if !status.is_success() {
                if is_mirror_target {
                    if let Some(m) = params.mirrors.as_deref() {
                        m.evict(&req_url);
                    }
                    retries += 1;
                    if retries < retries_limit {
                        continue;
                    }
                }
                coordinator.reset_unflushed(lease.chunk_index);
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::Http {
                    status: Some(code),
                    message: format!("segment HTTP {status}"),
                });
            }

            // Validate 200 vs 206 consistency.
            if status == reqwest::StatusCode::OK && (request_start > 0 || sent_if_range) {
                coordinator.reset_unflushed(lease.chunk_index);
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::RemoteResourceChanged(
                    "server returned 200 OK instead of 206 Partial Content for range/If-Range request"
                        .to_string(),
                ));
            }

            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                if let Some(cr) = resp
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                {
                    let expected_prefix = format!("bytes {request_start}-");
                    if !cr.starts_with(&expected_prefix) {
                        coordinator.reset_unflushed(lease.chunk_index);
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(CoreError::RemoteResourceChanged(format!(
                            "unexpected Content-Range '{cr}', expected prefix '{expected_prefix}'"
                        )));
                    }
                    if src.expected_total_bytes > 0 {
                        if let Some((_, total_str)) = cr.rsplit_once('/') {
                            if let Ok(cr_total) = total_str.trim().parse::<i64>() {
                                if cr_total != src.expected_total_bytes {
                                    coordinator.reset_unflushed(lease.chunk_index);
                                    coordinator.mark_failed(lease.chunk_index);
                                    return Err(CoreError::RemoteResourceChanged(format!(
                                        "remote file size changed from {} to {cr_total} bytes",
                                        src.expected_total_bytes
                                    )));
                                }
                            }
                        }
                    }
                }
                if let (Some(expected_etag), Some(actual_etag)) = (
                    src.expected_etag.as_deref(),
                    resp.headers()
                        .get(header::ETAG)
                        .and_then(|v| v.to_str().ok()),
                ) {
                    if !expected_etag.starts_with("W/")
                        && !actual_etag.starts_with("W/")
                        && expected_etag.trim() != actual_etag.trim()
                    {
                        coordinator.reset_unflushed(lease.chunk_index);
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(CoreError::RemoteResourceChanged(format!(
                            "remote ETag changed from {expected_etag} to {actual_etag}"
                        )));
                    }
                }

                let acks = ack_count.fetch_add(1, Ordering::AcqRel) + 1;
                let cur_target = target_workers.load(Ordering::Acquire);
                let live_requested = params
                    .dynamic_max_conns
                    .load(Ordering::Acquire)
                    .clamp(1, 48);
                let host_cap = self.host_caps.effective_cap(&host, live_requested);
                if cur_target < host_cap && acks >= cur_target.min(2) {
                    let next_target = (cur_target * 2).min(host_cap);
                    target_workers.store(next_target, Ordering::Release);
                    ramp_notify.notify_one();
                } else if cur_target > host_cap {
                    target_workers.store(host_cap, Ordering::Release);
                }
            } else if status == reqwest::StatusCode::OK {
                let live_requested = params
                    .dynamic_max_conns
                    .load(Ordering::Acquire)
                    .clamp(1, 48);
                let host_cap = self.host_caps.effective_cap(&host, live_requested);
                let cur_target = target_workers.load(Ordering::Acquire);
                if cur_target < host_cap {
                    let next_target = (cur_target * 2).min(host_cap);
                    target_workers.store(next_target, Ordering::Release);
                    ramp_notify.notify_one();
                }
            }

            let expected_overlap = if overlap > 0 {
                Some(
                    params
                        .writer
                        .read_exact_at(request_start as u64, overlap as usize)
                        .await?,
                )
            } else {
                None
            };

            let mut overlap_buf: Vec<u8> = Vec::with_capacity(overlap as usize);
            let mut overlap_verified = overlap == 0;
            let offset_before_request = start_from;
            let mut stream = resp.bytes_stream();
            let mut stream_error: Option<CoreError> = None;

            {
                let _healthy_guard = HealthyStreamGuard::enter(
                    healthy_streaming_workers,
                    has_proven_healthy_traffic,
                );

                loop {
                    if cancel_flag.load(Ordering::Acquire) {
                        let _ = buffered_writer.flush(coordinator, lease.chunk_index).await;
                        coordinator.reset_unflushed(lease.chunk_index);
                        coordinator.release_to_pending(lease.chunk_index);
                        return Err(CoreError::Canceled);
                    }

                    let next_item =
                        tokio::time::timeout(params.read_stall_timeout, stream.next()).await;
                    let bytes = match next_item {
                        Ok(Some(Ok(b))) => b,
                        Ok(Some(Err(e))) => {
                            stream_error = Some(CoreError::Http {
                                status: None,
                                message: e.to_string(),
                            });
                            break;
                        }
                        Ok(None) => break,
                        Err(_) => {
                            stream_error = Some(CoreError::Http {
                                status: None,
                                message: format!(
                                    "worker {worker_id} chunk {} stalled after {}s without data",
                                    lease.chunk_index,
                                    params.read_stall_timeout.as_secs()
                                ),
                            });
                            break;
                        }
                    };

                    let mut slice = bytes.as_ref();
                    if !overlap_verified {
                        let need = (overlap as usize) - overlap_buf.len();
                        let take = need.min(slice.len());
                        overlap_buf.extend_from_slice(&slice[..take]);
                        slice = &slice[take..];

                        if overlap_buf.len() == overlap as usize {
                            if expected_overlap.as_deref() != Some(overlap_buf.as_slice()) {
                                coordinator.reset_unflushed(lease.chunk_index);
                                coordinator.mark_failed(lease.chunk_index);
                                return Err(CoreError::RemoteResourceChanged(
                                    "64-byte resume overlap mismatch: remote file changed on server"
                                        .to_string(),
                                ));
                            }
                            overlap_verified = true;
                        }
                    }

                    if slice.is_empty() {
                        continue;
                    }

                    let Some((accepted, write_offset, reached_end)) =
                        coordinator.try_claim_bytes(lease.chunk_index, slice.len())
                    else {
                        break;
                    };

                    params.limiter.throttle(&params.download_id, accepted).await;
                    params.speed_tracker.record_bytes(accepted);
                    buffered_writer
                        .append(
                            write_offset,
                            &slice[..accepted],
                            coordinator,
                            lease.chunk_index,
                        )
                        .await?;

                    if reached_end || accepted < slice.len() {
                        break;
                    }
                }
            }

            // Always flush buffered bytes to disk so Pause / Stall / Drop loses zero received data.
            let flush_res = buffered_writer.flush(coordinator, lease.chunk_index).await;
            coordinator.reset_unflushed(lease.chunk_index);
            flush_res?;

            if let Some((committed, expected_end)) = coordinator.current_range(lease.chunk_index) {
                lease.current_offset = committed;

                if stream_error.is_none() && !overlap_verified {
                    coordinator.mark_failed(lease.chunk_index);
                    return Err(CoreError::RemoteResourceChanged(
                        "remote stream terminated before 64-byte resume overlap could be verified"
                            .to_string(),
                    ));
                }

                if expected_end >= 0 && committed > expected_end {
                    coordinator.mark_completed(lease.chunk_index);

                    let live_cap = self.host_caps.effective_cap(
                        &host,
                        params
                            .dynamic_max_conns
                            .load(Ordering::Acquire)
                            .clamp(1, 48),
                    );
                    if active_workers.load(Ordering::Acquire) > live_cap {
                        return Ok(());
                    }

                    match coordinator
                        .try_acquire_next(worker_id)
                        .or_else(|| coordinator.try_steal_work(worker_id))
                    {
                        Some(next) => {
                            lease = next;
                            retries = 0;
                            rate_limit_retries = 0;
                            continue;
                        }
                        None => return Ok(()),
                    }
                }

                // Mid-stream error or premature EOF before segment completion:
                // Reset retry counter if substantial progress (>= 256 KiB) was flushed on this attempt
                // so a 50 GB download over hours doesn't exhaust retries from occasional ISP hiccups!
                if committed - offset_before_request >= 256 * 1024 && stream_error.is_some() {
                    retries = 0;
                }

                if let Some(err) = stream_error {
                    if healthy_streaming_workers.load(Ordering::Acquire) > 0 && retries >= 2 {
                        self.yield_excess_worker(
                            worker_id,
                            lease.chunk_index,
                            &host,
                            "stream stall/drop",
                            healthy_streaming_workers,
                            target_workers,
                            coordinator,
                        );
                        return Ok(());
                    }
                    retries += 1;
                    if params.auto_reconnect
                        && !is_loopback_host(&host)
                        && retries >= 2
                        && retries < retries_limit
                    {
                        wait_for_host_connectivity(&host, params.heavy_marathon_mode, cancel_flag)
                            .await;
                    }
                    if retries >= retries_limit {
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(err);
                    }
                    let delay = compute_backoff_delay(params.base_retry_delay_ms, retries);
                    if !sleep_cancellable(delay, cancel_flag).await {
                        coordinator.release_to_pending(lease.chunk_index);
                        return Err(CoreError::Canceled);
                    }
                } else {
                    // Clean premature EOF before reaching expected_end.
                    retries += 1;
                    if retries >= retries_limit {
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(CoreError::Http {
                            status: None,
                            message: "premature EOF before segment completion after max retries"
                                .to_string(),
                        });
                    }
                    let delay = compute_backoff_delay(params.base_retry_delay_ms, retries);
                    if !sleep_cancellable(delay, cancel_flag).await {
                        coordinator.release_to_pending(lease.chunk_index);
                        return Err(CoreError::Canceled);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn yield_excess_worker(
        &self,
        worker_id: usize,
        chunk_index: i32,
        host: &str,
        reason: &str,
        healthy_streaming_workers: &AtomicUsize,
        target_workers: &AtomicUsize,
        coordinator: &SegmentCoordinator,
    ) {
        let proven_healthy = healthy_streaming_workers.load(Ordering::Acquire);
        let detected_cap = if proven_healthy > 0 {
            proven_healthy
        } else {
            worker_id.max(1)
        };
        let locked = self.host_caps.lock_host_ceiling(host, detected_cap);
        target_workers.store(locked, Ordering::Release);
        coordinator.reset_unflushed(chunk_index);
        coordinator.release_to_pending(chunk_index);
        crate::ActivityLog::record(
            "INFO",
            "HTTP",
            &format!(
                "Host '{host}' limited parallel connections ({reason}); locked optimal concurrency at {locked} and yielded worker #{worker_id} cleanly."
            ),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_single_stream(
        &self,
        download_id: &str,
        url: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
        writer: &ZeroMergeFileWriter,
        limiter: &TokenBucketBandwidthLimiter,
        cancel_flag: &AtomicBool,
        progress_counter: Option<&Arc<AtomicI64>>,
    ) -> Result<i64> {
        let out = self
            .download_single_stream_detailed(
                download_id,
                url,
                headers,
                cookies,
                writer,
                limiter,
                cancel_flag,
                progress_counter,
                None,
            )
            .await?;
        Ok(out.bytes_written)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_single_stream_detailed(
        &self,
        download_id: &str,
        url: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
        writer: &ZeroMergeFileWriter,
        limiter: &TokenBucketBandwidthLimiter,
        cancel_flag: &AtomicBool,
        progress_counter: Option<&Arc<AtomicI64>>,
        total_bytes_counter: Option<&Arc<AtomicI64>>,
    ) -> Result<SingleStreamOutcome> {
        self.download_single_stream_with_telemetry(
            download_id,
            url,
            headers,
            cookies,
            writer,
            limiter,
            cancel_flag,
            progress_counter,
            total_bytes_counter,
            Duration::from_secs(45),
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_single_stream_with_telemetry(
        &self,
        download_id: &str,
        url: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
        writer: &ZeroMergeFileWriter,
        limiter: &TokenBucketBandwidthLimiter,
        cancel_flag: &AtomicBool,
        progress_counter: Option<&Arc<AtomicI64>>,
        total_bytes_counter: Option<&Arc<AtomicI64>>,
        read_stall_timeout: Duration,
        speed_tracker: Option<&Arc<SpeedTracker>>,
    ) -> Result<SingleStreamOutcome> {
        let mut last_err: Option<CoreError> = None;
        let mut resp_pair: Option<(Url, reqwest::Response)> = None;

        for attempt in 0..3u32 {
            if cancel_flag.load(Ordering::Acquire) {
                return Err(CoreError::Canceled);
            }
            match self
                .send_following_safe_redirects(Method::GET, url, headers, cookies, &[])
                .await
            {
                Ok((final_url, resp)) => {
                    resp_pair = Some((final_url, resp));
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 2
                        && !sleep_cancellable(
                            Duration::from_millis(400 * u64::from(attempt + 1)),
                            cancel_flag,
                        )
                        .await
                    {
                        return Err(CoreError::Canceled);
                    }
                }
            }
        }

        let (mut final_url, mut resp) = match resp_pair {
            Some(p) => p,
            None => {
                return Err(last_err.unwrap_or_else(|| CoreError::Http {
                    status: None,
                    message: "single-stream GET failed".into(),
                }));
            }
        };

        // Fallback 1: retry without forwarded headers on HTTP 400 (Google Takeout / CDN).
        if resp.status() == reqwest::StatusCode::BAD_REQUEST && !headers.is_empty() {
            crate::ActivityLog::record(
                "WARN",
                "HTTP",
                &format!(
                    "Single-stream HTTP 400 for {download_id}; retrying without forwarded headers"
                ),
            );
            let empty_headers = HashMap::new();
            if let Ok((fu, r)) = self
                .send_following_safe_redirects(Method::GET, url, &empty_headers, cookies, &[])
                .await
            {
                final_url = fu;
                resp = r;
            }
        }

        // Fallback 2: retry with minimal Google auth cookies or without cookies on HTTP 400.
        if resp.status() == reqwest::StatusCode::BAD_REQUEST {
            if let Some(raw_ck) = cookies.filter(|s| !s.trim().is_empty()) {
                let empty_headers = HashMap::new();
                let is_google = final_url
                    .host_str()
                    .map(|h| {
                        let l = h.to_ascii_lowercase();
                        l.ends_with(".google.com") || l.ends_with(".googleusercontent.com")
                    })
                    .unwrap_or(false);
                let minimal_cookie = if is_google {
                    filter_google_auth_cookies(raw_ck)
                } else {
                    None
                };
                if let Ok((fu, r)) = self
                    .send_following_safe_redirects(
                        Method::GET,
                        url,
                        &empty_headers,
                        minimal_cookie.as_deref(),
                        &[],
                    )
                    .await
                {
                    final_url = fu;
                    resp = r;
                }
            }
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let snippet = resp
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(180)
                .collect::<String>()
                .replace(['\r', '\n'], " ");
            crate::ActivityLog::record(
                "ERROR",
                "HTTP",
                &format!(
                    "Download {download_id} failed HTTP {status} at {final_url} (body: {snippet})"
                ),
            );
            return Err(CoreError::Http {
                status: Some(status.as_u16()),
                message: if snippet.trim().is_empty() {
                    format!("HTTP {status}")
                } else {
                    format!("HTTP {status}: {}", snippet.trim())
                },
            });
        }

        let parsed_meta = parse_probe_headers(&final_url, resp.headers(), false);
        let final_host = final_url
            .host_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if final_host == "accounts.google.com"
            && parsed_meta
                .mime_type
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().starts_with("text/html"))
        {
            return Err(CoreError::Http {
                status: Some(401),
                message: "Google session expired or redirected to login (accounts.google.com) — please restart the download from your browser.".into(),
            });
        }

        if let (Some(total), Some(counter)) = (parsed_meta.total_bytes, total_bytes_counter) {
            if total > 0 {
                counter.store(total, Ordering::Release);
            }
        }

        let flush_size = writer.flush_buffer_size().min(1024 * 1024);
        let mut offset = 0u64;
        let mut buf = Vec::with_capacity(flush_size);
        let mut stream = resp.bytes_stream();
        let stall = read_stall_timeout.max(Duration::from_secs(15));

        loop {
            if cancel_flag.load(Ordering::Acquire) {
                if !buf.is_empty() {
                    let _ = writer.write_at(offset, &buf).await;
                }
                return Err(CoreError::Canceled);
            }
            let chunk = match tokio::time::timeout(stall, stream.next()).await {
                Ok(Some(Ok(b))) => b,
                Ok(Some(Err(e))) => {
                    if !buf.is_empty() {
                        let _ = writer.write_at(offset, &buf).await;
                    }
                    return Err(CoreError::Http {
                        status: None,
                        message: e.to_string(),
                    });
                }
                Ok(None) => break,
                Err(_) => {
                    if !buf.is_empty() {
                        let _ = writer.write_at(offset, &buf).await;
                    }
                    return Err(CoreError::Http {
                        status: None,
                        message: format!(
                            "single-stream download stalled after {}s without data",
                            stall.as_secs()
                        ),
                    });
                }
            };

            limiter.throttle(download_id, chunk.len()).await;
            if let Some(st) = speed_tracker {
                st.record_bytes(chunk.len());
            }
            buf.extend_from_slice(&chunk);
            if buf.len() >= flush_size {
                let len = buf.len() as u64;
                let flushed = std::mem::replace(&mut buf, Vec::with_capacity(flush_size));
                buf = writer.write_owned_buf_at(offset, flushed).await?;
                offset += len;
            }
            if let Some(counter) = progress_counter {
                counter.store((offset + buf.len() as u64) as i64, Ordering::Release);
            }
        }

        if !buf.is_empty() {
            let len = buf.len() as u64;
            let _ = writer.write_owned_buf_at(offset, buf).await?;
            offset += len;
            if let Some(counter) = progress_counter {
                counter.store(offset as i64, Ordering::Release);
            }
        }
        writer.flush_all().await?;
        Ok(SingleStreamOutcome {
            bytes_written: offset as i64,
            total_bytes: parsed_meta.total_bytes,
            suggested_filename: parsed_meta.suggested_filename,
            mime_type: parsed_meta.mime_type,
            final_url: final_url.to_string(),
        })
    }
}

fn is_loopback_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    lower.is_empty() || lower == "localhost" || lower == "127.0.0.1" || lower == "::1"
}

fn compute_backoff_delay(base_retry_delay_ms: u64, attempt: u32) -> Duration {
    let base = base_retry_delay_ms.clamp(100, 5_000);
    let shift = attempt.saturating_sub(1).min(6);
    let exp = base.saturating_mul(1u64 << shift).min(15_000);
    let jitter = rand::thread_rng().gen_range(25..=200);
    Duration::from_millis((exp + jitter).min(15_200))
}

async fn wait_for_host_connectivity(
    host: &str,
    heavy_marathon_mode: bool,
    cancel_flag: &AtomicBool,
) {
    if host.is_empty() || is_loopback_host(host) {
        return;
    }
    let max_wait = if heavy_marathon_mode {
        Duration::from_secs(60 * 60)
    } else {
        Duration::from_secs(5 * 60)
    };
    let deadline = tokio::time::Instant::now() + max_wait;

    // Quick initial check: if DNS still resolves immediately, the outage is server-side not local network.
    if tokio::time::timeout(Duration::from_secs(2), tokio::net::lookup_host((host, 443)))
        .await
        .is_ok_and(|r| r.is_ok())
    {
        return;
    }

    crate::ActivityLog::record(
        "WARN",
        "HTTP",
        &format!(
            "Network connectivity lost for '{host}'; freezing worker and waiting up to {}m for reconnect...",
            max_wait.as_secs() / 60
        ),
    );

    while tokio::time::Instant::now() < deadline {
        if cancel_flag.load(Ordering::Acquire) {
            return;
        }
        if tokio::time::timeout(Duration::from_secs(2), tokio::net::lookup_host((host, 443)))
            .await
            .is_ok_and(|r| r.is_ok())
        {
            crate::ActivityLog::record(
                "INFO",
                "HTTP",
                &format!("Network connectivity restored for '{host}'; resuming download."),
            );
            return;
        }
        if !sleep_cancellable(Duration::from_secs(3), cancel_flag).await {
            return;
        }
    }
}

async fn sleep_cancellable(duration: Duration, cancel_flag: &AtomicBool) -> bool {
    let deadline = tokio::time::Instant::now() + duration;
    loop {
        if cancel_flag.load(Ordering::Acquire) {
            return false;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return true;
        }
        let step = (deadline - now).min(Duration::from_millis(100));
        tokio::time::sleep(step).await;
    }
}

fn parse_probe_headers(final_url: &Url, headers: &HeaderMap, is_partial: bool) -> ProbeResult {
    let mut total_bytes = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&n| n >= 0);

    if let Some(cr) = headers
        .get(header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
    {
        if let Some((_, total_str)) = cr.rsplit_once('/') {
            if let Ok(total) = total_str.trim().parse::<i64>() {
                total_bytes = Some(total);
            }
        }
    }

    let supports_ranges = is_partial
        || headers
            .get(header::ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_ascii_lowercase().contains("bytes"))
            .unwrap_or(false);

    let mime_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let raw_suggested = headers
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_disposition_filename)
        .or_else(|| {
            final_url
                .path_segments()
                .and_then(|mut s| s.next_back())
                .filter(|s| !s.is_empty())
                .map(sanitize_filename)
        });

    let suggested_filename =
        raw_suggested.map(|name| ensure_extension_from_mime_type(&name, mime_type.as_deref()));

    ProbeResult {
        final_url: final_url.to_string(),
        total_bytes,
        supports_ranges,
        etag: headers
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned),
        last_modified: headers
            .get(header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned),
        mime_type,
        suggested_filename,
    }
}
