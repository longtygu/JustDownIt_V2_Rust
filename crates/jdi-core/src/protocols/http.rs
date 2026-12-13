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
use crate::engine::segment_coordinator::SegmentCoordinator;
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::models::{ProbeResult, ProxyConfig, ProxyType};
use crate::protocols::host_cap_tracker::HostCapTracker;
use crate::protocols::mirror_pool::build_headers_for_url;
use crate::protocols::multi_ip_dns::MultiIpDnsResolver;
use crate::text::{parse_content_disposition_filename, sanitize_filename};
use crate::{CoreError, Result};

pub const OVERLAP_VERIFY_BYTES: i64 = 64;
const MAX_REDIRECTS: usize = 10;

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
        let mut current = origin.clone();

        for _ in 0..=MAX_REDIRECTS {
            let mut h: HeaderMap = build_headers_for_url(&origin, &current, base_headers, cookies);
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
        let head_extra = [(header::CONNECTION, HeaderValue::from_static("close"))];
        if let Ok((final_url, resp)) = self
            .send_following_safe_redirects(Method::HEAD, url, headers, cookies, &head_extra)
            .await
        {
            if resp.status().is_success() {
                let probe = parse_probe_headers(&final_url, resp.headers(), false);
                if probe.total_bytes.is_some() && probe.supports_ranges {
                    return Ok(probe);
                }
            }
        }

        // Fallback: GET Range: bytes=0-0 (also handles servers rejecting HEAD).
        let range_extra = [
            (header::RANGE, HeaderValue::from_static("bytes=0-0")),
            (header::CONNECTION, HeaderValue::from_static("close")),
        ];
        let (final_url, resp) = self
            .send_following_safe_redirects(Method::GET, url, headers, cookies, &range_extra)
            .await?;

        if !resp.status().is_success() {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("probe returned HTTP {}", resp.status()),
            });
        }

        let is_partial = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        Ok(parse_probe_headers(&final_url, resp.headers(), is_partial))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_segmented(
        self: &Arc<Self>,
        download_id: String,
        url: String,
        headers: HashMap<String, String>,
        cookies: Option<String>,
        max_connections: usize,
        enable_overlap_verify: bool,
        coordinator: Arc<SegmentCoordinator>,
        writer: Arc<ZeroMergeFileWriter>,
        limiter: Arc<TokenBucketBandwidthLimiter>,
        cancel_flag: Arc<AtomicBool>,
        checkpoint_notify: Arc<Notify>,
    ) -> Result<()> {
        let host = Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .unwrap_or_default();

        let requested = max_connections.clamp(1, 48);
        let active_workers = Arc::new(AtomicUsize::new(0));
        let target_workers = Arc::new(AtomicUsize::new(1)); // ACK-paced slow-start begins at 1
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
                    let url_c = url.clone();
                    let host_c = host.clone();
                    let headers_c = headers.clone();
                    let cookies_c = cookies.clone();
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
                                &url_c,
                                &host_c,
                                &headers_c,
                                cookies_c.as_deref(),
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
                // Wait briefly before retrying pending segments (e.g. after 503 yield).
                tokio::time::sleep(Duration::from_millis(60)).await;
                if coordinator.try_acquire_next(next_worker_id).is_none()
                    && !coordinator.is_all_completed()
                {
                    // No pending/active segments left -> check if anything failed.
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
                // Put the probed segment back cleanly so the top of loop spawns it.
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
        url: &str,
        host: &str,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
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

            let resp = match self
                .send_following_safe_redirects(
                    Method::GET,
                    url,
                    headers,
                    cookies,
                    &[(header::RANGE, range_header)],
                )
                .await
            {
                Ok((_, r)) => r,
                Err(e) => {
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
                coordinator.mark_failed(lease.chunk_index);
                return Err(CoreError::Http {
                    status: Some(status.as_u16()),
                    message: format!("segment HTTP {status}"),
                });
            }

            // ACK-paced slow-start: ramp 1 -> 2 -> 4 -> 8 -> 16 -> 32 -> 48 on confirmed 206.
            if status == reqwest::StatusCode::PARTIAL_CONTENT {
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
            let flush_limit = writer.flush_buffer_size();
            let mut write_buf: Vec<u8> = Vec::with_capacity(flush_limit.min(512 * 1024));
            let mut write_offset = lease.current_offset as u64;

            let mut stream = resp.bytes_stream();
            while let Some(chunk_res) = stream.next().await {
                if cancel_flag.load(Ordering::Acquire) {
                    if !write_buf.is_empty() {
                        writer.write_at(write_offset, &write_buf).await?;
                        lease.current_offset += write_buf.len() as i64;
                        coordinator.report_progress(lease.chunk_index, lease.current_offset);
                    }
                    coordinator.release_to_pending(lease.chunk_index);
                    checkpoint_notify.notify_one();
                    return Err(CoreError::Canceled);
                }

                let bytes = match chunk_res {
                    Ok(b) => b,
                    Err(e) => {
                        if !write_buf.is_empty() {
                            writer.write_at(write_offset, &write_buf).await?;
                            lease.current_offset += write_buf.len() as i64;
                            coordinator.report_progress(lease.chunk_index, lease.current_offset);
                            write_buf.clear();
                        }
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

                // Atomic check against stolen EndOffset to guarantee zero overlapping writes.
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
                    writer.write_at(write_offset, &write_buf).await?;
                    write_offset += write_buf.len() as u64;
                    lease.current_offset = write_offset as i64;
                    coordinator.report_progress(lease.chunk_index, lease.current_offset);
                    write_buf.clear();
                    checkpoint_notify.notify_one();
                }

                if to_take < slice.len() {
                    break;
                }
            }

            if !write_buf.is_empty() {
                writer.write_at(write_offset, &write_buf).await?;
                write_offset += write_buf.len() as u64;
                lease.current_offset = write_offset as i64;
                coordinator.report_progress(lease.chunk_index, lease.current_offset);
                write_buf.clear();
                checkpoint_notify.notify_one();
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
