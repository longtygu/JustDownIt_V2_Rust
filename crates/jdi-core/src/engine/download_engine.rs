use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use tokio::sync::{broadcast, Notify};
use uuid::Uuid;

use crate::automation::post_processor::{PostProcessOptions, PostProcessor};
use crate::automation::site_rules::SiteRulesService;
use crate::eco::eco_power::{
    compute_policy, effective_speed_limit_bps, EcoPolicy, EcoPowerService, PowerProfile,
};
use crate::engine::backpressure::DiskBackpressureController;
use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::hash_verifier::HashVerifier;
use crate::engine::segment_coordinator::{SegmentCoordinator, MIN_STEAL_THRESHOLD};
use crate::engine::speed_tracker::SpeedTracker;
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::media::yt_dlp::{is_direct_progressive_media_candidate, YtDlpMediaEngine};
use crate::models::{
    AuthType, ChunkState, DownloadItem, DownloadPerformanceMode, DownloadProgressSnapshot,
    DownloadProtocol, DownloadRequest, DownloadStatus, EngineSnapshot, HashAlgorithmType,
    PortableSettings, PowerSource, ProxyConfig, ProxyType,
};
use crate::protocols::debrid::DebridService;
use crate::protocols::ftp::FtpProtocolHandler;
use crate::protocols::host_cap_tracker::HostCapTracker;
use crate::protocols::host_resolvers::HostResolverService;
use crate::protocols::http::{
    is_generic_or_extensionless_name, HttpProtocolHandler, LiveSource, SegmentedDownloadParams,
};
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
    status_live: Arc<RwLock<DownloadStatus>>,
    speed_tracker: Arc<SpeedTracker>,
    live_source: RwLock<Option<Arc<LiveSource>>>,
    url_host: RwLock<String>,
    is_segmented_http: AtomicBool,
    dynamic_max_conns: Arc<AtomicUsize>,
    requested_max_conns: usize,
    sequential_mode: bool,
    started_at_utc: DateTime<Utc>,
    handle: tokio::task::JoinHandle<()>,
}

pub struct DownloadEngine {
    repo: Arc<dyn DownloadRepository>,
    platform: Arc<dyn PlatformServices>,
    settings: RwLock<PortableSettings>,
    dns: Arc<MultiIpDnsResolver>,
    host_caps: Arc<HostCapTracker>,
    backpressure: RwLock<Arc<DiskBackpressureController>>,
    limiter: Arc<TokenBucketBandwidthLimiter>,
    default_http_handler: RwLock<Option<(u64, Arc<HttpProtocolHandler>)>>,
    data_revision: Arc<AtomicU64>,
    eco_power: RwLock<Option<Arc<EcoPowerService>>>,
    torrent_engine: RwLock<Option<Arc<TorrentEngine>>>,
    media_engine: RwLock<Option<Arc<YtDlpMediaEngine>>>,
    post_processor: RwLock<Option<Arc<PostProcessor>>>,
    active_tasks: Mutex<HashMap<String, ActiveTask>>,
    deferred_retries: Mutex<HashMap<String, (Instant, u32)>>,
    monitor_running: AtomicBool,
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
            backpressure: RwLock::new(backpressure),
            limiter,
            default_http_handler: RwLock::new(None),
            data_revision: Arc::new(AtomicU64::new(1)),
            eco_power: RwLock::new(None),
            torrent_engine: RwLock::new(None),
            media_engine: RwLock::new(None),
            post_processor: RwLock::new(None),
            active_tasks: Mutex::new(HashMap::new()),
            deferred_retries: Mutex::new(HashMap::new()),
            monitor_running: AtomicBool::new(false),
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
        let settings = self.settings.read().clone();
        let policy = if let Some(eco) = self.eco_power.read().as_ref() {
            eco.policy_for_download(clamped_req, file_total_bytes, queued_hint)
        } else {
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
        };
        let eff_limit = effective_speed_limit_bps(&settings, policy.effective_mode);
        self.limiter.set_global_limit(eff_limit);
        policy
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

    pub fn data_revision(&self) -> u64 {
        self.data_revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.data_revision.fetch_add(1, Ordering::Release);
    }

    fn current_backpressure(&self) -> Arc<DiskBackpressureController> {
        Arc::clone(&self.backpressure.read())
    }

    fn get_http_handler(
        &self,
        proxy: Option<&ProxyConfig>,
        read_timeout_secs: u64,
    ) -> Result<Arc<HttpProtocolHandler>> {
        let timeout_key = read_timeout_secs.max(15);
        let has_proxy = proxy.is_some_and(|p| {
            p.proxy_type != ProxyType::None && !p.host.trim().is_empty() && p.port > 0
        });
        if !has_proxy {
            if let Some((cached_secs, handler)) = self.default_http_handler.read().as_ref() {
                if *cached_secs == timeout_key {
                    return Ok(Arc::clone(handler));
                }
            }
            let created = Arc::new(HttpProtocolHandler::new(
                Arc::clone(&self.dns),
                Arc::clone(&self.host_caps),
                None,
                Duration::from_secs(timeout_key),
            )?);
            *self.default_http_handler.write() = Some((timeout_key, Arc::clone(&created)));
            return Ok(created);
        }
        Ok(Arc::new(HttpProtocolHandler::new(
            Arc::clone(&self.dns),
            Arc::clone(&self.host_caps),
            proxy,
            Duration::from_secs(timeout_key),
        )?))
    }

    pub fn update_settings(&self, new_settings: PortableSettings) {
        let resolved_mode = if let Some(eco) = self.eco_power.read().as_ref() {
            eco.update_settings(new_settings.clone());
            eco.resolve_effective_mode(0, self.active_tasks.lock().len())
        } else {
            new_settings.performance_mode
        };
        self.limiter
            .set_global_limit(effective_speed_limit_bps(&new_settings, resolved_mode));
        let desired_ram_mb =
            (new_settings.max_write_buffer_ram_mb.max(16) as usize).clamp(16, 1024);
        if self.backpressure.read().max_ram_mb() != desired_ram_mb {
            *self.backpressure.write() = Arc::new(DiskBackpressureController::new(desired_ram_mb));
        }
        *self.settings.write() = new_settings;

        self.rebalance_lead_file_workers();
    }

