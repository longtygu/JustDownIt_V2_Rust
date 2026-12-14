use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use tokio::sync::{broadcast, Notify};
use uuid::Uuid;

use crate::automation::site_rules::SiteRulesService;
use crate::engine::backpressure::DiskBackpressureController;
use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::hash_verifier::HashVerifier;
use crate::engine::segment_coordinator::SegmentCoordinator;
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::models::{
    AuthType, ChunkState, DownloadChunk, DownloadItem, DownloadProgressSnapshot, DownloadProtocol,
    DownloadRequest, DownloadStatus, EngineSnapshot, HashAlgorithmType, PortableSettings,
    PowerSource, ProxyConfig,
};
use crate::protocols::debrid::DebridService;
use crate::protocols::ftp::FtpProtocolHandler;
use crate::protocols::host_cap_tracker::HostCapTracker;
use crate::protocols::host_resolvers::HostResolverService;
use crate::protocols::http::HttpProtocolHandler;
use crate::protocols::multi_ip_dns::MultiIpDnsResolver;
use crate::protocols::sftp::SftpProtocolHandler;
use crate::text::sanitize_filename;
use crate::traits::{DownloadRepository, PlatformServices};
use crate::{CoreError, Result};

struct ActiveTask {
    cancel_flag: Arc<AtomicBool>,
    coordinator: Arc<SegmentCoordinator>,
    filename: String,
    total_bytes: i64,
    started_at: Instant,
    initial_downloaded: i64,
    handle: tokio::task::JoinHandle<()>,
}

pub struct DownloadEngine {
    repo: Arc<dyn DownloadRepository>,
    platform: Arc<dyn PlatformServices>,
    settings: RwLock<PortableSettings>,
    dns: Arc<MultiIpDnsResolver>,
    host_caps: Arc<HostCapTracker>,
    backpressure: Arc<DiskBackpressureController>,
    limiter: Arc<TokenBucketBandwidthLimiter>,
    active_tasks: Mutex<HashMap<String, ActiveTask>>,
    snapshot_tx: broadcast::Sender<EngineSnapshot>,
    lead_boost_notify: Arc<Notify>,
}

impl DownloadEngine {
    pub fn new(
        repo: Arc<dyn DownloadRepository>,
        platform: Arc<dyn PlatformServices>,
        settings: PortableSettings,
    ) -> Self {
        let backpressure = Arc::new(DiskBackpressureController::new(
            settings.max_write_buffer_ram_mb.max(16) as usize,
        ));
        let limiter = Arc::new(TokenBucketBandwidthLimiter::new(
            settings.global_speed_limit_bps.max(0) as u64,
        ));
        let (snapshot_tx, _) = broadcast::channel(64);

        Self {
            repo,
            platform,
            settings: RwLock::new(settings),
            dns: Arc::new(MultiIpDnsResolver::new()),
            host_caps: Arc::new(HostCapTracker::new()),
            backpressure,
            limiter,
            active_tasks: Mutex::new(HashMap::new()),
            snapshot_tx,
            lead_boost_notify: Arc::new(Notify::new()),
        }
    }

    pub async fn initialize(&self) -> Result<()> {
        // Recover any tasks left in Downloading/Probing state after an abrupt crash into Paused.
        let items = self.repo.get_all().await?;
        for mut item in items {
            if matches!(
                item.status,
                DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Verifying
            ) {
                item.status = DownloadStatus::Paused;
                item.updated_at = Utc::now();
                self.repo.upsert(&item).await?;
            }
        }
        Ok(())
    }

    pub fn subscribe_snapshots(&self) -> broadcast::Receiver<EngineSnapshot> {
        self.snapshot_tx.subscribe()
    }

