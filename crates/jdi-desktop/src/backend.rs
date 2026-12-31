use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use jdi_core::automation::categorization::CategorizationService;
use jdi_core::automation::post_processor::{PostProcessor, TokioProcessRunner};
use jdi_core::automation::queue_manager::QueueManager;
use jdi_core::automation::scheduler::SchedulerService;
use jdi_core::eco::eco_power::EcoPowerService;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::engine::preview_server::PreviewHandle;
use jdi_core::engine::remote_zip::RemoteZipService;
use jdi_core::media::converter::MediaConverterService;
use jdi_core::media::updater::MediaToolUpdaterService;
use jdi_core::media::yt_dlp::YtDlpMediaEngine;
use jdi_core::models::{
    CategoryRule, DownloadItem, DownloadLogEntry, DownloadQueue, PortableSettings,
};
use jdi_core::settings_store::PortableSettingsStore;
use jdi_core::torrent::engine::TorrentEngine;
use jdi_core::traits::{
    CategoryRuleRepository, DownloadRepository, PlatformServices, QueueRepository,
};
use jdi_core::updates::github_updater::GitHubAppUpdater;
use jdi_core::Result;
use jdi_data::{
    SqliteCategoryRuleRepository, SqliteDatabase, SqliteDownloadRepository, SqliteQueueRepository,
};
use jdi_platform::browser_installer::NativeMessagingInstaller;
use jdi_platform::paths::AppPaths;
use jdi_platform::OsPlatformServices;
use jdi_web::ipc_server::LocalIpcBridgeServer;
use jdi_web::remote_server::RemoteWebHostService;
use tokio::sync::Mutex as AsyncMutex;

pub struct DesktopBackend {
    pub paths: Arc<AppPaths>,
    pub platform: Arc<OsPlatformServices>,
    pub db: SqliteDatabase,
    pub download_repo: Arc<SqliteDownloadRepository>,
    pub queue_repo: Arc<SqliteQueueRepository>,
    pub category_repo: Arc<SqliteCategoryRuleRepository>,
    pub settings_store: Arc<PortableSettingsStore>,
    pub engine: Arc<DownloadEngine>,
    pub categorizer: Arc<CategorizationService>,
    pub queue_manager: Arc<QueueManager>,
    pub scheduler: Arc<SchedulerService>,
    pub eco_power: Arc<EcoPowerService>,
    pub post_processor: Arc<PostProcessor>,
    pub media_engine: Arc<YtDlpMediaEngine>,
    pub media_converter: Arc<MediaConverterService>,
    pub tool_updater: Arc<MediaToolUpdaterService>,
    pub app_updater: Arc<GitHubAppUpdater>,
    pub browser_installer: Arc<NativeMessagingInstaller>,
    pub ipc_bridge: Arc<LocalIpcBridgeServer>,
    pub remote_web: Arc<RemoteWebHostService>,
    pub remote_zip: Arc<RemoteZipService>,
    pub torrent_engine: AsyncMutex<Option<Arc<TorrentEngine>>>,
    pub active_preview: AsyncMutex<Option<PreviewHandle>>,
    remote_web_config: AsyncMutex<(bool, String, u16, String)>,
}

impl std::fmt::Debug for DesktopBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopBackend")
            .field("base_dir", &self.paths.base_dir())
            .finish()
    }
}

impl DesktopBackend {
    pub async fn initialize(paths: AppPaths) -> Result<(Arc<Self>, PortableSettings)> {
        Self::initialize_with_ipc(paths, jdi_platform::ipc::DEFAULT_PIPE_NAME, None).await
    }