    pub async fn initialize(&self) -> Result<()> {
        // Recover any tasks left in active states after an abrupt crash into Paused,
        // and reset any ChunkState::Active segments back to Pending (V1 InitializeAsync parity).
        let items = self.repo.get_all().await?;
        for mut item in items {
            if matches!(
                item.status,
                DownloadStatus::Downloading
                    | DownloadStatus::Probing
                    | DownloadStatus::Verifying
                    | DownloadStatus::PostProcessing
                    | DownloadStatus::Seeding
            ) {
                item.status = DownloadStatus::Paused;
                item.updated_at = Utc::now();
                self.repo.upsert(&item).await?;

                let mut chunks = self.repo.get_chunks(&item.id).await?;
                let mut changed = false;
                for c in &mut chunks {
                    if c.state == ChunkState::Active {
                        c.state = ChunkState::Pending;
                        c.updated_at = Utc::now();
                        changed = true;
                    }
                }
                if changed {
                    self.repo.save_chunks(&item.id, &chunks).await?;
                }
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
                let speed = t.speed_tracker.current_speed_bps();
                let eta = t.speed_tracker.current_eta(total_bytes, downloaded);
                let chunks = t.coordinator.chunk_snapshots();
                let active_conns = chunks
                    .iter()
                    .filter(|c| c.state == ChunkState::Active)
                    .count();
                let status = *t.status_live.read();

                DownloadProgressSnapshot {
                    download_id: id.clone(),
                    filename: t.filename.read().clone(),
                    status,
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
        self.bump_revision();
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
            .get_all_summaries()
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

        self.deferred_retries.lock().remove(download_id);

        if self.active_tasks.lock().contains_key(download_id) {
            return Ok(());
        }

        item.status = DownloadStatus::Probing;
        item.error_message = None;
        if item.started_at.is_none() {
            item.started_at = Some(Utc::now());
        }
        let started_utc = item.started_at.unwrap_or_else(Utc::now);
        item.updated_at = Utc::now();
        self.repo.upsert(&item).await?;
        self.bump_revision();
        crate::ActivityLog::record(
            "INFO",
            "Engine",
            &format!("Start {} ({:?}) -> {}", item.id, item.protocol, item.url),
        );

        let existing_chunks = self.repo.get_chunks(download_id).await?;
        let coordinator = Arc::new(SegmentCoordinator::new(existing_chunks));
        coordinator.set_sequential_mode(item.sequential_mode);
        let stream_downloaded = Arc::new(AtomicI64::new(item.downloaded_bytes.max(0)));
        let total_bytes_live = Arc::new(AtomicI64::new(item.total_bytes));
        let filename_live = Arc::new(RwLock::new(item.filename.clone()));
        let status_live = Arc::new(RwLock::new(DownloadStatus::Probing));
        let speed_tracker = Arc::new(SpeedTracker::new());
        let requested_conns = item.max_connections.clamp(1, 48) as usize;
        let dynamic_max_conns = Arc::new(AtomicUsize::new(if item.sequential_mode {
            1
        } else {
            requested_conns
        }));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let start_gate = Arc::new(Notify::new());
        let initial_host = url::Url::parse(&item.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .unwrap_or_default();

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
            let status_bg = Arc::clone(&status_live);
            let speed_bg = Arc::clone(&speed_tracker);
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
                        &status_bg,
                        &speed_bg,
                        &dyn_max_bg,
                        &cancel_bg,
                    )
                    .await;

                // Capture the active task's latest coordinator before removing it, because fresh
                // segmented probes replace `t.coordinator` inside `active_tasks`.
                let latest_coord = {
                    let mut guard = engine.active_tasks.lock();
                    guard
                        .remove(&dl_id)
                        .map(|t| t.coordinator)
                        .unwrap_or_else(|| Arc::clone(&coord_bg))
                };
                engine.sync_eco_active_count();
                engine.limiter.remove_download_limit(&dl_id);
                engine.rebalance_lead_file_workers();
                engine.lead_boost_notify.notify_waiters();

                if let Err(err) = result {
                    if !matches!(err, CoreError::Canceled) {
                        // Crash-safe failure persistence: always flush chunk state and latest
                        // durable downloaded_bytes before marking Failed (V1 parity).
                        latest_coord.requeue_active_as_pending();
                        let snap_chunks = latest_coord.snapshot();
                        if !snap_chunks.is_empty() {
                            let _ = engine.repo.save_chunks(&dl_id, &snap_chunks).await;
                        }
                        let latest_bytes = latest_coord
                            .downloaded_bytes()
                            .max(stream_bg.load(Ordering::Acquire));

                        if let Ok(Some(mut failed)) = engine.repo.get_by_id(&dl_id).await {
                            if !matches!(
                                failed.status,
                                DownloadStatus::Canceled | DownloadStatus::Paused
                            ) {
                                failed.downloaded_bytes = failed.downloaded_bytes.max(latest_bytes);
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

                                let cfg = engine.settings.read().clone();
                                let host = url::Url::parse(&failed.url)
                                    .ok()
                                    .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                                    .unwrap_or_default();
                                let is_local = host.is_empty()
                                    || host == "localhost"
                                    || host == "127.0.0.1"
                                    || host == "::1";
                                if cfg.auto_reconnect_on_network_drop
                                    && !is_local
                                    && is_transient_network_error(&err)
                                {
                                    engine.schedule_deferred_marathon_retry(&dl_id);
                                    engine.ensure_monitor_loop();
                                }
                            }
                        }
                    }
                }
                engine.bump_revision();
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
                    status_live,
                    speed_tracker,
                    live_source: RwLock::new(None),
                    url_host: RwLock::new(initial_host),
                    is_segmented_http: AtomicBool::new(false),
                    dynamic_max_conns,
                    requested_max_conns: requested_conns,
                    sequential_mode: item.sequential_mode,
                    started_at_utc: started_utc,
                    handle,
                },
            );
        }

        self.sync_eco_active_count();
        self.rebalance_lead_file_workers();
        start_gate.notify_one();
        self.ensure_monitor_loop();
        self.broadcast_snapshot();
        Ok(())
    }