    pub fn active_snapshots(&self) -> Vec<DownloadProgressSnapshot> {
        let tasks = self.active_tasks.lock();
        tasks
            .iter()
            .map(|(id, t)| {
                let downloaded = t.coordinator.downloaded_bytes();
                let elapsed = t.started_at.elapsed().as_secs_f64().max(0.05);
                let delta = (downloaded - t.initial_downloaded).max(0) as f64;
                let speed = delta / elapsed;
                let eta = if t.total_bytes > 0 && speed > 1.0 && downloaded < t.total_bytes {
                    Some(Duration::from_secs_f64(
                        ((t.total_bytes - downloaded) as f64) / speed,
                    ))
                } else {
                    None
                };
                let chunks = t.coordinator.chunk_snapshots();
                let active_conns = chunks
                    .iter()
                    .filter(|c| c.state == ChunkState::Active)
                    .count();

                DownloadProgressSnapshot {
                    download_id: id.clone(),
                    filename: t.filename.clone(),
                    status: DownloadStatus::Downloading,
                    total_bytes: t.total_bytes,
                    downloaded_bytes: downloaded,
                    speed_bytes_per_second: speed,
                    estimated_remaining: eta,
                    active_connections: active_conns,
                    work_steal_count: t.coordinator.work_steal_count(),
                    chunks,
                    error_message: None,
                }
            })
            .collect()
    }