    pub async fn initialize_with_ipc(
        paths: AppPaths,
        ipc_endpoint: &str,
        loopback_port: Option<u16>,
    ) -> Result<(Arc<Self>, PortableSettings)> {
        let paths = Arc::new(paths);
        let platform = Arc::new(OsPlatformServices::new(paths.base_dir().to_path_buf()));
        let platform_dyn: Arc<dyn PlatformServices> = platform.clone();

        let settings_store = Arc::new(PortableSettingsStore::new(
            paths.config_file(),
            platform.secrets(),
        ));
        let settings = settings_store.load().await.unwrap_or_default();

        let db = SqliteDatabase::open(&paths.database_file())?;
        db.migrate().await?;

        let download_repo = Arc::new(SqliteDownloadRepository::with_secrets(
            db.clone(),
            platform.secrets(),
        ));
        let queue_repo = Arc::new(SqliteQueueRepository::new(db.clone()));
        let category_repo = Arc::new(SqliteCategoryRuleRepository::new(db.clone()));

        let dl_repo_dyn: Arc<dyn DownloadRepository> = download_repo.clone();
        let queue_repo_dyn: Arc<dyn QueueRepository> = queue_repo.clone();
        let cat_repo_dyn: Arc<dyn CategoryRuleRepository> = category_repo.clone();

        let engine = Arc::new(DownloadEngine::new(
            dl_repo_dyn.clone(),
            platform_dyn.clone(),
            settings.clone(),
        ));

        let tool_updater = Arc::new(MediaToolUpdaterService::new(paths.bin_dir()));

        // Always pass the managed bin/ffmpeg path + install_dir + tool_updater so YtDlpMediaEngine
        // resolves tools across bin/ + install_dir + PATH and auto-bootstraps missing tools seamlessly.
        let ffmpeg_managed = Some(paths.ffmpeg_path());
        let media_engine = Arc::new(YtDlpMediaEngine::with_updater(
            paths.yt_dlp_path(),
            ffmpeg_managed.clone(),
            Some(paths.install_dir().to_path_buf()),
            paths.base_dir().join("tmp"),
            tool_updater.clone(),
        ));
        let media_converter = Arc::new(MediaConverterService::new(ffmpeg_managed.clone()));
        let post_processor = Arc::new(PostProcessor::with_hooks(
            Arc::new(TokioProcessRunner),
            None,
            ffmpeg_managed,
        ));
        engine.set_media_engine(media_engine.clone());
        engine.set_post_processor(post_processor.clone());
        engine.initialize().await?;

        let categorizer = Arc::new(CategorizationService::new(
            cat_repo_dyn,
            Some(settings.clone()),
        ));
        let queue_manager = Arc::new(QueueManager::new(
            queue_repo_dyn,
            dl_repo_dyn.clone(),
            engine.clone(),
        ));
        let scheduler = Arc::new(SchedulerService::new(
            queue_manager.clone(),
            dl_repo_dyn.clone(),
            Duration::from_secs(3),
        ));
        scheduler.start();

        let eco_power = Arc::new(EcoPowerService::new(platform.power(), settings.clone()));
        engine.set_eco_power(eco_power.clone());
        let app_updater = Arc::new(GitHubAppUpdater::new(
            env!("CARGO_PKG_VERSION"),
            paths.install_dir().to_path_buf(),
        ));
        let browser_installer = Arc::new(NativeMessagingInstaller::new(
            paths.install_dir().to_path_buf(),
            paths.base_dir().to_path_buf(),
        ));

        let ipc_bridge = Arc::new(LocalIpcBridgeServer::new(
            engine.clone(),
            categorizer.clone(),
            settings.clone(),
            ipc_endpoint,
            loopback_port,
        ));
        ipc_bridge.set_queue_repo(queue_repo.clone());
        if let Err(e) = ipc_bridge.start().await {
            tracing::warn!(error = %e, "Failed to start local IPC browser bridge");
        }

        let remote_web = Arc::new(RemoteWebHostService::new(
            engine.clone(),
            dl_repo_dyn,
            categorizer.clone(),
            eco_power.clone(),
            settings.clone(),
        ));
        if settings.remote_web_api_enabled && !settings.remote_web_api_key.trim().is_empty() {
            let _ = remote_web
                .start(
                    &settings.remote_web_api_bind_address,
                    settings.remote_web_api_port,
                    &settings.remote_web_api_key,
                )
                .await;
        }

        let backend = Arc::new(Self {
            paths,
            platform,
            db,
            download_repo,
            queue_repo,
            category_repo,
            settings_store,
            engine,
            categorizer,
            queue_manager,
            scheduler,
            eco_power,
            post_processor,
            media_engine,
            media_converter,
            tool_updater,
            app_updater,
            browser_installer,
            ipc_bridge,
            remote_web,
            remote_zip: Arc::new(RemoteZipService::new()),
            torrent_engine: AsyncMutex::new(None),
            active_preview: AsyncMutex::new(None),
            remote_web_config: AsyncMutex::new((
                settings.remote_web_api_enabled,
                settings.remote_web_api_bind_address.clone(),
                settings.remote_web_api_port,
                settings.remote_web_api_key.clone(),
            )),
        });

        Ok((backend, settings))
    }