    pub async fn pause(&self, download_id: &str) -> Result<()> {
        self.deferred_retries.lock().remove(download_id);
        let task = self.active_tasks.lock().remove(download_id);
        self.sync_eco_active_count();
        if let Some(t) = task {
            t.cancel_flag.store(true, Ordering::Release);
            let mut handle = t.handle;
            if tokio::time::timeout(Duration::from_secs(4), &mut handle)
                .await
                .is_err()
            {
                handle.abort();
                let _ = handle.await;
            }
            self.limiter.remove_download_limit(download_id);
            t.coordinator.requeue_active_as_pending();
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
            self.rebalance_lead_file_workers();
        } else if let Some(mut item) = self.repo.get_by_id(download_id).await? {
            if matches!(
                item.status,
                DownloadStatus::Queued
                    | DownloadStatus::Downloading
                    | DownloadStatus::Probing
                    | DownloadStatus::Seeding
            ) {
                item.status = DownloadStatus::Paused;
                item.updated_at = Utc::now();
                self.repo.upsert(&item).await?;
            }
        }
        self.bump_revision();
        self.broadcast_snapshot();
        Ok(())
    }

    pub async fn pause_all(&self) -> Result<()> {
        self.deferred_retries.lock().clear();
        let drained: Vec<(String, ActiveTask)> = {
            let mut map = self.active_tasks.lock();
            map.drain().collect()
        };
        if drained.is_empty() {
            return Ok(());
        }
        for (_, t) in &drained {
            t.cancel_flag.store(true, Ordering::Release);
        }
        self.sync_eco_active_count();

        let futs = drained.into_iter().map(|(download_id, t)| {
            let repo = Arc::clone(&self.repo);
            let limiter = Arc::clone(&self.limiter);
            async move {
                let mut handle = t.handle;
                if tokio::time::timeout(Duration::from_millis(2500), &mut handle)
                    .await
                    .is_err()
                {
                    handle.abort();
                    let _ = handle.await;
                }
                limiter.remove_download_limit(&download_id);
                t.coordinator.requeue_active_as_pending();
                let chunks = t.coordinator.snapshot();
                let downloaded = t
                    .coordinator
                    .downloaded_bytes()
                    .max(t.stream_downloaded.load(Ordering::Acquire));
                if !chunks.is_empty() {
                    let _ = repo.save_chunks(&download_id, &chunks).await;
                }
                let _ = repo
                    .update_progress(&download_id, downloaded, DownloadStatus::Paused)
                    .await;
            }
        });
        futures_util::future::join_all(futs).await;
        self.bump_revision();
        self.broadcast_snapshot();
        Ok(())
    }

    pub async fn resume(self: &Arc<Self>, download_id: &str) -> Result<()> {
        self.start(download_id).await
    }

    pub async fn cancel(&self, download_id: &str, delete_files: bool) -> Result<()> {
        self.deferred_retries.lock().remove(download_id);
        let task = self.active_tasks.lock().remove(download_id);
        self.sync_eco_active_count();
        if let Some(t) = task {
            t.cancel_flag.store(true, Ordering::Release);
            let mut handle = t.handle;
            if tokio::time::timeout(Duration::from_secs(4), &mut handle)
                .await
                .is_err()
            {
                handle.abort();
                let _ = handle.await;
            }
            self.limiter.remove_download_limit(download_id);
            self.rebalance_lead_file_workers();
        }

        if let Some(mut item) = self.repo.get_by_id(download_id).await? {
            if item.protocol == DownloadProtocol::Torrent {
                let te_opt = self.torrent_engine.read().clone();
                if let (Some(te), Some(ih)) = (te_opt, item.torrent_info_hash.as_deref()) {
                    let _ = te.delete_by_info_hash(ih, delete_files).await;
                }
            }
            item.status = DownloadStatus::Canceled;
            item.updated_at = Utc::now();
            self.repo.upsert(&item).await?;

            if delete_files {
                let _ = tokio::fs::remove_file(&item.temp_path).await;
                let _ = tokio::fs::remove_file(&item.final_path).await;
            }
        }
        self.bump_revision();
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

        let cleaned_url = new_url.trim().to_string();
        item.url = cleaned_url.clone();
        if let Some(h) = &new_headers {
            item.headers_json = Some(serde_json::to_string(h)?);
        }
        if let Some(c) = &new_cookies {
            item.cookies_json = Some(c.clone());
        }
        item.error_message = None;
        if item.status == DownloadStatus::Failed {
            item.status = DownloadStatus::Paused;
        }
        item.updated_at = Utc::now();
        self.repo.upsert(&item).await?;
        self.bump_revision();
        self.repo
            .append_log(download_id, "Info", "Refreshed download URL")
            .await?;

        // Propagate refreshed URL immediately into any running download session (V1 parity).
        let live_src = {
            let tasks = self.active_tasks.lock();
            tasks
                .get(download_id)
                .and_then(|t| t.live_source.read().clone())
        };
        if let Some(src) = live_src {
            src.update_external(cleaned_url, new_headers, new_cookies);
        }

        Ok(())
    }

    fn schedule_deferred_marathon_retry(&self, download_id: &str) {
        let mut map = self.deferred_retries.lock();
        let next_attempt = map.get(download_id).map(|(_, a)| a + 1).unwrap_or(1);
        if next_attempt > 24 {
            return;
        }
        let delay_secs = match next_attempt {
            1 => 60,
            2 => 180,
            3 => 300,
            _ => 900,
        };
        map.insert(
            download_id.to_string(),
            (
                Instant::now() + Duration::from_secs(delay_secs),
                next_attempt,
            ),
        );
        crate::ActivityLog::record(
            "INFO",
            "Engine",
            &format!(
                "Scheduled Marathon auto-retry #{next_attempt} for {download_id} in {delay_secs}s"
            ),
        );
    }

    /// Zero-CPU-when-idle background monitor loop: emits live `EngineSnapshot` broadcasts,
    /// rebalances Lead File Priority Boost connections, and executes due Marathon auto-retries.
    /// Exits automatically as soon as both `active_tasks` and `deferred_retries` are empty.
    fn ensure_monitor_loop(self: &Arc<Self>) {
        if self
            .monitor_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let engine = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let (has_active, has_deferred) = {
                    let a = !engine.active_tasks.lock().is_empty();
                    let d = !engine.deferred_retries.lock().is_empty();
                    (a, d)
                };

                if !has_active && !has_deferred {
                    engine.monitor_running.store(false, Ordering::Release);
                    // Double-check to prevent lost wakeup if a task started right before store(false).
                    let recheck = !engine.active_tasks.lock().is_empty()
                        || !engine.deferred_retries.lock().is_empty();
                    if recheck
                        && engine
                            .monitor_running
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        continue;
                    }
                    break;
                }

                let tick_ms = engine
                    .eco_power
                    .read()
                    .as_ref()
                    .map(|e| e.current_policy().ui_refresh_interval_ms)
                    .unwrap_or(300)
                    .clamp(200, 1000);