    pub async fn enqueue(self: &Arc<Self>, req: DownloadRequest) -> Result<DownloadItem> {
        let settings = self.settings.read().clone();
        let req = SiteRulesService::new(settings.clone()).apply_rule(req);
        let raw_url = req.url.trim();
        let parsed = url::Url::parse(raw_url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid download URL: {e}")))?;

        let protocol = match parsed.scheme().to_ascii_lowercase().as_str() {
            "http" | "https" => DownloadProtocol::Http,
            "ftp" | "ftps" => DownloadProtocol::Ftp,
            "sftp" => DownloadProtocol::Sftp,
            "magnet" => DownloadProtocol::Torrent,
            other => {
                return Err(CoreError::InvalidArgument(format!(
                    "unsupported URL scheme: {other}"
                )));
            }
        };

        let save_dir = if req.save_directory.trim().is_empty() {
            settings.default_download_directory.clone()
        } else {
            req.save_directory.clone()
        };

        let suggested_name = req
            .filename
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(sanitize_filename)
            .unwrap_or_else(|| {
                parsed
                    .path_segments()
                    .and_then(|mut s| s.next_back())
                    .filter(|s| !s.is_empty())
                    .map(sanitize_filename)
                    .unwrap_or_else(|| "download.bin".to_string())
            });

        let id = format!("dl_{}", &Uuid::new_v4().simple().to_string()[..12]);
        let final_path = Path::new(&save_dir).join(&suggested_name);
        let temp_path = PathBuf::from(format!("{}.jdi.part", final_path.display()));
        let now = Utc::now();

        let headers_json = if req.headers.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&req.headers)?)
        };
        let proxy_json = req.proxy.as_ref().map(serde_json::to_string).transpose()?;
        let mirror_urls_json = if req.mirror_urls.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&req.mirror_urls)?)
        };

        let item = DownloadItem {
            id: id.clone(),
            url: raw_url.to_string(),
            original_url: raw_url.to_string(),
            filename: suggested_name,
            save_directory: save_dir,
            final_path: final_path.to_string_lossy().into_owned(),
            temp_path: temp_path.to_string_lossy().into_owned(),
            protocol,
            status: DownloadStatus::Queued,
            category: req.category.unwrap_or_else(|| "General".to_string()),
            queue_id: req.queue_id.unwrap_or_else(|| "main".to_string()),
            total_bytes: -1,
            downloaded_bytes: 0,
            supports_ranges: false,
            etag: None,
            last_modified: None,
            mime_type: None,
            headers_json,
            cookies_json: req.cookies,
            auth_type: req.auth_type.unwrap_or(AuthType::None),
            auth_payload: req.auth_payload,
            proxy_json,
            max_connections: req
                .max_connections
                .unwrap_or(settings.default_max_connections)
                .clamp(1, 48),
            speed_limit_bps: req.speed_limit_bps.max(0),
            expected_hash_algo: req.expected_hash_algo.map(|a| a.as_str().to_string()),
            expected_hash_value: req.expected_hash_value,
            actual_hash_value: None,
            hash_verified: None,
            media_format_id: None,
            torrent_info_hash: None,
            torrent_selected_files_json: None,
            share_ratio_limit: None,
            upload_limit_bps: 0,
            mirror_urls_json,
            sequential_mode: req.sequential_mode,
            error_message: None,
            retry_count: 0,
            created_at: now,
            started_at: None,
            completed_at: None,
            updated_at: now,
        };

        self.repo.upsert(&item).await?;
        if req.auto_start {
            self.start(&id).await?;
        }
        Ok(item)
    }

    pub async fn start(self: &Arc<Self>, download_id: &str) -> Result<()> {
        let mut item = self
            .repo
            .get_by_id(download_id)
            .await?
            .ok_or_else(|| CoreError::NotFound(download_id.to_string()))?;

        if item.status == DownloadStatus::Completed {
            return Ok(());
        }

        let existing_chunks = self.repo.get_chunks(download_id).await?;
        let coordinator = Arc::new(SegmentCoordinator::new(existing_chunks));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let start_gate = Arc::new(Notify::new());

        // Atomically reserve the slot before allowing the background task to execute or remove itself,
        // preventing concurrent double-start and zombie ActiveTask entries on immediate failure.
        {
            let mut tasks = self.active_tasks.lock();
            if tasks.contains_key(download_id) {
                return Ok(());
            }

            let engine = Arc::clone(self);
            let dl_id = download_id.to_string();
            let coord_bg = Arc::clone(&coordinator);
            let cancel_bg = Arc::clone(&cancel_flag);
            let gate_bg = Arc::clone(&start_gate);

            let handle = tokio::spawn(async move {
                gate_bg.notified().await;
                let result = engine
                    .execute_http_task(&dl_id, &coord_bg, &cancel_bg)
                    .await;

                engine.active_tasks.lock().remove(&dl_id);
                engine.lead_boost_notify.notify_waiters();

                if let Err(err) = result {
                    if !matches!(err, CoreError::Canceled) {
                        if let Ok(Some(mut failed)) = engine.repo.get_by_id(&dl_id).await {
                            failed.status = DownloadStatus::Failed;
                            failed.error_message = Some(err.to_string());
                            failed.retry_count += 1;
                            failed.updated_at = Utc::now();
                            let _ = engine.repo.upsert(&failed).await;
                            let _ = engine
                                .repo
                                .append_log(&dl_id, "Error", &err.to_string())
                                .await;
                        }
                    }
                }
                engine.broadcast_snapshot();
            });

            tasks.insert(
                download_id.to_string(),
                ActiveTask {
                    cancel_flag,
                    coordinator,
                    filename: item.filename.clone(),
                    total_bytes: item.total_bytes,
                    started_at: Instant::now(),
                    initial_downloaded: item.downloaded_bytes,
                    handle,
                },
            );
        }

        item.status = DownloadStatus::Probing;
        item.error_message = None;
        if item.started_at.is_none() {
            item.started_at = Some(Utc::now());
        }
        item.updated_at = Utc::now();
        self.repo.upsert(&item).await?;

        start_gate.notify_one();
        self.broadcast_snapshot();
        Ok(())
    }

    pub async fn pause(&self, download_id: &str) -> Result<()> {
        let task = self.active_tasks.lock().remove(download_id);
        if let Some(t) = task {
            t.cancel_flag.store(true, Ordering::Release);
            let mut handle = t.handle;
            if tokio::time::timeout(Duration::from_secs(3), &mut handle)
                .await
                .is_err()
            {
                handle.abort();
                let _ = handle.await;
            }
            let chunks = t.coordinator.snapshot();
            let downloaded = t.coordinator.downloaded_bytes();
            if !chunks.is_empty() {
                self.repo.save_chunks(download_id, &chunks).await?;
            }
            self.repo
                .update_progress(download_id, downloaded, DownloadStatus::Paused)
                .await?;
        } else if let Some(mut item) = self.repo.get_by_id(download_id).await? {
            if matches!(
                item.status,
                DownloadStatus::Queued | DownloadStatus::Downloading | DownloadStatus::Probing
            ) {
                item.status = DownloadStatus::Paused;
                item.updated_at = Utc::now();
                self.repo.upsert(&item).await?;
            }
        }
        self.broadcast_snapshot();
        Ok(())
    }

    pub async fn resume(self: &Arc<Self>, download_id: &str) -> Result<()> {
        self.start(download_id).await
    }

    pub async fn cancel(&self, download_id: &str, delete_files: bool) -> Result<()> {
        let task = self.active_tasks.lock().remove(download_id);
        if let Some(t) = task {
            t.cancel_flag.store(true, Ordering::Release);
            let _ = tokio::time::timeout(Duration::from_secs(3), t.handle).await;
        }

        if let Some(mut item) = self.repo.get_by_id(download_id).await? {
            item.status = DownloadStatus::Canceled;
            item.updated_at = Utc::now();
            self.repo.upsert(&item).await?;

            if delete_files {
                let _ = tokio::fs::remove_file(&item.temp_path).await;
                let _ = tokio::fs::remove_file(&item.final_path).await;
            }
        }
        self.broadcast_snapshot();
        Ok(())
    }

    pub async fn refresh_url(
        &self,
        download_id: &str,
        new_url: String,
        new_headers: Option<HashMap<String, String>>,
        new_cookies: Option<String>,
    ) -> Result<()> {
        let _ = url::Url::parse(new_url.trim())
            .map_err(|e| CoreError::InvalidArgument(format!("invalid refresh URL: {e}")))?;

        let mut item = self
            .repo
            .get_by_id(download_id)
            .await?
            .ok_or_else(|| CoreError::NotFound(download_id.to_string()))?;

        item.url = new_url.trim().to_string();
        if let Some(h) = new_headers {
            item.headers_json = Some(serde_json::to_string(&h)?);
        }
        if let Some(c) = new_cookies {
            item.cookies_json = Some(c);
        }
        item.error_message = None;
        if item.status == DownloadStatus::Failed {
            item.status = DownloadStatus::Paused;
        }
        item.updated_at = Utc::now();
        self.repo.upsert(&item).await?;
        self.repo
            .append_log(download_id, "Info", "Refreshed download URL")
            .await?;
        Ok(())
    }

    fn broadcast_snapshot(&self) {
        let items = self.active_snapshots();
        let aggregate = items.iter().map(|i| i.speed_bytes_per_second).sum();
        let snap = EngineSnapshot {
            active_download_count: items.len(),
            aggregate_speed_bytes_per_second: aggregate,
            items,
        };
        let _ = self.snapshot_tx.send(snap);
    }

    async fn execute_http_task(
        self: &Arc<Self>,
        download_id: &str,
        coordinator: &Arc<SegmentCoordinator>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let mut item = self
            .repo
            .get_by_id(download_id)
            .await?
            .ok_or_else(|| CoreError::NotFound(download_id.to_string()))?;

        let settings = self.settings.read().clone();

        // Dispatch FTP / SFTP downloads to their native Rust protocol handlers.
        if matches!(
            item.protocol,
            DownloadProtocol::Ftp | DownloadProtocol::Sftp
        ) {
            return self
                .execute_ftp_or_sftp_task(&mut item, &settings, cancel_flag)
                .await;
        }

        let mut headers: HashMap<String, String> = item
            .headers_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();

        // Inject Authorization header for Basic / Bearer auth when not already supplied.
        if let Some(payload) = item
            .auth_payload
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let has_auth = headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("authorization"));
            if !has_auth {
                match item.auth_type {
                    AuthType::Bearer => {
                        headers.insert("Authorization".to_string(), format!("Bearer {payload}"));
                    }
                    AuthType::Basic => {
                        use base64::Engine;
                        let encoded =
                            base64::engine::general_purpose::STANDARD.encode(payload.as_bytes());
                        headers.insert("Authorization".to_string(), format!("Basic {encoded}"));
                    }
                    _ => {}
                }
            }
        }

        let proxy: Option<ProxyConfig> = item
            .proxy_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());

        let handler = Arc::new(HttpProtocolHandler::new(
            Arc::clone(&self.dns),
            Arc::clone(&self.host_caps),
            proxy.as_ref(),
            Duration::from_secs(settings.read_timeout_seconds.max(5) as u64),
        )?);

        let mut effective_url = if settings.enable_host_resolvers {
            HostResolverService::resolve_url(handler.client(), &item.url).await
        } else {
            item.url.clone()
        };

        if settings.enable_debrid && !settings.debrid_api_key.trim().is_empty() {
            let debrid = DebridService::new(settings.clone());
            if let Ok(Some(unrestricted)) = debrid.unrestrict_link(&effective_url).await {
                effective_url = unrestricted.direct_url;
            }
        }

        let probe = handler
            .probe(&effective_url, &headers, item.cookies_json.as_deref())
            .await?;

        // Strip sensitive headers & cookies if probe followed a cross-origin redirect.
        let mut download_headers = headers;
        let mut download_cookies = item.cookies_json.clone();
        if let (Ok(orig_u), Ok(final_u)) = (
            url::Url::parse(&effective_url),
            url::Url::parse(&probe.final_url),
        ) {
            if !crate::protocols::mirror_pool::same_origin(&orig_u, &final_u) {
                download_headers.retain(|k, _| {
                    !matches!(
                        k.to_ascii_lowercase().as_str(),
                        "authorization" | "cookie" | "referer"
                    )
                });
                download_cookies = None;
            }
        }

        if cancel_flag.load(Ordering::Acquire) {
            return Err(CoreError::Canceled);
        }

        // Preserve existing partial file path when resuming; validate remote metadata consistency.
        let is_resuming = !coordinator.snapshot().is_empty()
            && tokio::fs::try_exists(&item.temp_path)
                .await
                .unwrap_or(false);

        if is_resuming {
            if let Some(probed_total) = probe.total_bytes {
                if item.total_bytes > 0 && probed_total != item.total_bytes {
                    return Err(CoreError::RemoteResourceChanged(format!(
                        "remote content length changed on resume: stored {}, server {}",
                        item.total_bytes, probed_total
                    )));
                }
            }
            if let (Some(stored_etag), Some(probed_etag)) =
                (item.etag.as_deref(), probe.etag.as_deref())
            {
                if !stored_etag.starts_with("W/")
                    && !probed_etag.starts_with("W/")
                    && stored_etag != probed_etag
                {
                    return Err(CoreError::RemoteResourceChanged(format!(
                        "remote ETag changed on resume: stored {stored_etag}, server {probed_etag}"
                    )));
                }
            }
            if let (Some(stored_lm), Some(probed_lm)) = (
                item.last_modified.as_deref(),
                probe.last_modified.as_deref(),
            ) {
                if stored_lm != probed_lm {
                    return Err(CoreError::RemoteResourceChanged(format!(
                        "remote Last-Modified changed on resume: stored {stored_lm}, server {probed_lm}"
                    )));
                }
            }
        } else if let Some(suggested) = probe.suggested_filename.filter(|s| !s.is_empty()) {
            if item.filename == "download.bin" {
                item.filename = suggested;
                let fp = Path::new(&item.save_directory).join(&item.filename);
                item.final_path = fp.to_string_lossy().into_owned();
                item.temp_path = format!("{}.jdi.part", fp.display());
            }
        }

        if let Some(total) = probe.total_bytes {
            item.total_bytes = total;
            // Free disk space check before preallocating.
            let min_reserve = (settings.minimum_free_disk_space_mb.max(0) as u64) * 1024 * 1024;
            if let Ok(avail) = self
                .platform
                .fs()
                .free_disk_space_bytes(Path::new(&item.save_directory))
            {
                let needed = (total.max(0) as u64).saturating_add(min_reserve);
                if !is_resuming && avail < needed {
                    return Err(CoreError::InsufficientDiskSpace {
                        required: needed,
                        available: avail,
                    });
                }
            }
        }

        item.supports_ranges = probe.supports_ranges;
        item.etag = probe.etag.or(item.etag);
        item.last_modified = probe.last_modified.or(item.last_modified);
        item.mime_type = probe.mime_type.or(item.mime_type);
        item.status = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(&item).await?;

        if item.speed_limit_bps > 0 {
            self.limiter
                .set_download_limit(download_id, item.speed_limit_bps as u64);
        }

        let flush_size = match self.platform.power().power_source() {
            PowerSource::Battery => settings.buffer_flush_size_dc_bytes.max(65_536) as usize,
            _ => settings.buffer_flush_size_ac_bytes.max(65_536) as usize,
        };

        let writer = Arc::new(ZeroMergeFileWriter::open(
            PathBuf::from(&item.temp_path),
            (item.total_bytes > 0).then_some(item.total_bytes as u64),
            self.platform.fs(),
            Arc::clone(&self.backpressure),
            flush_size,
        )?);

        if item.supports_ranges && item.total_bytes > 0 {
            let active_coord = if is_resuming {
                Arc::clone(coordinator)
            } else {
                let init_chunks = vec![DownloadChunk {
                    download_id: download_id.to_string(),
                    chunk_index: 0,
                    start_offset: 0,
                    end_offset: item.total_bytes - 1,
                    current_offset: 0,
                    state: ChunkState::Pending,
                    updated_at: Utc::now(),
                }];
                self.repo.save_chunks(download_id, &init_chunks).await?;
                let fresh = Arc::new(SegmentCoordinator::new(init_chunks));
                if let Some(t) = self.active_tasks.lock().get_mut(download_id) {
                    t.coordinator = Arc::clone(&fresh);
                    t.total_bytes = item.total_bytes;
                }
                fresh
            };

            let checkpoint_notify = Arc::new(Notify::new());
            let ck_interval = Duration::from_millis(
                settings.chunk_checkpoint_interval_ms.clamp(50, 10_000) as u64,
            );
            let ck_repo = Arc::clone(&self.repo);
            let ck_coord = Arc::clone(&active_coord);
            let ck_cancel = Arc::clone(cancel_flag);
            let ck_notify = Arc::clone(&checkpoint_notify);
            let ck_id = download_id.to_string();
            let ck_done = Arc::new(AtomicBool::new(false));
            let ck_done_bg = Arc::clone(&ck_done);

            let checkpointer = tokio::spawn(async move {
                while !ck_done_bg.load(Ordering::Acquire) && !ck_cancel.load(Ordering::Acquire) {
                    tokio::select! {
                        _ = ck_notify.notified() => {}
                        _ = tokio::time::sleep(ck_interval) => {}
                    }
                    let chunks = ck_coord.snapshot();
                    let downloaded = ck_coord.downloaded_bytes();
                    let _ = ck_repo.save_chunks(&ck_id, &chunks).await;
                    let _ = ck_repo
                        .update_progress(&ck_id, downloaded, DownloadStatus::Downloading)
                        .await;
                }
            });

            let max_conns = if item.sequential_mode {
                1
            } else {
                item.max_connections.clamp(1, 48) as usize
            };

            let mirror_urls: Vec<String> = item
                .mirror_urls_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();
            let mirror_pool = if !mirror_urls.is_empty() && item.total_bytes > 0 {
                crate::protocols::mirror_pool::MirrorPool::verify_same_bytes(
                    &probe.final_url,
                    &mirror_urls,
                    item.total_bytes as u64,
                    &download_headers,
                    download_cookies.as_deref(),
                )
                .await
                .ok()
                .map(Arc::new)
            } else {
                None
            };

            let dl_res = handler
                .download_segmented(
                    download_id.to_string(),
                    probe.final_url.clone(),
                    download_headers,
                    download_cookies,
                    mirror_pool,
                    max_conns,
                    settings.enable_resume_overlap_verification,
                    Arc::clone(&active_coord),
                    Arc::clone(&writer),
                    Arc::clone(&self.limiter),
                    Arc::clone(cancel_flag),
                    checkpoint_notify,
                )
                .await;

            ck_done.store(true, Ordering::Release);
            let _ = checkpointer.await;
            dl_res?;

            let final_chunks = active_coord.snapshot();
            self.repo.save_chunks(download_id, &final_chunks).await?;
            item.downloaded_bytes = item.total_bytes;
        } else {
            let written = handler
                .download_single_stream(
                    download_id,
                    &probe.final_url,
                    &download_headers,
                    download_cookies.as_deref(),
                    &writer,
                    &self.limiter,
                    cancel_flag,
                )
                .await?;
            item.downloaded_bytes = written;
            if item.total_bytes < 0 {
                item.total_bytes = written;
            }
        }

        writer.finalize(Path::new(&item.final_path)).await?;

        // Optional expected hash verification.
        if let (Some(algo_str), Some(expected)) = (
            item.expected_hash_algo.as_deref(),
            item.expected_hash_value.as_deref(),
        ) {
            let algo = match algo_str.to_ascii_lowercase().as_str() {
                "md5" => Some(HashAlgorithmType::Md5),
                "sha1" => Some(HashAlgorithmType::Sha1),
                "sha256" => Some(HashAlgorithmType::Sha256),
                "sha512" => Some(HashAlgorithmType::Sha512),
                _ => None,
            };
            if let Some(a) = algo {
                let ver = HashVerifier::verify(Path::new(&item.final_path), a, expected).await?;
                item.actual_hash_value = Some(ver.actual_hash);
                item.hash_verified = Some(ver.is_match);
                if !ver.is_match {
                    return Err(CoreError::RemoteResourceChanged(
                        "final hash verification failed".to_string(),
                    ));
                }
            }
        }

        item.status = DownloadStatus::Completed;
        item.completed_at = Some(Utc::now());
        item.updated_at = Utc::now();
        self.repo.upsert(&item).await?;
        self.repo
            .append_log(download_id, "Info", "Download completed")
            .await?;
        Ok(())
    }

    async fn execute_ftp_or_sftp_task(
        &self,
        item: &mut DownloadItem,
        settings: &PortableSettings,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let probe = match item.protocol {
            DownloadProtocol::Ftp => FtpProtocolHandler::probe(&item.url).await?,
            DownloadProtocol::Sftp => {
                let key_path = (item.auth_type == AuthType::SshKey)
                    .then(|| item.auth_payload.as_deref().map(PathBuf::from))
                    .flatten();
                SftpProtocolHandler::probe(&item.url, key_path.as_deref(), None).await?
            }
            _ => unreachable!(),
        };

        if let Some(total) = probe.total_bytes {
            item.total_bytes = total;
        }
        item.supports_ranges = probe.supports_ranges;
        item.status = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;

        let resume_offset = tokio::fs::metadata(&item.temp_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);

        let writer = Arc::new(ZeroMergeFileWriter::open(
            PathBuf::from(&item.temp_path),
            (item.total_bytes > 0).then_some(item.total_bytes as u64),
            self.platform.fs(),
            Arc::clone(&self.backpressure),
            settings.buffer_flush_size_ac_bytes.max(65_536) as usize,
        )?);

        let written = match item.protocol {
            DownloadProtocol::Ftp => {
                FtpProtocolHandler::download(
                    &item.id,
                    &item.url,
                    resume_offset,
                    Arc::clone(&writer),
                    Arc::clone(&self.limiter),
                    Arc::clone(cancel_flag),
                )
                .await?
            }
            DownloadProtocol::Sftp => {
                let key_path = (item.auth_type == AuthType::SshKey)
                    .then(|| item.auth_payload.as_deref().map(PathBuf::from))
                    .flatten();
                SftpProtocolHandler::download(
                    &item.id,
                    &item.url,
                    resume_offset,
                    key_path.as_deref(),
                    None,
                    Arc::clone(&writer),
                    Arc::clone(&self.limiter),
                    Arc::clone(cancel_flag),
                )
                .await?
            }
            _ => unreachable!(),
        };

        writer.finalize(Path::new(&item.final_path)).await?;
        item.downloaded_bytes = written;
        if item.total_bytes < 0 {
            item.total_bytes = written;
        }
        item.status = DownloadStatus::Completed;
        item.completed_at = Some(Utc::now());
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;
        self.repo
            .append_log(&item.id, "Info", "FTP/SFTP download completed")
            .await?;
        Ok(())
    }
}