    pub async fn ensure_torrent_engine(
        &self,
        settings: &PortableSettings,
    ) -> Result<Arc<TorrentEngine>> {
        let mut guard = self.torrent_engine.lock().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(Arc::clone(existing));
        }
        let te = Arc::new(
            TorrentEngine::new(
                PathBuf::from(&settings.default_download_directory),
                self.paths.torrent_cache_dir(),
                0,
                settings.global_speed_limit_bps.max(0) as u64,
            )
            .await?,
        );
        self.engine.set_torrent_engine(Arc::clone(&te));
        *guard = Some(Arc::clone(&te));
        Ok(te)
    }

    pub async fn ensure_torrent_ready_for_url(
        &self,
        url: &str,
        settings: &PortableSettings,
    ) -> Result<()> {
        let lower = url.trim().to_ascii_lowercase();
        if lower.starts_with("magnet:") || lower.ends_with(".torrent") {
            let _ = self.ensure_torrent_engine(settings).await?;
        }
        Ok(())
    }

    pub async fn ensure_torrent_ready_for_item(
        &self,
        download_id: &str,
        settings: &PortableSettings,
    ) -> Result<()> {
        if let Ok(Some(item)) = self.download_repo.get_by_id(download_id).await {
            if item.protocol == jdi_core::models::DownloadProtocol::Torrent {
                let _ = self.ensure_torrent_engine(settings).await?;
            }
        }
        Ok(())
    }

    pub async fn apply_settings(&self, settings: &PortableSettings) -> Result<()> {
        self.settings_store.save(settings).await?;
        self.eco_power.update_settings(settings.clone());
        self.engine.update_settings(settings.clone());
        self.ipc_bridge.update_settings(settings.clone());
        self.remote_web.update_settings(settings.clone());

        let autostart_exe = {
            #[cfg(target_os = "linux")]
            {
                std::env::var_os("APPIMAGE")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| std::env::current_exe().ok())
            }
            #[cfg(not(target_os = "linux"))]
            {
                std::env::current_exe().ok()
            }
        };
        if let Some(exe) = autostart_exe {
            let start_with_os = settings.start_with_windows;
            let _ = tokio::task::spawn_blocking(move || {
                let _ = jdi_platform::os_integration::set_autostart(start_with_os, &exe);
            })
            .await;
        }

        let desired_web = (
            settings.remote_web_api_enabled,
            settings.remote_web_api_bind_address.clone(),
            settings.remote_web_api_port,
            settings.remote_web_api_key.clone(),
        );
        let mut prev_web = self.remote_web_config.lock().await;
        if *prev_web != desired_web {
            if self.remote_web.is_running().await {
                self.remote_web.stop().await;
            }
            if settings.remote_web_api_enabled && !settings.remote_web_api_key.trim().is_empty() {
                let _ = self
                    .remote_web
                    .start(
                        &settings.remote_web_api_bind_address,
                        settings.remote_web_api_port,
                        &settings.remote_web_api_key,
                    )
                    .await;
            }
            *prev_web = desired_web;
        }
        Ok(())
    }

    pub async fn load_downloads(&self) -> Vec<DownloadItem> {
        self.download_repo
            .get_all_summaries()
            .await
            .unwrap_or_default()
    }

    pub async fn load_queues(&self) -> Vec<DownloadQueue> {
        self.queue_repo.get_all().await.unwrap_or_default()
    }

    pub async fn load_category_rules(&self) -> Vec<CategoryRule> {
        self.category_repo.get_all().await.unwrap_or_default()
    }

    pub async fn load_logs(&self, download_id: &str) -> Vec<DownloadLogEntry> {
        self.download_repo
            .get_logs(download_id, 150)
            .await
            .unwrap_or_default()
    }

    pub async fn load_chunks(&self, download_id: &str) -> Vec<jdi_core::models::ChunkSnapshot> {
        self.download_repo
            .get_chunks(download_id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|c| jdi_core::models::ChunkSnapshot {
                chunk_index: c.chunk_index,
                start_offset: c.start_offset,
                end_offset: c.end_offset,
                current_offset: c.current_offset,
                state: c.state,
            })
            .collect()
    }

    pub async fn shutdown(&self) {
        let _ = tokio::time::timeout(Duration::from_millis(250), self.scheduler.stop()).await;
        // Gracefully pause active transfers concurrently so sparse writers flush and final checkpoints persist.
        let _ = tokio::time::timeout(Duration::from_millis(2500), self.engine.pause_all()).await;
        let _ = tokio::time::timeout(Duration::from_millis(400), self.ipc_bridge.stop()).await;
        let _ = tokio::time::timeout(Duration::from_millis(250), self.remote_web.stop()).await;
        if let Ok(mut guard) =
            tokio::time::timeout(Duration::from_millis(150), self.active_preview.lock()).await
        {
            if let Some(preview) = guard.take() {
                let _ = tokio::time::timeout(Duration::from_millis(200), preview.shutdown()).await;
            }
        }
        if let Ok(guard) =
            tokio::time::timeout(Duration::from_millis(200), self.torrent_engine.lock()).await
        {
            if let Some(te) = guard.as_ref() {
                let _ = tokio::time::timeout(Duration::from_millis(350), te.shutdown()).await;
            }
        }
        let _ = tokio::time::timeout(
            Duration::from_millis(300),
            self.download_repo.checkpoint_wal(),
        )
        .await;
    }
}
