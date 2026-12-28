use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use tokio::sync::{broadcast, Notify};
use uuid::Uuid;

use crate::automation::post_processor::{PostProcessOptions, PostProcessor};
use crate::automation::site_rules::SiteRulesService;
use crate::eco::eco_power::{compute_policy, EcoPolicy, EcoPowerService, PowerProfile};
use crate::engine::backpressure::DiskBackpressureController;
use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::hash_verifier::HashVerifier;
use crate::engine::segment_coordinator::{SegmentCoordinator, MIN_STEAL_THRESHOLD};
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::media::yt_dlp::YtDlpMediaEngine;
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
use crate::protocols::mirror_pool::{same_origin, MirrorPool};
use crate::protocols::multi_ip_dns::MultiIpDnsResolver;
use crate::protocols::sftp::SftpProtocolHandler;
use crate::protocols::tls_impersonation::TlsImpersonationService;
use crate::text::sanitize_filename;
use crate::torrent::engine::TorrentEngine;
use crate::traits::{DownloadRepository, PlatformServices};
use crate::{CoreError, Result};

struct ActiveTask {
    cancel_flag: Arc<AtomicBool>,
    coordinator: Arc<SegmentCoordinator>,
    stream_downloaded: Arc<AtomicI64>,
    filename: Arc<RwLock<String>>,
    total_bytes: Arc<AtomicI64>,
    dynamic_max_conns: Arc<AtomicUsize>,
    requested_max_conns: usize,
    sequential_mode: bool,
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
    eco_power: RwLock<Option<Arc<EcoPowerService>>>,
    torrent_engine: RwLock<Option<Arc<TorrentEngine>>>,
    media_engine: RwLock<Option<Arc<YtDlpMediaEngine>>>,
    post_processor: RwLock<Option<Arc<PostProcessor>>>,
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
            eco_power: RwLock::new(None),
            torrent_engine: RwLock::new(None),
            media_engine: RwLock::new(None),
            post_processor: RwLock::new(None),
            active_tasks: Mutex::new(HashMap::new()),
            snapshot_tx,
            lead_boost_notify: Arc::new(Notify::new()),
        }
    }

    pub fn set_eco_power(&self, eco: Arc<EcoPowerService>) {
        *self.eco_power.write() = Some(eco);
    }

    pub fn set_torrent_engine(&self, engine: Arc<TorrentEngine>) {
        *self.torrent_engine.write() = Some(engine);
    }

    pub fn set_media_engine(&self, engine: Arc<YtDlpMediaEngine>) {
        *self.media_engine.write() = Some(engine);
    }

    pub fn set_post_processor(&self, pp: Arc<PostProcessor>) {
        *self.post_processor.write() = Some(pp);
    }

    pub fn effective_policy_for(
        &self,
        requested_connections: usize,
        file_total_bytes: i64,
        queued_hint: usize,
    ) -> EcoPolicy {
        let clamped_req = requested_connections.clamp(1, 48);
        if let Some(eco) = self.eco_power.read().as_ref() {
            return eco.policy_for_download(clamped_req, file_total_bytes, queued_hint);
        }
        let settings = self.settings.read().clone();
        let profile = match self.platform.power().power_source() {
            PowerSource::Battery => PowerProfile::Battery,
            _ => PowerProfile::Ac,
        };
        let fullscreen = self.platform.power().is_fullscreen_app_active();
        let active = self.active_tasks.lock().len().max(1);
        compute_policy(
            &settings,
            profile,
            false,
            active,
            fullscreen,
            clamped_req,
            file_total_bytes,
            queued_hint.max(active),
        )
    }

    fn sync_eco_active_count(&self) {
        let active = self.active_tasks.lock().len();
        if let Some(eco) = self.eco_power.read().as_ref() {
            eco.set_active_download_count(active);
        }
    }

    pub fn max_concurrent_downloads(&self) -> usize {
        let settings = self.settings.read().clone();
        let policy = self.effective_policy_for(
            settings.default_max_connections.clamp(1, 48) as usize,
            -1,
            0,
        );
        policy.max_concurrent_files.max(1)
    }

    pub fn repo(&self) -> &Arc<dyn DownloadRepository> {
        &self.repo
    }

    pub fn set_global_speed_limit_bps(&self, bps: u64) {
        self.limiter.set_global_limit(bps);
        self.settings.write().global_speed_limit_bps = bps as i64;
    }

    pub fn update_settings(&self, new_settings: PortableSettings) {
        self.limiter
            .set_global_limit(new_settings.global_speed_limit_bps.max(0) as u64);
        if let Some(eco) = self.eco_power.read().as_ref() {
            eco.update_settings(new_settings.clone());
        }
        *self.settings.write() = new_settings;

        // Live-scale active downloads immediately when performance mode or connection cap changes!
        let active_meta: Vec<(Arc<AtomicUsize>, usize, i64, bool)> = {
            let tasks = self.active_tasks.lock();
            tasks
                .values()
                .map(|t| {
                    (
                        Arc::clone(&t.dynamic_max_conns),
                        t.requested_max_conns,
                        t.total_bytes.load(Ordering::Acquire),
                        t.sequential_mode,
                    )
                })
                .collect()
        };
        let active_count = active_meta.len().max(1);
        for (dyn_max, req_conns, total_bytes, seq) in active_meta {
            if seq {
                dyn_max.store(1, Ordering::Release);
            } else {
                let policy = self.effective_policy_for(req_conns, total_bytes, active_count);
                let max_useful = if total_bytes > 0 {
                    (total_bytes / MIN_STEAL_THRESHOLD).max(1) as usize
                } else {
                    policy.max_connections
                };
                dyn_max.store(
                    policy.max_connections.min(max_useful).max(1),
                    Ordering::Release,
                );
            }
        }
    }

    pub async fn initialize(&self) -> Result<()> {
        // Recover any tasks left in Downloading/Probing/Verifying state after an abrupt crash into Paused.
        let items = self.repo.get_all().await?;
        for mut item in items {
            if matches!(
                item.status,
                DownloadStatus::Downloading
                    | DownloadStatus::Probing
                    | DownloadStatus::Verifying
                    | DownloadStatus::PostProcessing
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
                let downloaded = t
                    .coordinator
                    .downloaded_bytes()
                    .max(t.stream_downloaded.load(Ordering::Acquire));
                let total_bytes = t.total_bytes.load(Ordering::Acquire);
                let elapsed = t.started_at.elapsed().as_secs_f64().max(0.05);
                let delta = (downloaded - t.initial_downloaded).max(0) as f64;
                let speed = delta / elapsed;
                let eta = if total_bytes > 0 && speed > 1.0 && downloaded < total_bytes {
                    Some(Duration::from_secs_f64(
                        ((total_bytes - downloaded) as f64) / speed,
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
                    filename: t.filename.read().clone(),
                    status: DownloadStatus::Downloading,
                    total_bytes,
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
        let is_local_torrent = {
            let p = Path::new(raw_url);
            raw_url.to_ascii_lowercase().ends_with(".torrent") && p.is_file()
        };

        let (protocol, fallback_name) = if is_local_torrent {
            let fname = Path::new(raw_url)
                .file_name()
                .and_then(|n| n.to_str())
                .map(sanitize_filename)
                .unwrap_or_else(|| "torrent.torrent".to_string());
            (DownloadProtocol::Torrent, fname)
        } else {
            let parsed = url::Url::parse(raw_url)
                .map_err(|e| CoreError::InvalidArgument(format!("invalid download URL: {e}")))?;
            let proto = match parsed.scheme().to_ascii_lowercase().as_str() {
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
            let fname = parsed
                .path_segments()
                .and_then(|mut s| s.next_back())
                .filter(|s| !s.is_empty())
                .map(sanitize_filename)
                .unwrap_or_else(|| "download.bin".to_string());
            (proto, fname)
        };

        let save_dir = if req.save_directory.trim().is_empty() {
            settings.default_download_directory.clone()
        } else {
            req.save_directory.clone()
        };

        let base_name = req
            .filename
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(sanitize_filename)
            .unwrap_or(fallback_name);

        let id = format!("dl_{}", &Uuid::new_v4().simple().to_string()[..12]);
        let (final_path, temp_path, suggested_name) = self
            .allocate_unique_paths(&save_dir, &base_name, None)
            .await;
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

    async fn allocate_unique_paths(
        &self,
        save_dir: &str,
        filename: &str,
        exclude_id: Option<&str>,
    ) -> (PathBuf, PathBuf, String) {
        let existing_paths: std::collections::HashSet<String> = self
            .repo
            .get_all()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|d| exclude_id != Some(d.id.as_str()))
            .filter(|d| {
                !matches!(
                    d.status,
                    DownloadStatus::Canceled | DownloadStatus::Completed
                )
            })
            .map(|d| d.final_path.to_ascii_lowercase())
            .collect();

        let dir = Path::new(save_dir);
        let candidate = dir.join(filename);
        let candidate_part = PathBuf::from(format!("{}.jdi.part", candidate.display()));
        let key = candidate.to_string_lossy().to_ascii_lowercase();

        if !candidate.exists() && !candidate_part.exists() && !existing_paths.contains(&key) {
            return (candidate, candidate_part, filename.to_string());
        }

        let p = Path::new(filename);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("download");
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();

        for i in 1..10_000 {
            let alt_name = format!("{stem} ({i}){ext}");
            let alt_final = dir.join(&alt_name);
            let alt_part = PathBuf::from(format!("{}.jdi.part", alt_final.display()));
            let alt_key = alt_final.to_string_lossy().to_ascii_lowercase();
            if !alt_final.exists() && !alt_part.exists() && !existing_paths.contains(&alt_key) {
                return (alt_final, alt_part, alt_name);
            }
        }

        let fallback_name = format!("{stem}_{}{ext}", &Uuid::new_v4().simple().to_string()[..8]);
        let alt_final = dir.join(&fallback_name);
        let alt_part = PathBuf::from(format!("{}.jdi.part", alt_final.display()));
        (alt_final, alt_part, fallback_name)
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

        // Quick check to avoid redundant DB writes if already active.
        if self.active_tasks.lock().contains_key(download_id) {
            return Ok(());
        }

        // Persist `Probing` status BEFORE registering/spawning ActiveTask so concurrent pause/cancel
        // can never be overwritten back to `Probing` after removing the task.
        item.status = DownloadStatus::Probing;
        item.error_message = None;
        if item.started_at.is_none() {
            item.started_at = Some(Utc::now());
        }
        item.updated_at = Utc::now();
        self.repo.upsert(&item).await?;
        crate::ActivityLog::record(
            "INFO",
            "Engine",
            &format!("Start {} ({:?}) -> {}", item.id, item.protocol, item.url),
        );

        let existing_chunks = self.repo.get_chunks(download_id).await?;
        let coordinator = Arc::new(SegmentCoordinator::new(existing_chunks));
        let stream_downloaded = Arc::new(AtomicI64::new(item.downloaded_bytes.max(0)));
        let total_bytes_live = Arc::new(AtomicI64::new(item.total_bytes));
        let filename_live = Arc::new(RwLock::new(item.filename.clone()));
        let requested_conns = item.max_connections.clamp(1, 48) as usize;
        let dynamic_max_conns = Arc::new(AtomicUsize::new(if item.sequential_mode {
            1
        } else {
            requested_conns
        }));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let start_gate = Arc::new(Notify::new());

        {
            let mut tasks = self.active_tasks.lock();
            if tasks.contains_key(download_id) {
                return Ok(());
            }

            let engine = Arc::clone(self);
            let dl_id = download_id.to_string();
            let coord_bg = Arc::clone(&coordinator);
            let stream_bg = Arc::clone(&stream_downloaded);
            let total_bg = Arc::clone(&total_bytes_live);
            let fname_bg = Arc::clone(&filename_live);
            let dyn_max_bg = Arc::clone(&dynamic_max_conns);
            let cancel_bg = Arc::clone(&cancel_flag);
            let gate_bg = Arc::clone(&start_gate);

            let handle = tokio::spawn(async move {
                gate_bg.notified().await;
                let result = engine
                    .execute_task(
                        &dl_id,
                        &coord_bg,
                        &stream_bg,
                        &total_bg,
                        &fname_bg,
                        &dyn_max_bg,
                        &cancel_bg,
                    )
                    .await;

                engine.active_tasks.lock().remove(&dl_id);
                engine.sync_eco_active_count();
                engine.limiter.remove_download_limit(&dl_id);
                engine.lead_boost_notify.notify_waiters();

                if let Err(err) = result {
                    if !matches!(err, CoreError::Canceled) {
                        if let Ok(Some(mut failed)) = engine.repo.get_by_id(&dl_id).await {
                            if !matches!(
                                failed.status,
                                DownloadStatus::Canceled | DownloadStatus::Paused
                            ) {
                                failed.status = DownloadStatus::Failed;
                                failed.error_message = Some(err.to_string());
                                failed.retry_count += 1;
                                failed.updated_at = Utc::now();
                                let _ = engine.repo.upsert(&failed).await;
                                let _ = engine
                                    .repo
                                    .append_log(&dl_id, "Error", &err.to_string())
                                    .await;
                                crate::ActivityLog::record(
                                    "ERROR",
                                    "Engine",
                                    &format!("Task {dl_id} failed: {err}"),
                                );
                            }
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
                    stream_downloaded,
                    filename: filename_live,
                    total_bytes: total_bytes_live,
                    dynamic_max_conns,
                    requested_max_conns: requested_conns,
                    sequential_mode: item.sequential_mode,
                    started_at: Instant::now(),
                    initial_downloaded: item.downloaded_bytes,
                    handle,
                },
            );
        }

        self.sync_eco_active_count();
        start_gate.notify_one();
        self.broadcast_snapshot();
        Ok(())
    }

    pub async fn pause(&self, download_id: &str) -> Result<()> {
        let task = self.active_tasks.lock().remove(download_id);
        self.sync_eco_active_count();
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
            self.limiter.remove_download_limit(download_id);
            let chunks = t.coordinator.snapshot();
            let downloaded = t
                .coordinator
                .downloaded_bytes()
                .max(t.stream_downloaded.load(Ordering::Acquire));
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

    pub async fn pause_all(&self) -> Result<()> {
        let ids: Vec<String> = self.active_tasks.lock().keys().cloned().collect();
        for id in ids {
            let _ = self.pause(&id).await;
        }
        Ok(())
    }

    pub async fn resume(self: &Arc<Self>, download_id: &str) -> Result<()> {
        self.start(download_id).await
    }

    pub async fn cancel(&self, download_id: &str, delete_files: bool) -> Result<()> {
        let task = self.active_tasks.lock().remove(download_id);
        self.sync_eco_active_count();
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
            self.limiter.remove_download_limit(download_id);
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

    #[allow(clippy::too_many_arguments)]
    async fn execute_task(
        self: &Arc<Self>,
        download_id: &str,
        coordinator: &Arc<SegmentCoordinator>,
        stream_downloaded: &Arc<AtomicI64>,
        total_bytes_live: &Arc<AtomicI64>,
        filename_live: &Arc<RwLock<String>>,
        dynamic_max_conns: &Arc<AtomicUsize>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let mut item = self
            .repo
            .get_by_id(download_id)
            .await?
            .ok_or_else(|| CoreError::NotFound(download_id.to_string()))?;

        let settings = self.settings.read().clone();

        match item.protocol {
            DownloadProtocol::Ftp | DownloadProtocol::Sftp => {
                return self
                    .execute_ftp_or_sftp_task(&mut item, &settings, stream_downloaded, cancel_flag)
                    .await;
            }
            DownloadProtocol::Torrent => {
                return self
                    .execute_torrent_task(&mut item, stream_downloaded, cancel_flag)
                    .await;
            }
            DownloadProtocol::Media => {
                return self
                    .execute_media_task(
                        &mut item,
                        stream_downloaded,
                        total_bytes_live,
                        filename_live,
                        cancel_flag,
                    )
                    .await;
            }
            DownloadProtocol::Http => {}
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

        let active_now = { self.active_tasks.lock().len().max(1) };
        let pre_policy = self.effective_policy_for(
            item.max_connections.clamp(1, 48) as usize,
            item.total_bytes,
            active_now,
        );

        let handler = Arc::new(HttpProtocolHandler::new(
            Arc::clone(&self.dns),
            Arc::clone(&self.host_caps),
            proxy.as_ref(),
            Duration::from_secs(pre_policy.read_timeout_secs.max(5)),
        )?);

        let original_url_parsed = url::Url::parse(&item.url).ok();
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

        // Strip sensitive credentials if HostResolver or Debrid rewrote the URL to a different origin.
        let mut probe_headers = headers;
        let mut probe_cookies = item.cookies_json.clone();
        if let (Some(orig_u), Ok(eff_u)) = (&original_url_parsed, url::Url::parse(&effective_url)) {
            if !same_origin(orig_u, &eff_u) {
                strip_sensitive_headers(&mut probe_headers);
                probe_cookies = None;
            }
        }

        let probe_res = handler
            .probe(&effective_url, &probe_headers, probe_cookies.as_deref())
            .await;

        let probe = match probe_res {
            Ok(p) => {
                crate::ActivityLog::record(
                    "INFO",
                    "HTTP",
                    &format!(
                        "Probe OK {} total={:?} ranges={} final={}",
                        item.id, p.total_bytes, p.supports_ranges, p.final_url
                    ),
                );
                p
            }
            Err(CoreError::Http {
                status: Some(code @ (400 | 405 | 416 | 501)),
                message,
            }) => {
                crate::ActivityLog::record(
                    "WARN",
                    "HTTP",
                    &format!(
                        "Probe returned HTTP {code} for {} ({message}); falling back to direct single-stream GET",
                        item.id
                    ),
                );
                let _ = self
                    .repo
                    .append_log(
                        &item.id,
                        "Warn",
                        &format!("Probe HTTP {code}; falling back to single-stream GET"),
                    )
                    .await;
                crate::models::ProbeResult {
                    final_url: effective_url.clone(),
                    total_bytes: None,
                    supports_ranges: false,
                    etag: None,
                    last_modified: None,
                    suggested_filename: None,
                    mime_type: None,
                }
            }
            Err(CoreError::Http {
                status: Some(403 | 503),
                ..
            }) if settings.enable_tls_impersonation_fallback => {
                crate::ActivityLog::record(
                    "WARN",
                    "HTTP",
                    &format!(
                        "Probe HTTP 403/503 for {}; trying TLS impersonation fallback",
                        item.id
                    ),
                );
                let tls_svc = TlsImpersonationService::new(settings.clone());
                if tls_svc.is_available() {
                    if let Some(parent) = Path::new(&item.temp_path).parent() {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                    let res = tls_svc
                        .download(
                            &effective_url,
                            Path::new(&item.temp_path),
                            &probe_headers,
                            probe_cookies.as_deref(),
                            proxy.as_ref(),
                        )
                        .await?;
                    if res.succeeded {
                        item.downloaded_bytes = res.bytes_downloaded as i64;
                        item.total_bytes = res.bytes_downloaded as i64;
                        self.verify_expected_hash(&mut item).await?;
                        tokio::fs::rename(&item.temp_path, &item.final_path).await?;
                        return self.finalize_completed_item(&mut item, &settings).await;
                    }
                }
                return Err(CoreError::Http {
                    status: Some(403),
                    message: "HTTP 403/503 and TLS impersonation fallback unavailable or failed"
                        .into(),
                });
            }
            Err(e) => return Err(e),
        };

        // Strip sensitive headers & cookies if probe followed a cross-origin redirect.
        // Preserve cookies across Google Drive / Takeout hops (*.google.com <-> *.googleusercontent.com).
        let mut download_headers = probe_headers;
        let mut download_cookies = probe_cookies;
        if let (Ok(orig_u), Ok(final_u)) = (
            url::Url::parse(&effective_url),
            url::Url::parse(&probe.final_url),
        ) {
            if !same_origin(&orig_u, &final_u)
                && !crate::protocols::mirror_pool::is_same_google_drive_family(&orig_u, &final_u)
            {
                crate::ActivityLog::record(
                    "INFO",
                    "HTTP",
                    &format!(
                        "Cross-origin redirect for {}: stripping sensitive headers",
                        item.id
                    ),
                );
                strip_sensitive_headers(&mut download_headers);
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
            let generic_name = item.filename == "download.bin"
                || item.filename.eq_ignore_ascii_case("watch")
                || item.filename.eq_ignore_ascii_case("download")
                || (!item.filename.contains('.') && suggested.contains('.'));
            if generic_name {
                let (fp, tp, unique_name) = self
                    .allocate_unique_paths(&item.save_directory, &suggested, Some(&item.id))
                    .await;
                item.filename = unique_name;
                item.final_path = fp.to_string_lossy().into_owned();
                item.temp_path = tp.to_string_lossy().into_owned();
            }
        }

        if let Some(total) = probe.total_bytes {
            item.total_bytes = total;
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

        let queued_count = self
            .repo
            .get_all()
            .await
            .map(|all| {
                all.iter()
                    .filter(|d| {
                        matches!(
                            d.status,
                            DownloadStatus::Queued
                                | DownloadStatus::Probing
                                | DownloadStatus::Downloading
                        )
                    })
                    .count()
            })
            .unwrap_or(1);

        let mode_policy = self.effective_policy_for(
            item.max_connections.clamp(1, 48) as usize,
            item.total_bytes,
            queued_count,
        );

        let flush_size = mode_policy.flush_buffer_bytes.max(65_536);

        let writer = Arc::new(ZeroMergeFileWriter::open(
            PathBuf::from(&item.temp_path),
            (item.total_bytes > 0).then_some(item.total_bytes as u64),
            self.platform.fs(),
            Arc::clone(&self.backpressure),
            flush_size,
        )?);

        if item.supports_ranges && item.total_bytes > 0 {
            let max_useful = (item.total_bytes / MIN_STEAL_THRESHOLD).max(1) as usize;
            let effective_max_conns = if item.sequential_mode {
                1
            } else {
                mode_policy.max_connections.min(max_useful).max(1)
            };
            let initial_workers = if item.sequential_mode {
                1
            } else {
                mode_policy.initial_workers.min(effective_max_conns).max(1)
            };
            dynamic_max_conns.store(effective_max_conns, Ordering::Release);

            let _ = self
                .repo
                .append_log(
                    download_id,
                    "Info",
                    &format!(
                        "Segmented HTTP | Mode: {:?} (configured: {:?}) | Connections: {} (initial {}) | Buffer: {} KB | Retries: {}",
                        mode_policy.effective_mode,
                        settings.performance_mode,
                        effective_max_conns,
                        initial_workers,
                        flush_size / 1024,
                        mode_policy.max_retries
                    ),
                )
                .await;
            crate::ActivityLog::record(
                "INFO",
                "HTTP",
                &format!(
                    "Segmented start {} mode={:?} max_conns={} initial={} buffer_kb={}",
                    download_id,
                    mode_policy.effective_mode,
                    effective_max_conns,
                    initial_workers,
                    flush_size / 1024
                ),
            );

            let active_coord = if is_resuming {
                Arc::clone(coordinator)
            } else {
                // Pre-split the file into `initial_workers` contiguous sub-ranges so every worker
                // requests a genuine partial range (guaranteed HTTP 206) and opens independent
                // parallel TCP connections immediately instead of waiting on serial slow-start.
                let chunk_count = initial_workers.max(1);
                let base_len = item.total_bytes / (chunk_count as i64);
                let mut init_chunks = Vec::with_capacity(chunk_count);
                let now = Utc::now();
                for idx in 0..chunk_count {
                    let start = (idx as i64) * base_len;
                    let end = if idx + 1 == chunk_count {
                        item.total_bytes - 1
                    } else {
                        ((idx as i64) + 1) * base_len - 1
                    };
                    if start <= end {
                        init_chunks.push(DownloadChunk {
                            download_id: download_id.to_string(),
                            chunk_index: idx as i32,
                            start_offset: start,
                            end_offset: end,
                            current_offset: start,
                            state: ChunkState::Pending,
                            updated_at: now,
                        });
                    }
                }
                self.repo.save_chunks(download_id, &init_chunks).await?;
                let fresh = Arc::new(SegmentCoordinator::new(init_chunks));
                if let Some(t) = self.active_tasks.lock().get_mut(download_id) {
                    t.coordinator = Arc::clone(&fresh);
                }
                total_bytes_live.store(item.total_bytes, Ordering::Release);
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
                    if ck_done_bg.load(Ordering::Acquire) || ck_cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let chunks = ck_coord.snapshot();
                    let downloaded = ck_coord.downloaded_bytes();
                    let _ = ck_repo.save_chunks(&ck_id, &chunks).await;
                    let _ = ck_repo
                        .update_progress(&ck_id, downloaded, DownloadStatus::Downloading)
                        .await;
                }
            });

            let mirror_urls: Vec<String> = item
                .mirror_urls_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();
            let mirror_pool = if !mirror_urls.is_empty() && item.total_bytes > 0 {
                MirrorPool::verify_same_bytes_with_proxy(
                    &probe.final_url,
                    &mirror_urls,
                    item.total_bytes as u64,
                    &download_headers,
                    download_cookies.as_deref(),
                    proxy.as_ref(),
                )
                .await
                .ok()
                .map(Arc::new)
            } else {
                None
            };

            let dl_res = handler
                .download_segmented_with_options(
                    download_id.to_string(),
                    probe.final_url.clone(),
                    download_headers,
                    download_cookies,
                    mirror_pool,
                    Arc::clone(dynamic_max_conns),
                    initial_workers,
                    mode_policy.max_retries,
                    settings.enable_resume_overlap_verification,
                    Arc::clone(&active_coord),
                    Arc::clone(&writer),
                    Arc::clone(&self.limiter),
                    Arc::clone(cancel_flag),
                    Arc::clone(&checkpoint_notify),
                )
                .await;

            ck_done.store(true, Ordering::Release);
            checkpoint_notify.notify_one();
            let _ = tokio::time::timeout(Duration::from_millis(500), checkpointer).await;
            dl_res?;

            let final_chunks = active_coord.snapshot();
            self.repo.save_chunks(download_id, &final_chunks).await?;
            item.downloaded_bytes = item.total_bytes;
        } else {
            let outcome = handler
                .download_single_stream_detailed(
                    download_id,
                    &probe.final_url,
                    &download_headers,
                    download_cookies.as_deref(),
                    &writer,
                    &self.limiter,
                    cancel_flag,
                    Some(stream_downloaded),
                    Some(total_bytes_live),
                )
                .await?;
            stream_downloaded.store(outcome.bytes_written, Ordering::Release);
            item.downloaded_bytes = outcome.bytes_written;
            if let Some(t) = outcome.total_bytes.filter(|&v| v > 0) {
                item.total_bytes = t;
                total_bytes_live.store(t, Ordering::Release);
            } else if item.total_bytes < 0 {
                item.total_bytes = outcome.bytes_written;
                total_bytes_live.store(outcome.bytes_written, Ordering::Release);
            }
            if outcome.mime_type.is_some() {
                item.mime_type = outcome.mime_type;
            }
            if let Some(suggested) = outcome.suggested_filename.filter(|s| !s.is_empty()) {
                let generic_name = item.filename == "download.bin"
                    || item.filename.eq_ignore_ascii_case("watch")
                    || item.filename.eq_ignore_ascii_case("download")
                    || (!item.filename.contains('.') && suggested.contains('.'));
                if generic_name {
                    let (fp, _tp, unique_name) = self
                        .allocate_unique_paths(&item.save_directory, &suggested, Some(&item.id))
                        .await;
                    item.filename = unique_name.clone();
                    item.final_path = fp.to_string_lossy().into_owned();
                    *filename_live.write() = unique_name;
                }
            }
        }

        // Flush and verify expected hash BEFORE moving `.jdi.part` to `final_path`
        // so corrupt downloads never appear at the destination path.
        writer.flush_all().await?;
        self.verify_expected_hash(&mut item).await?;

        writer.finalize(Path::new(&item.final_path)).await?;
        self.finalize_completed_item(&mut item, &settings).await
    }

    async fn execute_ftp_or_sftp_task(
        &self,
        item: &mut DownloadItem,
        settings: &PortableSettings,
        stream_downloaded: &Arc<AtomicI64>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let ftp_creds = (item.auth_type == AuthType::FtpCredentials)
            .then(|| {
                item.auth_payload
                    .as_deref()
                    .and_then(|p| p.split_once(':'))
                    .map(|(u, pw)| (u.to_string(), pw.to_string()))
            })
            .flatten();

        let (ssh_key_path, ssh_passphrase) = if item.auth_type == AuthType::SshKey {
            match item.auth_payload.as_deref() {
                Some(raw) => {
                    if let Some((p, pass)) = raw.split_once('\n') {
                        (Some(PathBuf::from(p.trim())), Some(pass.to_string()))
                    } else {
                        (Some(PathBuf::from(raw.trim())), None)
                    }
                }
                None => (None, None),
            }
        } else {
            (None, None)
        };

        let probe = match item.protocol {
            DownloadProtocol::Ftp => {
                FtpProtocolHandler::probe_with_credentials(&item.url, ftp_creds.clone()).await?
            }
            DownloadProtocol::Sftp => {
                SftpProtocolHandler::probe(
                    &item.url,
                    ssh_key_path.as_deref(),
                    ssh_passphrase.as_deref(),
                )
                .await?
            }
            _ => unreachable!(),
        };

        if let Some(suggested) = probe.suggested_filename.filter(|s| !s.is_empty()) {
            if item.filename == "download.bin" && item.downloaded_bytes == 0 {
                let (fp, tp, unique_name) = self
                    .allocate_unique_paths(&item.save_directory, &suggested, Some(&item.id))
                    .await;
                item.filename = unique_name;
                item.final_path = fp.to_string_lossy().into_owned();
                item.temp_path = tp.to_string_lossy().into_owned();
            }
        }

        if let Some(total) = probe.total_bytes {
            item.total_bytes = total;
        }
        item.supports_ranges = probe.supports_ranges;
        item.status = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;

        if item.speed_limit_bps > 0 {
            self.limiter
                .set_download_limit(&item.id, item.speed_limit_bps as u64);
        }

        // Use persisted `item.downloaded_bytes` (never sparse-preallocated `metadata().len()`)
        // so paused FTP/SFTP transfers resume from the exact last written byte!
        let part_exists = tokio::fs::try_exists(&item.temp_path)
            .await
            .unwrap_or(false);
        let resume_offset = if part_exists && item.supports_ranges && item.downloaded_bytes > 0 {
            let file_len = tokio::fs::metadata(&item.temp_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            (item.downloaded_bytes as u64).min(file_len)
        } else {
            0
        };
        stream_downloaded.store(resume_offset as i64, Ordering::Release);

        // Do NOT sparse-preallocate sequential FTP/SFTP `.jdi.part` files.
        let writer = Arc::new(ZeroMergeFileWriter::open(
            PathBuf::from(&item.temp_path),
            None,
            self.platform.fs(),
            Arc::clone(&self.backpressure),
            settings.buffer_flush_size_ac_bytes.max(65_536) as usize,
        )?);

        let written = match item.protocol {
            DownloadProtocol::Ftp => {
                FtpProtocolHandler::download_with_options(
                    &item.id,
                    &item.url,
                    resume_offset,
                    ftp_creds,
                    Arc::clone(&writer),
                    Arc::clone(&self.limiter),
                    Arc::clone(cancel_flag),
                    Some(Arc::clone(stream_downloaded)),
                )
                .await?
            }
            DownloadProtocol::Sftp => {
                SftpProtocolHandler::download_with_progress(
                    &item.id,
                    &item.url,
                    resume_offset,
                    ssh_key_path.as_deref(),
                    ssh_passphrase.as_deref(),
                    Arc::clone(&writer),
                    Arc::clone(&self.limiter),
                    Arc::clone(cancel_flag),
                    Some(Arc::clone(stream_downloaded)),
                )
                .await?
            }
            _ => unreachable!(),
        };

        writer.flush_all().await?;
        self.verify_expected_hash(item).await?;
        writer.finalize(Path::new(&item.final_path)).await?;

        item.downloaded_bytes = written;
        if item.total_bytes < 0 {
            item.total_bytes = written;
        }
        self.finalize_completed_item(item, settings).await
    }

    async fn execute_torrent_task(
        &self,
        item: &mut DownloadItem,
        stream_downloaded: &Arc<AtomicI64>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let torrent_engine = self.torrent_engine.read().clone().ok_or_else(|| {
            CoreError::Platform("TorrentEngine is not attached to DownloadEngine".into())
        })?;

        let selected: Option<Vec<usize>> = item
            .torrent_selected_files_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());

        let handle = torrent_engine
            .start_download(
                &item.url,
                Some(PathBuf::from(&item.save_directory)),
                selected,
                item.share_ratio_limit,
            )
            .await?;

        item.torrent_info_hash = Some(handle.info_hash().as_string());
        item.status = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;

        loop {
            if cancel_flag.load(Ordering::Acquire) {
                let _ = torrent_engine.pause(&handle).await;
                return Err(CoreError::Canceled);
            }
            let st = handle.stats();
            stream_downloaded.store(st.progress_bytes as i64, Ordering::Release);
            if st.total_bytes > 0 {
                item.total_bytes = st.total_bytes as i64;
                if let Some(t) = self.active_tasks.lock().get(&item.id) {
                    t.total_bytes.store(item.total_bytes, Ordering::Release);
                }
            }
            if st.finished {
                item.downloaded_bytes = st.progress_bytes as i64;
                item.status = DownloadStatus::Completed;
                item.completed_at = Some(Utc::now());
                item.updated_at = Utc::now();
                self.repo.upsert(item).await?;
                self.repo
                    .append_log(&item.id, "Info", "Torrent download completed")
                    .await?;
                return Ok(());
            }
            if matches!(st.state, librqbit::TorrentStatsState::Error) {
                return Err(CoreError::Internal(
                    st.error.unwrap_or_else(|| "torrent download error".into()),
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    async fn execute_media_task(
        &self,
        item: &mut DownloadItem,
        stream_downloaded: &Arc<AtomicI64>,
        total_bytes_live: &Arc<AtomicI64>,
        filename_live: &Arc<RwLock<String>>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let media_engine = self.media_engine.read().clone().ok_or_else(|| {
            CoreError::Platform("YtDlpMediaEngine is not attached to DownloadEngine".into())
        })?;

        tokio::fs::create_dir_all(&item.save_directory).await?;

        item.status = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;

        let headers: HashMap<String, String> = item
            .headers_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let referer = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
            .map(|(_, v)| v.as_str());
        let user_agent = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
            .map(|(_, v)| v.as_str());

        let raw_format_id = item.media_format_id.as_deref().unwrap_or("");
        let format_id = crate::media::yt_dlp::normalize_yt_dlp_format_id(raw_format_id, false);
        crate::ActivityLog::record(
            "INFO",
            "Media",
            &format!(
                "yt-dlp start {} format='{format_id}' url={}",
                item.id, item.url
            ),
        );

        // Use yt-dlp's `%(title)s.%(ext)s` template when the queued filename is a generic URL
        // segment (e.g. `watch`, `download.bin`, or extensionless YouTube ID `pvg-81ybSx4`),
        // matching V1's YtDlpMediaEngine so files get real titles & extensions on disk!
        let has_real_ext = Path::new(&item.filename)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| !e.is_empty() && !e.eq_ignore_ascii_case("bin"));
        let output_template = if has_real_ext {
            item.final_path.clone()
        } else {
            Path::new(&item.save_directory)
                .join("%(title)s.%(ext)s")
                .to_string_lossy()
                .into_owned()
        };

        let dl_counter = Arc::clone(stream_downloaded);
        let tot_counter = Arc::clone(total_bytes_live);
        let fname_updater = Arc::clone(filename_live);

        let outcome = media_engine
            .download_media_detailed(
                &item.url,
                &format_id,
                &output_template,
                item.cookies_json.as_deref(),
                referer,
                user_agent,
                Some(Arc::clone(cancel_flag)),
                move |upd| {
                    if upd.total_bytes > 0 {
                        tot_counter.store(upd.total_bytes, Ordering::Release);
                        let done = ((upd.percent / 100.0) * (upd.total_bytes as f64)) as i64;
                        dl_counter.store(done, Ordering::Release);
                    }
                },
                move |dest_path| {
                    if let Some(leaf) = dest_path.file_name().and_then(|s| s.to_str()) {
                        if !leaf.is_empty() {
                            *fname_updater.write() = leaf.to_string();
                        }
                    }
                },
            )
            .await?;

        if cancel_flag.load(Ordering::Acquire) {
            return Err(CoreError::Canceled);
        }

        // Resolve the real output file on disk (yt-dlp may append `.mkv`/`.webm`/`.mp4`/`.mp3`).
        let mut resolved_file: Option<PathBuf> = outcome.final_path.filter(|p| p.is_file());
        if resolved_file.is_none() {
            let direct = PathBuf::from(&item.final_path);
            if direct.is_file() {
                resolved_file = Some(direct);
            } else {
                // Fallback: look for `<stem>.<ext>` matching `item.filename` in `save_directory`.
                let stem_lower = Path::new(&item.filename)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !stem_lower.is_empty() {
                    if let Ok(mut rd) = tokio::fs::read_dir(&item.save_directory).await {
                        while let Ok(Some(ent)) = rd.next_entry().await {
                            let p = ent.path();
                            if p.is_file() {
                                if let Some(s) = p.file_stem().and_then(|v| v.to_str()) {
                                    if s.eq_ignore_ascii_case(&stem_lower) {
                                        resolved_file = Some(p);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(real_path) = resolved_file {
            if let Some(leaf) = real_path.file_name().and_then(|s| s.to_str()) {
                item.filename = leaf.to_string();
                *filename_live.write() = item.filename.clone();
            }
            item.final_path = real_path.to_string_lossy().into_owned();
        }

        let final_len = tokio::fs::metadata(&item.final_path)
            .await
            .map(|m| m.len() as i64)
            .unwrap_or_else(|_| {
                stream_downloaded
                    .load(Ordering::Acquire)
                    .max(outcome.total_bytes.max(0))
            });
        item.downloaded_bytes = final_len;
        item.total_bytes = final_len.max(item.total_bytes);
        total_bytes_live.store(item.total_bytes, Ordering::Release);
        let settings = self.settings.read().clone();
        self.finalize_completed_item(item, &settings).await
    }

    async fn verify_expected_hash(&self, item: &mut DownloadItem) -> Result<()> {
        let (Some(algo_str), Some(expected)) = (
            item.expected_hash_algo.as_deref(),
            item.expected_hash_value.as_deref(),
        ) else {
            return Ok(());
        };
        let file_path = PathBuf::from(&item.temp_path);
        let algo = match algo_str.to_ascii_lowercase().as_str() {
            "md5" => Some(HashAlgorithmType::Md5),
            "sha1" => Some(HashAlgorithmType::Sha1),
            "sha256" => Some(HashAlgorithmType::Sha256),
            "sha512" => Some(HashAlgorithmType::Sha512),
            _ => None,
        };
        if let Some(a) = algo {
            let ver = HashVerifier::verify(&file_path, a, expected).await?;
            item.actual_hash_value = Some(ver.actual_hash);
            item.hash_verified = Some(ver.is_match);
            if !ver.is_match {
                let _ = tokio::fs::remove_file(&file_path).await;
                return Err(CoreError::RemoteResourceChanged(
                    "final hash verification failed".to_string(),
                ));
            }
        }
        Ok(())
    }

    async fn finalize_completed_item(
        &self,
        item: &mut DownloadItem,
        settings: &PortableSettings,
    ) -> Result<()> {
        // Tag downloaded file(s) with Windows Mark-of-the-Web (`:Zone.Identifier` ADS) before
        // post-processing or user execution so SmartScreen / Protected View stay active.
        if !item.final_path.trim().is_empty() {
            let referer = item
                .headers_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<HashMap<String, String>>(raw).ok())
                .and_then(|map| {
                    map.into_iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                        .map(|(_, v)| v)
                });
            let final_path = PathBuf::from(&item.final_path);
            let source_url = item.url.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::engine::zone::mark_all(&final_path, &source_url, referer.as_deref());
            })
            .await;
        }

        let maybe_pp = self.post_processor.read().clone();
        if let Some(pp) = maybe_pp {
            let needs_pp = settings.auto_extract_archives
                || settings.scan_with_windows_defender
                || settings.auto_convert_media
                || !settings.custom_post_process_rules.is_empty();
            if needs_pp {
                item.status = DownloadStatus::PostProcessing;
                item.updated_at = Utc::now();
                let _ = self.repo.upsert(item).await;
                let opts = PostProcessOptions {
                    auto_extract_archives: settings.auto_extract_archives,
                    scan_with_malware_scanner: settings.scan_with_windows_defender,
                    auto_move_directory: None,
                    completion_action: crate::models::PostCompletionAction::None,
                    auto_convert_media: settings.auto_convert_media,
                    auto_convert_video_format: Some(settings.auto_convert_video_format.clone()),
                    auto_convert_audio_format: Some(settings.auto_convert_audio_format.clone()),
                    auto_convert_overwrite_original: settings.auto_convert_overwrite_original,
                    custom_rules: settings.custom_post_process_rules.clone(),
                };
                if let Ok(res) = pp.execute(item, &opts).await {
                    if let Some(moved) = res.final_path_after_move {
                        item.final_path = moved;
                    }
                    if let Some(diag) = res.diagnostic_message {
                        let _ = self.repo.append_log(&item.id, "Info", &diag).await;
                    }
                }
            }
        }

        item.status = DownloadStatus::Completed;
        item.completed_at = Some(Utc::now());
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;
        self.repo
            .append_log(&item.id, "Info", "Download completed")
            .await?;
        crate::ActivityLog::record(
            "INFO",
            "Engine",
            &format!("Completed {} ({} bytes)", item.id, item.downloaded_bytes),
        );
        Ok(())
    }
}

fn strip_sensitive_headers(headers: &mut HashMap<String, String>) {
    headers.retain(|k, _| {
        !matches!(
            k.to_ascii_lowercase().as_str(),
            "authorization" | "cookie" | "referer"
        )
    });
}
