use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

/// Detects one-shot / live on-the-fly relay hosts (e.g. Send Anywhere dynamic ZIP transfers)
/// that stall on `HEAD` or invalidate single-use download tokens when probed with `Range: bytes=0-0`.
pub fn is_one_shot_or_live_relay_host(uri: &Url) -> bool {
    let host = uri.host_str().unwrap_or_default().to_ascii_lowercase();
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
    uri.path().to_ascii_lowercase().contains("/web/v1/key/")
}

pub struct HttpProtocolHandler {
    client: reqwest::Client,
    host_caps: Arc<HostCapTracker>,
}

impl HttpProtocolHandler {
    pub fn new(
        dns: Arc<MultiIpDnsResolver>,
        host_caps: Arc<HostCapTracker>,
        proxy: Option<&ProxyConfig>,
        read_timeout: Duration,
    ) -> Result<Self> {
        let mut builder = reqwest::Client::builder()
            .dns_resolver(dns)
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_deflate()
            .no_brotli()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(read_timeout)
            .user_agent("JustDownIt/1.0.0");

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

        let client = builder.build().map_err(|e| CoreError::Http {
            status: None,
            message: format!("failed to build HTTP client: {e}"),
        })?;

        Ok(Self { client, host_caps })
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
        let mut current = Url::parse(initial_url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;

        for _ in 0..=MAX_REDIRECTS {
            let mut h: HeaderMap =
                build_headers_for_url(credential_origin, &current, base_headers, cookies);
            for (k, v) in extra_headers {
                h.insert(k.clone(), v.clone());
            }

            let resp = self
                .client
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

        let head_extra = [(header::CONNECTION, HeaderValue::from_static("close"))];
        let mut head_probe: Option<ProbeResult> = None;
        if let Ok(Ok((final_url, resp))) = tokio::time::timeout(
            PROBE_HEAD_TIMEOUT,
            self.send_following_safe_redirects(Method::HEAD, url, headers, cookies, &head_extra),
        )
        .await
        {
            if resp.status().is_success() {
                let probe = parse_probe_headers(&final_url, resp.headers(), false);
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
                    return Err(CoreError::Http {
                        status: Some(resp.status().as_u16()),
                        message: format!("probe returned HTTP {}", resp.status()),
                    });
                }
                let is_partial = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
                Ok(parse_probe_headers(&final_url, resp.headers(), is_partial))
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
        let primary_origin = Url::parse(&url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;
        let host = primary_origin
            .host_str()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        let requested = max_connections.clamp(1, 48);
        let active_workers = Arc::new(AtomicUsize::new(0));
        let target_workers = Arc::new(AtomicUsize::new(1));
        let ack_count = Arc::new(AtomicUsize::new(0));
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

            let host_cap = self.host_caps.effective_cap(&host, requested);
            let desired = target_workers.load(Ordering::Acquire).min(host_cap).max(1);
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
                    let acks_c = Arc::clone(&ack_count);
                    let fatal_c = Arc::clone(&fatal_error);
                    let notify_c = Arc::clone(&checkpoint_notify);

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
                                requested,
                                enable_overlap_verify,
                                &coord,
                                &writer_c,
                                &limiter_c,
                                &cancel_c,
                                &active_c,
                                &target_c,
                                &acks_c,
                                &notify_c,
                            )
                            .await;
                        active_c.fetch_sub(1, Ordering::AcqRel);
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
                    _ = tokio::time::sleep(Duration::from_millis(40)) => {}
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
        requested_max: usize,
        enable_overlap_verify: bool,
        coordinator: &SegmentCoordinator,
        writer: &ZeroMergeFileWriter,
        limiter: &TokenBucketBandwidthLimiter,
        cancel_flag: &AtomicBool,
        active_workers: &AtomicUsize,
        target_workers: &AtomicUsize,
        ack_count: &AtomicUsize,
        checkpoint_notify: &Notify,
    ) -> Result<()> {
        let mut retries = 0u32;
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
                match coordinator
                    .try_acquire_next(worker_id)
                    .or_else(|| coordinator.try_steal_work(worker_id))
                {
                    Some(next) => {
                        lease = next;
                        retries = 0;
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
                .send_with_origin(
                    Method::GET,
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
                    if retries >= 5 {
                        coordinator.mark_failed(lease.chunk_index);
                        return Err(e);
                    }
                    tokio::time::sleep(Duration::from_millis(150 * u64::from(retries))).await;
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
                coordinator.release_to_pending(lease.chunk_index);
                tokio::time::sleep(Duration::from_millis(120)).await;
                return Ok(());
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
                let host_cap = self.host_caps.effective_cap(host, requested_max);
                if cur_target < host_cap && acks >= cur_target {
                    let next_target = (cur_target * 2).min(host_cap);
                    target_workers.store(next_target, Ordering::Release);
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
                        if retries >= 5 {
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
                if retries >= 5 {
                    coordinator.mark_failed(lease.chunk_index);
                    return Err(CoreError::Http {
                        status: None,
                        message: "premature EOF before segment completion after max retries"
                            .to_string(),
                    });
                }
                tokio::time::sleep(Duration::from_millis(120 * u64::from(retries))).await;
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
    ) -> Result<i64> {
        let (_, resp) = self
            .send_following_safe_redirects(Method::GET, url, headers, cookies, &[])
            .await?;
        if !resp.status().is_success() {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("HTTP {}", resp.status()),
            });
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
        }
        if !buf.is_empty() {
            writer.write_at(offset, &buf).await?;
            offset += buf.len() as u64;
        }
        writer.flush_all().await?;
        Ok(offset as i64)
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