                tokio::time::sleep(Duration::from_millis(tick_ms)).await;

                if has_active {
                    engine.rebalance_lead_file_workers();
                    engine.broadcast_snapshot();
                }

                if has_deferred {
                    let now = Instant::now();
                    let due_ids: Vec<String> = {
                        let mut map = engine.deferred_retries.lock();
                        let due: Vec<String> = map
                            .iter()
                            .filter(|(_, (when, _))| *when <= now)
                            .map(|(id, _)| id.clone())
                            .collect();
                        for id in &due {
                            map.remove(id);
                        }
                        due
                    };
                    for id in due_ids {
                        if let Ok(Some(item)) = engine.repo.get_by_id(&id).await {
                            if item.status == DownloadStatus::Failed {
                                let _ = engine.start(&id).await;
                            }
                        }
                    }
                }
            }
        });
    }

    /// Ported 1:1 from V1 `ComputeDynamicTargetWorkers` & `SelectLeadDownloadId`:
    /// When multiple segmented HTTP tasks run concurrently, dedicate the full mode socket budget
    /// to the Lead File (highest progress by >2% margin, tie-broken FIFO by `started_at`), while
    /// keeping secondary files at 2–4 warm-standby sockets so they never starve the Lead File.
    fn rebalance_lead_file_workers(&self) {
        struct Candidate {
            id: String,
            dyn_max: Arc<AtomicUsize>,
            requested: usize,
            downloaded: i64,
            total: i64,
            sequential: bool,
            segmented: bool,
            host: String,
            started_at: DateTime<Utc>,
        }

        let candidates: Vec<Candidate> = {
            let tasks = self.active_tasks.lock();
            tasks
                .iter()
                .map(|(id, t)| Candidate {
                    id: id.clone(),
                    dyn_max: Arc::clone(&t.dynamic_max_conns),
                    requested: t.requested_max_conns,
                    downloaded: t
                        .coordinator
                        .downloaded_bytes()
                        .max(t.stream_downloaded.load(Ordering::Acquire)),
                    total: t.total_bytes.load(Ordering::Acquire),
                    sequential: t.sequential_mode,
                    segmented: t.is_segmented_http.load(Ordering::Acquire),
                    host: t.url_host.read().clone(),
                    started_at: t.started_at_utc,
                })
                .collect()
        };

        if candidates.is_empty() {
            return;
        }

        let segmented_candidates: Vec<&Candidate> = candidates
            .iter()
            .filter(|c| c.segmented && !c.sequential)
            .collect();

        // Select lead download ID (V1 SelectLeadDownloadId).
        let mut lead_id: Option<&str> = None;
        let mut best_progress = -1.0f64;
        let mut best_time = DateTime::<Utc>::MAX_UTC;
        for c in &segmented_candidates {
            let progress = if c.total > 0 {
                (c.downloaded as f64 / c.total as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let clearly_ahead = progress > best_progress + 0.02;
            let tied_and_earlier =
                (progress - best_progress).abs() <= 0.02 && c.started_at < best_time;
            if lead_id.is_none() || clearly_ahead || tied_and_earlier {
                lead_id = Some(&c.id);
                best_progress = progress;
                best_time = c.started_at;
            }
        }

        let lead_host = lead_id
            .and_then(|lid| segmented_candidates.iter().find(|c| c.id == lid))
            .map(|c| c.host.as_str())
            .unwrap_or("");

        for c in &candidates {
            if c.sequential {
                c.dyn_max.store(1, Ordering::Release);
                continue;
            }
            let max_useful = if c.total > 0 {
                (c.total / MIN_STEAL_THRESHOLD).max(1) as usize
            } else {
                48
            };
            let is_lead = segmented_candidates.len() <= 1 || lead_id == Some(c.id.as_str());
            let policy = self.effective_policy_for(c.requested, c.total, 1);

            let target = if is_lead {
                policy.max_connections.min(max_useful).max(1)
            } else {
                let same_host = !lead_host.is_empty() && lead_host.eq_ignore_ascii_case(&c.host);
                let secondary_cap = match policy.effective_mode {
                    DownloadPerformanceMode::Eco => 2,
                    _ if same_host => 2,
                    _ => 4,
                };
                secondary_cap
                    .min(policy.max_connections)
                    .min(max_useful)
                    .max(1)
            };
            c.dyn_max.store(target, Ordering::Release);
        }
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
        status_live: &Arc<RwLock<DownloadStatus>>,
        speed_tracker: &Arc<SpeedTracker>,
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
                    .execute_ftp_or_sftp_task(
                        &mut item,
                        &settings,
                        stream_downloaded,
                        total_bytes_live,
                        status_live,
                        speed_tracker,
                        cancel_flag,
                    )
                    .await;
            }
            DownloadProtocol::Torrent => {
                return self
                    .execute_torrent_task(
                        &mut item,
                        &settings,
                        stream_downloaded,
                        total_bytes_live,
                        status_live,
                        speed_tracker,
                        cancel_flag,
                    )
                    .await;
            }
            DownloadProtocol::Media => {
                return self
                    .execute_media_task(
                        &mut item,
                        coordinator,
                        stream_downloaded,
                        total_bytes_live,
                        filename_live,
                        status_live,
                        speed_tracker,
                        dynamic_max_conns,
                        cancel_flag,
                    )
                    .await;
            }
            DownloadProtocol::Http => {}
        }

        self.execute_http_task(
            &mut item,
            &settings,
            coordinator,
            stream_downloaded,
            total_bytes_live,
            filename_live,
            status_live,
            speed_tracker,
            dynamic_max_conns,
            cancel_flag,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_http_task(
        self: &Arc<Self>,
        item: &mut DownloadItem,
        settings: &PortableSettings,
        coordinator: &Arc<SegmentCoordinator>,
        stream_downloaded: &Arc<AtomicI64>,
        total_bytes_live: &Arc<AtomicI64>,
        filename_live: &Arc<RwLock<String>>,
        status_live: &Arc<RwLock<DownloadStatus>>,
        speed_tracker: &Arc<SpeedTracker>,
        dynamic_max_conns: &Arc<AtomicUsize>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let download_id = item.id.clone();
        *status_live.write() = DownloadStatus::Probing;

        let mut headers: HashMap<String, String> = item
            .headers_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();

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

        let handler = self.get_http_handler(proxy.as_ref(), pre_policy.read_timeout_secs)?;

        let original_url_parsed = url::Url::parse(&item.url).ok();
        let mut effective_url = item.url.clone();
        let mut probe_headers = headers;
        let mut probe_cookies = item.cookies_json.clone();

        let is_resuming_pre = !coordinator.snapshot().is_empty()
            && tokio::fs::try_exists(&item.temp_path)
                .await
                .unwrap_or(false);

        if settings.enable_host_resolvers && HostResolverService::can_resolve(&effective_url) {
            if let Some(resolved) = HostResolverService::resolve_detailed(
                handler.client(),
                &effective_url,
                &probe_headers,
                probe_cookies.as_deref(),
            )
            .await
            {
                effective_url = resolved.resolved_url;
                for (k, v) in resolved.additional_headers {
                    probe_headers.insert(k, v);
                }
                if resolved.cookies.is_some() {
                    probe_cookies = resolved.cookies;
                }
                if !is_resuming_pre {
                    if let Some(suggested) = resolved
                        .suggested_filename
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| sanitize_filename(&s))
                    {
                        if is_generic_or_extensionless_name(&item.filename) {
                            let (fp, tp, unique_name) = self
                                .allocate_unique_paths(
                                    &item.save_directory,
                                    &suggested,
                                    Some(&item.id),
                                )
                                .await;
                            item.filename = unique_name.clone();
                            item.final_path = fp.to_string_lossy().into_owned();
                            item.temp_path = tp.to_string_lossy().into_owned();
                            *filename_live.write() = unique_name;
                        }
                    }
                }
                let _ = self
                    .repo
                    .append_log(
                        &download_id,
                        "Info",
                        &format!(
                            "Host resolver ({}) resolved direct URL.",
                            resolved.resolver_name
                        ),
                    )
                    .await;
            }
        }

        if settings.enable_debrid && !settings.debrid_api_key.trim().is_empty() {
            let debrid = DebridService::new(settings.clone());
            if let Ok(Some(unrestricted)) = debrid.unrestrict_link(&effective_url).await {
                effective_url = unrestricted.direct_url;
            }
        }

        if let (Some(orig_u), Ok(eff_u)) = (&original_url_parsed, url::Url::parse(&effective_url)) {
            if !same_origin(orig_u, &eff_u)
                && !crate::protocols::mirror_pool::is_same_google_drive_family(orig_u, &eff_u)
            {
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
                        self.verify_expected_hash(item).await?;
                        tokio::fs::rename(&item.temp_path, &item.final_path).await?;
                        return self
                            .finalize_completed_item(item, settings, status_live)
                            .await;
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
            let generic_name = is_generic_or_extensionless_name(&item.filename)
                || (!item.filename.contains('.') && suggested.contains('.'));
            if generic_name {
                let (fp, tp, unique_name) = self
                    .allocate_unique_paths(&item.save_directory, &suggested, Some(&item.id))
                    .await;
                item.filename = unique_name.clone();
                item.final_path = fp.to_string_lossy().into_owned();
                item.temp_path = tp.to_string_lossy().into_owned();
                *filename_live.write() = unique_name;
            }
        }

        if let Some(total) = probe.total_bytes {
            item.total_bytes = total;
            total_bytes_live.store(total, Ordering::Release);
            let min_reserve = (settings.minimum_free_disk_space_mb.max(0) as u64) * 1024 * 1024;
            if let Ok(avail) = self
                .platform
                .fs()
                .free_disk_space_bytes(Path::new(&item.save_directory))
            {
                let already_have = if is_resuming {
                    coordinator.downloaded_bytes().max(0) as u64
                } else {
                    0
                };
                let remaining_needed = (total.max(0) as u64).saturating_sub(already_have);
                let needed = remaining_needed.saturating_add(min_reserve);
                if avail < needed {
                    return Err(CoreError::InsufficientDiskSpace {
                        required: needed,
                        available: avail,
                    });
                }
            }
        }

        item.supports_ranges = probe.supports_ranges;
        item.etag = probe.etag.or_else(|| item.etag.clone());
        item.last_modified = probe.last_modified.or_else(|| item.last_modified.clone());
        item.mime_type = probe.mime_type.or_else(|| item.mime_type.clone());
        item.status = DownloadStatus::Downloading;
        *status_live.write() = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;

        if item.speed_limit_bps > 0 {
            self.limiter
                .set_download_limit(&download_id, item.speed_limit_bps as u64);
        }

        let queued_count = self
            .repo
            .get_all_summaries()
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
            self.current_backpressure(),
            flush_size,
        )?);

        let live_source = Arc::new(LiveSource::new(
            item.original_url.clone(),
            probe.final_url.clone(),
            download_headers.clone(),
            download_cookies.clone(),
            item.total_bytes,
            item.etag.clone(),
            item.last_modified.clone(),
        )?);

        // Attach LiveSource & final host to ActiveTask for live refresh_url and Lead-File Boost.
        {
            let tasks = self.active_tasks.lock();
            if let Some(t) = tasks.get(&download_id) {
                *t.live_source.write() = Some(Arc::clone(&live_source));
                *t.url_host.write() = live_source.current_host();
            }
        }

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

            {
                let tasks = self.active_tasks.lock();
                if let Some(t) = tasks.get(&download_id) {
                    t.is_segmented_http.store(true, Ordering::Release);
                }
            }
            self.rebalance_lead_file_workers();

            let _ = self
                .repo
                .append_log(
                    &download_id,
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
                let chunk_seed_count = if item.sequential_mode {
                    mode_policy.max_connections.max(2)
                } else {
                    initial_workers
                };
                let init_chunks = SegmentCoordinator::create_initial_chunks(
                    &download_id,
                    item.total_bytes,
                    chunk_seed_count,
                    true,
                    item.sequential_mode,
                );
                self.repo.save_chunks(&download_id, &init_chunks).await?;
                let fresh = Arc::new(SegmentCoordinator::new(init_chunks));
                fresh.set_sequential_mode(item.sequential_mode);
                if let Some(t) = self.active_tasks.lock().get_mut(&download_id) {
                    t.coordinator = Arc::clone(&fresh);
                }
                total_bytes_live.store(item.total_bytes, Ordering::Release);
                fresh
            };

            // Debounced periodic SQLite checkpointer (eliminates per-256KB write storms!).
            let configured_ck_ms = settings.chunk_checkpoint_interval_ms.max(100) as u64;
            let active_count = self.active_tasks.lock().len().max(1);
            let effective_ck_ms = if configured_ck_ms < 500 {
                // Honor small test intervals explicitly configured by integration tests.
                configured_ck_ms
            } else {
                match mode_policy.effective_mode {
                    DownloadPerformanceMode::Heavy24x7 => configured_ck_ms.max(5000),
                    DownloadPerformanceMode::Eco => configured_ck_ms.max(4000),
                    _ if active_count > 1 => configured_ck_ms.max(3000),
                    _ => configured_ck_ms.max(1500),
                }
            };
            let ck_interval = Duration::from_millis(effective_ck_ms);
            let ck_repo = Arc::clone(&self.repo);
            let ck_coord = Arc::clone(&active_coord);
            let ck_cancel = Arc::clone(cancel_flag);
            let ck_id = download_id.clone();
            let ck_done = Arc::new(AtomicBool::new(false));
            let ck_done_bg = Arc::clone(&ck_done);

            let checkpointer = tokio::spawn(async move {
                let mut last_saved_bytes: i64 = -1;
                let mut last_saved_chunks: usize = 0;
                while !ck_done_bg.load(Ordering::Acquire) && !ck_cancel.load(Ordering::Acquire) {
                    tokio::time::sleep(ck_interval).await;
                    if ck_done_bg.load(Ordering::Acquire) || ck_cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let downloaded = ck_coord.downloaded_bytes();
                    let chunks = ck_coord.snapshot();
                    if downloaded == last_saved_bytes && chunks.len() == last_saved_chunks {
                        continue;
                    }
                    if ck_repo.save_chunks(&ck_id, &chunks).await.is_ok() {
                        let _ = ck_repo
                            .update_progress(&ck_id, downloaded, DownloadStatus::Downloading)
                            .await;
                        last_saved_bytes = downloaded;
                        last_saved_chunks = chunks.len();
                    }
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
                .execute_segmented(SegmentedDownloadParams {
                    download_id: download_id.clone(),
                    live_source: Arc::clone(&live_source),
                    mirrors: mirror_pool,
                    dynamic_max_conns: Arc::clone(dynamic_max_conns),
                    initial_workers,
                    max_retries: mode_policy.max_retries,
                    base_retry_delay_ms: settings.base_retry_delay_ms.clamp(100, 5000) as u64,
                    read_stall_timeout: Duration::from_secs(mode_policy.read_timeout_secs.max(15)),
                    auto_reconnect: mode_policy.auto_reconnect,
                    heavy_marathon_mode: mode_policy.effective_mode
                        == DownloadPerformanceMode::Heavy24x7,
                    enable_host_resolvers: settings.enable_host_resolvers,
                    enable_overlap_verify: settings.enable_resume_overlap_verification,
                    coordinator: Arc::clone(&active_coord),
                    writer: Arc::clone(&writer),
                    limiter: Arc::clone(&self.limiter),
                    speed_tracker: Arc::clone(speed_tracker),
                    cancel_flag: Arc::clone(cancel_flag),
                })
                .await;

            ck_done.store(true, Ordering::Release);
            let _ = tokio::time::timeout(Duration::from_millis(500), checkpointer).await;
            dl_res?;

            let final_chunks = active_coord.snapshot();
            self.repo.save_chunks(&download_id, &final_chunks).await?;
            item.downloaded_bytes = item.total_bytes;
        } else {
            let outcome = handler
                .download_single_stream_with_telemetry(
                    &download_id,
                    &probe.final_url,
                    &download_headers,
                    download_cookies.as_deref(),
                    &writer,
                    &self.limiter,
                    cancel_flag,
                    Some(stream_downloaded),
                    Some(total_bytes_live),
                    Duration::from_secs(mode_policy.read_timeout_secs.max(15)),
                    Some(speed_tracker),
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
                let generic_name = is_generic_or_extensionless_name(&item.filename)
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

        *status_live.write() = DownloadStatus::Verifying;
        writer.flush_all().await?;
        self.verify_expected_hash(item).await?;

        writer.finalize(Path::new(&item.final_path)).await?;
        self.finalize_completed_item(item, settings, status_live)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_ftp_or_sftp_task(
        &self,
        item: &mut DownloadItem,
        settings: &PortableSettings,
        stream_downloaded: &Arc<AtomicI64>,
        total_bytes_live: &Arc<AtomicI64>,
        status_live: &Arc<RwLock<DownloadStatus>>,
        speed_tracker: &Arc<SpeedTracker>,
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
            total_bytes_live.store(total, Ordering::Release);
        }
        item.supports_ranges = probe.supports_ranges;
        item.status = DownloadStatus::Downloading;
        *status_live.write() = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;
        self.bump_revision();

        if item.speed_limit_bps > 0 {
            self.limiter
                .set_download_limit(&item.id, item.speed_limit_bps as u64);
        }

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

        let writer = Arc::new(ZeroMergeFileWriter::open(
            PathBuf::from(&item.temp_path),
            None,
            self.platform.fs(),
            self.current_backpressure(),
            settings.buffer_flush_size_ac_bytes.max(65_536) as usize,
        )?);

        // Live 250ms SpeedTracker + 2s SQLite progress observer for FTP/SFTP streams.
        let obs_done = Arc::new(AtomicBool::new(false));
        let obs_done_bg = Arc::clone(&obs_done);
        let obs_counter = Arc::clone(stream_downloaded);
        let obs_speed = Arc::clone(speed_tracker);
        let obs_repo = Arc::clone(&self.repo);
        let obs_id = item.id.clone();
        let obs_cancel = Arc::clone(cancel_flag);
        let observer = tokio::spawn(async move {
            let mut prev_bytes = obs_counter.load(Ordering::Acquire).max(0);
            let mut last_persist = Instant::now();
            while !obs_done_bg.load(Ordering::Acquire) && !obs_cancel.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let cur = obs_counter.load(Ordering::Acquire).max(0);
                let delta = cur.saturating_sub(prev_bytes) as u64;
                if delta > 0 {
                    obs_speed.record_bytes(delta.min(usize::MAX as u64) as usize);
                    prev_bytes = cur;
                }
                if last_persist.elapsed() >= Duration::from_secs(2) && cur > 0 {
                    let _ = obs_repo
                        .update_progress(&obs_id, cur, DownloadStatus::Downloading)
                        .await;
                    last_persist = Instant::now();
                }
            }
        });

        let transfer_res = match item.protocol {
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
                .await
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
                .await
            }
            _ => unreachable!(),
        };

        obs_done.store(true, Ordering::Release);
        observer.abort();
        let _ = observer.await;
        let written = transfer_res?;

        writer.flush_all().await?;
        self.verify_expected_hash(item).await?;
        writer.finalize(Path::new(&item.final_path)).await?;

        item.downloaded_bytes = written;
        if item.total_bytes < 0 {
            item.total_bytes = written;
            total_bytes_live.store(written, Ordering::Release);
        }
        self.finalize_completed_item(item, settings, status_live)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_torrent_task(
        &self,
        item: &mut DownloadItem,
        settings: &PortableSettings,
        stream_downloaded: &Arc<AtomicI64>,
        total_bytes_live: &Arc<AtomicI64>,
        status_live: &Arc<RwLock<DownloadStatus>>,
        speed_tracker: &Arc<SpeedTracker>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let torrent_engine = self.torrent_engine.read().clone().ok_or_else(|| {
            CoreError::Platform("TorrentEngine is not attached to DownloadEngine".into())
        })?;

        let selected: Option<Vec<usize>> = item
            .torrent_selected_files_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());

        let ratio_limit = item.share_ratio_limit.filter(|&r| r > 0.0 && r.is_finite());

        let handle = torrent_engine
            .start_download(
                &item.url,
                Some(PathBuf::from(&item.save_directory)),
                selected,
                ratio_limit,
            )
            .await?;

        item.torrent_info_hash = Some(handle.info_hash().as_string());
        item.status = DownloadStatus::Downloading;
        *status_live.write() = DownloadStatus::Downloading;
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;
        self.bump_revision();

        let mut last_bytes: u64 = 0;
        let mut last_up_bytes: u64 = 0;
        let mut last_tick = Instant::now();
        let mut last_db_persist = Instant::now();
        let mut is_seeding = false;

        loop {
            if cancel_flag.load(Ordering::Acquire) {
                let _ = torrent_engine.pause(&handle).await;
                return Err(CoreError::Canceled);
            }
            let st = handle.stats();
            let dt = last_tick.elapsed().as_secs_f64();
            if dt >= 0.4 {
                if is_seeding {
                    let delta_up = st.uploaded_bytes.saturating_sub(last_up_bytes);
                    let up_speed = (delta_up as f64) / dt;
                    speed_tracker.set_external_telemetry(up_speed, None);
                    last_up_bytes = st.uploaded_bytes;
                } else {
                    let delta = st.progress_bytes.saturating_sub(last_bytes);
                    let speed = (delta as f64) / dt;
                    let eta = if st.total_bytes > st.progress_bytes && speed > 1.0 {
                        Some(Duration::from_secs_f64(
                            ((st.total_bytes - st.progress_bytes) as f64) / speed,
                        ))
                    } else {
                        None
                    };
                    speed_tracker.set_external_telemetry(speed, eta);
                    last_bytes = st.progress_bytes;
                }
                last_tick = Instant::now();
            }

            stream_downloaded.store(st.progress_bytes as i64, Ordering::Release);
            if st.total_bytes > 0 {
                item.total_bytes = st.total_bytes as i64;
                total_bytes_live.store(item.total_bytes, Ordering::Release);
            }

            if !is_seeding
                && last_db_persist.elapsed() >= Duration::from_secs(2)
                && st.progress_bytes > 0
            {
                let _ = self
                    .repo
                    .update_progress(
                        &item.id,
                        st.progress_bytes as i64,
                        DownloadStatus::Downloading,
                    )
                    .await;
                last_db_persist = Instant::now();
            }

            if st.finished {
                item.downloaded_bytes = st.progress_bytes as i64;
                item.total_bytes = st.total_bytes.max(st.progress_bytes) as i64;
                total_bytes_live.store(item.total_bytes, Ordering::Release);

                if let Some(limit) = ratio_limit {
                    if !crate::torrent::engine::should_stop_for_share_ratio(
                        st.progress_bytes,
                        st.uploaded_bytes,
                        Some(limit),
                    ) {
                        if !is_seeding {
                            is_seeding = true;
                            last_up_bytes = st.uploaded_bytes;
                            item.status = DownloadStatus::Seeding;
                            *status_live.write() = DownloadStatus::Seeding;
                            item.updated_at = Utc::now();
                            let _ = self.repo.upsert(item).await;
                            let _ = self
                                .repo
                                .append_log(
                                    &item.id,
                                    "Info",
                                    &format!(
                                        "Torrent finished; seeding until share ratio {limit:.2}"
                                    ),
                                )
                                .await;
                            self.bump_revision();
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                }

                let _ = torrent_engine.pause(&handle).await;
                return self
                    .finalize_completed_item(item, settings, status_live)
                    .await;
            }
            if matches!(st.state, librqbit::TorrentStatsState::Error) {
                return Err(CoreError::Internal(
                    st.error.unwrap_or_else(|| "torrent download error".into()),
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_media_task(
        self: &Arc<Self>,
        item: &mut DownloadItem,
        coordinator: &Arc<SegmentCoordinator>,
        stream_downloaded: &Arc<AtomicI64>,
        total_bytes_live: &Arc<AtomicI64>,
        filename_live: &Arc<RwLock<String>>,
        status_live: &Arc<RwLock<DownloadStatus>>,
        speed_tracker: &Arc<SpeedTracker>,
        dynamic_max_conns: &Arc<AtomicUsize>,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let settings = self.settings.read().clone();
        let raw_format_id = item.media_format_id.as_deref().unwrap_or("").to_string();

        // Hybrid Direct-Media Offload: direct progressive .mp4/.mkv/.mp3/etc. URLs bypass
        // single-process yt-dlp and run on the multi-segment Rust HTTP engine (up to 48 connections)!
        if is_direct_progressive_media_candidate(&item.url, &raw_format_id) {
            let proxy: Option<ProxyConfig> = item
                .proxy_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok());
            if let Ok(probe_handler) = self.get_http_handler(proxy.as_ref(), 15) {
                let hdrs: HashMap<String, String> = item
                    .headers_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_default();
                if let Ok(probe) = probe_handler
                    .probe(&item.url, &hdrs, item.cookies_json.as_deref())
                    .await
                {
                    let mime_lower = probe
                        .mime_type
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let is_binary_media = !mime_lower.contains("text/html")
                        && !mime_lower.contains("mpegurl")
                        && !mime_lower.contains("dash+xml");
                    if is_binary_media {
                        crate::ActivityLog::record(
                            "INFO",
                            "Media",
                            &format!(
                                "Direct progressive media detected for {}; offloading to Rust multi-segment HTTP engine",
                                item.id
                            ),
                        );
                        let _ = self
                            .repo
                            .append_log(
                                &item.id,
                                "Info",
                                "Direct progressive media detected; offloading to multi-segment Rust HTTP engine.",
                            )
                            .await;
                        item.protocol = DownloadProtocol::Http;
                        item.updated_at = Utc::now();
                        let _ = self.repo.upsert(item).await;
                        return self
                            .execute_http_task(
                                item,
                                &settings,
                                coordinator,
                                stream_downloaded,
                                total_bytes_live,
                                filename_live,
                                status_live,
                                speed_tracker,
                                dynamic_max_conns,
                                cancel_flag,
                            )
                            .await;
                    }
                }
            }
        }

        let media_engine = self.media_engine.read().clone().ok_or_else(|| {
            CoreError::Platform("YtDlpMediaEngine is not attached to DownloadEngine".into())
        })?;

        tokio::fs::create_dir_all(&item.save_directory).await?;

        item.status = DownloadStatus::Downloading;
        *status_live.write() = DownloadStatus::Downloading;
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

        let policy = self.effective_policy_for(item.max_connections.clamp(1, 48) as usize, -1, 1);
        let concurrent_fragments: u8 = match policy.effective_mode {
            DownloadPerformanceMode::Eco => 2,
            DownloadPerformanceMode::Heavy24x7 => 6,
            DownloadPerformanceMode::Turbo => 16,
            DownloadPerformanceMode::Balance | DownloadPerformanceMode::Auto => 8,
        };

        crate::ActivityLog::record(
            "INFO",
            "Media",
            &format!(
                "yt-dlp start {} mode={:?} fragments={} format='{}' url={}",
                item.id, policy.effective_mode, concurrent_fragments, raw_format_id, item.url
            ),
        );

        let generic_name = is_generic_or_extensionless_name(&item.filename);
        let has_real_ext = Path::new(&item.filename)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| !e.is_empty() && !e.eq_ignore_ascii_case("bin"));
        let output_template = if has_real_ext && !generic_name {
            item.final_path.clone()
        } else if !item.filename.trim().is_empty()
            && !generic_name
            && !item.filename.eq_ignore_ascii_case("Media Stream")
        {
            let stem = Path::new(&item.filename)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&item.filename);
            Path::new(&item.save_directory)
                .join(format!("{}.%(ext)s", sanitize_filename(stem)))
                .to_string_lossy()
                .into_owned()
        } else {
            Path::new(&item.save_directory)
                .join("%(title)s.%(ext)s")
                .to_string_lossy()
                .into_owned()
        };

        // Monotonic multi-stream progress tracking (so DASH video + audio streams never jump
        // backwards from 100% -> 0% when yt-dlp starts downloading the second stream).
        let completed_streams_bytes = Arc::new(AtomicI64::new(0));
        let current_stream_max = Arc::new(AtomicI64::new(0));
        let last_db_persist = Arc::new(Mutex::new(Instant::now()));

        let dl_counter = Arc::clone(stream_downloaded);
        let tot_counter = Arc::clone(total_bytes_live);
        let speed_ref = Arc::clone(speed_tracker);
        let comp_prog = Arc::clone(&completed_streams_bytes);
        let cur_max_prog = Arc::clone(&current_stream_max);
        let persist_guard = Arc::clone(&last_db_persist);
        let repo_prog = Arc::clone(&self.repo);
        let id_prog = item.id.clone();

        let comp_dest = Arc::clone(&completed_streams_bytes);
        let cur_max_dest = Arc::clone(&current_stream_max);
        let fname_updater = Arc::clone(filename_live);

        let outcome = media_engine
            .download_media_detailed_with_fragments(
                &item.url,
                &raw_format_id,
                &output_template,
                item.cookies_json.as_deref(),
                referer,
                user_agent,
                Some(concurrent_fragments),
                Some(Arc::clone(cancel_flag)),
                move |upd| {
                    speed_ref.set_external_telemetry(upd.speed_bps, upd.eta);
                    if upd.total_bytes > 0 {
                        let base = comp_prog.load(Ordering::Acquire);
                        let current_done =
                            ((upd.percent / 100.0) * (upd.total_bytes as f64)).round() as i64;
                        cur_max_prog.fetch_max(upd.total_bytes, Ordering::AcqRel);
                        let total_monotonic = base.saturating_add(upd.total_bytes);
                        let done_monotonic = base.saturating_add(current_done);
                        tot_counter.fetch_max(total_monotonic, Ordering::AcqRel);
                        dl_counter.fetch_max(done_monotonic, Ordering::AcqRel);

                        let should_persist = {
                            let mut last = persist_guard.lock();
                            if last.elapsed() >= Duration::from_millis(1500) || upd.percent >= 99.9
                            {
                                *last = Instant::now();
                                true
                            } else {
                                false
                            }
                        };
                        if should_persist {
                            let repo_c = Arc::clone(&repo_prog);
                            let id_c = id_prog.clone();
                            tokio::spawn(async move {
                                let _ = repo_c
                                    .update_progress(
                                        &id_c,
                                        done_monotonic,
                                        DownloadStatus::Downloading,
                                    )
                                    .await;
                            });
                        }
                    }
                },
                move |dest_path| {
                    let prev_stream = cur_max_dest.swap(0, Ordering::AcqRel);
                    if prev_stream > 0 {
                        comp_dest.fetch_add(prev_stream, Ordering::AcqRel);
                    }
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

        let mut resolved_file: Option<PathBuf> = outcome.final_path.filter(|p| p.is_file());
        if resolved_file.is_none() {
            let direct = PathBuf::from(&item.final_path);
            if direct.is_file() {
                resolved_file = Some(direct);
            } else {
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
        self.finalize_completed_item(item, &settings, status_live)
            .await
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
        status_live: &Arc<RwLock<DownloadStatus>>,
    ) -> Result<()> {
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
                *status_live.write() = DownloadStatus::PostProcessing;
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
        *status_live.write() = DownloadStatus::Completed;
        item.completed_at = Some(Utc::now());
        item.updated_at = Utc::now();
        self.repo.upsert(item).await?;
        self.bump_revision();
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

fn is_transient_network_error(err: &CoreError) -> bool {
    match err {
        CoreError::Io(_) => true,
        CoreError::Http { status: None, .. } => true,
        CoreError::Http {
            status: Some(code), ..
        } => matches!(code, 429 | 502 | 503 | 504 | 509),
        _ => false,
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
