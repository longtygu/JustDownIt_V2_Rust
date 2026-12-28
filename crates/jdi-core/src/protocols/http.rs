use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::Method;
use tokio::sync::Notify;
use tokio::task::JoinSet;
use url::Url;

use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::segment_coordinator::{SegmentCoordinator, MIN_STEAL_THRESHOLD};
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::models::{ProbeResult, ProxyConfig, ProxyType};
use crate::protocols::host_cap_tracker::HostCapTracker;
use crate::protocols::mirror_pool::{build_headers_for_url, MirrorPool};
use crate::protocols::multi_ip_dns::MultiIpDnsResolver;
use crate::text::{parse_content_disposition_filename, sanitize_filename};
use crate::{CoreError, Result};

pub const OVERLAP_VERIFY_BYTES: i64 = 64;
const MAX_REDIRECTS: usize = 10;
const PROBE_HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_RANGE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RATE_LIMIT_RETRIES: u32 = 8;

/// Metadata returned after a completed single-stream HTTP download.
#[derive(Debug, Clone)]
pub struct SingleStreamOutcome {
    pub bytes_written: i64,
    pub total_bytes: Option<i64>,
    pub suggested_filename: Option<String>,
    pub mime_type: Option<String>,
    pub final_url: String,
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
        self.send_with_origin(
            method,
            &origin,
            initial_url,
            base_headers,
            cookies,
            extra_headers,
        )
        .await
    }

    async fn send_with_origin(
        &self,
        method: Method,
        credential_origin: &Url,
        initial_url: &str,
        base_headers: &HashMap<String, String>,
        cookies: Option<&str>,
        extra_headers: &[(header::HeaderName, HeaderValue)],
    ) -> Result<(Url, reqwest::Response)> {
        self.send_with_client(
            &self.client,
            method,
            credential_origin,
            initial_url,
            base_headers,
            cookies,
            extra_headers,
        )
        .await
    }

    /// Sends a segmented range request over the dedicated HTTP/1.1 multi-socket pool so each
    /// worker gets its own TCP connection & congestion window; falls back to the ALPN H2/H1
    /// client if a rare origin rejects HTTP/1.1 at the transport layer.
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
                    current = current.join(loc).map_err(|e| CoreError::Http {
                        status: Some(resp.status().as_u16()),
                        message: format!("invalid redirect location '{loc}': {e}"),
                    })?;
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

        // One-shot / live on-the-fly relay hosts invalidate single-use tokens on extra probes:
        // skip HEAD + Range probes and fall directly into a single GET stream.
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

        // Close probe connections immediately so strict limit_conn hosts do not count
        // the probe socket against the parallel download worker slots.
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
                // Many CDNs (including Google Drive) omit Content-Disposition on HEAD and only emit it on GET.
                if !has_cd && probe.suggested_filename.is_none() {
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
                            if rp.suggested_filename.is_some() {
                                probe.suggested_filename = rp.suggested_filename;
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
                    // Strict CDNs (Google Drive Takeout, signed relays, anti-range proxies) often reject
                    // `Range: bytes=0-0` with HTTP 400/405/416/501 while accepting a normal GET stream.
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
            Err(_) => {
                // Range probe timed out (common on live relays / streaming proxies) -> fall back to single stream.
                Ok(head_probe.unwrap_or(ProbeResult {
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
                }))
            }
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
        checkpoint_notify: Arc<Notify>,
    ) -> Result<()> {
        let primary_origin = Url::parse(&url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;
        let host = primary_origin
            .host_str()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        let initial_cap = dynamic_max_conns.load(Ordering::Acquire).clamp(1, 48);
        let host_initial_cap = self.host_caps.effective_cap(&host, initial_cap);
        let start_workers = initial_workers.clamp(1, host_initial_cap);
        let active_workers = Arc::new(AtomicUsize::new(0));
        let target_workers = Arc::new(AtomicUsize::new(start_workers));
        let ack_count = Arc::new(AtomicUsize::new(0));
        let ramp_notify = Arc::new(Notify::new());
        let fatal_error: Arc<parking_lot::Mutex<Option<CoreError>>> =
            Arc::new(parking_lot::Mutex::new(None));

        let mut join_set: JoinSet<()> = JoinSet::new();
        let mut next_worker_id = 0usize;

        loop {
            if cancel_flag.load(Ordering::Acquire) {
                join_set.abort_all();
                return Err(CoreError::Canceled);
            }
            if let Some(err) = fatal_error.lock().take() {
                join_set.abort_all();
                return Err(err);
            }
            if coordinator.is_all_completed() {
                break;
            }

            let live_requested = dynamic_max_conns.load(Ordering::Acquire).clamp(1, 48);
            let host_cap = self.host_caps.effective_cap(&host, live_requested);
            let desired = target_workers
                .load(Ordering::Acquire)
                .min(host_cap)
                .min(live_requested)
                .max(1);
            let running = active_workers.load(Ordering::Acquire);

            if running < desired {
                let lease = coordinator
                    .try_acquire_next(next_worker_id)
                    .or_else(|| coordinator.try_steal_work(next_worker_id));

                if let Some(lease) = lease {
                    let worker_id = next_worker_id;
                    next_worker_id += 1;
                    active_workers.fetch_add(1, Ordering::AcqRel);

                    let handler = Arc::clone(self);
                    let dl_id = download_id.clone();
                    let origin_c = primary_origin.clone();
                    let url_c = url.clone();
                    let host_c = host.clone();
                    let headers_c = headers.clone();
                    let cookies_c = cookies.clone();
                    let mirrors_c = mirrors.clone();
                    let coord = Arc::clone(&coordinator);
                    let writer_c = Arc::clone(&writer);
                    let limiter_c = Arc::clone(&limiter);
                    let cancel_c = Arc::clone(&cancel_flag);
                    let active_c = Arc::clone(&active_workers);
                    let target_c = Arc::clone(&target_workers);
                    let dyn_max_c = Arc::clone(&dynamic_max_conns);
                    let acks_c = Arc::clone(&ack_count);
                    let ramp_c = Arc::clone(&ramp_notify);
                    let fatal_c = Arc::clone(&fatal_error);
                    let notify_c = Arc::clone(&checkpoint_notify);
                    let retries_limit = max_retries.max(3);

                    join_set.spawn(async move {
                        let res = handler
                            .run_worker_loop(
                                worker_id,
                                &dl_id,
                                &origin_c,
                                &url_c,
                                &host_c,
                                &headers_c,
                                cookies_c.as_deref(),
                                mirrors_c.as_deref(),
                                lease,
                                &dyn_max_c,
                                retries_limit,
                                enable_overlap_verify,
                                &coord,
                                &writer_c,
                                &limiter_c,
                                &cancel_c,
                                &active_c,
                                &target_c,
                                &acks_c,
                                &ramp_c,
                                &notify_c,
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
                if coordinator.is_all_completed() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
                if coordinator.try_acquire_next(next_worker_id).is_none()
                    && !coordinator.is_all_completed()
                {
                    let snap = coordinator.snapshot();
                    if snap
                        .iter()
                        .all(|c| matches!(c.state, crate::models::ChunkState::Completed))
                    {
                        break;
                    }
                    if let Some(err) = fatal_error.lock().take() {
                        return Err(err);
                    }
                    return Err(CoreError::Http {
                        status: None,
                        message: "download stalled with unfinished segments".to_string(),
                    });
                }
                for c in coordinator.snapshot() {
                    if c.state == crate::models::ChunkState::Active {
                        coordinator.release_to_pending(c.chunk_index);
                    }
                }
            } else {
                tokio::select! {
                    _ = join_set.join_next() => {}
                    _ = ramp_notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(30)) => {}
                }
            }
        }

        while join_set.join_next().await.is_some() {}
        if let Some(err) = fatal_error.lock().take() {
            return Err(err);
        }
        writer.flush_all().await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_worker_loop(
        &self,
        worker_id: usize,
        download_id: &str,
        primary_origin: &Url,
        primary_url: &str,
        host: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
        mirrors: Option<&MirrorPool>,
        mut lease: crate::engine::segment_coordinator::SegmentLease,
        dynamic_max_conns: &AtomicUsize,
        max_retries: u32,
        enable_overlap_verify: bool,
        coordinator: &SegmentCoordinator,
        writer: &ZeroMergeFileWriter,
        limiter: &TokenBucketBandwidthLimiter,
        cancel_flag: &AtomicBool,
        active_workers: &AtomicUsize,
        target_workers: &AtomicUsize,
        ack_count: &AtomicUsize,
        ramp_notify: &Notify,
        checkpoint_notify: &Notify,
    ) -> Result<()> {
        let mut retries = 0u32;
        let mut rate_limit_retries = 0u32;
        // Keep per-worker buffered flush window strictly below half of MIN_STEAL_THRESHOLD so
        // work-stealing never splits inside unflushed bytes, and clamp every write to end_offset.
        let flush_limit = writer
            .flush_buffer_size()
            .min((MIN_STEAL_THRESHOLD / 2) as usize)
            .max(64 * 1024);

        loop {
            if cancel_flag.load(Ordering::Acquire) {
                coordinator.release_to_pending(lease.chunk_index);
                return Err(CoreError::Canceled);
            }

            let cur_end = lease.end_offset();
            if lease.current_offset > cur_end {
                coordinator.mark_completed(lease.chunk_index);
                checkpoint_notify.notify_one();

                // Gracefully shed excess workers when the user switches to a lower performance mode mid-download.
                let live_cap = self
                    .host_caps
                    .effective_cap(host, dynamic_max_conns.load(Ordering::Acquire).clamp(1, 48));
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

            let overlap = if enable_overlap_verify && lease.current_offset > lease.start_offset {
                (lease.current_offset - lease.start_offset).min(OVERLAP_VERIFY_BYTES)
            } else {
                0
            };
            let request_start = lease.current_offset - overlap;
            let range_header = HeaderValue::from_str(&format!("bytes={request_start}-{cur_end}"))
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

            let req_url = mirrors
                .and_then(|m| m.next_mirror())
                .unwrap_or_else(|| primary_url.to_string());

            let resp = match self
                .send_segment_request(
                    primary_origin,
                    &req_url,
                    headers,
                    cookies,
                    &[(header::RANGE, range_header)],
                )
                .await
            {
                Ok((_, r)) => r,
                Err(e) => {
                    if let Some(m) = mirrors {
                        if req_url != primary_url {
                            m.evict(&req_url);
                        }
                    }
                    retries += 1;
                    if retries >= max_retries {
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(e);
                    }
                    let delay_ms = (200u64.saturating_mul(u64::from(retries))).min(4000);
                    if !sleep_cancellable(Duration::from_millis(delay_ms), cancel_flag).await {
                        coordinator.release_to_pending(lease.chunk_index);
                        return Err(CoreError::Canceled);
                    }
                    continue;
                }
            };

            let status = resp.status();
            if status == reqwest::StatusCode::SERVICE_UNAVAILABLE
                || status == reqwest::StatusCode::TOO_MANY_REQUESTS
            {
                let cur_active = active_workers.load(Ordering::Acquire);
                let new_cap = self.host_caps.record_rate_limit(host, cur_active);
                target_workers.store(new_cap, Ordering::Release);

                rate_limit_retries += 1;
                if rate_limit_retries > MAX_RATE_LIMIT_RETRIES {
                    coordinator.mark_failed(lease.chunk_index);
                    return Err(CoreError::Http {
                        status: Some(status.as_u16()),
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
                    .map(|s| s.clamp(1, 15));
                let backoff = match retry_after_secs {
                    Some(s) => Duration::from_secs(s),
                    None => Duration::from_millis(
                        500u64
                            .saturating_mul(1u64 << (rate_limit_retries - 1).min(5))
                            .min(15_000),
                    ),
                };

                // Shed excess workers down to `new_cap`; keep surviving worker(s) on this chunk
                // so `rate_limit_retries` enforces a strict upper bound instead of spinning forever.
                if cur_active > new_cap {
                    coordinator.release_to_pending(lease.chunk_index);
                    sleep_cancellable(backoff.min(Duration::from_secs(2)), cancel_flag).await;
                    return Ok(());
                }
                if !sleep_cancellable(backoff, cancel_flag).await {
                    coordinator.release_to_pending(lease.chunk_index);
                    return Err(CoreError::Canceled);
                }
                continue;
            }

            if !status.is_success() {
                if let Some(m) = mirrors {
                    if req_url != primary_url {
                        m.evict(&req_url);
                        retries += 1;
                        if retries < 5 {
                            continue;
                        }
                    }
                }
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::Http {
                    status: Some(status.as_u16()),
                    message: format!("segment HTTP {status}"),
                });
            }

            // Reject 200 OK when requesting a non-zero offset (server ignored Range header),
            // and validate Content-Range starts at `request_start` on 206 Partial Content.
            if status == reqwest::StatusCode::OK && request_start > 0 {
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::RemoteResourceChanged(
                    "server ignored Range header and returned 200 OK for non-zero offset"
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
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(CoreError::RemoteResourceChanged(format!(
                            "unexpected Content-Range '{cr}', expected prefix '{expected_prefix}'"
                        )));
                    }
                }
                let acks = ack_count.fetch_add(1, Ordering::AcqRel) + 1;
                let cur_target = target_workers.load(Ordering::Acquire);
                let live_requested = dynamic_max_conns.load(Ordering::Acquire).clamp(1, 48);
                let host_cap = self.host_caps.effective_cap(host, live_requested);
                if cur_target < host_cap && acks >= cur_target.min(2) {
                    let next_target = (cur_target * 2).min(host_cap);
                    target_workers.store(next_target, Ordering::Release);
                    ramp_notify.notify_one();
                } else if cur_target > host_cap {
                    target_workers.store(host_cap, Ordering::Release);
                }
            } else if status == reqwest::StatusCode::OK {
                // Server returned 200 OK for bytes=0-end; if we haven't split yet, keep trying
                // to ramp on chunk 1+ so servers that return 200 for full-file 0..end still scale
                // up once sub-ranges are requested.
                let live_requested = dynamic_max_conns.load(Ordering::Acquire).clamp(1, 48);
                let host_cap = self.host_caps.effective_cap(host, live_requested);
                let cur_target = target_workers.load(Ordering::Acquire);
                if cur_target < host_cap {
                    let next_target = (cur_target * 2).min(host_cap);
                    target_workers.store(next_target, Ordering::Release);
                    ramp_notify.notify_one();
                }
            }

            let expected_overlap = if overlap > 0 {
                Some(
                    writer
                        .read_exact_at(request_start as u64, overlap as usize)
                        .await?,
                )
            } else {
                None
            };

            let mut overlap_buf: Vec<u8> = Vec::with_capacity(overlap as usize);
            let mut overlap_verified = overlap == 0;
            let mut write_buf: Vec<u8> = Vec::with_capacity(flush_limit);
            let mut write_offset = lease.current_offset as u64;
            let offset_before_request = lease.current_offset;

            let mut stream = resp.bytes_stream();
            let mut stream_errored = false;

            while let Some(chunk_res) = stream.next().await {
                if cancel_flag.load(Ordering::Acquire) {
                    flush_clamped(
                        writer,
                        coordinator,
                        &mut lease,
                        &mut write_offset,
                        &mut write_buf,
                    )
                    .await?;
                    coordinator.release_to_pending(lease.chunk_index);
                    checkpoint_notify.notify_one();
                    return Err(CoreError::Canceled);
                }

                let bytes = match chunk_res {
                    Ok(b) => b,
                    Err(e) => {
                        flush_clamped(
                            writer,
                            coordinator,
                            &mut lease,
                            &mut write_offset,
                            &mut write_buf,
                        )
                        .await?;
                        stream_errored = true;
                        retries += 1;
                        if retries >= max_retries {
                            coordinator.mark_failed(lease.chunk_index);
                            return Err(CoreError::Http {
                                status: None,
                                message: e.to_string(),
                            });
                        }
                        break;
                    }
                };

                limiter.throttle(download_id, bytes.len()).await;

                let mut slice = bytes.as_ref();
                if !overlap_verified {
                    let need = (overlap as usize) - overlap_buf.len();
                    let take = need.min(slice.len());
                    overlap_buf.extend_from_slice(&slice[..take]);
                    slice = &slice[take..];

                    if overlap_buf.len() == overlap as usize {
                        if expected_overlap.as_deref() != Some(overlap_buf.as_slice()) {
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

                let latest_end = lease.end_offset();
                let remaining_allowed =
                    (latest_end - (write_offset as i64 + write_buf.len() as i64) + 1).max(0)
                        as usize;
                if remaining_allowed == 0 {
                    break;
                }

                let to_take = slice.len().min(remaining_allowed);
                write_buf.extend_from_slice(&slice[..to_take]);

                if write_buf.len() >= flush_limit {
                    flush_clamped(
                        writer,
                        coordinator,
                        &mut lease,
                        &mut write_offset,
                        &mut write_buf,
                    )
                    .await?;
                    checkpoint_notify.notify_one();
                }

                if to_take < slice.len() {
                    break;
                }
            }

            flush_clamped(
                writer,
                coordinator,
                &mut lease,
                &mut write_offset,
                &mut write_buf,
            )
            .await?;
            checkpoint_notify.notify_one();

            if !stream_errored && !overlap_verified {
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::RemoteResourceChanged(
                    "remote stream terminated before 64-byte resume overlap could be verified"
                        .to_string(),
                ));
            }

            if lease.current_offset > lease.end_offset() {
                coordinator.mark_completed(lease.chunk_index);
                checkpoint_notify.notify_one();

                // Gracefully shed excess workers if user switched to a lower mode mid-download.
                let live_cap = self
                    .host_caps
                    .effective_cap(host, dynamic_max_conns.load(Ordering::Acquire).clamp(1, 48));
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
                    }
                    None => return Ok(()),
                }
            } else if !stream_errored {
                // Clean premature EOF before reaching end_offset: retry with strict cap.
                if lease.current_offset > offset_before_request {
                    retries = retries.saturating_add(1);
                } else {
                    retries += 1;
                }
                if retries >= max_retries {
                    coordinator.mark_failed(lease.chunk_index);
                    return Err(CoreError::Http {
                        status: None,
                        message: "premature EOF before segment completion after max retries"
                            .to_string(),
                    });
                }
                let delay_ms = (150u64.saturating_mul(u64::from(retries))).min(3000);
                if !sleep_cancellable(Duration::from_millis(delay_ms), cancel_flag).await {
                    coordinator.release_to_pending(lease.chunk_index);
                    return Err(CoreError::Canceled);
                }
            }
        }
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

        // Fallback 1: if server rejected forwarded headers with HTTP 400 (common on Google Takeout/CDN),
        // retry once with empty forwarded headers (keeping sanitized cookies).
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

        // Fallback 2: if still HTTP 400 and cookies were provided, retry with minimal Google auth
        // cookies (for Google hosts) or without cookies (for non-Google hosts).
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
                crate::ActivityLog::record(
                    "WARN",
                    "HTTP",
                    &format!(
                        "Single-stream still HTTP 400 for {download_id}; retrying with {} cookies",
                        if minimal_cookie.is_some() {
                            "minimal Google auth"
                        } else {
                            "no"
                        }
                    ),
                );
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

        // Guard against silent redirect to Google Accounts login HTML page when expecting a file.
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

        let mut offset = 0u64;
        let mut buf = Vec::with_capacity(writer.flush_buffer_size().min(512 * 1024));
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if cancel_flag.load(Ordering::Acquire) {
                return Err(CoreError::Canceled);
            }
            let bytes = chunk.map_err(|e| CoreError::Http {
                status: None,
                message: e.to_string(),
            })?;
            limiter.throttle(download_id, bytes.len()).await;
            buf.extend_from_slice(&bytes);
            if buf.len() >= writer.flush_buffer_size() {
                writer.write_at(offset, &buf).await?;
                offset += buf.len() as u64;
                buf.clear();
            }
            if let Some(counter) = progress_counter {
                counter.store((offset + buf.len() as u64) as i64, Ordering::Release);
            }
        }
        if !buf.is_empty() {
            writer.write_at(offset, &buf).await?;
            offset += buf.len() as u64;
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

async fn flush_clamped(
    writer: &ZeroMergeFileWriter,
    coordinator: &SegmentCoordinator,
    lease: &mut crate::engine::segment_coordinator::SegmentLease,
    write_offset: &mut u64,
    write_buf: &mut Vec<u8>,
) -> Result<()> {
    if write_buf.is_empty() {
        return Ok(());
    }
    let allowed = (lease.end_offset() - (*write_offset as i64) + 1).max(0) as usize;
    let clamped = write_buf.len().min(allowed);
    if clamped > 0 {
        writer
            .write_at(*write_offset, &write_buf[..clamped])
            .await?;
        *write_offset += clamped as u64;
        lease.current_offset = *write_offset as i64;
        coordinator.report_progress(lease.chunk_index, lease.current_offset);
    }
    write_buf.clear();
    Ok(())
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

    let suggested_filename = headers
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
        mime_type: headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned),
        suggested_filename,
    }
}
