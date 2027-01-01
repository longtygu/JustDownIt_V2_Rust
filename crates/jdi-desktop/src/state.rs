use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use iced::{window, Element, Size, Subscription, Task, Theme};
use jdi_core::automation::batch_expander::BatchUrlExpander;
use jdi_core::automation::queue_manager::QueueCompletedEvent;
use jdi_core::eco::clipboard::ClipboardUrlParser;
use jdi_core::engine::preview_server::HttpPartPreviewServer;
use jdi_core::engine::remote_zip::RemoteZipEntry;
use jdi_core::media::converter::{
    plan_shrink, MediaConvertRequest, MediaProbeSummary, ShrinkPlan, ShrinkPreset,
};
use jdi_core::media::parser::MediaInfo;
use jdi_core::media::sponsorblock::SponsorBlockMode;
use jdi_core::media::updater::{
    ManagedToolId, ManagedToolInfo, ToolDownloadProgress, ToolTransferStage,
};
use jdi_core::models::{
    AuthType, CategoryRule, CategoryRuleType, ChunkSnapshot, CustomPostProcessRule, DownloadItem,
    DownloadLogEntry, DownloadPerformanceMode, DownloadProgressSnapshot, DownloadProtocol,
    DownloadQueue, DownloadRequest, DownloadStatus, HashAlgorithmType, PortableSettings,
    PostCompletionAction, PostProcessActionType, ProxyConfig, ProxyType, SiteRule,
};
use jdi_core::torrent::engine::{TorrentFileFilter, TorrentMetadata};
use jdi_core::traits::{CategoryRuleRepository, DownloadRepository, QueueRepository};
use jdi_core::updates::github_updater::{
    AppUpdateInfo, UpdateDownloadProgress, UpdateTransferStage,
};
use jdi_core::ActivityLog;
use jdi_platform::browser_installer::{
    ensure_extension_directory_synchronized, BrowserAutoInstallResult, DetectedBrowserInfo,
    DEFAULT_DETERMINISTIC_EXTENSION_ID,
};
use jdi_platform::paths::AppPaths;
use jdi_platform::telemetry::{AppResourceSnapshot, AppTelemetrySampler, SystemHardwareInfo};
use jdi_web::ipc_contracts::{BrowserDownloadInterceptedEvent, BrowserMediaDownloadRequestedEvent};
use tokio::sync::broadcast;

use crate::backend::DesktopBackend;
use crate::i18n::{Language, Localization};
use crate::theme::importer::ExternalThemeImporter;
use crate::theme::{
    set_active_font_family, with_alpha, AppearancePalette, AppearancePaletteBuilder, GlassMaterial,
    BUILT_IN_PRESETS,
};
use crate::tray::{TrayAction, TrayController};
use crate::views;
use crate::widgets::speed_graph::ChartStyle;

const MAX_SPEED_SAMPLES: usize = 60;
pub const LEGAL_NOTICE_VERSION: &str = "1.0";

// Lock-free cursor & wheel scroll tracking inside `event::listen_with` so moving the mouse or
// scrolling the wheel NEVER dispatches per-pixel Iced messages or triggers full-window CPU repaints.
static LAST_CURSOR_BITS: AtomicU64 = AtomicU64::new(0);
static HAS_CURSOR_POS: AtomicBool = AtomicBool::new(false);
static LAST_WHEEL_EPOCH_MS: AtomicU64 = AtomicU64::new(0);

fn monotonic_epoch() -> &'static Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now)
}

pub fn record_cursor_position(pos: iced::Point) {
    let packed = ((pos.x.to_bits() as u64) << 32) | (pos.y.to_bits() as u64);
    LAST_CURSOR_BITS.store(packed, Ordering::Relaxed);
    HAS_CURSOR_POS.store(true, Ordering::Relaxed);
}

pub fn last_cursor_position() -> Option<iced::Point> {
    if !HAS_CURSOR_POS.load(Ordering::Relaxed) {
        return None;
    }
    let packed = LAST_CURSOR_BITS.load(Ordering::Relaxed);
    let x = f32::from_bits((packed >> 32) as u32);
    let y = f32::from_bits((packed & 0xFFFF_FFFF) as u32);
    Some(iced::Point::new(x, y))
}

pub fn record_wheel_scroll() {
    let ms = monotonic_epoch().elapsed().as_millis().max(1) as u64;
    LAST_WHEEL_EPOCH_MS.store(ms, Ordering::Relaxed);
}

pub fn is_wheel_scrolling_recently(window_ms: u64) -> bool {
    let last = LAST_WHEEL_EPOCH_MS.load(Ordering::Relaxed);
    if last == 0 {
        return false;
    }
    let now = monotonic_epoch().elapsed().as_millis() as u64;
    now.saturating_sub(last) < window_ms
}

#[derive(Debug, Clone)]
pub struct ModeToastState {
    pub mode: DownloadPerformanceMode,
    pub shown_at: std::time::Instant,
    pub duration_ms: u32,
}

impl ModeToastState {
    pub fn elapsed_ms(&self) -> f32 {
        self.shown_at.elapsed().as_secs_f32() * 1000.0
    }

    pub fn is_expired(&self) -> bool {
        self.elapsed_ms() >= self.duration_ms as f32
    }

    pub fn remaining_fraction(&self) -> f32 {
        let total = (self.duration_ms as f32).max(500.0);
        (1.0 - self.elapsed_ms() / total).clamp(0.0, 1.0)
    }

    /// Returns 0.0..1.0 animation intensity (ease-in first 220ms, steady, ease-out last 240ms).
    pub fn visibility_t(&self) -> f32 {
        let elapsed = self.elapsed_ms();
        let total = (self.duration_ms as f32).max(500.0);
        if elapsed < 220.0 {
            crate::theme::ease_out_cubic(elapsed / 220.0)
        } else if elapsed > total - 240.0 {
            let rem = (total - elapsed).max(0.0);
            crate::theme::ease_out_cubic(rem / 240.0)
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegalDocTab {
    Disclaimer,
    ApacheLicense,
    Privacy,
    ThirdPartyNotice,
}

#[derive(Debug, Clone)]
pub struct BootConfig {
    pub paths: AppPaths,
    pub initial_settings: PortableSettings,
    pub start_minimized: bool,
    pub initial_urls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum WindowKind {
    Main,
    AddDownload,
    BatchDownload,
    MediaDownload,
    MediaConverter,
    TorrentSelection,
    BrowserDownloadPopup,
    RemoteZipPicker,
    RefreshAddress(String),
    TaskDetails(String),
    QueueManager,
    CategoryRules,
    Settings,
    AppUpdate,
    Donate,
    LegalNotice,
    PowerCountdown,
    MiniWidget,
    DropZone,
}

#[derive(Debug, Clone)]
pub struct ToolTransferUiState {
    pub tool_id: ManagedToolId,
    pub progress: ToolDownloadProgress,
    pub speed_history: VecDeque<f64>,
}

impl ToolTransferUiState {
    pub const MAX_SAMPLES: usize = 42;

    pub fn new(tool_id: ManagedToolId, initial: ToolDownloadProgress) -> Self {
        let mut speed_history = VecDeque::with_capacity(Self::MAX_SAMPLES);
        speed_history.push_back(initial.speed_bps.max(0.0));
        Self {
            tool_id,
            progress: initial,
            speed_history,
        }
    }

    pub fn update(&mut self, next: ToolDownloadProgress) {
        self.progress = next;
        if self.speed_history.len() >= Self::MAX_SAMPLES {
            self.speed_history.pop_front();
        }
        self.speed_history
            .push_back(self.progress.speed_bps.max(0.0));
    }

    pub fn speed_samples(&self) -> Vec<f64> {
        self.speed_history.iter().copied().collect()
    }
}

#[derive(Debug, Clone)]
pub struct DownloadContextMenu {
    pub download_id: String,
    pub position: iced::Point,
    pub opened_at: std::time::Instant,
}

#[derive(Debug, Clone, Default)]
pub struct TaskDetailsInspectState {
    pub download_id: String,
    pub sha256_computing: bool,
    pub sha256_result: Option<std::result::Result<String, String>>,
    pub virus_scanning: bool,
    pub virus_result: Option<std::result::Result<(bool, String), String>>,
    pub image_preview: Option<iced::widget::image::Handle>,
    pub text_preview: Option<String>,
    pub file_exists: bool,
    pub actual_disk_bytes: Option<u64>,
    pub preview_loaded: bool,
}

pub fn performance_mode_index(mode: DownloadPerformanceMode) -> usize {
    match mode {
        DownloadPerformanceMode::Eco => 0,
        DownloadPerformanceMode::Balance => 1,
        DownloadPerformanceMode::Turbo => 2,
        DownloadPerformanceMode::Heavy24x7 => 3,
        DownloadPerformanceMode::Auto => 4,
    }
}

#[derive(Debug, Clone)]
pub struct AppUpdateUiState {
    pub stage: UpdateTransferStage,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: f64,
    pub eta_seconds: Option<u64>,
    pub status_message: String,
    pub downloaded_path: Option<PathBuf>,
    pub sha256_verified: bool,
    pub speed_samples: Vec<f64>,
    pub logs: Vec<String>,
}

impl Default for AppUpdateUiState {
    fn default() -> Self {
        Self {
            stage: UpdateTransferStage::Idle,
            downloaded_bytes: 0,
            total_bytes: 0,
            speed_bps: 0.0,
            eta_seconds: None,
            status_message: String::new(),
            downloaded_path: None,
            sha256_verified: false,
            speed_samples: Vec::new(),
            logs: Vec::new(),
        }
    }
}

impl AppUpdateUiState {
    pub fn progress_fraction(&self) -> f32 {
        match self.stage {
            UpdateTransferStage::Completed | UpdateTransferStage::VerifyingSha256 => 1.0,
            _ if self.total_bytes > 0 => {
                (self.downloaded_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }

    pub fn push_speed_sample(&mut self, bps: f64) {
        self.speed_samples.push(bps.max(0.0));
        if self.speed_samples.len() > 64 {
            let excess = self.speed_samples.len() - 64;
            self.speed_samples.drain(0..excess);
        }
    }

    pub fn push_log(&mut self, entry: impl Into<String>) {
        self.logs.push(entry.into());
        if self.logs.len() > 40 {
            let excess = self.logs.len() - 40;
            self.logs.drain(0..excess);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarFilter {
    All,
    Active,
    Paused,
    Completed,
    Failed,
    Queued,
    Category(CategoryKind),
    MediaAll,
    TorrentAll,
    TorrentSeeding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryKind {
    Video,
    Audio,
    Documents,
    Archives,
    Programs,
    General,
}

impl CategoryKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Documents => "Documents",
            Self::Archives => "Archives",
            Self::Programs => "Programs",
            Self::General => "General",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Overview,
    Segments,
    Logs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Appearance,
    Downloads,
    PostProcessing,
    Integrations,
    Updates,
    Diagnostics,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticsSubTab {
    Performance,
    StorageLogs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeCategoryFilter {
    All,
    OsSkin,
    Style,
}

#[derive(Debug, Clone, Default)]
pub struct SidebarCounts {
    pub all: usize,
    pub active: usize,
    pub paused: usize,
    pub completed: usize,
    pub failed: usize,
    pub queued: usize,
    pub video: usize,
    pub audio: usize,
    pub documents: usize,
    pub archives: usize,
    pub programs: usize,
    pub general: usize,
    pub media_all: usize,
    pub torrent_all: usize,
    pub torrent_seeding: usize,
}

#[derive(Debug, Clone, Default)]
pub struct AddDownloadForm {
    pub url: String,
    pub filename: String,
    pub save_dir: String,
    pub queue_id: String,
    pub max_connections: String,
    pub mirror_urls: String,
    pub expected_hash: String,
    pub hash_algo: String,
    pub cookies: String,
    pub referer: String,
    pub auth_user: String,
    pub auth_pass: String,
    pub proxy_host: String,
    pub proxy_port: String,
    pub sequential_mode: bool,
    pub use_tls_impersonation: bool,
    pub auto_start: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct BatchDownloadForm {
    pub template: String,
    pub save_dir: String,
    pub queue_id: String,
    pub preview_urls: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MediaDownloadForm {
    pub url: String,
    pub suggested_title: String,
    pub save_dir: String,
    pub format_id: String,
    pub audio_only: bool,
    pub audio_extract_format: String,
    pub audio_bitrate_text: String,
    pub max_detected_audio_bitrate_kbps: Option<u32>,
    pub sponsorblock_mode: SponsorBlockMode,
    pub cookies: String,
    pub referer: String,
    pub user_agent: String,
    pub probing: bool,
    pub info: Option<MediaInfo>,
    pub active_download_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MediaConverterForm {
    pub files: Vec<String>,
    pub mode_shrink: bool,
    pub target_format: String,
    pub video_codec: String,
    pub crf_text: String,
    pub max_height_text: String,
    pub audio_bitrate_text: String,
    pub trim_start: String,
    pub trim_end: String,
    pub overwrite_original: bool,
    pub shrink_preset: ShrinkPreset,
    pub shrink_custom_mb_text: String,
    pub probe_summary: Option<MediaProbeSummary>,
    pub shrink_plan: Option<ShrinkPlan>,
    pub running: bool,
    pub status: String,
}

impl Default for MediaConverterForm {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            mode_shrink: false,
            target_format: "mp4".to_string(),
            video_codec: "auto".to_string(),
            crf_text: "23".to_string(),
            max_height_text: String::new(),
            audio_bitrate_text: "192".to_string(),
            trim_start: String::new(),
            trim_end: String::new(),
            overwrite_original: false,
            shrink_preset: ShrinkPreset::Discord10Mb,
            shrink_custom_mb_text: "10".to_string(),
            probe_summary: None,
            shrink_plan: None,
            running: false,
            status: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TorrentSelectionForm {
    pub source: String,
    pub save_dir: String,
    pub share_ratio_limit: String,
    pub upload_limit_kbps: String,
    pub search_query: String,
    pub filter: Option<TorrentFileFilter>,
    pub loading: bool,
    pub metadata: Option<TorrentMetadata>,
    pub selected_indices: HashSet<usize>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BrowserPopupForm {
    pub url: String,
    pub filename: String,
    pub save_dir: String,
    pub category: String,
    pub reported_size: i64,
    pub headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub active_download_id: Option<String>,
    pub starting: bool,
    pub error: Option<String>,
    pub speed_samples: VecDeque<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct RemoteZipForm {
    pub url: String,
    pub save_dir: String,
    pub loading: bool,
    pub entries: Vec<RemoteZipEntry>,
    pub status: String,
}

#[derive(Debug, Clone, Default)]
pub struct RefreshAddressForm {
    pub download_id: String,
    pub new_url: String,
    pub cookies: String,
    pub referer: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct QueueEditorForm {
    pub id: String,
    pub name: String,
    pub max_concurrent: String,
    pub schedule_enabled: bool,
    pub start_time: String,
    pub stop_time: String,
    pub post_action: PostCompletionAction,
}

impl Default for QueueEditorForm {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            max_concurrent: "4".to_string(),
            schedule_enabled: false,
            start_time: "00:00".to_string(),
            stop_time: "06:00".to_string(),
            post_action: PostCompletionAction::None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RuleEditorForm {
    pub id: String,
    pub category_name: String,
    pub target_directory: String,
    pub priority: String,
    pub rule_type: CategoryRuleType,
    pub pattern: String,
    pub sim_filename: String,
    pub sim_url: String,
    pub sim_result: String,
}

impl Default for RuleEditorForm {
    fn default() -> Self {
        Self {
            id: String::new(),
            category_name: String::new(),
            target_directory: String::new(),
            priority: "10".to_string(),
            rule_type: CategoryRuleType::Extension,
            pattern: String::new(),
            sim_filename: String::new(),
            sim_url: String::new(),
            sim_result: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PowerCountdownState {
    pub queue_name: String,
    pub action: PostCompletionAction,
    pub seconds_remaining: u32,
}

#[derive(Debug, Clone)]
pub enum Message {
    // Lifecycle & Window Management
    BackendReady(Box<std::result::Result<(Arc<DesktopBackend>, PortableSettings), String>>),
    Tick,
    Noop,
    OpenWindow(WindowKind),
    WindowOpened(window::Id),
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    DragWindow(window::Id),
    MinimizeWindow(window::Id),
    MaximizeWindow(window::Id),
    FileDropped(window::Id, PathBuf),
    QuitApp,
    ShutdownComplete,
    ClipboardPolled(Option<String>),
    SettingsThemeFilePicked(Option<PathBuf>),
    ToolStatusRefreshed(bool, bool),

    // Data refresh & live events
    DownloadsLoaded(Vec<DownloadItem>),
    QueuesLoaded(Vec<DownloadQueue>),
    RulesLoaded(Vec<CategoryRule>),
    LogsLoaded(String, Vec<DownloadLogEntry>),
    ChunksLoaded(String, Vec<ChunkSnapshot>),
    ActionDone(std::result::Result<String, String>),

    // Main window filters, selection & toolbar actions
    SetSidebarFilter(SidebarFilter),
    ToggleCategoriesExpanded,
    SetQueueFilter(String),
    SearchChanged(String),
    SetBulkMode(bool),
    LoadMoreDownloads,
    ShowAllDownloads,
    SelectDownload(String),
    ToggleRowChecked(String),
    SelectAllFiltered,
    ClearSelection,
    StartDownload(String),
    PauseDownload(String),
    ResumeDownload(String),
    CancelDownload(String),
    DeleteDownload(String, bool),
    BulkStart,
    BulkPause,
    BulkDelete(bool),
    StopAll,
    OpenDownloadedFile(String),
    RevealDownloadFolder(String),
    CopyDownloadUrl(String),
    CopyDownloadFilename(String),
    RestartDownload(String),
    PreviewDownload(String),
    PreviewStarted(std::result::Result<String, String>),
    VerifyDownloadHash(String),
    ScanDownloadVirus(String),
    TaskDetailsPreviewLoaded(
        String,
        Option<iced::widget::image::Handle>,
        Option<String>,
        bool,
        Option<u64>,
    ),
    TaskDetailsSha256Finished(String, std::result::Result<String, String>),
    TaskDetailsVirusFinished(String, std::result::Result<(bool, String), String>),
    CopyTextToClipboard(String, String),
    TaskDetailsDeleteAndClose(window::Id, String, bool),
    SetInspectorTab(InspectorTab),
    ToggleInspectorExpanded,
    ToggleSegmentTray,
    ToggleCompactSegments,
    SetPerformanceMode(DownloadPerformanceMode),
    CursorMoved(window::Id, iced::Point),
    MainWindowResized(window::Id, Size),
    DownloadListScrolled(f32),
    OpenRowContextMenu(String),
    CloseContextMenu,
    ToggleUpdateDetailsExpanded,

    // Add Download Dialog
    AddUrlChanged(String),
    AddFilenameChanged(String),
    AddSaveDirChanged(String),
    AddBrowseDir,
    AddQueueChanged(String),
    AddConnectionsChanged(String),
    AddMirrorsChanged(String),
    AddHashChanged(String),
    AddCookiesChanged(String),
    AddRefererChanged(String),
    AddAuthUserChanged(String),
    AddAuthPassChanged(String),
    AddProxyHostChanged(String),
    AddProxyPortChanged(String),
    AddToggleSequential(bool),
    AddToggleTlsImpersonation(bool),
    AddSubmit(bool),

    // Batch Download Dialog
    BatchTemplateChanged(String),
    BatchSaveDirChanged(String),
    BatchBrowseDir,
    BatchSubmit,

    // Media Download Dialog
    MediaUrlChanged(String),
    MediaSaveDirChanged(String),
    MediaBrowseDir,
    MediaFormatChanged(String),
    MediaAudioOnlyToggled(bool),
    MediaAudioFormatChanged(String),
    MediaAudioBitrateChanged(String),
    MediaSponsorBlockChanged(SponsorBlockMode),
    MediaMinimizeToMain,
    MediaProbe,
    MediaProbed(std::result::Result<MediaInfo, String>),
    MediaSubmit,

    // Media Converter & Shrink-to-Size Window
    ConverterPickFiles,
    ConverterFilesPicked(Vec<String>),
    ConverterClearFiles,
    ConverterToggleShrinkMode(bool),
    ConverterFormatChanged(String),
    ConverterVideoCodecChanged(String),
    ConverterCrfChanged(String),
    ConverterMaxHeightChanged(String),
    ConverterAudioBitrateChanged(String),
    ConverterTrimStartChanged(String),
    ConverterTrimEndChanged(String),
    ConverterOverwriteToggled(bool),
    ConverterShrinkPresetChanged(ShrinkPreset),
    ConverterShrinkCustomMbChanged(String),
    ConverterProbed(std::result::Result<MediaProbeSummary, String>),
    ConverterRun,
    ConverterFinished(std::result::Result<String, String>),

    // Torrent Selection Dialog
    TorrentSourceChanged(String),
    TorrentPickFile,
    TorrentSaveDirChanged(String),
    TorrentShareRatioChanged(String),
    TorrentUploadLimitChanged(String),
    TorrentSearchChanged(String),
    TorrentFilterChanged(TorrentFileFilter),
    TorrentInspect,
    TorrentInspected(std::result::Result<TorrentMetadata, String>),
    TorrentToggleFile(usize),
    TorrentSubmit,

    // Browser Popup
    BrowserPopupFilenameChanged(String),
    BrowserPopupSaveDirChanged(String),
    BrowserPopupBrowseDir,
    BrowserPopupCopyUrl,
    BrowserPopupAccept(bool),
    BrowserPopupEnqueued(std::result::Result<(String, String), String>),
    BrowserPopupMinimizeToMain,
    BrowserPopupDismiss,

    // Remote ZIP Picker
    RemoteZipUrlChanged(String),
    RemoteZipSaveDirChanged(String),
    RemoteZipInspect,
    RemoteZipInspected(std::result::Result<Vec<RemoteZipEntry>, String>),
    RemoteZipExtract(RemoteZipEntry),

    // Refresh Address Dialog
    RefreshUrlChanged(String),
    RefreshCookiesChanged(String),
    RefreshSubmit,

    // Queue Manager
    QueueSelectEdit(DownloadQueue),
    QueueNew,
    QueueNameChanged(String),
    QueueMaxConcurrentChanged(String),
    QueueScheduleToggled(bool),
    QueueStartTimeChanged(String),
    QueueStopTimeChanged(String),
    QueuePostActionChanged(PostCompletionAction),
    QueueSave,
    QueueDelete(String),

    // Category Rules Manager
    RuleSelectEdit(CategoryRule),
    RuleNew,
    RuleCategoryChanged(String),
    RuleTargetDirChanged(String),
    RulePriorityChanged(String),
    RuleTypeChanged(CategoryRuleType),
    RulePatternChanged(String),
    RuleSave,
    RuleDelete(String),
    RuleSimFilenameChanged(String),
    RuleSimUrlChanged(String),
    RuleSimulate,
    RuleSimulated(String),

    // Settings Window (8 tabs)
    SetSettingsTab(SettingsTab),
    SetDiagnosticsSubTab(DiagnosticsSubTab),
    TelemetrySampled(AppResourceSnapshot),
    SetThemeCategoryFilter(ThemeCategoryFilter),
    SettingsSelectLanguage(Language),
    SettingsSelectThemePreset(String),
    SettingsSetThemeMode(String),
    SettingsAccentChanged(String),
    SettingsSurfaceColorChanged(String),
    SettingsCardColorChanged(String),
    SettingsProgressColorChanged(String),
    SettingsClearCustomColor(u8),
    SettingsSelectChartStyle(ChartStyle),
    SettingsSelectFont(String),
    SettingsCustomFontChanged(String),
    SettingsBaseFontSizeChanged(f32),
    SettingsSidebarWidthChanged(f32),
    SettingsNavWidthChanged(f32),
    SettingsCardMaxWidthChanged(f32),
    SettingsTabPaddingChanged(f32),
    SettingsCardPaddingChanged(f32),
    SettingsCardRadiusChanged(f32),
    SettingsButtonRadiusChanged(f32),
    SettingsSelectGlassMaterial(GlassMaterial),
    SettingsWindowOpacityChanged(f32),
    SettingsCardOpacityChanged(f32),
    SettingsBackdropBlurChanged(i32),
    SettingsToggleGpu(bool),
    SettingsToggleMiniWidget(bool),
    SettingsToggleDropZone(bool),
    SettingsTogglePromptBrowser(bool),
    SettingsToggleClipboard(bool),
    SettingsToggleToasts(bool),
    SettingsToggleMinimizeTray(bool),
    SettingsToggleAutostart(bool),
    SettingsToggleAutoUpdates(bool),
    SettingsToggleAnimations(bool),
    SettingsModeToastDurationChanged(String),
    SettingsModeToastPreset(u32),
    SettingsDownloadDirChanged(String),
    SettingsBrowseDownloadDir,
    SettingsTogglePerTypeFolders(bool),
    SettingsPerTypeFolderChanged(u8, String),
    SettingsBrowsePerTypeFolder(u8),
    SettingsMaxConnChanged(String),
    SettingsStepMaxConn(i32),
    SettingsMaxConcurrentChanged(String),
    SettingsGlobalLimitChanged(String),
    SettingsStepGlobalLimit(i64),
    SettingsSetDraftPerformanceMode(DownloadPerformanceMode),
    SettingsModeProfileConnsChanged(String),
    SettingsModeProfileStepConns(i32),
    SettingsModeProfileConcurrentChanged(String),
    SettingsModeProfileStepConcurrent(i32),
    SettingsModeProfileSpeedCapChanged(String),
    SettingsModeProfileStepSpeedCap(i64),
    SettingsModeProfileToggleEcoQos(bool),
    SettingsModeProfileTogglePreventSleep(bool),
    SettingsToggleAutoEcoBattery(bool),
    SettingsToggleAutoEcoMinimized(bool),
    SettingsAutoTurboLargeFileChanged(String),
    SettingsStepAutoTurboLargeFile(i32),
    SettingsResetModeProfiles,
    SettingsTogglePreventSleep(bool),
    SettingsToggleAutoTurbo(bool),
    SettingsToggleAutoReconnect(bool),
    SettingsToggleLowImpact(bool),
    SettingsMinFreeDiskChanged(String),
    SettingsStepMinFreeDisk(i64),
    SettingsReadTimeoutChanged(String),
    SettingsStepReadTimeout(i32),
    SettingsToggleResumeOverlap(bool),
    SettingsToggleHostResolvers(bool),
    SettingsToggleHttpPreview(bool),
    SettingsRamCapChanged(String),
    SettingsStepRamCap(i32),
    SettingsSiteRuleDomainChanged(String),
    SettingsSiteRuleMaxConnChanged(String),
    SettingsSiteRuleSpeedLimitChanged(String),
    SettingsSiteRuleSeqToggled(bool),
    SettingsSiteRuleTlsToggled(bool),
    SettingsAddSiteRule,
    SettingsToggleSiteRule(String),
    SettingsRemoveSiteRule(String),
    SettingsToggleAutoExtract(bool),
    SettingsToggleVirusScan(bool),
    SettingsAutoMoveDirChanged(String),
    SettingsBrowseAutoMoveDir,
    SettingsToggleAutoConvert(bool),
    SettingsAutoConvertVideoFmtChanged(String),
    SettingsAutoConvertAudioFmtChanged(String),
    SettingsAutoConvertOverwriteToggled(bool),
    SettingsPpApplyTemplate(u8),
    SettingsPpRuleNameChanged(String),
    SettingsPpRuleActionChanged(PostProcessActionType),
    SettingsPpRuleDomainChanged(String),
    SettingsPpRuleExtsChanged(String),
    SettingsPpRuleFormatChanged(String),
    SettingsPpRuleTargetDirChanged(String),
    SettingsPpRuleBrowseTargetDir,
    SettingsPpRuleCommandChanged(String),
    SettingsPpRuleOverwriteChanged(bool),
    SettingsPpRuleEnabledChanged(bool),
    SettingsPpRuleEdit(String),
    SettingsPpRuleNew,
    SettingsAddPpRule,
    SettingsTogglePpRule(String),
    SettingsRemovePpRule(String),
    SettingsCopyMcpSnippet,
    SettingsToggleRemoteWeb(bool),
    SettingsRemoteWebPortChanged(String),
    SettingsGenerateApiKey,
    SettingsToggleAria2(bool),
    SettingsToggleMcp(bool),
    SettingsToggleDebrid(bool),
    SettingsDebridProviderChanged(String),
    SettingsDebridKeyChanged(String),
    SettingsImportTheme,
    SettingsExportTheme,
    SettingsResetAppearance,
    SettingsInstallBrowsers,
    SettingsScanBrowsers,
    SettingsBrowsersScanned(Vec<DetectedBrowserInfo>, String),
    SettingsOpenExtensionFolder,
    SettingsCopyExtensionPath,
    SettingsCopyBrowserUrl(String),
    SettingsExtensionIdChanged(String),
    SettingsInstallBrowserWithId,
    SettingsUninstallBrowsers,
    SettingsExtMinSizeChanged(String),
    SettingsExtMonitoredChanged(String),
    SettingsExtIgnoredChanged(String),
    SettingsBrowsersInstalled(std::result::Result<BrowserAutoInstallResult, String>),
    SettingsCheckAppUpdate,
    SettingsOpenUpdateDialog,
    AppUpdateChecked(std::result::Result<AppUpdateInfo, String>),
    AppUpdateStartDownload,
    AppUpdateCancelDownload,
    AppUpdateDownloadFinished(std::result::Result<PathBuf, String>),
    AppUpdateInstallNow,
    AppUpdateInstallLaunched(std::result::Result<(String, bool), String>),
    AppUpdateOpenDownloaded,
    SettingsScanTools,
    SettingsToolsScanned(Vec<ManagedToolInfo>),
    SettingsToolDownload(ManagedToolId),
    SettingsToolRepair(ManagedToolId),
    SettingsToolDelete(ManagedToolId),
    SettingsToolCancel(ManagedToolId),
    SettingsToolDismissError(ManagedToolId),
    SettingsToolOpFinished(ManagedToolId, std::result::Result<String, String>),
    SettingsUpdateYtDlp,
    SettingsUpdateFfmpeg,
    SettingsCheckpointWal,
    SettingsToggleDetailedLog(bool),
    SettingsRefreshActivityLog,
    SettingsCopyActivityLog,
    SettingsOpenLogsFolder,
    SettingsClearActivityLog,
    SettingsSave,

    // Power Countdown, Legal Notice, Donate, Animations & Links
    AnimTick,
    DismissModeToast,
    DonateSelectTier(usize),
    DonateCopyField(String),
    LegalSelectTab(LegalDocTab),
    OpenLegalDoc(LegalDocTab),
    LegalAccept,
    LegalDecline,
    PowerExecuteNow,
    PowerCancel,
    OpenExternalUrl(String),
    DismissBanner,
}

pub struct JustDownItApp {
    pub boot: BootConfig,
    pub backend: Option<Arc<DesktopBackend>>,
    pub settings: PortableSettings,
    pub draft_settings: PortableSettings,
    pub loc: Localization,
    pub palette: AppearancePalette,
    pub tray: Option<TrayController>,

    // Open windows registry
    pub windows: BTreeMap<window::Id, WindowKind>,

    // Broadcast receivers polled on Tick
    pub browser_dl_rx: Option<broadcast::Receiver<BrowserDownloadInterceptedEvent>>,
    pub browser_media_rx: Option<broadcast::Receiver<BrowserMediaDownloadRequestedEvent>>,
    pub queue_done_rx: Option<broadcast::Receiver<QueueCompletedEvent>>,
    pub show_main_rx: Option<broadcast::Receiver<()>>,

    // Live data & snapshots
    pub downloads: Vec<DownloadItem>,
    pub live_snapshots: HashMap<String, DownloadProgressSnapshot>,
    pub queues: Vec<DownloadQueue>,
    pub category_rules: Vec<CategoryRule>,
    pub selected_logs: Vec<DownloadLogEntry>,
    pub selected_stored_chunks: Vec<ChunkSnapshot>,
    pub aggregate_speed_bps: f64,
    pub active_count: usize,
    pub speed_history: VecDeque<f64>,

    // Main UI state
    pub sidebar_filter: SidebarFilter,
    pub categories_expanded: bool,
    pub queue_filter_id: String,
    pub search_query: String,
    pub bulk_mode: bool,
    pub selected_download_id: Option<String>,
    pub checked_ids: HashSet<String>,
    pub inspector_tab: InspectorTab,
    pub inspector_expanded: bool,
    pub segment_tray_expanded: bool,
    pub status_banner: Option<String>,
    pub update_info: Option<AppUpdateInfo>,
    pub app_update_ui: AppUpdateUiState,
    pub update_details_expanded: bool,
    pub update_neon_phase: f32,
    pub update_progress_shared: Option<Arc<Mutex<UpdateDownloadProgress>>>,
    pub update_cancel_flag: Option<Arc<AtomicBool>>,
    pub browser_install_summary: String,
    pub detected_browsers: Vec<DetectedBrowserInfo>,
    pub extension_staged_dir: String,
    pub browser_extension_id_input: String,
    pub managed_tools: Vec<ManagedToolInfo>,
    pub tools_scanning: bool,
    pub tool_busy: HashMap<ManagedToolId, String>,
    pub active_tool_transfers: HashMap<ManagedToolId, ToolTransferUiState>,
    pub tool_progress_shared: HashMap<ManagedToolId, Arc<Mutex<ToolDownloadProgress>>>,
    pub tool_cancel_flags: HashMap<ManagedToolId, Arc<AtomicBool>>,
    pub tool_errors: HashMap<ManagedToolId, String>,
    pub activity_log_preview: String,

    // Clipboard monitor state
    pub tick_counter: u64,
    pub last_clipboard_text: String,
    pub clipboard_poll_in_flight: bool,
    pub downloads_reload_in_flight: bool,
    pub logs_reload_in_flight: bool,
    pub last_seen_engine_rev: u64,
    pub visible_rows_limit: usize,
    pub quitting: bool,
    pub yt_dlp_installed: bool,
    pub ffmpeg_installed: bool,

    // Raw text buffers for numeric Settings inputs (allows clearing/backspacing cleanly)
    pub draft_max_conn_text: String,
    pub draft_max_concurrent_text: String,
    pub draft_global_limit_text: String,
    pub draft_ram_cap_text: String,
    pub draft_min_free_disk_text: String,
    pub draft_read_timeout_text: String,
    pub draft_remote_port_text: String,
    pub draft_mode_toast_secs_text: String,
    pub draft_ext_min_size_text: String,
    pub draft_mode_conns_text: String,
    pub draft_mode_concurrent_text: String,
    pub draft_mode_speed_cap_text: String,
    pub draft_auto_turbo_mb_text: String,

    // Per-Site Rules draft form (V1 parity)
    pub site_rule_draft_domain: String,
    pub site_rule_draft_max_conn: String,
    pub site_rule_draft_speed_kbps: String,
    pub site_rule_draft_seq: bool,
    pub site_rule_draft_tls: bool,

    // Smooth 60 FPS animation, right-click context menu & floating Mode Switch Toast state
    pub mode_toast: Option<ModeToastState>,
    pub prev_performance_mode: DownloadPerformanceMode,
    pub mode_slide_pos: f32,
    pub mode_anim_start: Option<std::time::Instant>,
    pub last_anim_tick: Option<std::time::Instant>,
    pub last_list_scroll_at: Option<std::time::Instant>,
    pub last_list_scroll_y: f32,
    pub cursor_position: iced::Point,
    pub main_window_size: Size,
    pub context_menu: Option<DownloadContextMenu>,
    pub task_details_state: TaskDetailsInspectState,
    pub inspector_anim_height: f32,
    pub categories_anim_t: f32,
    pub segment_tray_anim_t: f32,
    pub sidebar_view_anim_t: f32,
    pub tab_transition_t: f32,
    pub window_open_anim_t: f32,
    pub tool_drawer_anim_t: HashMap<ManagedToolId, f32>,

    // Donate window state (5 VietQR tiers)
    pub donate_selected_tier: usize,
    pub donate_copied_feedback: Option<String>,

    // Draft fields for Domain-Scoped Custom Post-Processing Rules (full V1 parity)
    pub pp_rule_editing_id: Option<String>,
    pub pp_rule_draft_name: String,
    pub pp_rule_draft_action: PostProcessActionType,
    pub pp_rule_draft_domain: String,
    pub pp_rule_draft_exts: String,
    pub pp_rule_draft_format: String,
    pub pp_rule_draft_target_dir: String,
    pub pp_rule_draft_command: String,
    pub pp_rule_draft_overwrite: bool,
    pub pp_rule_draft_enabled: bool,

    // Dialog & Secondary Window states
    pub settings_tab: SettingsTab,
    pub diagnostics_sub_tab: DiagnosticsSubTab,
    pub hardware_info: SystemHardwareInfo,
    pub perf_telemetry_sampler: Arc<Mutex<AppTelemetrySampler>>,
    pub perf_sample_in_flight: bool,
    pub latest_resource_snap: AppResourceSnapshot,
    pub perf_cpu_history: VecDeque<f64>,
    pub perf_ram_mb_history: VecDeque<f64>,
    pub perf_disk_io_history: VecDeque<f64>,
    pub windows_transparency_enabled: bool,
    pub theme_category_filter: ThemeCategoryFilter,
    pub add_form: AddDownloadForm,
    pub batch_form: BatchDownloadForm,
    pub media_form: MediaDownloadForm,
    pub converter_form: MediaConverterForm,
    pub torrent_form: TorrentSelectionForm,
    pub browser_popup: Option<BrowserPopupForm>,
    pub remote_zip_form: RemoteZipForm,
    pub refresh_form: RefreshAddressForm,
    pub queue_form: QueueEditorForm,
    pub rule_form: RuleEditorForm,
    pub power_countdown: Option<PowerCountdownState>,
    pub legal_tab: LegalDocTab,
}

impl JustDownItApp {
    pub fn new(boot: BootConfig) -> (Self, Task<Message>) {
        let settings = boot.initial_settings.clone();
        set_active_font_family(&settings.font_family_name);
        let loc = Localization::new(&settings.language);
        crate::theme::set_active_language(loc.effective());
        let palette = AppearancePaletteBuilder::from_settings(&settings);
        let tray = TrayController::try_create(&loc, settings.performance_mode);

        let mut app = Self {
            boot: boot.clone(),
            backend: None,
            draft_settings: settings.clone(),
            settings: settings.clone(),
            loc,
            palette,
            tray,
            windows: BTreeMap::new(),
            browser_dl_rx: None,
            browser_media_rx: None,
            queue_done_rx: None,
            show_main_rx: None,
            downloads: Vec::new(),
            live_snapshots: HashMap::new(),
            queues: Vec::new(),
            category_rules: Vec::new(),
            selected_logs: Vec::new(),
            selected_stored_chunks: Vec::new(),
            aggregate_speed_bps: 0.0,
            active_count: 0,
            speed_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            sidebar_filter: SidebarFilter::All,
            categories_expanded: false,
            queue_filter_id: String::new(),
            search_query: String::new(),
            bulk_mode: false,
            selected_download_id: None,
            checked_ids: HashSet::new(),
            inspector_tab: InspectorTab::Overview,
            inspector_expanded: true,
            segment_tray_expanded: true,
            status_banner: None,
            update_info: None,
            app_update_ui: AppUpdateUiState::default(),
            update_details_expanded: false,
            update_neon_phase: 0.0,
            update_progress_shared: None,
            update_cancel_flag: None,
            browser_install_summary: String::new(),
            detected_browsers: Vec::new(),
            extension_staged_dir: boot
                .paths
                .base_dir()
                .join("extension")
                .to_string_lossy()
                .into_owned(),
            browser_extension_id_input: DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string(),
            managed_tools: Vec::new(),
            tools_scanning: false,
            tool_busy: HashMap::new(),
            active_tool_transfers: HashMap::new(),
            tool_progress_shared: HashMap::new(),
            tool_cancel_flags: HashMap::new(),
            tool_errors: HashMap::new(),
            activity_log_preview: ActivityLog::snapshot(240),
            tick_counter: 0,
            last_clipboard_text: String::new(),
            clipboard_poll_in_flight: false,
            downloads_reload_in_flight: false,
            logs_reload_in_flight: false,
            last_seen_engine_rev: 0,
            visible_rows_limit: 100,
            quitting: false,
            yt_dlp_installed: boot.paths.yt_dlp_path().is_file(),
            ffmpeg_installed: boot.paths.ffmpeg_path().is_file(),
            draft_max_conn_text: settings.default_max_connections.to_string(),
            draft_max_concurrent_text: settings.max_concurrent_downloads.to_string(),
            draft_global_limit_text: (settings.global_speed_limit_bps / 1024).to_string(),
            draft_ram_cap_text: settings.max_write_buffer_ram_mb.to_string(),
            draft_min_free_disk_text: settings.minimum_free_disk_space_mb.to_string(),
            draft_read_timeout_text: settings.read_timeout_seconds.to_string(),
            draft_remote_port_text: settings.remote_web_api_port.to_string(),
            draft_mode_toast_secs_text: format!(
                "{:.1}",
                settings.mode_toast_duration_ms as f64 / 1000.0
            ),
            draft_ext_min_size_text: settings.extension_intercept_min_size_mb.to_string(),
            draft_mode_conns_text: settings
                .performance_mode_profiles
                .profile(settings.performance_mode)
                .max_connections
                .to_string(),
            draft_mode_concurrent_text: settings
                .performance_mode_profiles
                .profile(settings.performance_mode)
                .max_concurrent_downloads
                .to_string(),
            draft_mode_speed_cap_text: settings
                .performance_mode_profiles
                .profile(settings.performance_mode)
                .speed_limit_kbps
                .to_string(),
            draft_auto_turbo_mb_text: settings.auto_turbo_large_file_mb.to_string(),
            site_rule_draft_domain: String::new(),
            site_rule_draft_max_conn: String::new(),
            site_rule_draft_speed_kbps: String::new(),
            site_rule_draft_seq: false,
            site_rule_draft_tls: false,
            mode_toast: None,
            prev_performance_mode: settings.performance_mode,
            mode_slide_pos: performance_mode_index(settings.performance_mode) as f32,
            mode_anim_start: None,
            last_anim_tick: None,
            last_list_scroll_at: None,
            last_list_scroll_y: 0.0,
            cursor_position: iced::Point::ORIGIN,
            main_window_size: Size::new(1280.0, 780.0),
            context_menu: None,
            task_details_state: TaskDetailsInspectState::default(),
            inspector_anim_height: 152.0,
            categories_anim_t: 0.0,
            segment_tray_anim_t: 1.0,
            sidebar_view_anim_t: 1.0,
            tab_transition_t: 1.0,
            window_open_anim_t: 1.0,
            tool_drawer_anim_t: HashMap::new(),
            donate_selected_tier: 0,
            donate_copied_feedback: None,
            pp_rule_editing_id: None,
            pp_rule_draft_name: String::new(),
            pp_rule_draft_action: PostProcessActionType::ConvertMedia,
            pp_rule_draft_domain: String::new(),
            pp_rule_draft_exts: ".mkv, .webm".to_string(),
            pp_rule_draft_format: "mp4".to_string(),
            pp_rule_draft_target_dir: String::new(),
            pp_rule_draft_command: String::new(),
            pp_rule_draft_overwrite: false,
            pp_rule_draft_enabled: true,
            settings_tab: SettingsTab::General,
            diagnostics_sub_tab: DiagnosticsSubTab::Performance,
            hardware_info: SystemHardwareInfo::collect(),
            perf_telemetry_sampler: Arc::new(Mutex::new(AppTelemetrySampler::new())),
            perf_sample_in_flight: false,
            latest_resource_snap: AppResourceSnapshot::default(),
            perf_cpu_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            perf_ram_mb_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            perf_disk_io_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            windows_transparency_enabled:
                jdi_platform::os_integration::is_windows_transparency_enabled(),
            theme_category_filter: ThemeCategoryFilter::All,
            add_form: AddDownloadForm {
                save_dir: settings.default_download_directory.clone(),
                queue_id: "main".to_string(),
                max_connections: settings.default_max_connections.to_string(),
                hash_algo: "SHA-256".to_string(),
                auto_start: true,
                ..Default::default()
            },
            batch_form: BatchDownloadForm {
                save_dir: settings.default_download_directory.clone(),
                queue_id: "main".to_string(),
                ..Default::default()
            },
            media_form: MediaDownloadForm {
                save_dir: settings.default_download_directory.clone(),
                format_id: "bestvideo+bestaudio/best".to_string(),
                audio_extract_format: "mp3".to_string(),
                audio_bitrate_text: "192".to_string(),
                ..Default::default()
            },
            converter_form: MediaConverterForm::default(),
            torrent_form: TorrentSelectionForm {
                save_dir: settings.default_download_directory.clone(),
                filter: Some(TorrentFileFilter::All),
                ..Default::default()
            },
            browser_popup: None,
            remote_zip_form: RemoteZipForm {
                save_dir: settings.default_download_directory.clone(),
                ..Default::default()
            },
            refresh_form: RefreshAddressForm::default(),
            queue_form: QueueEditorForm {
                max_concurrent: "4".to_string(),
                ..Default::default()
            },
            rule_form: RuleEditorForm {
                priority: "10".to_string(),
                target_directory: settings.default_download_directory.clone(),
                ..Default::default()
            },
            power_countdown: None,
            legal_tab: LegalDocTab::Disclaimer,
        };

        let mut tasks = Vec::new();

        if !boot.start_minimized || app.tray.is_none() {
            tasks.push(app.open_or_focus_window(WindowKind::Main));
            if settings.accepted_legal_notice_version != LEGAL_NOTICE_VERSION {
                tasks.push(app.open_or_focus_window(WindowKind::LegalNotice));
            }
        }
        if settings.enable_mini_widget {
            tasks.push(app.open_or_focus_window(WindowKind::MiniWidget));
        }
        if settings.enable_drop_zone {
            tasks.push(app.open_or_focus_window(WindowKind::DropZone));
        }

        let paths = boot.paths.clone();
        tasks.push(Task::perform(
            async move {
                Box::new(
                    DesktopBackend::initialize(paths)
                        .await
                        .map_err(|e| e.to_string()),
                )
            },
            Message::BackendReady,
        ));

        (app, Task::batch(tasks))
    }

    /// Headless constructor used by unit/integration tests (no OS window or tray spawned).
    pub fn new_headless(settings: PortableSettings) -> Self {
        set_active_font_family(&settings.font_family_name);
        let loc = Localization::new(&settings.language);
        let palette = AppearancePaletteBuilder::from_settings(&settings);
        let boot = BootConfig {
            paths: AppPaths::resolve(None),
            initial_settings: settings.clone(),
            start_minimized: true,
            initial_urls: Vec::new(),
        };
        let draft_max_conn_text = settings.default_max_connections.to_string();
        let draft_max_concurrent_text = settings.max_concurrent_downloads.to_string();
        let draft_global_limit_text = (settings.global_speed_limit_bps / 1024).to_string();
        let draft_ram_cap_text = settings.max_write_buffer_ram_mb.to_string();
        let draft_min_free_disk_text = settings.minimum_free_disk_space_mb.to_string();
        let draft_read_timeout_text = settings.read_timeout_seconds.to_string();
        let draft_remote_port_text = settings.remote_web_api_port.to_string();
        let draft_mode_toast_secs_text =
            format!("{:.1}", settings.mode_toast_duration_ms as f64 / 1000.0);
        let draft_ext_min_size_text = settings.extension_intercept_min_size_mb.to_string();
        let init_perf_mode = settings.performance_mode;
        let init_mode_prof = settings
            .performance_mode_profiles
            .profile(init_perf_mode)
            .clone();
        let init_auto_turbo_mb = settings.auto_turbo_large_file_mb;
        let default_ext_dir = boot
            .paths
            .base_dir()
            .join("extension")
            .to_string_lossy()
            .into_owned();
        Self {
            boot,
            backend: None,
            draft_settings: settings.clone(),
            settings,
            loc,
            palette,
            tray: None,
            windows: BTreeMap::new(),
            browser_dl_rx: None,
            browser_media_rx: None,
            queue_done_rx: None,
            show_main_rx: None,
            downloads: Vec::new(),
            live_snapshots: HashMap::new(),
            queues: Vec::new(),
            category_rules: Vec::new(),
            selected_logs: Vec::new(),
            selected_stored_chunks: Vec::new(),
            aggregate_speed_bps: 0.0,
            active_count: 0,
            speed_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            sidebar_filter: SidebarFilter::All,
            categories_expanded: false,
            queue_filter_id: String::new(),
            search_query: String::new(),
            bulk_mode: false,
            selected_download_id: None,
            checked_ids: HashSet::new(),
            inspector_tab: InspectorTab::Overview,
            inspector_expanded: true,
            segment_tray_expanded: true,
            status_banner: None,
            update_info: None,
            app_update_ui: AppUpdateUiState::default(),
            update_details_expanded: false,
            update_neon_phase: 0.0,
            update_progress_shared: None,
            update_cancel_flag: None,
            browser_install_summary: String::new(),
            detected_browsers: Vec::new(),
            extension_staged_dir: default_ext_dir,
            browser_extension_id_input: DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string(),
            managed_tools: Vec::new(),
            tools_scanning: false,
            tool_busy: HashMap::new(),
            active_tool_transfers: HashMap::new(),
            tool_progress_shared: HashMap::new(),
            tool_cancel_flags: HashMap::new(),
            tool_errors: HashMap::new(),
            activity_log_preview: ActivityLog::snapshot(240),
            tick_counter: 0,
            last_clipboard_text: String::new(),
            clipboard_poll_in_flight: false,
            downloads_reload_in_flight: false,
            logs_reload_in_flight: false,
            last_seen_engine_rev: 0,
            visible_rows_limit: 100,
            quitting: false,
            yt_dlp_installed: false,
            ffmpeg_installed: false,
            draft_max_conn_text,
            draft_max_concurrent_text,
            draft_global_limit_text,
            draft_ram_cap_text,
            draft_min_free_disk_text,
            draft_read_timeout_text,
            draft_remote_port_text,
            draft_mode_toast_secs_text,
            draft_ext_min_size_text,
            draft_mode_conns_text: init_mode_prof.max_connections.to_string(),
            draft_mode_concurrent_text: init_mode_prof.max_concurrent_downloads.to_string(),
            draft_mode_speed_cap_text: init_mode_prof.speed_limit_kbps.to_string(),
            draft_auto_turbo_mb_text: init_auto_turbo_mb.to_string(),
            site_rule_draft_domain: String::new(),
            site_rule_draft_max_conn: String::new(),
            site_rule_draft_speed_kbps: String::new(),
            site_rule_draft_seq: false,
            site_rule_draft_tls: false,
            mode_toast: None,
            prev_performance_mode: init_perf_mode,
            mode_slide_pos: performance_mode_index(init_perf_mode) as f32,
            mode_anim_start: None,
            last_anim_tick: None,
            last_list_scroll_at: None,
            last_list_scroll_y: 0.0,
            cursor_position: iced::Point::ORIGIN,
            main_window_size: Size::new(1280.0, 780.0),
            context_menu: None,
            task_details_state: TaskDetailsInspectState::default(),
            inspector_anim_height: 152.0,
            categories_anim_t: 0.0,
            segment_tray_anim_t: 1.0,
            sidebar_view_anim_t: 1.0,
            tab_transition_t: 1.0,
            window_open_anim_t: 1.0,
            tool_drawer_anim_t: HashMap::new(),
            donate_selected_tier: 0,
            donate_copied_feedback: None,
            pp_rule_editing_id: None,
            pp_rule_draft_name: String::new(),
            pp_rule_draft_action: PostProcessActionType::ConvertMedia,
            pp_rule_draft_domain: String::new(),
            pp_rule_draft_exts: ".mkv, .webm".to_string(),
            pp_rule_draft_format: "mp4".to_string(),
            pp_rule_draft_target_dir: String::new(),
            pp_rule_draft_command: String::new(),
            pp_rule_draft_overwrite: false,
            pp_rule_draft_enabled: true,
            settings_tab: SettingsTab::General,
            diagnostics_sub_tab: DiagnosticsSubTab::Performance,
            hardware_info: SystemHardwareInfo::collect(),
            perf_telemetry_sampler: Arc::new(Mutex::new(AppTelemetrySampler::new())),
            perf_sample_in_flight: false,
            latest_resource_snap: AppResourceSnapshot::default(),
            perf_cpu_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            perf_ram_mb_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            perf_disk_io_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            windows_transparency_enabled: true,
            theme_category_filter: ThemeCategoryFilter::All,
            add_form: AddDownloadForm::default(),
            batch_form: BatchDownloadForm::default(),
            media_form: MediaDownloadForm {
                audio_extract_format: "mp3".to_string(),
                audio_bitrate_text: "192".to_string(),
                ..Default::default()
            },
            converter_form: MediaConverterForm::default(),
            torrent_form: TorrentSelectionForm::default(),
            browser_popup: None,
            remote_zip_form: RemoteZipForm::default(),
            refresh_form: RefreshAddressForm::default(),
            queue_form: QueueEditorForm::default(),
            rule_form: RuleEditorForm::default(),
            power_countdown: None,
            legal_tab: LegalDocTab::Disclaimer,
        }
    }

    pub fn has_accepted_legal_notice(&self) -> bool {
        self.settings.accepted_legal_notice_version == LEGAL_NOTICE_VERSION
    }

    pub fn sidebar_counts(&self) -> SidebarCounts {
        let mut c = SidebarCounts {
            all: self.downloads.len(),
            ..Default::default()
        };
        for d in &self.downloads {
            match d.status {
                DownloadStatus::Downloading
                | DownloadStatus::Probing
                | DownloadStatus::Verifying
                | DownloadStatus::PostProcessing => c.active += 1,
                DownloadStatus::Paused => c.paused += 1,
                DownloadStatus::Queued => c.queued += 1,
                DownloadStatus::Completed => c.completed += 1,
                DownloadStatus::Failed | DownloadStatus::Canceled => c.failed += 1,
                DownloadStatus::Seeding => c.torrent_seeding += 1,
            }
            match d.category.to_ascii_lowercase().as_str() {
                "video" => c.video += 1,
                "audio" => c.audio += 1,
                "documents" => c.documents += 1,
                "archives" => c.archives += 1,
                "programs" => c.programs += 1,
                _ => c.general += 1,
            }
            if d.protocol == DownloadProtocol::Media {
                c.media_all += 1;
            }
            if d.protocol == DownloadProtocol::Torrent {
                c.torrent_all += 1;
            }
        }
        c
    }

    pub fn filtered_downloads(&self) -> Vec<&DownloadItem> {
        let query = self.search_query.trim().to_ascii_lowercase();
        self.downloads
            .iter()
            .filter(|d| {
                if !self.queue_filter_id.is_empty() && d.queue_id != self.queue_filter_id {
                    return false;
                }
                let matches_sidebar = match self.sidebar_filter {
                    SidebarFilter::All => true,
                    SidebarFilter::Active => matches!(
                        d.status,
                        DownloadStatus::Downloading
                            | DownloadStatus::Probing
                            | DownloadStatus::Verifying
                            | DownloadStatus::PostProcessing
                    ),
                    SidebarFilter::Paused => d.status == DownloadStatus::Paused,
                    SidebarFilter::Queued => d.status == DownloadStatus::Queued,
                    SidebarFilter::Completed => d.status == DownloadStatus::Completed,
                    SidebarFilter::Failed => {
                        matches!(d.status, DownloadStatus::Failed | DownloadStatus::Canceled)
                    }
                    SidebarFilter::Category(cat) => d.category.eq_ignore_ascii_case(cat.name()),
                    SidebarFilter::MediaAll => d.protocol == DownloadProtocol::Media,
                    SidebarFilter::TorrentAll => d.protocol == DownloadProtocol::Torrent,
                    SidebarFilter::TorrentSeeding => {
                        d.protocol == DownloadProtocol::Torrent
                            && d.status == DownloadStatus::Seeding
                    }
                };
                if !matches_sidebar {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                d.filename.to_ascii_lowercase().contains(&query)
                    || d.url.to_ascii_lowercase().contains(&query)
                    || d.category.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn selected_download(&self) -> Option<&DownloadItem> {
        let id = self.selected_download_id.as_deref()?;
        self.downloads.iter().find(|d| d.id == id)
    }

    pub fn selected_chunks(&self) -> Vec<ChunkSnapshot> {
        if let Some(live) = self
            .selected_download_id
            .as_deref()
            .and_then(|id| self.live_snapshots.get(id))
            .map(|s| s.chunks.clone())
            .filter(|c| !c.is_empty())
        {
            return live;
        }
        self.selected_stored_chunks.clone()
    }

    pub fn title(&self, window_id: window::Id) -> String {
        match self.windows.get(&window_id) {
            Some(WindowKind::Main) => self.loc.tr("App_Title").to_string(),
            Some(WindowKind::AddDownload) => self.loc.tr("Dialog_Add_Title").to_string(),
            Some(WindowKind::BatchDownload) => self.loc.tr("Dialog_Batch_Title").to_string(),
            Some(WindowKind::MediaDownload) => self.loc.tr("Dialog_Media_Title").to_string(),
            Some(WindowKind::MediaConverter) => self.loc.tr("Dialog_Converter_Title").to_string(),
            Some(WindowKind::TorrentSelection) => self.loc.tr("Dialog_Torrent_Title").to_string(),
            Some(WindowKind::BrowserDownloadPopup) => {
                self.loc.tr("Dialog_BrowserPopup_Title").to_string()
            }
            Some(WindowKind::RemoteZipPicker) => self.loc.tr("Dialog_RemoteZip_Title").to_string(),
            Some(WindowKind::RefreshAddress(_)) => {
                self.loc.tr("Dialog_RefreshAddr_Title").to_string()
            }
            Some(WindowKind::TaskDetails(_)) => self.loc.tr("Dialog_TaskDetails_Title").to_string(),
            Some(WindowKind::QueueManager) => self.loc.tr("Dialog_Queues_Title").to_string(),
            Some(WindowKind::CategoryRules) => self.loc.tr("Dialog_Rules_Title").to_string(),
            Some(WindowKind::Settings) => self.loc.tr("Settings_Title").to_string(),
            Some(WindowKind::AppUpdate) => self.loc.tr("Dialog_AppUpdate_Title").to_string(),
            Some(WindowKind::Donate) => self.loc.tr("Dialog_Donate_Title").to_string(),
            Some(WindowKind::LegalNotice) => self.loc.tr("Dialog_Legal_Title").to_string(),
            Some(WindowKind::PowerCountdown) => self.loc.tr("Dialog_Power_Title").to_string(),
            Some(WindowKind::MiniWidget) => self.loc.tr("Widget_Mini_Title").to_string(),
            Some(WindowKind::DropZone) => self.loc.tr("Widget_DropZone_Title").to_string(),
            None => "JustDownIt V2".to_string(),
        }
    }

    pub fn theme(&self, _window_id: window::Id) -> Theme {
        self.palette.to_iced_theme()
    }

    pub fn style(&self, _theme: &Theme) -> iced::daemon::Appearance {
        iced::daemon::Appearance {
            background_color: with_alpha(self.palette.window_surface, 1.0),
            text_color: self.palette.text_primary,
        }
    }

    pub fn active_chart_style(&self) -> ChartStyle {
        if self.windows.values().any(|k| *k == WindowKind::Settings) {
            ChartStyle::from_id(&self.draft_settings.chart_style)
        } else {
            ChartStyle::from_id(&self.settings.chart_style)
        }
    }

    fn is_perf_monitor_visible(&self) -> bool {
        self.settings_tab == SettingsTab::Diagnostics
            && self.diagnostics_sub_tab == DiagnosticsSubTab::Performance
            && self.windows.values().any(|k| *k == WindowKind::Settings)
    }

    fn spawn_perf_sample_task(&mut self) -> Task<Message> {
        if self.perf_sample_in_flight {
            return Task::none();
        }
        self.perf_sample_in_flight = true;
        let sampler = Arc::clone(&self.perf_telemetry_sampler);
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    sampler.lock().map(|mut s| s.sample()).unwrap_or_default()
                })
                .await
                .unwrap_or_default()
            },
            Message::TelemetrySampled,
        )
    }

    fn has_smooth_glide_animation(&self) -> bool {
        if self.quitting {
            return false;
        }
        if self.mode_toast.is_some() {
            return true;
        }
        if !self.settings.enable_animations {
            return false;
        }
        let target_insp = if self.inspector_expanded { 152.0 } else { 0.0 };
        let insp_moving = (self.inspector_anim_height - target_insp).abs() > 0.5;
        let target_cat = if self.categories_expanded { 1.0 } else { 0.0 };
        let cat_moving = (self.categories_anim_t - target_cat).abs() > 0.006;
        let target_seg = if self.segment_tray_expanded { 1.0 } else { 0.0 };
        let seg_moving = (self.segment_tray_anim_t - target_seg).abs() > 0.006;
        let tool_drawer_moving = self.tool_drawer_anim_t.values().any(|&v| v < 0.992);
        let target_mode_pos = performance_mode_index(self.settings.performance_mode) as f32;
        let mode_moving = (self.mode_slide_pos - target_mode_pos).abs() > 0.004
            || self
                .mode_anim_start
                .is_some_and(|t| t.elapsed() < Duration::from_millis(320));
        insp_moving || cat_moving || seg_moving || tool_drawer_moving || mode_moving
    }

    fn has_update_neon_pulse(&self) -> bool {
        !self.quitting
            && self.settings.enable_animations
            && self.settings_tab == SettingsTab::Updates
            && self.windows.values().any(|k| *k == WindowKind::Settings)
            && (self
                .update_info
                .as_ref()
                .is_some_and(|u| u.is_update_available)
                || matches!(
                    self.app_update_ui.stage,
                    UpdateTransferStage::Downloading | UpdateTransferStage::VerifyingSha256
                ))
    }

    pub fn has_active_animation(&self) -> bool {
        self.has_smooth_glide_animation() || self.has_update_neon_pulse()
    }

    fn needs_fast_telemetry_tick(&self) -> bool {
        self.active_count > 0
            || self.update_progress_shared.is_some()
            || !self.tool_progress_shared.is_empty()
            || self.power_countdown.is_some()
            || self
                .browser_popup
                .as_ref()
                .is_some_and(|bp| bp.active_download_id.is_some())
    }

    pub fn mode_anim_progress(&self) -> f32 {
        if !self.settings.enable_animations {
            return 1.0;
        }
        match self.mode_anim_start {
            Some(start) => {
                let t = (start.elapsed().as_secs_f32() / 0.24).clamp(0.0, 1.0);
                crate::theme::ease_out_cubic(t)
            }
            None => 1.0,
        }
    }

    /// Subtle single-arch border accent glow (peaks softly at 20% and decays smoothly — no harsh flicker).
    pub fn mode_pulse_intensity(&self) -> f32 {
        if !self.settings.enable_animations {
            return 0.0;
        }
        match self.mode_anim_start {
            Some(start) => {
                let t = (start.elapsed().as_secs_f32() / 0.26).clamp(0.0, 1.0);
                if t >= 1.0 {
                    0.0
                } else {
                    (t * std::f32::consts::PI).sin() * (1.0 - t)
                }
            }
            None => 0.0,
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        // Adaptive telemetry tick: 250ms while transfers/updates are active, 500ms while Task
        // Manager performance monitor is visible, 750ms when completely idle.
        let tick_ms = if self.needs_fast_telemetry_tick() {
            250
        } else if self.is_perf_monitor_visible() {
            500
        } else {
            750
        };
        let mut subs = vec![
            iced::time::every(Duration::from_millis(tick_ms)).map(|_| Message::Tick),
            window::close_requests().map(Message::WindowCloseRequested),
            window::close_events().map(Message::WindowClosed),
            iced::event::listen_with(|event, _status, id| match event {
                iced::Event::Window(window::Event::FileDropped(path)) => {
                    Some(Message::FileDropped(id, path))
                }
                iced::Event::Window(window::Event::Resized(size)) => {
                    Some(Message::MainWindowResized(id, size))
                }
                iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                    // Record cursor coordinates lock-free WITHOUT emitting a Message so moving
                    // the mouse never forces full-window CPU repaints.
                    record_cursor_position(position);
                    None
                }
                iced::Event::Mouse(iced::mouse::Event::WheelScrolled { .. }) => {
                    // Track active wheel scrolling lock-free so Tick defers DB reloads without
                    // bouncing every wheel notch through update()/view().
                    record_wheel_scroll();
                    None
                }
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                    ..
                }) => Some(Message::CloseContextMenu),
                _ => None,
            }),
        ];
        if self.has_smooth_glide_animation() {
            // Smooth 60 FPS on GPU or 30 FPS on CPU software renderer strictly during short glides.
            let anim_ms = if self.settings.enable_gpu_acceleration {
                16
            } else {
                33
            };
            subs.push(iced::time::every(Duration::from_millis(anim_ms)).map(|_| Message::AnimTick));
        } else if self.has_update_neon_pulse() {
            // Gentle 10 FPS cadence for the neon update banner glow so CPU stays near 0%.
            subs.push(iced::time::every(Duration::from_millis(100)).map(|_| Message::AnimTick));
        }
        Subscription::batch(subs)
    }

    pub fn view(&self, window_id: window::Id) -> Element<'_, Message> {
        match self.windows.get(&window_id) {
            Some(WindowKind::Main) => views::main_window::view(self, window_id),
            Some(WindowKind::Settings) => views::settings_window::view(self, window_id),
            Some(kind) => views::dialogs::view(self, window_id, kind),
            None => iced::widget::text("Loading...").into(),
        }
    }

    fn open_or_focus_window(&mut self, kind: WindowKind) -> Task<Message> {
        if let Some((&existing_id, _)) = self.windows.iter().find(|(_, k)| **k == kind) {
            return Task::batch([
                window::minimize(existing_id, false),
                window::gain_focus(existing_id),
            ]);
        }

        let (size, level, resizable) = match kind {
            WindowKind::Main => (Size::new(1280.0, 780.0), window::Level::Normal, true),
            WindowKind::Settings => (Size::new(1080.0, 740.0), window::Level::Normal, true),
            WindowKind::AddDownload => (Size::new(660.0, 580.0), window::Level::Normal, true),
            WindowKind::BatchDownload => (Size::new(680.0, 540.0), window::Level::Normal, true),
            WindowKind::MediaDownload => (Size::new(780.0, 660.0), window::Level::Normal, true),
            WindowKind::MediaConverter => (Size::new(720.0, 540.0), window::Level::Normal, true),
            WindowKind::TorrentSelection => (Size::new(740.0, 600.0), window::Level::Normal, true),
            WindowKind::BrowserDownloadPopup => {
                (Size::new(620.0, 430.0), window::Level::AlwaysOnTop, true)
            }
            WindowKind::RemoteZipPicker => (Size::new(700.0, 540.0), window::Level::Normal, true),
            WindowKind::RefreshAddress(_) => {
                (Size::new(580.0, 350.0), window::Level::Normal, false)
            }
            WindowKind::TaskDetails(_) => (Size::new(860.0, 680.0), window::Level::Normal, true),
            WindowKind::QueueManager => (Size::new(740.0, 560.0), window::Level::Normal, true),
            WindowKind::CategoryRules => (Size::new(780.0, 600.0), window::Level::Normal, true),
            WindowKind::AppUpdate => (Size::new(740.0, 640.0), window::Level::Normal, true),
            WindowKind::Donate => (Size::new(710.0, 645.0), window::Level::Normal, false),
            WindowKind::LegalNotice => (Size::new(760.0, 600.0), window::Level::AlwaysOnTop, true),
            WindowKind::PowerCountdown => {
                (Size::new(480.0, 270.0), window::Level::AlwaysOnTop, false)
            }
            WindowKind::MiniWidget => (Size::new(308.0, 134.0), window::Level::AlwaysOnTop, false),
            WindowKind::DropZone => (Size::new(220.0, 156.0), window::Level::AlwaysOnTop, false),
        };

        let min_size = match kind {
            WindowKind::Main => Some(Size::new(1120.0, 660.0)),
            WindowKind::Settings => Some(Size::new(940.0, 640.0)),
            _ => None,
        };

        let (id, open_task) = window::open(window::Settings {
            size,
            min_size,
            icon: crate::widgets::brand::app_window_icon(),
            decorations: false,
            transparent: false,
            resizable,
            level,
            exit_on_close_request: false,
            ..Default::default()
        });
        self.windows.insert(id, kind);
        open_task.map(Message::WindowOpened)
    }

    fn close_window_kind(&mut self, kind: &WindowKind) -> Task<Message> {
        let ids: Vec<window::Id> = self
            .windows
            .iter()
            .filter_map(|(&id, k)| (k == kind).then_some(id))
            .collect();
        Task::batch(ids.into_iter().map(window::close))
    }

    fn refresh_palette_and_loc(&mut self) {
        set_active_font_family(&self.settings.font_family_name);
        self.loc = Localization::new(&self.settings.language);
        crate::theme::set_active_language(self.loc.effective());
        self.palette = AppearancePaletteBuilder::from_settings(&self.settings);
        jdi_platform::os_integration::apply_win32_window_glass(
            self.settings.window_opacity as f32,
            &self.settings.window_backdrop,
            self.palette.is_dark,
            self.settings.backdrop_blur_strength,
            self.palette.chrome_style.uses_sharp_window_corners(),
        );
        if let Some(t) = &self.tray {
            t.sync(&self.loc, self.settings.performance_mode);
        }
    }

    fn apply_draft_appearance_preview(&mut self) {
        set_active_font_family(&self.draft_settings.font_family_name);
        self.palette = AppearancePaletteBuilder::from_settings(&self.draft_settings);
        jdi_platform::os_integration::apply_win32_window_glass(
            self.draft_settings.window_opacity as f32,
            &self.draft_settings.window_backdrop,
            self.palette.is_dark,
            self.draft_settings.backdrop_blur_strength,
            self.palette.chrome_style.uses_sharp_window_corners(),
        );
    }

    pub fn sync_draft_text_fields(&mut self) {
        self.draft_max_conn_text = self.draft_settings.default_max_connections.to_string();
        self.draft_max_concurrent_text = self.draft_settings.max_concurrent_downloads.to_string();
        self.draft_global_limit_text =
            (self.draft_settings.global_speed_limit_bps / 1024).to_string();
        self.draft_ram_cap_text = self.draft_settings.max_write_buffer_ram_mb.to_string();
        self.draft_min_free_disk_text = self.draft_settings.minimum_free_disk_space_mb.to_string();
        self.draft_read_timeout_text = self.draft_settings.read_timeout_seconds.to_string();
        self.draft_remote_port_text = self.draft_settings.remote_web_api_port.to_string();
        self.draft_mode_toast_secs_text = format!(
            "{:.1}",
            self.draft_settings.mode_toast_duration_ms as f64 / 1000.0
        );
        self.draft_ext_min_size_text = self
            .draft_settings
            .extension_intercept_min_size_mb
            .to_string();
        let prof = self
            .draft_settings
            .performance_mode_profiles
            .profile(self.draft_settings.performance_mode);
        self.draft_mode_conns_text = prof.max_connections.to_string();
        self.draft_mode_concurrent_text = prof.max_concurrent_downloads.to_string();
        self.draft_mode_speed_cap_text = prof.speed_limit_kbps.to_string();
        self.draft_auto_turbo_mb_text = self.draft_settings.auto_turbo_large_file_mb.to_string();
    }

    fn reload_downloads_task(&mut self) -> Task<Message> {
        if self.downloads_reload_in_flight {
            return Task::none();
        }
        let Some(b) = self.backend.clone() else {
            return Task::none();
        };
        self.downloads_reload_in_flight = true;
        Task::perform(
            async move { b.load_downloads().await },
            Message::DownloadsLoaded,
        )
    }

    fn send_toast(&self, summary: &str, body: &str) {
        if !self.settings.enable_toast_notifications {
            return;
        }
        let s = summary.to_string();
        let b = body.to_string();
        std::thread::spawn(move || {
            let _ = notify_rust::Notification::new()
                .appname("JustDownIt V2")
                .summary(&s)
                .body(&b)
                .show();
        });
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::BackendReady(res) => match *res {
                Ok((backend, mut loaded_settings)) => {
                    // Preserve legal acceptance if the user already clicked Accept while BackendReady was in flight.
                    let accepted_during_boot = self.settings.accepted_legal_notice_version
                        == LEGAL_NOTICE_VERSION
                        && loaded_settings.accepted_legal_notice_version != LEGAL_NOTICE_VERSION;
                    if accepted_during_boot {
                        loaded_settings.accepted_legal_notice_version =
                            LEGAL_NOTICE_VERSION.to_string();
                    }
                    self.settings = loaded_settings.clone();
                    self.draft_settings = loaded_settings.clone();
                    self.prev_performance_mode = self.settings.performance_mode;
                    self.mode_slide_pos =
                        performance_mode_index(self.settings.performance_mode) as f32;
                    self.sync_draft_text_fields();
                    self.refresh_palette_and_loc();
                    let sink = loaded_settings
                        .enable_detailed_activity_log
                        .then(|| self.boot.paths.base_dir().join("logs").join("activity.log"));
                    ActivityLog::set_file_sink(sink);
                    ActivityLog::record(
                        "INFO",
                        "App",
                        &format!(
                            "Backend ready (portable={}, detailed_log={}, gpu={})",
                            self.boot.paths.is_portable_mode(),
                            loaded_settings.enable_detailed_activity_log,
                            loaded_settings.enable_gpu_acceleration
                        ),
                    );
                    self.activity_log_preview = ActivityLog::snapshot(240);
                    self.yt_dlp_installed = backend.media_engine.is_available();
                    self.ffmpeg_installed = backend.media_engine.is_ffmpeg_available();
                    self.browser_dl_rx = Some(backend.ipc_bridge.subscribe_download_intercepted());
                    self.browser_media_rx =
                        Some(backend.ipc_bridge.subscribe_media_download_requested());
                    self.queue_done_rx = Some(backend.queue_manager.subscribe_queue_completed());
                    self.show_main_rx = Some(backend.ipc_bridge.subscribe_show_main());
                    self.backend = Some(Arc::clone(&backend));

                    let mut tasks = vec![
                        self.reload_downloads_task(),
                        Task::perform(
                            {
                                let b = Arc::clone(&backend);
                                async move { b.load_queues().await }
                            },
                            Message::QueuesLoaded,
                        ),
                        Task::perform(
                            {
                                let b = Arc::clone(&backend);
                                async move { b.load_category_rules().await }
                            },
                            Message::RulesLoaded,
                        ),
                    ];

                    if accepted_during_boot {
                        let b = Arc::clone(&backend);
                        let s = loaded_settings.clone();
                        tasks.push(Task::perform(
                            async move {
                                let _ = b.settings_store.save(&s).await;
                            },
                            |_| Message::Noop,
                        ));
                    }

                    if loaded_settings.accepted_legal_notice_version != LEGAL_NOTICE_VERSION
                        && !self.boot.start_minimized
                    {
                        tasks.push(self.open_or_focus_window(WindowKind::LegalNotice));
                    }

                    if loaded_settings.auto_check_for_updates {
                        let b = Arc::clone(&backend);
                        tasks.push(Task::perform(
                            async move {
                                b.app_updater
                                    .check_for_update()
                                    .await
                                    .map_err(|e| e.to_string())
                            },
                            Message::AppUpdateChecked,
                        ));
                    }

                    // Enqueue any CLI URLs / magnet links / local .torrent files passed at launch.
                    for raw_url in self.boot.initial_urls.clone() {
                        let b = Arc::clone(&backend);
                        let settings_snapshot = loaded_settings.clone();
                        let dir = loaded_settings.default_download_directory.clone();
                        tasks.push(Task::perform(
                            async move {
                                let _ = b
                                    .ensure_torrent_ready_for_url(&raw_url, &settings_snapshot)
                                    .await;
                                let hint = infer_filename_hint(&raw_url);
                                let (category, save_directory) = match b
                                    .categorizer
                                    .resolve(&hint, &raw_url, &PathBuf::from(&dir))
                                    .await
                                {
                                    Ok(r) => (Some(r.category_name), r.target_directory),
                                    Err(_) => (None, dir),
                                };
                                b.engine
                                    .enqueue(DownloadRequest {
                                        url: raw_url,
                                        save_directory,
                                        category,
                                        auto_start: true,
                                        ..Default::default()
                                    })
                                    .await
                                    .map(|d| format!("Added {}", d.filename))
                                    .map_err(|e| e.to_string())
                            },
                            Message::ActionDone,
                        ));
                    }

                    Task::batch(tasks)
                }
                Err(e) => {
                    self.status_banner = Some(format!("Startup error: {e}"));
                    Task::none()
                }
            },

            Message::Noop => Task::none(),
            Message::Tick => {
                self.tick_counter = self.tick_counter.wrapping_add(1);
                let mut tasks = Vec::new();

                // 1. Poll live telemetry from DownloadEngine
                if let Some(b) = &self.backend {
                    let items = b.engine.active_snapshots();
                    let aggregate: f64 = items.iter().map(|s| s.speed_bytes_per_second).sum();
                    self.aggregate_speed_bps = aggregate;
                    self.active_count = items.len();
                    let has_nonzero_history = self.speed_history.iter().any(|&v| v > 0.0);
                    if aggregate > 0.0 || has_nonzero_history {
                        self.speed_history.pop_front();
                        self.speed_history.push_back(aggregate);
                    }
                    if !items.is_empty() || !self.live_snapshots.is_empty() {
                        self.live_snapshots.clear();
                        for item in items {
                            self.live_snapshots.insert(item.download_id.clone(), item);
                        }
                    }

                    // Keep Browser Download Popup's per-task speed sparkline live even when Main is closed/hidden
                    if let Some(bp) = &mut self.browser_popup {
                        if let Some(dl_id) = &bp.active_download_id {
                            let task_speed = self
                                .live_snapshots
                                .get(dl_id)
                                .map(|s| s.speed_bytes_per_second)
                                .unwrap_or(0.0);
                            if bp.speed_samples.len() >= 42 {
                                bp.speed_samples.pop_front();
                            }
                            bp.speed_samples.push_back(task_speed);
                        }
                    }

                    // Event-driven DB reload when DownloadEngine revision bumps, plus a slow
                    // safety-net cadence (60 ticks) for external IPC/Web/QueueManager updates.
                    // Only advance `last_seen_engine_rev` once the reload actually launches so
                    // bumps arriving mid-reload trigger an immediate follow-up refresh.
                    let rev = b.engine.data_revision();
                    let rev_changed = rev != self.last_seen_engine_rev;
                    let safety_refresh = self.tick_counter.is_multiple_of(60);
                    let actively_scrolling = is_wheel_scrolling_recently(320)
                        || self
                            .last_list_scroll_at
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(320));
                    if (rev_changed || safety_refresh)
                        && !self.downloads_reload_in_flight
                        && !actively_scrolling
                    {
                        self.last_seen_engine_rev = rev;
                        let bc_opt = self.backend.clone();
                        let sel_logs_id = if self.inspector_tab == InspectorTab::Logs
                            && !self.logs_reload_in_flight
                        {
                            self.selected_download_id.clone()
                        } else {
                            None
                        };
                        tasks.push(self.reload_downloads_task());
                        if let (Some(bc), Some(sel_id)) = (bc_opt, sel_logs_id) {
                            self.logs_reload_in_flight = true;
                            tasks.push(Task::perform(
                                async move {
                                    let logs = bc.load_logs(&sel_id).await;
                                    (sel_id, logs)
                                },
                                |(id, logs)| Message::LogsLoaded(id, logs),
                            ));
                        }
                    }
                }

                // 1b. Poll live App Update transfer telemetry when downloading an update
                if let Some(shared) = &self.update_progress_shared {
                    if let Ok(snap) = shared.lock() {
                        self.app_update_ui.stage = snap.stage;
                        self.app_update_ui.downloaded_bytes = snap.downloaded_bytes;
                        self.app_update_ui.total_bytes = snap.total_bytes;
                        self.app_update_ui.speed_bps = snap.speed_bps;
                        self.app_update_ui.eta_seconds = snap.eta_seconds;
                        self.app_update_ui.push_speed_sample(snap.speed_bps);
                        if !snap.message.is_empty() {
                            self.app_update_ui.status_message = snap.message.clone();
                        }
                    }
                }

                // 1c. Poll live Tool download/repair telemetry independently for EVERY active tool
                for (tool_id, shared) in &self.tool_progress_shared {
                    if let Ok(snap) = shared.lock() {
                        if let Some(active) = self.active_tool_transfers.get_mut(tool_id) {
                            active.update(snap.clone());
                        }
                    }
                }

                // 1d. Periodically refresh Diagnostics live activity log or Task Manager telemetry
                let settings_open = self.windows.values().any(|k| *k == WindowKind::Settings);
                if settings_open && self.settings_tab == SettingsTab::Diagnostics {
                    match self.diagnostics_sub_tab {
                        DiagnosticsSubTab::Performance => {
                            let cadence = if self.needs_fast_telemetry_tick() {
                                4
                            } else {
                                2
                            };
                            if self.tick_counter.is_multiple_of(cadence) {
                                tasks.push(self.spawn_perf_sample_task());
                            }
                        }
                        DiagnosticsSubTab::StorageLogs => {
                            if self.tick_counter.is_multiple_of(4)
                                && !is_wheel_scrolling_recently(350)
                            {
                                self.activity_log_preview = ActivityLog::snapshot(240);
                            }
                        }
                    }
                }

                // 2. Poll System Tray actions
                if let Some(tray) = &self.tray {
                    for action in tray.poll_actions() {
                        match action {
                            TrayAction::ShowMain => {
                                jdi_platform::os_integration::bring_process_windows_to_front();
                                tasks.push(self.open_or_focus_window(WindowKind::Main));
                            }
                            TrayAction::AddDownload => {
                                tasks.push(self.open_or_focus_window(WindowKind::AddDownload));
                            }
                            TrayAction::PauseAll => {
                                tasks.push(self.update(Message::StopAll));
                            }
                            TrayAction::ResumeAll => {
                                if let Some(b) = self.backend.clone() {
                                    let settings_snapshot = self.settings.clone();
                                    let ids: Vec<String> = self
                                        .downloads
                                        .iter()
                                        .filter(|d| {
                                            matches!(
                                                d.status,
                                                DownloadStatus::Paused | DownloadStatus::Queued
                                            )
                                        })
                                        .map(|d| d.id.clone())
                                        .collect();
                                    tasks.push(Task::perform(
                                        async move {
                                            for id in ids {
                                                let _ = b
                                                    .ensure_torrent_ready_for_item(
                                                        &id,
                                                        &settings_snapshot,
                                                    )
                                                    .await;
                                                let _ = b.engine.resume(&id).await;
                                            }
                                            Ok("Resumed paused tasks".to_string())
                                        },
                                        Message::ActionDone,
                                    ));
                                }
                            }
                            TrayAction::ToggleMiniWidget => {
                                if self.windows.values().any(|k| *k == WindowKind::MiniWidget) {
                                    self.settings.enable_mini_widget = false;
                                    self.draft_settings.enable_mini_widget = false;
                                    tasks.push(self.close_window_kind(&WindowKind::MiniWidget));
                                } else {
                                    self.settings.enable_mini_widget = true;
                                    self.draft_settings.enable_mini_widget = true;
                                    tasks.push(self.open_or_focus_window(WindowKind::MiniWidget));
                                }
                                if let Some(b) = self.backend.clone() {
                                    let s = self.settings.clone();
                                    tasks.push(Task::perform(
                                        async move {
                                            let _ = b.settings_store.save(&s).await;
                                        },
                                        |_| Message::Noop,
                                    ));
                                }
                            }
                            TrayAction::ToggleDropZone => {
                                if self.windows.values().any(|k| *k == WindowKind::DropZone) {
                                    self.settings.enable_drop_zone = false;
                                    self.draft_settings.enable_drop_zone = false;
                                    tasks.push(self.close_window_kind(&WindowKind::DropZone));
                                } else {
                                    self.settings.enable_drop_zone = true;
                                    self.draft_settings.enable_drop_zone = true;
                                    tasks.push(self.open_or_focus_window(WindowKind::DropZone));
                                }
                                if let Some(b) = self.backend.clone() {
                                    let s = self.settings.clone();
                                    tasks.push(Task::perform(
                                        async move {
                                            let _ = b.settings_store.save(&s).await;
                                        },
                                        |_| Message::Noop,
                                    ));
                                }
                            }
                            TrayAction::OpenSettings => {
                                self.draft_settings = self.settings.clone();
                                self.sync_draft_text_fields();
                                tasks.push(self.open_or_focus_window(WindowKind::Settings));
                            }
                            TrayAction::OpenDonate => {
                                tasks.push(self.open_or_focus_window(WindowKind::Donate));
                            }
                            TrayAction::SetPerformanceMode(mode) => {
                                tasks.push(self.update(Message::SetPerformanceMode(mode)));
                            }
                            TrayAction::Quit => {
                                return self.update(Message::QuitApp);
                            }
                        }
                    }
                }

                // 3. Poll Browser Extension & Single-Instance IPC events (lag-resilient)
                let mut should_show_main = false;
                if let Some(rx) = &mut self.show_main_rx {
                    loop {
                        match rx.try_recv() {
                            Ok(()) => should_show_main = true,
                            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                                should_show_main = true;
                            }
                            Err(_) => break,
                        }
                    }
                }
                if should_show_main {
                    jdi_platform::os_integration::bring_process_windows_to_front();
                    tasks.push(self.open_or_focus_window(WindowKind::Main));
                    if !self.has_accepted_legal_notice() {
                        tasks.push(self.open_or_focus_window(WindowKind::LegalNotice));
                    }
                }

                let mut dl_ev = None;
                if let Some(rx) = &mut self.browser_dl_rx {
                    loop {
                        match rx.try_recv() {
                            Ok(ev) => {
                                dl_ev = Some(ev);
                                break;
                            }
                            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                }
                if let Some(ev) = dl_ev {
                    ActivityLog::record(
                        "INFO",
                        "IPC",
                        &format!("HTTP capture: {} ({})", ev.filename, ev.url),
                    );
                    self.browser_popup = Some(BrowserPopupForm {
                        url: ev.url,
                        filename: ev.filename,
                        save_dir: ev.save_directory,
                        category: ev.category,
                        reported_size: ev.reported_file_size,
                        headers: ev.headers,
                        cookies: ev.cookies,
                        active_download_id: None,
                        starting: false,
                        error: None,
                        speed_samples: VecDeque::from(vec![0.0; 42]),
                    });
                    tasks.push(self.open_or_focus_window(WindowKind::BrowserDownloadPopup));
                }

                let mut media_ev = None;
                if let Some(rx) = &mut self.browser_media_rx {
                    loop {
                        match rx.try_recv() {
                            Ok(ev) => {
                                media_ev = Some(ev);
                                break;
                            }
                            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                }
                if let Some(ev) = media_ev {
                    ActivityLog::record(
                        "INFO",
                        "IPC",
                        &format!("Media request captured: {}", ev.url),
                    );
                    self.media_form.url = ev.url;
                    self.media_form.suggested_title = ev.title.unwrap_or_default();
                    self.media_form.cookies = ev.cookies.unwrap_or_default();
                    self.media_form.referer = ev.referer.unwrap_or_default();
                    self.media_form.user_agent = ev.user_agent.unwrap_or_default();
                    self.media_form.info = None;
                    self.media_form.error = None;
                    let raw_preset = ev.format_preset.unwrap_or_default();
                    let preset_lower = raw_preset.trim().to_ascii_lowercase();
                    if matches!(
                        preset_lower.as_str(),
                        "mp3" | "audio" | "m4a" | "flac" | "opus" | "wav" | "aac"
                    ) {
                        self.media_form.audio_only = true;
                        self.media_form.audio_extract_format = if preset_lower == "audio" {
                            "mp3".to_string()
                        } else {
                            preset_lower
                        };
                        self.media_form.format_id = "bestaudio/best".to_string();
                    } else {
                        self.media_form.audio_only = false;
                        self.media_form.format_id =
                            jdi_core::media::yt_dlp::normalize_yt_dlp_format_id(&raw_preset, false);
                    }
                    tasks.push(self.open_or_focus_window(WindowKind::MediaDownload));
                    tasks.push(self.update(Message::MediaProbe));
                }

                let mut queue_ev = None;
                if let Some(rx) = &mut self.queue_done_rx {
                    loop {
                        match rx.try_recv() {
                            Ok(ev) => {
                                queue_ev = Some(ev);
                                break;
                            }
                            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                }
                if let Some(ev) = queue_ev {
                    self.send_toast(
                        "Queue Completed",
                        &format!("Queue '{}' finished.", ev.queue_name),
                    );
                    if ev.post_action != PostCompletionAction::None {
                        self.power_countdown = Some(PowerCountdownState {
                            queue_name: ev.queue_name,
                            action: ev.post_action,
                            seconds_remaining: 60,
                        });
                        tasks.push(self.open_or_focus_window(WindowKind::PowerCountdown));
                    }
                }

                // 4. Tick Power Countdown once per second (every 4 ticks)
                if self.tick_counter.is_multiple_of(4) {
                    let mut trigger_power = false;
                    if let Some(pc) = &mut self.power_countdown {
                        if pc.seconds_remaining <= 1 {
                            trigger_power = true;
                        } else {
                            pc.seconds_remaining -= 1;
                        }
                    }
                    if trigger_power {
                        tasks.push(self.update(Message::PowerExecuteNow));
                    }
                }

                // 5. Off-thread Clipboard URL Monitor (every ~1.5s = 6 ticks, never blocks UI thread)
                if self.settings.enable_clipboard_monitor
                    && !self.clipboard_poll_in_flight
                    && self.tick_counter.is_multiple_of(6)
                {
                    self.clipboard_poll_in_flight = true;
                    tasks.push(Task::perform(
                        async move {
                            tokio::task::spawn_blocking(|| {
                                arboard::Clipboard::new()
                                    .ok()
                                    .and_then(|mut cb| cb.get_text().ok())
                            })
                            .await
                            .ok()
                            .flatten()
                        },
                        Message::ClipboardPolled,
                    ));
                }

                Task::batch(tasks)
            }

            Message::ClipboardPolled(opt_text) => {
                self.clipboard_poll_in_flight = false;
                if let Some(text) = opt_text {
                    if !text.is_empty() && text != self.last_clipboard_text {
                        self.last_clipboard_text = text.clone();
                        let urls = ClipboardUrlParser::extract_urls(&text);
                        if let Some(first) = urls.first() {
                            if first.starts_with("magnet:?") {
                                self.torrent_form.source = first.clone();
                                return self.open_or_focus_window(WindowKind::TorrentSelection);
                            }
                            self.add_form.url = first.clone();
                            self.status_banner = Some(format!("Clipboard link detected: {first}"));
                        }
                    }
                }
                Task::none()
            }

            Message::OpenWindow(kind) => {
                self.context_menu = None;
                if kind == WindowKind::Settings {
                    self.draft_settings = self.settings.clone();
                    self.sync_draft_text_fields();
                    self.windows_transparency_enabled =
                        jdi_platform::os_integration::is_windows_transparency_enabled();
                    let open_task = self.open_or_focus_window(kind);
                    if self.settings_tab == SettingsTab::Diagnostics
                        && self.diagnostics_sub_tab == DiagnosticsSubTab::Performance
                    {
                        let sample_task = self.spawn_perf_sample_task();
                        return Task::batch([open_task, sample_task]);
                    }
                    return open_task;
                } else if let WindowKind::RefreshAddress(ref id) = kind {
                    self.refresh_form.download_id = id.clone();
                    if let Some(dl) = self.downloads.iter().find(|d| d.id == *id) {
                        self.refresh_form.new_url = dl.url.clone();
                    }
                } else if let WindowKind::TaskDetails(ref id) = kind {
                    // Close any previously open TaskDetails window so `task_details_state` stays 1:1
                    let close_old_ids: Vec<window::Id> = self
                        .windows
                        .iter()
                        .filter_map(|(&wid, k)| {
                            matches!(k, WindowKind::TaskDetails(old_id) if old_id != id)
                                .then_some(wid)
                        })
                        .collect();
                    let close_old_task = Task::batch(close_old_ids.into_iter().map(window::close));
                    self.selected_download_id = Some(id.clone());
                    self.task_details_state = TaskDetailsInspectState {
                        download_id: id.clone(),
                        ..Default::default()
                    };
                    let open_task = self.open_or_focus_window(kind.clone());
                    if let Some(dl) = self.downloads.iter().find(|d| d.id == *id).cloned() {
                        let id_owned = id.clone();
                        let preview_task = Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    load_task_details_preview(&dl.final_path, &dl.temp_path)
                                })
                                .await
                                .unwrap_or((None, None, false, None))
                            },
                            move |(img, txt, exists, bytes)| {
                                Message::TaskDetailsPreviewLoaded(
                                    id_owned.clone(),
                                    img,
                                    txt,
                                    exists,
                                    bytes,
                                )
                            },
                        );
                        return Task::batch([close_old_task, open_task, preview_task]);
                    }
                    return Task::batch([close_old_task, open_task]);
                }
                self.open_or_focus_window(kind)
            }
            Message::WindowOpened(id) => {
                jdi_platform::os_integration::apply_win32_window_glass(
                    self.settings.window_opacity as f32,
                    &self.settings.window_backdrop,
                    self.palette.is_dark,
                    self.settings.backdrop_blur_strength,
                    self.palette.chrome_style.uses_sharp_window_corners(),
                );
                if matches!(
                    self.windows.get(&id),
                    Some(WindowKind::Main | WindowKind::BrowserDownloadPopup)
                ) {
                    jdi_platform::os_integration::bring_process_windows_to_front();
                    return window::gain_focus(id);
                }
                Task::none()
            }
            Message::WindowCloseRequested(id) => {
                let kind = self.windows.get(&id).cloned();
                if matches!(kind, Some(WindowKind::LegalNotice))
                    && !self.has_accepted_legal_notice()
                {
                    return self.update(Message::QuitApp);
                }
                // Closing a floating widget explicitly disables its setting so saving Settings
                // later never resurrects it unexpectedly as an always-on-top overlay.
                if matches!(kind, Some(WindowKind::MiniWidget | WindowKind::DropZone)) {
                    if matches!(kind, Some(WindowKind::MiniWidget)) {
                        self.settings.enable_mini_widget = false;
                        self.draft_settings.enable_mini_widget = false;
                    } else {
                        self.settings.enable_drop_zone = false;
                        self.draft_settings.enable_drop_zone = false;
                    }
                    let mut tasks = vec![window::close(id)];
                    if let Some(b) = self.backend.clone() {
                        let s = self.settings.clone();
                        tasks.push(Task::perform(
                            async move {
                                let _ = b.apply_settings(&s).await;
                            },
                            |_| Message::Noop,
                        ));
                    }
                    return Task::batch(tasks);
                }
                if matches!(kind, Some(WindowKind::Settings)) {
                    // Revert unsaved live preview theme/language changes when closing Settings via Cancel/X.
                    self.draft_settings = self.settings.clone();
                    self.sync_draft_text_fields();
                    self.refresh_palette_and_loc();
                    return window::close(id);
                }
                let is_main = matches!(kind, Some(WindowKind::Main));
                if is_main && self.settings.minimize_to_tray_on_close && self.tray.is_some() {
                    window::close(id)
                } else if is_main {
                    self.update(Message::QuitApp)
                } else {
                    window::close(id)
                }
            }
            Message::WindowClosed(id) => {
                let removed = self.windows.remove(&id);
                if matches!(removed, Some(WindowKind::Settings)) {
                    let needs_revert = self.draft_settings.theme != self.settings.theme
                        || self.draft_settings.theme_preset != self.settings.theme_preset
                        || self.draft_settings.accent_color_hex != self.settings.accent_color_hex
                        || self.draft_settings.language != self.settings.language
                        || self.draft_settings.window_backdrop != self.settings.window_backdrop
                        || (self.draft_settings.window_opacity - self.settings.window_opacity)
                            .abs()
                            > 0.001
                        || self.draft_settings.font_family_name != self.settings.font_family_name
                        || self.draft_settings.chart_style != self.settings.chart_style;
                    self.draft_settings = self.settings.clone();
                    self.sync_draft_text_fields();
                    if needs_revert {
                        self.refresh_palette_and_loc();
                    }
                }
                if self.windows.is_empty() && self.tray.is_none() {
                    return iced::exit();
                }
                Task::none()
            }
            Message::DragWindow(id) => window::drag(id),
            Message::MinimizeWindow(id) => window::minimize(id, true),
            Message::MaximizeWindow(id) => window::toggle_maximize(id),

            Message::FileDropped(_id, path) => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if ext == "torrent" {
                    self.torrent_form.source = path.to_string_lossy().into_owned();
                    return self.open_or_focus_window(WindowKind::TorrentSelection);
                }
                if matches!(
                    ext.as_str(),
                    "mp4" | "mkv" | "webm" | "avi" | "mov" | "mp3" | "wav" | "flac" | "m4a"
                ) {
                    self.converter_form
                        .files
                        .push(path.to_string_lossy().into_owned());
                    return self.open_or_focus_window(WindowKind::MediaConverter);
                }
                if matches!(ext.as_str(), "json" | "yaml" | "yml")
                    && std::fs::metadata(&path).is_ok_and(|m| m.len() <= 2 * 1024 * 1024)
                {
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("theme.json");
                        if let Ok(payload) =
                            ExternalThemeImporter::parse_file_content(name, &content)
                        {
                            payload.apply_to(&mut self.settings);
                            self.draft_settings = self.settings.clone();
                            self.refresh_palette_and_loc();
                            self.status_banner = Some(format!("Imported theme '{}'", payload.name));
                            if let Some(b) = self.backend.clone() {
                                let s = self.settings.clone();
                                return Task::perform(
                                    async move {
                                        b.apply_settings(&s)
                                            .await
                                            .map(|_| "Theme saved".to_string())
                                            .map_err(|e| e.to_string())
                                    },
                                    Message::ActionDone,
                                );
                            }
                        }
                    }
                }
                Task::none()
            }

            Message::QuitApp => {
                if self.quitting {
                    return Task::none();
                }
                self.quitting = true;
                // Immediately terminate the system tray thread & remove its icon so it never
                // hangs shutdown or leaves a ghost taskbar icon behind.
                if let Some(tray) = self.tray.take() {
                    tray.shutdown();
                }
                // Close all open windows immediately so the UI feels instant (< 30ms).
                let mut tasks: Vec<Task<Message>> =
                    self.windows.keys().copied().map(window::close).collect();
                if let Some(b) = self.backend.clone() {
                    tasks.push(Task::perform(
                        async move {
                            let _ = tokio::time::timeout(Duration::from_millis(1600), b.shutdown())
                                .await;
                        },
                        |_| Message::ShutdownComplete,
                    ));
                    return Task::batch(tasks);
                }
                tasks.push(iced::exit());
                Task::batch(tasks)
            }
            Message::ShutdownComplete => {
                // Watchdog: in iced 0.13 on Windows, `iced::exit()` can stall if all windows were
                // already closed (e.g. quitting from the system tray while minimized). Guarantee
                // hard process exit within 350ms so `.justdownit.lock` is always released cleanly.
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(350));
                    std::process::exit(0);
                });
                iced::exit()
            }

            Message::DownloadsLoaded(items) => {
                self.downloads_reload_in_flight = false;
                self.downloads = items;
                Task::none()
            }
            Message::QueuesLoaded(qs) => {
                self.queues = qs;
                Task::none()
            }
            Message::RulesLoaded(rules) => {
                self.category_rules = rules;
                Task::none()
            }
            Message::LogsLoaded(id, logs) => {
                self.logs_reload_in_flight = false;
                if self.selected_download_id.as_deref() == Some(id.as_str()) {
                    self.selected_logs = logs;
                }
                Task::none()
            }
            Message::ChunksLoaded(id, chunks) => {
                if self.selected_download_id.as_deref() == Some(id.as_str()) {
                    self.selected_stored_chunks = chunks;
                }
                Task::none()
            }
            Message::ToolStatusRefreshed(yt, ff) => {
                self.yt_dlp_installed = yt;
                self.ffmpeg_installed = ff;
                Task::none()
            }
            Message::ActionDone(Ok(msg)) => {
                if !msg.is_empty() {
                    self.status_banner = Some(msg);
                }
                self.reload_downloads_task()
            }
            Message::ActionDone(Err(err)) => {
                ActivityLog::record("ERROR", "App", &err);
                self.status_banner = Some(format!("Error: {err}"));
                Task::none()
            }

            // Main window interactions
            Message::SetSidebarFilter(f) => {
                if self.sidebar_filter != f {
                    self.sidebar_filter = f;
                    self.visible_rows_limit = 100;
                }
                Task::none()
            }
            Message::ToggleCategoriesExpanded => {
                self.categories_expanded = !self.categories_expanded;
                if self.settings.enable_animations {
                    self.last_anim_tick = Some(std::time::Instant::now());
                } else {
                    self.categories_anim_t = if self.categories_expanded { 1.0 } else { 0.0 };
                }
                Task::none()
            }
            Message::SetQueueFilter(qid) => {
                if self.queue_filter_id != qid {
                    self.queue_filter_id = qid;
                    self.visible_rows_limit = 100;
                }
                Task::none()
            }
            Message::SearchChanged(q) => {
                if self.search_query != q {
                    self.search_query = q;
                    self.visible_rows_limit = 100;
                }
                Task::none()
            }
            Message::LoadMoreDownloads => {
                self.visible_rows_limit = self.visible_rows_limit.saturating_add(100);
                Task::none()
            }
            Message::ShowAllDownloads => {
                self.visible_rows_limit = usize::MAX;
                Task::none()
            }
            Message::SetBulkMode(bulk) => {
                if self.bulk_mode != bulk {
                    self.bulk_mode = bulk;
                    if !bulk {
                        self.checked_ids.clear();
                    }
                }
                Task::none()
            }
            Message::SelectDownload(id) => {
                self.selected_download_id = Some(id.clone());
                self.selected_stored_chunks.clear();
                if let Some(b) = self.backend.clone() {
                    let b_logs = Arc::clone(&b);
                    let id_logs = id.clone();
                    let t_logs = Task::perform(
                        async move {
                            let logs = b_logs.load_logs(&id_logs).await;
                            (id_logs, logs)
                        },
                        |(id, logs)| Message::LogsLoaded(id, logs),
                    );
                    let t_chunks = Task::perform(
                        async move {
                            let chunks = b.load_chunks(&id).await;
                            (id, chunks)
                        },
                        |(id, chunks)| Message::ChunksLoaded(id, chunks),
                    );
                    return Task::batch([t_logs, t_chunks]);
                }
                Task::none()
            }
            Message::ToggleRowChecked(id) => {
                if !self.checked_ids.remove(&id) {
                    self.checked_ids.insert(id);
                }
                Task::none()
            }
            Message::SelectAllFiltered => {
                let ids: Vec<String> = self
                    .filtered_downloads()
                    .into_iter()
                    .map(|d| d.id.clone())
                    .collect();
                self.checked_ids.extend(ids);
                Task::none()
            }
            Message::ClearSelection => {
                self.checked_ids.clear();
                Task::none()
            }
            Message::StartDownload(id) | Message::ResumeDownload(id) => {
                self.context_menu = None;
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let settings_snapshot = self.settings.clone();
                Task::perform(
                    async move {
                        let _ = b
                            .ensure_torrent_ready_for_item(&id, &settings_snapshot)
                            .await;
                        b.engine
                            .resume(&id)
                            .await
                            .map(|_| "Started download".to_string())
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::PauseDownload(id) => {
                self.context_menu = None;
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        b.engine
                            .pause(&id)
                            .await
                            .map(|_| "Paused download".to_string())
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::CancelDownload(id) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        b.engine
                            .cancel(&id, false)
                            .await
                            .map(|_| "Canceled download".to_string())
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::DeleteDownload(id, delete_file) => {
                self.context_menu = None;
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                self.checked_ids.remove(&id);
                if self.selected_download_id.as_deref() == Some(id.as_str()) {
                    self.selected_download_id = None;
                }
                Task::perform(
                    async move {
                        let _ = b.engine.cancel(&id, delete_file).await;
                        b.download_repo
                            .delete(&id)
                            .await
                            .map(|_| "Removed download".to_string())
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::BulkStart => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let settings_snapshot = self.settings.clone();
                let ids: Vec<String> = self.checked_ids.iter().cloned().collect();
                Task::perform(
                    async move {
                        for id in ids {
                            let _ = b
                                .ensure_torrent_ready_for_item(&id, &settings_snapshot)
                                .await;
                            let _ = b.engine.resume(&id).await;
                        }
                        Ok("Started selected tasks".to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::BulkPause => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let ids: Vec<String> = self.checked_ids.iter().cloned().collect();
                Task::perform(
                    async move {
                        for id in ids {
                            let _ = b.engine.pause(&id).await;
                        }
                        Ok("Paused selected tasks".to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::BulkDelete(delete_files) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let ids: Vec<String> = self.checked_ids.drain().collect();
                Task::perform(
                    async move {
                        for id in ids {
                            let _ = b.engine.cancel(&id, delete_files).await;
                            let _ = b.download_repo.delete(&id).await;
                        }
                        Ok("Deleted selected tasks".to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::StopAll => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let ids: Vec<String> = self
                    .downloads
                    .iter()
                    .filter(|d| {
                        matches!(
                            d.status,
                            DownloadStatus::Downloading | DownloadStatus::Probing
                        )
                    })
                    .map(|d| d.id.clone())
                    .collect();
                Task::perform(
                    async move {
                        for id in ids {
                            let _ = b.engine.pause(&id).await;
                        }
                        Ok("Paused all active downloads".to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::OpenDownloadedFile(id) => {
                self.context_menu = None;
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    let target = if std::path::Path::new(&d.final_path).exists() {
                        d.final_path.clone()
                    } else {
                        d.save_directory.clone()
                    };
                    let _ = open::that(target);
                }
                Task::none()
            }
            Message::RevealDownloadFolder(id) => {
                self.context_menu = None;
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    let path = if std::path::Path::new(&d.final_path).exists() {
                        PathBuf::from(&d.final_path)
                    } else {
                        PathBuf::from(&d.save_directory)
                    };
                    let _ = jdi_platform::os_integration::reveal_in_file_manager(&path);
                }
                Task::none()
            }
            Message::CopyDownloadUrl(id) => {
                self.context_menu = None;
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    let url = d.url.clone();
                    self.last_clipboard_text = url.clone();
                    self.status_banner = Some("Copied URL to clipboard".to_string());
                    return iced::clipboard::write(url);
                }
                Task::none()
            }
            Message::PreviewDownload(id) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let path = if std::path::Path::new(&d.temp_path).exists() {
                            PathBuf::from(&d.temp_path)
                        } else {
                            PathBuf::from(&d.final_path)
                        };
                        let handle =
                            HttpPartPreviewServer::start(path, d.total_bytes.max(0) as u64)
                                .await
                                .map_err(|e| e.to_string())?;
                        let url = handle.url().to_string();
                        let mut guard = b.active_preview.lock().await;
                        if let Some(old) = guard.replace(handle) {
                            old.shutdown().await;
                        }
                        let _ = open::that(&url);
                        Ok(format!("Streaming preview started: {url}"))
                    },
                    Message::PreviewStarted,
                )
            }
            Message::PreviewStarted(res) => match res {
                Ok(msg) => {
                    self.status_banner = Some(msg);
                    Task::none()
                }
                Err(e) => {
                    self.status_banner = Some(format!("Preview error: {e}"));
                    Task::none()
                }
            },
            Message::VerifyDownloadHash(id) => {
                if self.task_details_state.download_id == id
                    && self.task_details_state.sha256_computing
                {
                    return Task::none();
                }
                let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() else {
                    return Task::none();
                };
                if self.task_details_state.download_id == id {
                    self.task_details_state.sha256_computing = true;
                    self.task_details_state.sha256_result = None;
                }
                let id_for_cb = id.clone();
                Task::perform(
                    async move {
                        let p = if std::path::Path::new(&d.final_path).is_file() {
                            PathBuf::from(&d.final_path)
                        } else {
                            PathBuf::from(&d.temp_path)
                        };
                        jdi_core::engine::hash_verifier::HashVerifier::compute(
                            &p,
                            HashAlgorithmType::Sha256,
                        )
                        .await
                        .map_err(|e| e.to_string())
                    },
                    move |res| Message::TaskDetailsSha256Finished(id_for_cb.clone(), res),
                )
            }
            Message::TaskDetailsSha256Finished(id, res) => {
                if self.task_details_state.download_id == id {
                    self.task_details_state.sha256_computing = false;
                    self.task_details_state.sha256_result = Some(res.clone());
                }
                match res {
                    Ok(sha) => {
                        self.status_banner = Some(format!("SHA-256: {sha}"));
                    }
                    Err(e) => {
                        self.status_banner = Some(format!("SHA-256 error: {e}"));
                    }
                }
                Task::none()
            }
            Message::ScanDownloadVirus(id) => {
                if self.task_details_state.download_id == id
                    && self.task_details_state.virus_scanning
                {
                    return Task::none();
                }
                let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() else {
                    return Task::none();
                };
                if self.task_details_state.download_id == id {
                    self.task_details_state.virus_scanning = true;
                    self.task_details_state.virus_result = None;
                }
                let id_for_cb = id.clone();
                Task::perform(
                    async move {
                        let p = if std::path::Path::new(&d.final_path).is_file() {
                            PathBuf::from(&d.final_path)
                        } else {
                            PathBuf::from(&d.temp_path)
                        };
                        jdi_core::automation::post_processor::scan_file_on_demand(&p).await
                    },
                    move |res| Message::TaskDetailsVirusFinished(id_for_cb.clone(), res),
                )
            }
            Message::TaskDetailsVirusFinished(id, res) => {
                if self.task_details_state.download_id == id {
                    self.task_details_state.virus_scanning = false;
                    self.task_details_state.virus_result = Some(res.clone());
                }
                match res {
                    Ok((_, summary)) => {
                        self.status_banner = Some(format!("Virus Scan: {summary}"));
                    }
                    Err(e) => {
                        self.status_banner = Some(format!("Virus Scan: {e}"));
                    }
                }
                Task::none()
            }
            Message::TaskDetailsPreviewLoaded(id, img, txt, exists, bytes) => {
                if self.task_details_state.download_id == id {
                    self.task_details_state.image_preview = img;
                    self.task_details_state.text_preview = txt;
                    self.task_details_state.file_exists = exists;
                    self.task_details_state.actual_disk_bytes = bytes;
                    self.task_details_state.preview_loaded = true;
                }
                Task::none()
            }
            Message::CopyTextToClipboard(label, value) => {
                self.status_banner = Some(format!("Copied {label}"));
                iced::clipboard::write(value)
            }
            Message::TaskDetailsDeleteAndClose(win_id, id, delete_file) => {
                let del_task = self.update(Message::DeleteDownload(id, delete_file));
                let close_task = window::close(win_id);
                Task::batch([del_task, close_task])
            }
            Message::SetInspectorTab(tab) => {
                self.inspector_tab = tab;
                if tab == InspectorTab::Logs {
                    if let (Some(b), Some(id)) =
                        (self.backend.clone(), self.selected_download_id.clone())
                    {
                        return Task::perform(
                            async move {
                                let logs = b.load_logs(&id).await;
                                (id, logs)
                            },
                            |(id, logs)| Message::LogsLoaded(id, logs),
                        );
                    }
                }
                Task::none()
            }
            Message::ToggleInspectorExpanded => {
                self.inspector_expanded = !self.inspector_expanded;
                if self.settings.enable_animations {
                    self.last_anim_tick = Some(std::time::Instant::now());
                } else {
                    self.inspector_anim_height = if self.inspector_expanded { 152.0 } else { 0.0 };
                }
                Task::none()
            }
            Message::ToggleSegmentTray => {
                self.segment_tray_expanded = !self.segment_tray_expanded;
                if self.settings.enable_animations {
                    self.last_anim_tick = Some(std::time::Instant::now());
                } else {
                    self.segment_tray_anim_t = if self.segment_tray_expanded { 1.0 } else { 0.0 };
                }
                Task::none()
            }
            Message::ToggleCompactSegments => {
                self.settings.compact_segment_view = !self.settings.compact_segment_view;
                if let Some(b) = self.backend.clone() {
                    let s = self.settings.clone();
                    return Task::perform(
                        async move {
                            let _ = b.settings_store.save(&s).await;
                            Ok(String::new())
                        },
                        Message::ActionDone,
                    );
                }
                Task::none()
            }
            Message::SetPerformanceMode(mode) => {
                self.prev_performance_mode = self.settings.performance_mode;
                self.settings.apply_performance_mode(mode);
                self.draft_settings.apply_performance_mode(mode);
                self.sync_draft_text_fields();
                self.mode_anim_start = Some(std::time::Instant::now());
                self.last_anim_tick = Some(std::time::Instant::now());
                if !self.settings.enable_animations {
                    self.mode_slide_pos = performance_mode_index(mode) as f32;
                }
                self.mode_toast = Some(ModeToastState {
                    mode,
                    shown_at: std::time::Instant::now(),
                    duration_ms: self.settings.mode_toast_duration_ms.clamp(500, 10_000),
                });
                if let Some(t) = &self.tray {
                    t.sync(&self.loc, mode);
                }
                if let Some(b) = self.backend.clone() {
                    let s = self.settings.clone();
                    return Task::perform(
                        async move {
                            match b.apply_settings(&s).await {
                                Ok(()) => Message::Noop,
                                Err(e) => Message::ActionDone(Err(e.to_string())),
                            }
                        },
                        |m| m,
                    );
                }
                Task::none()
            }
            Message::CursorMoved(win_id, pos) => {
                if self.windows.get(&win_id) == Some(&WindowKind::Main) {
                    self.cursor_position = pos;
                    record_cursor_position(pos);
                }
                Task::none()
            }
            Message::MainWindowResized(win_id, size) => {
                if self.windows.get(&win_id) == Some(&WindowKind::Main) {
                    if size.width >= 600.0 && size.height >= 400.0 {
                        self.main_window_size = size;
                    }
                    self.context_menu = None;
                }
                Task::none()
            }
            Message::DownloadListScrolled(offset_y) => {
                let moved = (offset_y - self.last_list_scroll_y).abs() > 4.0;
                self.last_list_scroll_y = offset_y;
                if moved {
                    self.last_list_scroll_at = Some(std::time::Instant::now());
                    if let Some(ctx) = &self.context_menu {
                        // Guard against spurious viewport layout scroll events right when menu opens
                        if ctx.opened_at.elapsed() > Duration::from_millis(300) {
                            self.context_menu = None;
                        }
                    }
                }
                Task::none()
            }
            Message::OpenRowContextMenu(id) => {
                let pos = last_cursor_position().unwrap_or(self.cursor_position);
                self.cursor_position = pos;
                self.context_menu = Some(DownloadContextMenu {
                    download_id: id.clone(),
                    position: pos,
                    opened_at: std::time::Instant::now(),
                });
                // Highlight the right-clicked record cleanly without triggering scroll dismissal
                if self.selected_download_id.as_deref() != Some(id.as_str()) {
                    return self.update(Message::SelectDownload(id));
                }
                Task::none()
            }
            Message::CloseContextMenu => {
                self.context_menu = None;
                Task::none()
            }
            Message::ToggleUpdateDetailsExpanded => {
                self.update_details_expanded = !self.update_details_expanded;
                Task::none()
            }
            Message::CopyDownloadFilename(id) => {
                self.context_menu = None;
                if let Some(item) = self.downloads.iter().find(|d| d.id == id) {
                    let name = item.filename.clone();
                    self.status_banner = Some(format!("Copied: {name}"));
                    return iced::clipboard::write(name);
                }
                Task::none()
            }
            Message::RestartDownload(id) => {
                self.context_menu = None;
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let settings_snapshot = self.settings.clone();
                Task::perform(
                    async move {
                        let _ = b.engine.pause(&id).await;
                        let _ = b
                            .ensure_torrent_ready_for_item(&id, &settings_snapshot)
                            .await;
                        b.engine
                            .resume(&id)
                            .await
                            .map(|_| "Restarted download".to_string())
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }

            // Add Download Dialog handlers
            Message::AddUrlChanged(v) => {
                self.add_form.url = v;
                self.add_form.error = None;
                Task::none()
            }
            Message::AddFilenameChanged(v) => {
                self.add_form.filename = v;
                Task::none()
            }
            Message::AddSaveDirChanged(v) => {
                self.add_form.save_dir = v;
                Task::none()
            }
            Message::AddBrowseDir => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_string_lossy().into_owned())
                },
                |opt| match opt {
                    Some(dir) => Message::AddSaveDirChanged(dir),
                    None => Message::Noop,
                },
            ),
            Message::AddQueueChanged(v) => {
                self.add_form.queue_id = v;
                Task::none()
            }
            Message::AddConnectionsChanged(v) => {
                self.add_form.max_connections = v;
                Task::none()
            }
            Message::AddMirrorsChanged(v) => {
                self.add_form.mirror_urls = v;
                Task::none()
            }
            Message::AddHashChanged(v) => {
                self.add_form.expected_hash = v;
                Task::none()
            }
            Message::AddCookiesChanged(v) => {
                self.add_form.cookies = v;
                Task::none()
            }
            Message::AddRefererChanged(v) => {
                self.add_form.referer = v;
                Task::none()
            }
            Message::AddAuthUserChanged(v) => {
                self.add_form.auth_user = v;
                Task::none()
            }
            Message::AddAuthPassChanged(v) => {
                self.add_form.auth_pass = v;
                Task::none()
            }
            Message::AddProxyHostChanged(v) => {
                self.add_form.proxy_host = v;
                Task::none()
            }
            Message::AddProxyPortChanged(v) => {
                self.add_form.proxy_port = v;
                Task::none()
            }
            Message::AddToggleSequential(v) => {
                self.add_form.sequential_mode = v;
                Task::none()
            }
            Message::AddToggleTlsImpersonation(v) => {
                self.add_form.use_tls_impersonation = v;
                Task::none()
            }
            Message::AddSubmit(auto_start) => {
                let url = self.add_form.url.trim().to_string();
                if url.is_empty() {
                    self.add_form.error = Some("Please enter a valid download URL.".into());
                    return Task::none();
                }
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let mut headers = HashMap::new();
                if !self.add_form.referer.trim().is_empty() {
                    headers.insert(
                        "Referer".to_string(),
                        self.add_form.referer.trim().to_string(),
                    );
                }
                let mirrors: Vec<String> = self
                    .add_form
                    .mirror_urls
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect();
                let (auth_type, auth_payload) = if !self.add_form.auth_user.trim().is_empty() {
                    (
                        AuthType::Basic,
                        Some(format!(
                            "{}:{}",
                            self.add_form.auth_user.trim(),
                            self.add_form.auth_pass
                        )),
                    )
                } else {
                    (AuthType::None, None)
                };
                let proxy = if !self.add_form.proxy_host.trim().is_empty() {
                    Some(ProxyConfig {
                        proxy_type: ProxyType::Http,
                        host: self.add_form.proxy_host.trim().to_string(),
                        port: self.add_form.proxy_port.trim().parse().unwrap_or(8080),
                        username: None,
                        password: None,
                    })
                } else {
                    None
                };

                let default_root = self.settings.default_download_directory.clone();
                let custom_save_dir = self.add_form.save_dir.trim().to_string();
                let user_customized_dir =
                    !custom_save_dir.is_empty() && custom_save_dir != default_root;
                let mut req = DownloadRequest {
                    url,
                    filename: (!self.add_form.filename.trim().is_empty())
                        .then(|| self.add_form.filename.trim().to_string()),
                    save_directory: if custom_save_dir.is_empty() {
                        default_root.clone()
                    } else {
                        custom_save_dir
                    },
                    queue_id: Some(if self.add_form.queue_id.trim().is_empty() {
                        "main".to_string()
                    } else {
                        self.add_form.queue_id.trim().to_string()
                    }),
                    max_connections: self.add_form.max_connections.trim().parse().ok(),
                    headers,
                    cookies: (!self.add_form.cookies.trim().is_empty())
                        .then(|| self.add_form.cookies.trim().to_string()),
                    auth_type: Some(auth_type),
                    auth_payload,
                    proxy,
                    expected_hash_algo: (!self.add_form.expected_hash.trim().is_empty())
                        .then_some(HashAlgorithmType::Sha256),
                    expected_hash_value: (!self.add_form.expected_hash.trim().is_empty())
                        .then(|| self.add_form.expected_hash.trim().to_string()),
                    mirror_urls: mirrors,
                    sequential_mode: self.add_form.sequential_mode,
                    use_tls_impersonation: self.add_form.use_tls_impersonation,
                    auto_start,
                    ..Default::default()
                };

                self.add_form.url.clear();
                self.add_form.filename.clear();
                let settings_snapshot = self.settings.clone();
                let close_task = self.close_window_kind(&WindowKind::AddDownload);
                let run_task = Task::perform(
                    async move {
                        let _ = b
                            .ensure_torrent_ready_for_url(&req.url, &settings_snapshot)
                            .await;
                        let hint = req
                            .filename
                            .clone()
                            .unwrap_or_else(|| infer_filename_hint(&req.url));
                        if let Ok(resolved) = b
                            .categorizer
                            .resolve(&hint, &req.url, &PathBuf::from(&default_root))
                            .await
                        {
                            req.category = Some(resolved.category_name);
                            if !user_customized_dir {
                                req.save_directory = resolved.target_directory;
                            }
                        }
                        // Route known video/audio platform pages & HLS/DASH streams to yt-dlp automatically.
                        let is_media_url = is_known_media_platform_or_playlist(&req.url);
                        if is_media_url {
                            let start_now = req.auto_start;
                            req.auto_start = false;
                            if req.category.as_deref() == Some("General") || req.category.is_none()
                            {
                                req.category = Some("Video".to_string());
                            }
                            let mut item =
                                b.engine.enqueue(req).await.map_err(|e| e.to_string())?;
                            item.protocol = DownloadProtocol::Media;
                            item.media_format_id = Some("bestvideo*+bestaudio/best".to_string());
                            b.download_repo
                                .upsert(&item)
                                .await
                                .map_err(|e| e.to_string())?;
                            if start_now {
                                b.engine.resume(&item.id).await.map_err(|e| e.to_string())?;
                            }
                            return Ok(format!("Queued media {}", item.filename));
                        }
                        b.engine
                            .enqueue(req)
                            .await
                            .map(|d| format!("Queued {}", d.filename))
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                );
                Task::batch([close_task, run_task])
            }

            // Batch Download Dialog handlers
            Message::BatchTemplateChanged(v) => {
                self.batch_form.template = v.clone();
                self.batch_form.preview_urls = BatchUrlExpander::expand_pattern(&v, 200);
                Task::none()
            }
            Message::BatchSaveDirChanged(v) => {
                self.batch_form.save_dir = v;
                Task::none()
            }
            Message::BatchBrowseDir => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_string_lossy().into_owned())
                },
                |opt| match opt {
                    Some(dir) => Message::BatchSaveDirChanged(dir),
                    None => Message::Noop,
                },
            ),
            Message::BatchSubmit => {
                let urls = BatchUrlExpander::expand_pattern(&self.batch_form.template, 500);
                if urls.is_empty() {
                    self.batch_form.error = Some("No valid URLs expanded.".into());
                    return Task::none();
                }
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let default_root = self.settings.default_download_directory.clone();
                let custom_save_dir = self.batch_form.save_dir.trim().to_string();
                let user_customized_dir =
                    !custom_save_dir.is_empty() && custom_save_dir != default_root;
                let save_dir = if custom_save_dir.is_empty() {
                    default_root.clone()
                } else {
                    custom_save_dir
                };
                let settings_snapshot = self.settings.clone();
                let count = urls.len();
                let close_task = self.close_window_kind(&WindowKind::BatchDownload);
                let run_task = Task::perform(
                    async move {
                        for u in urls {
                            let _ = b.ensure_torrent_ready_for_url(&u, &settings_snapshot).await;
                            let hint = infer_filename_hint(&u);
                            let (category, target_dir) = match b
                                .categorizer
                                .resolve(&hint, &u, &PathBuf::from(&default_root))
                                .await
                            {
                                Ok(r) => (
                                    Some(r.category_name),
                                    if user_customized_dir {
                                        save_dir.clone()
                                    } else {
                                        r.target_directory
                                    },
                                ),
                                Err(_) => (None, save_dir.clone()),
                            };
                            let _ = b
                                .engine
                                .enqueue(DownloadRequest {
                                    url: u,
                                    save_directory: target_dir,
                                    category,
                                    auto_start: true,
                                    ..Default::default()
                                })
                                .await;
                        }
                        Ok(format!("Enqueued {count} batch downloads"))
                    },
                    Message::ActionDone,
                );
                Task::batch([close_task, run_task])
            }

            // Media Download Dialog handlers
            Message::MediaUrlChanged(v) => {
                self.media_form.url = v;
                Task::none()
            }
            Message::MediaSaveDirChanged(v) => {
                self.media_form.save_dir = v;
                Task::none()
            }
            Message::MediaBrowseDir => {
                let cur = self.media_form.save_dir.clone();
                Task::perform(
                    async move {
                        let mut dlg = rfd::AsyncFileDialog::new();
                        if !cur.trim().is_empty() {
                            dlg = dlg.set_directory(&cur);
                        }
                        dlg.pick_folder()
                            .await
                            .map(|h| h.path().to_string_lossy().into_owned())
                    },
                    |opt| match opt {
                        Some(path) => Message::MediaSaveDirChanged(path),
                        None => Message::Noop,
                    },
                )
            }
            Message::MediaFormatChanged(v) => {
                self.media_form.format_id = v;
                Task::none()
            }
            Message::MediaAudioOnlyToggled(v) => {
                self.media_form.audio_only = v;
                self.media_form.format_id = if v {
                    "bestaudio/best".to_string()
                } else {
                    "bestvideo+bestaudio/best".to_string()
                };
                if v {
                    if self.media_form.audio_extract_format.trim().is_empty() {
                        self.media_form.audio_extract_format = "mp3".to_string();
                    }
                    if self.media_form.audio_bitrate_text.trim().is_empty() {
                        let def_abr = self
                            .media_form
                            .max_detected_audio_bitrate_kbps
                            .unwrap_or(192);
                        self.media_form.audio_bitrate_text = def_abr.to_string();
                    }
                }
                Task::none()
            }
            Message::MediaAudioFormatChanged(fmt) => {
                self.media_form.audio_extract_format = fmt;
                Task::none()
            }
            Message::MediaAudioBitrateChanged(v) => {
                // Keep numeric digits cleanly (max 4 digits, e.g. up to 1411 kbps)
                let cleaned: String = v.chars().filter(|c| c.is_ascii_digit()).take(4).collect();
                self.media_form.audio_bitrate_text = cleaned;
                Task::none()
            }
            Message::MediaSponsorBlockChanged(mode) => {
                self.media_form.sponsorblock_mode = mode;
                Task::none()
            }
            Message::MediaMinimizeToMain => {
                let close_media = self.close_window_kind(&WindowKind::MediaDownload);
                let focus_main = self.open_or_focus_window(WindowKind::Main);
                Task::batch([close_media, focus_main])
            }
            Message::MediaProbe => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let url = self.media_form.url.trim().to_string();
                let cookies =
                    (!self.media_form.cookies.is_empty()).then(|| self.media_form.cookies.clone());
                let referer = (!self.media_form.referer.trim().is_empty())
                    .then(|| self.media_form.referer.trim().to_string());
                let user_agent = (!self.media_form.user_agent.trim().is_empty())
                    .then(|| self.media_form.user_agent.trim().to_string());
                self.media_form.probing = true;
                self.media_form.error = None;
                Task::perform(
                    async move {
                        b.media_engine
                            .probe_formats_with_context(
                                &url,
                                cookies.as_deref(),
                                referer.as_deref(),
                                user_agent.as_deref(),
                            )
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::MediaProbed,
                )
            }
            Message::MediaProbed(res) => {
                self.media_form.probing = false;
                match res {
                    Ok(info) => {
                        let max_abr = info.max_detected_audio_bitrate_kbps();
                        self.media_form.max_detected_audio_bitrate_kbps = max_abr;
                        self.media_form.audio_bitrate_text = max_abr.unwrap_or(192).to_string();
                        if let Some(first) = info.formats.first() {
                            let cur_still_valid = info
                                .formats
                                .iter()
                                .any(|f| f.format_id == self.media_form.format_id.trim());
                            if !cur_still_valid {
                                self.media_form.format_id = first.format_id.clone();
                            }
                            self.media_form.audio_only =
                                info.formats.iter().all(|f| f.is_audio_only());
                        }
                        self.media_form.info = Some(info);
                    }
                    Err(e) => self.media_form.error = Some(e),
                }
                Task::none()
            }
            Message::MediaSubmit => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let mut url = self.media_form.url.trim().to_string();
                if url.is_empty() {
                    return Task::none();
                }
                let mut headers = HashMap::new();
                let mut selected_direct_url: Option<String> = None;
                let mut selected_direct_ext: Option<String> = None;
                let mut selected_is_audio_only = self.media_form.audio_only;
                if let Some(info) = &self.media_form.info {
                    if let Some(matched_fmt) = info
                        .formats
                        .iter()
                        .find(|f| f.format_id == self.media_form.format_id.trim())
                    {
                        if let Some(du) = &matched_fmt.direct_url {
                            selected_direct_url = Some(du.clone());
                            selected_direct_ext = Some(matched_fmt.ext.clone());
                        }
                        if matched_fmt.is_audio_only() {
                            selected_is_audio_only = true;
                        }
                    }
                    if let Some(du) = &selected_direct_url {
                        url = du.clone();
                    } else if let Some(resolved_url) = &info.resolved_stream_url {
                        url = resolved_url.clone();
                    }
                    if let Some(resolved_ref) = &info.resolved_referer {
                        headers.insert("Referer".to_string(), resolved_ref.clone());
                    }
                }
                if !self.media_form.referer.trim().is_empty() {
                    headers.insert(
                        "Referer".to_string(),
                        self.media_form.referer.trim().to_string(),
                    );
                }
                if !self.media_form.user_agent.trim().is_empty() {
                    headers.insert(
                        "User-Agent".to_string(),
                        self.media_form.user_agent.trim().to_string(),
                    );
                }

                // Pack v0.3.1+ audio extraction, bitrate & SponsorBlock directives cleanly for YtDlpMediaEngine.
                let mut format_directive = self.media_form.format_id.trim().to_string();
                let parsed_abr = self
                    .media_form
                    .audio_bitrate_text
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .map(|v| v.clamp(32, 1411));
                if selected_is_audio_only {
                    let af = if self.media_form.audio_extract_format.trim().is_empty() {
                        "mp3"
                    } else {
                        self.media_form.audio_extract_format.trim()
                    };
                    format_directive.push_str(&format!("|audio={af}"));
                    if let Some(kbps) = parsed_abr {
                        format_directive.push_str(&format!("|abr={kbps}"));
                    }
                }
                match self.media_form.sponsorblock_mode {
                    SponsorBlockMode::MarkChapters => format_directive.push_str("|sb=mark"),
                    SponsorBlockMode::Remove => format_directive.push_str("|sb=remove"),
                    SponsorBlockMode::Off => {}
                }

                let suggested_name = self
                    .media_form
                    .info
                    .as_ref()
                    .map(|i| i.title.trim())
                    .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("Untitled Media"))
                    .or_else(|| {
                        let t = self.media_form.suggested_title.trim();
                        (!t.is_empty()).then_some(t)
                    })
                    .map(jdi_core::text::sanitize_filename);

                // Only bypass yt-dlp/FFmpeg via direct HTTP when the user isn't requesting
                // SponsorBlock OR transcoding a direct audio track to a different format/bitrate.
                let target_audio_ext = self.media_form.audio_extract_format.trim();
                let bitrate_override = self.media_form.audio_only
                    && parsed_abr.is_some()
                    && parsed_abr != self.media_form.max_detected_audio_bitrate_kbps
                    && !matches!(
                        target_audio_ext.to_ascii_lowercase().as_str(),
                        "flac" | "wav"
                    );
                let needs_audio_transcode = self.media_form.audio_only
                    && (bitrate_override
                        || (!target_audio_ext.is_empty()
                            && selected_direct_ext
                                .as_deref()
                                .is_some_and(|src| !src.eq_ignore_ascii_case(target_audio_ext))));
                let use_direct_http = selected_direct_url.is_some()
                    && self.media_form.sponsorblock_mode == SponsorBlockMode::Off
                    && !needs_audio_transcode
                    && (!self.media_form.audio_only || selected_is_audio_only);

                let req = DownloadRequest {
                    url,
                    filename: if use_direct_http {
                        None
                    } else {
                        suggested_name
                    },
                    save_directory: if self.media_form.save_dir.trim().is_empty() {
                        self.settings.default_download_directory.clone()
                    } else {
                        self.media_form.save_dir.trim().to_string()
                    },
                    category: Some(if selected_is_audio_only {
                        "Audio".to_string()
                    } else {
                        "Video".to_string()
                    }),
                    headers,
                    cookies: (!self.media_form.cookies.is_empty())
                        .then(|| self.media_form.cookies.clone()),
                    auto_start: false,
                    ..Default::default()
                };
                let close_task = self.close_window_kind(&WindowKind::MediaDownload);
                let run_task = Task::perform(
                    async move {
                        let mut item = b.engine.enqueue(req).await.map_err(|e| e.to_string())?;
                        if !use_direct_http {
                            item.protocol = DownloadProtocol::Media;
                            item.media_format_id = Some(format_directive);
                            b.download_repo
                                .upsert(&item)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        b.engine.resume(&item.id).await.map_err(|e| e.to_string())?;
                        Ok(format!("Download started: {}", item.filename))
                    },
                    Message::ActionDone,
                );
                Task::batch([close_task, run_task])
            }

            // Media Converter & Shrink-to-Size Window handlers
            Message::ConverterPickFiles => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .add_filter(
                            "Media",
                            &[
                                "mp4", "mkv", "webm", "avi", "mov", "mp3", "wav", "flac", "m4a",
                                "opus", "ogg",
                            ],
                        )
                        .pick_files()
                        .await
                        .map(|files| {
                            files
                                .into_iter()
                                .map(|h| h.path().to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                },
                |paths| {
                    if paths.is_empty() {
                        Message::Noop
                    } else {
                        Message::ConverterFilesPicked(paths)
                    }
                },
            ),
            Message::ConverterFilesPicked(paths) => {
                let first_new = paths.first().cloned();
                self.converter_form.files.extend(paths);
                if let (Some(b), Some(first)) = (self.backend.clone(), first_new) {
                    return Task::perform(
                        async move {
                            b.media_converter
                                .probe_file(std::path::Path::new(&first))
                                .await
                                .map_err(|e| e.to_string())
                        },
                        Message::ConverterProbed,
                    );
                }
                Task::none()
            }
            Message::ConverterClearFiles => {
                self.converter_form.files.clear();
                self.converter_form.probe_summary = None;
                self.converter_form.shrink_plan = None;
                self.converter_form.status.clear();
                Task::none()
            }
            Message::ConverterToggleShrinkMode(shrink) => {
                self.converter_form.mode_shrink = shrink;
                self.recompute_converter_shrink_plan();
                Task::none()
            }
            Message::ConverterFormatChanged(f) => {
                self.converter_form.target_format = f;
                Task::none()
            }
            Message::ConverterVideoCodecChanged(c) => {
                self.converter_form.video_codec = c;
                Task::none()
            }
            Message::ConverterCrfChanged(v) => {
                self.converter_form.crf_text = v;
                Task::none()
            }
            Message::ConverterMaxHeightChanged(v) => {
                self.converter_form.max_height_text = v;
                Task::none()
            }
            Message::ConverterAudioBitrateChanged(v) => {
                self.converter_form.audio_bitrate_text = v;
                Task::none()
            }
            Message::ConverterTrimStartChanged(v) => {
                self.converter_form.trim_start = v;
                Task::none()
            }
            Message::ConverterTrimEndChanged(v) => {
                self.converter_form.trim_end = v;
                Task::none()
            }
            Message::ConverterOverwriteToggled(v) => {
                self.converter_form.overwrite_original = v;
                Task::none()
            }
            Message::ConverterShrinkPresetChanged(preset) => {
                self.converter_form.shrink_preset = preset;
                if let ShrinkPreset::CustomMb(mb) = preset {
                    self.converter_form.shrink_custom_mb_text = mb.to_string();
                }
                self.recompute_converter_shrink_plan();
                Task::none()
            }
            Message::ConverterShrinkCustomMbChanged(v) => {
                self.converter_form.shrink_custom_mb_text = v.clone();
                if let Ok(mb) = v.trim().parse::<u64>() {
                    self.converter_form.shrink_preset = ShrinkPreset::CustomMb(mb.max(1));
                    self.recompute_converter_shrink_plan();
                }
                Task::none()
            }
            Message::ConverterProbed(res) => {
                match res {
                    Ok(summary) => {
                        self.converter_form.probe_summary = Some(summary);
                        self.recompute_converter_shrink_plan();
                    }
                    Err(e) => {
                        self.converter_form.status = format!("Probe info: {e}");
                    }
                }
                Task::none()
            }
            Message::ConverterRun => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let files = self.converter_form.files.clone();
                if files.is_empty() {
                    return Task::none();
                }
                let shrink_mode = self.converter_form.mode_shrink;
                let target_bytes = self.converter_form.shrink_preset.target_bytes();
                let fmt = self.converter_form.target_format.clone();
                let vcodec = self.converter_form.video_codec.clone();
                let crf = self
                    .converter_form
                    .crf_text
                    .trim()
                    .parse::<u8>()
                    .unwrap_or(23);
                let max_height = self
                    .converter_form
                    .max_height_text
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|&h| h >= 144);
                let audio_kbps = self
                    .converter_form
                    .audio_bitrate_text
                    .trim()
                    .parse::<u32>()
                    .unwrap_or(192);
                let trim_start = (!self.converter_form.trim_start.trim().is_empty())
                    .then(|| self.converter_form.trim_start.trim().to_string());
                let trim_end = (!self.converter_form.trim_end.trim().is_empty())
                    .then(|| self.converter_form.trim_end.trim().to_string());
                let overwrite = self.converter_form.overwrite_original;
                self.converter_form.running = true;
                self.converter_form.status = if shrink_mode {
                    format!(
                        "Shrinking {} file(s) under {} MB (2-pass FFmpeg)...",
                        files.len(),
                        target_bytes / (1024 * 1024)
                    )
                } else {
                    format!("Converting {} file(s) to .{fmt}...", files.len())
                };
                Task::perform(
                    async move {
                        let mut ok_count = 0usize;
                        let mut last_err = None;
                        for f in &files {
                            let res = if shrink_mode {
                                b.media_converter
                                    .shrink_file(
                                        std::path::Path::new(f),
                                        None,
                                        target_bytes,
                                        |_| {},
                                    )
                                    .await
                                    .map(|(p, _)| p)
                            } else {
                                let req = MediaConvertRequest {
                                    input_path: f.clone(),
                                    output_directory: String::new(),
                                    target_format: fmt.clone(),
                                    overwrite_original: overwrite,
                                    video_codec: vcodec.clone(),
                                    crf,
                                    preset: "medium".to_string(),
                                    max_height,
                                    audio_bitrate_kbps: audio_kbps,
                                    trim_start: trim_start.clone(),
                                    trim_end: trim_end.clone(),
                                };
                                b.media_converter.convert_file(&req, |_| {}).await
                            };
                            match res {
                                Ok(_) => ok_count += 1,
                                Err(e) => last_err = Some(e.to_string()),
                            }
                        }
                        if ok_count == 0 {
                            if let Some(err) = last_err {
                                return Err(err);
                            }
                        }
                        if shrink_mode {
                            Ok(format!(
                                "Shrunk {ok_count}/{} file(s) under {} MB",
                                files.len(),
                                target_bytes / (1024 * 1024)
                            ))
                        } else {
                            Ok(format!(
                                "Converted {ok_count}/{} file(s) to .{fmt}",
                                files.len()
                            ))
                        }
                    },
                    Message::ConverterFinished,
                )
            }
            Message::ConverterFinished(res) => {
                self.converter_form.running = false;
                match res {
                    Ok(msg) => self.converter_form.status = msg,
                    Err(e) => self.converter_form.status = format!("Error: {e}"),
                }
                Task::none()
            }

            // Torrent Selection Dialog handlers
            Message::TorrentSourceChanged(v) => {
                self.torrent_form.source = v;
                Task::none()
            }
            Message::TorrentPickFile => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .add_filter("Torrent", &["torrent"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_string_lossy().into_owned())
                },
                |opt| match opt {
                    Some(path) => Message::TorrentSourceChanged(path),
                    None => Message::Noop,
                },
            ),
            Message::TorrentSaveDirChanged(v) => {
                self.torrent_form.save_dir = v;
                Task::none()
            }
            Message::TorrentShareRatioChanged(v) => {
                self.torrent_form.share_ratio_limit = v;
                Task::none()
            }
            Message::TorrentUploadLimitChanged(v) => {
                self.torrent_form.upload_limit_kbps = v;
                Task::none()
            }
            Message::TorrentSearchChanged(v) => {
                self.torrent_form.search_query = v;
                Task::none()
            }
            Message::TorrentFilterChanged(f) => {
                self.torrent_form.filter = Some(f);
                Task::none()
            }
            Message::TorrentInspect => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let src = self.torrent_form.source.trim().to_string();
                let s = self.settings.clone();
                self.torrent_form.loading = true;
                self.torrent_form.error = None;
                Task::perform(
                    async move {
                        let te = b
                            .ensure_torrent_engine(&s)
                            .await
                            .map_err(|e| e.to_string())?;
                        te.inspect(&src).await.map_err(|e| e.to_string())
                    },
                    Message::TorrentInspected,
                )
            }
            Message::TorrentInspected(res) => {
                self.torrent_form.loading = false;
                match res {
                    Ok(meta) => {
                        self.torrent_form.selected_indices =
                            meta.files.iter().map(|f| f.index).collect();
                        self.torrent_form.metadata = Some(meta);
                    }
                    Err(e) => self.torrent_form.error = Some(e),
                }
                Task::none()
            }
            Message::TorrentToggleFile(idx) => {
                if !self.torrent_form.selected_indices.remove(&idx) {
                    self.torrent_form.selected_indices.insert(idx);
                }
                Task::none()
            }
            Message::TorrentSubmit => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let src = self.torrent_form.source.trim().to_string();
                if src.is_empty() {
                    return Task::none();
                }
                let s = self.settings.clone();
                let selected: Vec<usize> =
                    self.torrent_form.selected_indices.iter().copied().collect();
                let ratio = self
                    .torrent_form
                    .share_ratio_limit
                    .trim()
                    .parse::<f64>()
                    .ok();
                let ul_bps = self
                    .torrent_form
                    .upload_limit_kbps
                    .trim()
                    .parse::<i64>()
                    .unwrap_or(0)
                    * 1024;
                let save_dir = if self.torrent_form.save_dir.trim().is_empty() {
                    self.settings.default_download_directory.clone()
                } else {
                    self.torrent_form.save_dir.trim().to_string()
                };
                let close_task = self.close_window_kind(&WindowKind::TorrentSelection);
                let run_task = Task::perform(
                    async move {
                        let _ = b.ensure_torrent_engine(&s).await;
                        let mut item = b
                            .engine
                            .enqueue(DownloadRequest {
                                url: src,
                                save_directory: save_dir,
                                auto_start: false,
                                ..Default::default()
                            })
                            .await
                            .map_err(|e| e.to_string())?;
                        item.protocol = DownloadProtocol::Torrent;
                        if !selected.is_empty() {
                            item.torrent_selected_files_json =
                                serde_json::to_string(&selected).ok();
                        }
                        item.share_ratio_limit = ratio;
                        item.upload_limit_bps = ul_bps;
                        b.download_repo
                            .upsert(&item)
                            .await
                            .map_err(|e| e.to_string())?;
                        b.engine.resume(&item.id).await.map_err(|e| e.to_string())?;
                        Ok(format!("Torrent started: {}", item.filename))
                    },
                    Message::ActionDone,
                );
                Task::batch([close_task, run_task])
            }

            // Browser Download Popup handlers (Confirm + Integrated Live Progress + Minimize to Main)
            Message::BrowserPopupFilenameChanged(v) => {
                if let Some(p) = &mut self.browser_popup {
                    p.filename = v;
                }
                Task::none()
            }
            Message::BrowserPopupSaveDirChanged(v) => {
                if let Some(p) = &mut self.browser_popup {
                    p.save_dir = v;
                }
                Task::none()
            }
            Message::BrowserPopupBrowseDir => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_string_lossy().into_owned())
                },
                |opt| match opt {
                    Some(dir) => Message::BrowserPopupSaveDirChanged(dir),
                    None => Message::Noop,
                },
            ),
            Message::BrowserPopupCopyUrl => {
                if let Some(p) = &self.browser_popup {
                    return iced::clipboard::write(p.url.clone());
                }
                Task::none()
            }
            Message::BrowserPopupAccept(auto_start) => {
                if !auto_start {
                    // Add paused to queue and close popup
                    let Some(p) = self.browser_popup.take() else {
                        return Task::none();
                    };
                    let close_task = self.close_window_kind(&WindowKind::BrowserDownloadPopup);
                    let Some(b) = self.backend.clone() else {
                        return close_task;
                    };
                    let run_task = Task::perform(
                        async move {
                            b.engine
                                .enqueue(DownloadRequest {
                                    url: p.url,
                                    filename: Some(p.filename),
                                    save_directory: p.save_dir,
                                    category: Some(p.category),
                                    headers: p.headers,
                                    cookies: p.cookies,
                                    auto_start: false,
                                    ..Default::default()
                                })
                                .await
                                .map(|d| format!("Queued {}", d.filename))
                                .map_err(|e| e.to_string())
                        },
                        Message::ActionDone,
                    );
                    return Task::batch([close_task, run_task]);
                }

                // Start immediately and stay on this popup in Live Progress mode
                let Some(p) = &mut self.browser_popup else {
                    return Task::none();
                };
                if p.starting || p.active_download_id.is_some() {
                    return Task::none();
                }
                p.starting = true;
                p.error = None;
                let req = DownloadRequest {
                    url: p.url.clone(),
                    filename: Some(p.filename.clone()),
                    save_directory: p.save_dir.clone(),
                    category: Some(p.category.clone()),
                    headers: p.headers.clone(),
                    cookies: p.cookies.clone(),
                    auto_start: true,
                    ..Default::default()
                };
                let Some(b) = self.backend.clone() else {
                    p.starting = false;
                    p.error = Some("Download engine not ready.".into());
                    return Task::none();
                };
                Task::perform(
                    async move {
                        b.engine
                            .enqueue(req)
                            .await
                            .map(|d| (d.id, d.filename))
                            .map_err(|e| e.to_string())
                    },
                    Message::BrowserPopupEnqueued,
                )
            }
            Message::BrowserPopupEnqueued(res) => match res {
                Ok((id, filename)) => {
                    if let Some(p) = &mut self.browser_popup {
                        p.starting = false;
                        p.error = None;
                        p.active_download_id = Some(id.clone());
                        if !filename.is_empty() {
                            p.filename = filename.clone();
                        }
                        p.speed_samples = VecDeque::from(vec![0.0; 42]);
                    }
                    self.selected_download_id = Some(id);
                    self.status_banner = Some(format!("Downloading {filename}"));
                    self.reload_downloads_task()
                }
                Err(err) => {
                    if let Some(p) = &mut self.browser_popup {
                        p.starting = false;
                        p.error = Some(err.clone());
                    }
                    self.status_banner = Some(format!("Error: {err}"));
                    Task::none()
                }
            },
            Message::BrowserPopupMinimizeToMain => {
                if let Some(id) = self
                    .browser_popup
                    .as_ref()
                    .and_then(|p| p.active_download_id.clone())
                {
                    self.selected_download_id = Some(id);
                }
                self.browser_popup = None;
                let close_task = self.close_window_kind(&WindowKind::BrowserDownloadPopup);
                let main_task = self.open_or_focus_window(WindowKind::Main);
                Task::batch([close_task, main_task, self.reload_downloads_task()])
            }
            Message::BrowserPopupDismiss => {
                self.browser_popup = None;
                self.close_window_kind(&WindowKind::BrowserDownloadPopup)
            }

            // Remote ZIP Picker handlers
            Message::RemoteZipUrlChanged(v) => {
                self.remote_zip_form.url = v;
                Task::none()
            }
            Message::RemoteZipSaveDirChanged(v) => {
                self.remote_zip_form.save_dir = v;
                Task::none()
            }
            Message::RemoteZipInspect => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let url = self.remote_zip_form.url.trim().to_string();
                self.remote_zip_form.loading = true;
                self.remote_zip_form.status =
                    "Reading ZIP central directory via HTTP Range...".into();
                Task::perform(
                    async move {
                        b.remote_zip
                            .list_entries(&url, &HashMap::new())
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::RemoteZipInspected,
                )
            }
            Message::RemoteZipInspected(res) => {
                self.remote_zip_form.loading = false;
                match res {
                    Ok(entries) => {
                        self.remote_zip_form.status = format!("Found {} entries", entries.len());
                        self.remote_zip_form.entries = entries;
                    }
                    Err(e) => self.remote_zip_form.status = format!("Error: {e}"),
                }
                Task::none()
            }
            Message::RemoteZipExtract(entry) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let url = self.remote_zip_form.url.trim().to_string();
                let safe_name = jdi_core::text::sanitize_filename(&entry.name);
                let out_path = PathBuf::from(&self.remote_zip_form.save_dir).join(&safe_name);
                Task::perform(
                    async move {
                        b.remote_zip
                            .extract_entry(&url, &entry, &out_path, &HashMap::new())
                            .await
                            .map(|_| format!("Extracted {safe_name}"))
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }

            // Refresh Address Dialog
            Message::RefreshUrlChanged(v) => {
                self.refresh_form.new_url = v;
                Task::none()
            }
            Message::RefreshCookiesChanged(v) => {
                self.refresh_form.cookies = v;
                Task::none()
            }
            Message::RefreshSubmit => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let id = self.refresh_form.download_id.clone();
                let new_url = self.refresh_form.new_url.trim().to_string();
                let cookies = (!self.refresh_form.cookies.trim().is_empty())
                    .then(|| self.refresh_form.cookies.trim().to_string());
                let close_task = self.close_window_kind(&WindowKind::RefreshAddress(id.clone()));
                let run_task = Task::perform(
                    async move {
                        b.engine
                            .refresh_url(&id, new_url, None, cookies)
                            .await
                            .map_err(|e| e.to_string())?;
                        b.engine.resume(&id).await.map_err(|e| e.to_string())?;
                        Ok("Address refreshed and resumed".to_string())
                    },
                    Message::ActionDone,
                );
                Task::batch([close_task, run_task])
            }

            // Queue Manager
            Message::QueueSelectEdit(q) => {
                self.queue_form = QueueEditorForm {
                    id: q.id,
                    name: q.name,
                    max_concurrent: q.max_concurrent.to_string(),
                    schedule_enabled: q.schedule_enabled,
                    start_time: q.start_time.unwrap_or_else(|| "00:00".into()),
                    stop_time: q.stop_time.unwrap_or_else(|| "06:00".into()),
                    post_action: q.post_action,
                };
                Task::none()
            }
            Message::QueueNew => {
                self.queue_form = QueueEditorForm {
                    id: format!("q-{}", &uuid::Uuid::new_v4().simple().to_string()[..6]),
                    name: "Custom Queue".into(),
                    max_concurrent: "2".into(),
                    schedule_enabled: false,
                    start_time: "22:00".into(),
                    stop_time: "06:00".into(),
                    post_action: PostCompletionAction::None,
                };
                Task::none()
            }
            Message::QueueNameChanged(v) => {
                self.queue_form.name = v;
                Task::none()
            }
            Message::QueueMaxConcurrentChanged(v) => {
                self.queue_form.max_concurrent = v;
                Task::none()
            }
            Message::QueueScheduleToggled(v) => {
                self.queue_form.schedule_enabled = v;
                Task::none()
            }
            Message::QueueStartTimeChanged(v) => {
                self.queue_form.start_time = v;
                Task::none()
            }
            Message::QueueStopTimeChanged(v) => {
                self.queue_form.stop_time = v;
                Task::none()
            }
            Message::QueuePostActionChanged(a) => {
                self.queue_form.post_action = a;
                Task::none()
            }
            Message::QueueSave => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let q = DownloadQueue {
                    id: if self.queue_form.id.trim().is_empty() {
                        format!("q-{}", &uuid::Uuid::new_v4().simple().to_string()[..6])
                    } else {
                        self.queue_form.id.trim().to_string()
                    },
                    name: self.queue_form.name.trim().to_string(),
                    max_concurrent: self.queue_form.max_concurrent.trim().parse().unwrap_or(2),
                    is_default: self.queue_form.id == "main",
                    schedule_enabled: self.queue_form.schedule_enabled,
                    start_time: Some(self.queue_form.start_time.clone()),
                    stop_time: Some(self.queue_form.stop_time.clone()),
                    days_mask: 127,
                    post_action: self.queue_form.post_action,
                    created_at: chrono::Utc::now(),
                };
                Task::perform(
                    async move {
                        let _ = b.queue_repo.upsert(&q).await;
                        b.load_queues().await
                    },
                    Message::QueuesLoaded,
                )
            }
            Message::QueueDelete(id) => {
                if id == "main" {
                    return Task::none();
                }
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let _ = b.queue_repo.delete(&id).await;
                        b.load_queues().await
                    },
                    Message::QueuesLoaded,
                )
            }

            // Category Rules Manager
            Message::RuleSelectEdit(r) => {
                self.rule_form.id = r.id;
                self.rule_form.category_name = r.category_name;
                self.rule_form.target_directory = r.target_directory;
                self.rule_form.priority = r.priority.to_string();
                self.rule_form.rule_type = r.rule_type;
                self.rule_form.pattern = r.pattern;
                Task::none()
            }
            Message::RuleNew => {
                self.rule_form.id =
                    format!("cat-{}", &uuid::Uuid::new_v4().simple().to_string()[..6]);
                self.rule_form.category_name.clear();
                self.rule_form.pattern.clear();
                Task::none()
            }
            Message::RuleCategoryChanged(v) => {
                self.rule_form.category_name = v;
                Task::none()
            }
            Message::RuleTargetDirChanged(v) => {
                self.rule_form.target_directory = v;
                Task::none()
            }
            Message::RulePriorityChanged(v) => {
                self.rule_form.priority = v;
                Task::none()
            }
            Message::RuleTypeChanged(t) => {
                self.rule_form.rule_type = t;
                Task::none()
            }
            Message::RulePatternChanged(v) => {
                self.rule_form.pattern = v;
                Task::none()
            }
            Message::RuleSave => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let rule = CategoryRule {
                    id: if self.rule_form.id.trim().is_empty() {
                        format!("cat-{}", &uuid::Uuid::new_v4().simple().to_string()[..6])
                    } else {
                        self.rule_form.id.trim().to_string()
                    },
                    category_name: self.rule_form.category_name.trim().to_string(),
                    target_directory: self.rule_form.target_directory.trim().to_string(),
                    priority: self.rule_form.priority.trim().parse().unwrap_or(10),
                    rule_type: self.rule_form.rule_type,
                    pattern: self.rule_form.pattern.trim().to_string(),
                    is_enabled: true,
                };
                Task::perform(
                    async move {
                        let _ = b.category_repo.upsert(&rule).await;
                        b.load_category_rules().await
                    },
                    Message::RulesLoaded,
                )
            }
            Message::RuleDelete(id) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let _ = b.category_repo.delete(&id).await;
                        b.load_category_rules().await
                    },
                    Message::RulesLoaded,
                )
            }
            Message::RuleSimFilenameChanged(v) => {
                self.rule_form.sim_filename = v;
                Task::none()
            }
            Message::RuleSimUrlChanged(v) => {
                self.rule_form.sim_url = v;
                Task::none()
            }
            Message::RuleSimulate => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let fname = self.rule_form.sim_filename.clone();
                let url = self.rule_form.sim_url.clone();
                let root = PathBuf::from(&self.settings.default_download_directory);
                Task::perform(
                    async move {
                        match b.categorizer.resolve(&fname, &url, &root).await {
                            Ok(r) => {
                                format!("Category: {} -> {}", r.category_name, r.target_directory)
                            }
                            Err(e) => format!("Error: {e}"),
                        }
                    },
                    Message::RuleSimulated,
                )
            }
            Message::RuleSimulated(res) => {
                self.rule_form.sim_result = res;
                Task::none()
            }

            // Settings Window (8 tabs)
            Message::SetSettingsTab(t) => {
                self.settings_tab = t;
                if t == SettingsTab::Updates {
                    return self.update(Message::SettingsScanTools);
                }
                if t == SettingsTab::Integrations {
                    return self.update(Message::SettingsScanBrowsers);
                }
                if t == SettingsTab::Diagnostics {
                    if self.diagnostics_sub_tab == DiagnosticsSubTab::Performance {
                        return self.spawn_perf_sample_task();
                    }
                    self.activity_log_preview = ActivityLog::snapshot(240);
                }
                Task::none()
            }
            Message::SetDiagnosticsSubTab(sub) => {
                self.diagnostics_sub_tab = sub;
                match sub {
                    DiagnosticsSubTab::Performance => self.spawn_perf_sample_task(),
                    DiagnosticsSubTab::StorageLogs => {
                        self.activity_log_preview = ActivityLog::snapshot(240);
                        Task::none()
                    }
                }
            }
            Message::TelemetrySampled(snap) => {
                self.perf_sample_in_flight = false;
                let ram_mb = snap.app_ram_bytes as f64 / (1024.0 * 1024.0);
                let disk_io_bps = snap.disk_read_bps + snap.disk_write_bps;
                self.perf_cpu_history.pop_front();
                self.perf_cpu_history.push_back(f64::from(snap.app_cpu_pct));
                self.perf_ram_mb_history.pop_front();
                self.perf_ram_mb_history.push_back(ram_mb);
                self.perf_disk_io_history.pop_front();
                self.perf_disk_io_history.push_back(disk_io_bps);
                self.latest_resource_snap = snap;
                Task::none()
            }
            Message::SettingsSelectChartStyle(style) => {
                self.draft_settings.chart_style = style.id().to_string();
                Task::none()
            }
            Message::SetThemeCategoryFilter(f) => {
                self.theme_category_filter = f;
                Task::none()
            }
            Message::SettingsSelectLanguage(lang) => {
                self.draft_settings.language = lang.code().to_string();
                self.loc.set_language(lang);
                crate::theme::set_active_language(self.loc.effective());
                if let Some(t) = &self.tray {
                    t.sync(&self.loc, self.settings.performance_mode);
                }
                Task::none()
            }
            Message::SettingsSelectThemePreset(preset_id) => {
                let preset = AppearancePaletteBuilder::resolve_preset(Some(&preset_id));
                self.draft_settings.theme_preset = preset.id.to_string();
                self.draft_settings.theme = preset.recommended_mode.to_string();
                self.draft_settings.accent_color_hex = preset.accent_hex.to_string();
                self.draft_settings.card_corner_radius = f64::from(preset.card_corner_radius);
                self.draft_settings.button_corner_radius = f64::from(preset.button_corner_radius);
                let mat = GlassMaterial::from_id(Some(preset.recommended_backdrop));
                let (win_op, card_op, blur, _, _) = mat.recommended_tuning();
                self.draft_settings.window_backdrop = mat.id().to_string();
                self.draft_settings.window_opacity = win_op;
                self.draft_settings.card_opacity = card_op;
                self.draft_settings.backdrop_blur_strength = blur;
                self.draft_settings.custom_surface_color_hex.clear();
                self.draft_settings.custom_card_color_hex.clear();
                self.draft_settings.custom_progress_color_hex.clear();
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsSetThemeMode(mode) => {
                self.draft_settings.theme = mode;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsAccentChanged(hex) => {
                self.draft_settings.accent_color_hex = hex;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsSurfaceColorChanged(hex) => {
                self.draft_settings.custom_surface_color_hex = hex;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsCardColorChanged(hex) => {
                self.draft_settings.custom_card_color_hex = hex;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsProgressColorChanged(hex) => {
                self.draft_settings.custom_progress_color_hex = hex;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsClearCustomColor(slot) => {
                match slot {
                    0 => self.draft_settings.custom_surface_color_hex.clear(),
                    1 => self.draft_settings.custom_card_color_hex.clear(),
                    _ => self.draft_settings.custom_progress_color_hex.clear(),
                }
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsSelectFont(font_name) => {
                self.draft_settings.font_family_name = font_name;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsCustomFontChanged(font_name) => {
                self.draft_settings.font_family_name = font_name;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsBaseFontSizeChanged(sz) => {
                self.draft_settings.base_font_size = f64::from(sz.clamp(11.0, 18.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsSidebarWidthChanged(w) => {
                self.draft_settings.sidebar_width = f64::from(w.clamp(180.0, 340.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsNavWidthChanged(w) => {
                self.draft_settings.settings_nav_width = f64::from(w.clamp(170.0, 320.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsCardMaxWidthChanged(w) => {
                self.draft_settings.card_max_width = f64::from(w.clamp(640.0, 1600.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsTabPaddingChanged(px) => {
                self.draft_settings.tab_padding_x = f64::from(px.clamp(6.0, 28.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsCardPaddingChanged(px) => {
                self.draft_settings.card_padding = f64::from(px.clamp(8.0, 24.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsCardRadiusChanged(r) => {
                self.draft_settings.card_corner_radius = f64::from(r.clamp(0.0, 22.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsButtonRadiusChanged(r) => {
                self.draft_settings.button_corner_radius = f64::from(r.clamp(0.0, 18.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsSelectGlassMaterial(mat) => {
                let (win_op, card_op, blur, card_r, btn_r) = mat.recommended_tuning();
                self.draft_settings.window_backdrop = mat.id().to_string();
                self.draft_settings.window_opacity = win_op;
                self.draft_settings.card_opacity = card_op;
                self.draft_settings.backdrop_blur_strength = blur;
                self.draft_settings.card_corner_radius = card_r;
                self.draft_settings.button_corner_radius = btn_r;
                self.windows_transparency_enabled =
                    jdi_platform::os_integration::is_windows_transparency_enabled();
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsWindowOpacityChanged(op) => {
                self.draft_settings.window_opacity = f64::from(op.clamp(0.55, 1.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsCardOpacityChanged(op) => {
                self.draft_settings.card_opacity = f64::from(op.clamp(0.45, 1.0));
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsBackdropBlurChanged(blur) => {
                self.draft_settings.backdrop_blur_strength = blur.clamp(0, 100);
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsToggleGpu(v) => {
                self.draft_settings.enable_gpu_acceleration = v;
                Task::none()
            }
            Message::SettingsToggleMiniWidget(v) => {
                self.draft_settings.enable_mini_widget = v;
                Task::none()
            }
            Message::SettingsToggleDropZone(v) => {
                self.draft_settings.enable_drop_zone = v;
                Task::none()
            }
            Message::SettingsTogglePromptBrowser(v) => {
                self.draft_settings.prompt_on_browser_download = v;
                Task::none()
            }
            Message::SettingsToggleClipboard(v) => {
                self.draft_settings.enable_clipboard_monitor = v;
                Task::none()
            }
            Message::SettingsToggleToasts(v) => {
                self.draft_settings.enable_toast_notifications = v;
                Task::none()
            }
            Message::SettingsToggleMinimizeTray(v) => {
                self.draft_settings.minimize_to_tray_on_close = v;
                Task::none()
            }
            Message::SettingsToggleAutostart(v) => {
                self.draft_settings.start_with_windows = v;
                Task::none()
            }
            Message::SettingsToggleAutoUpdates(v) => {
                self.draft_settings.auto_check_for_updates = v;
                Task::none()
            }
            Message::SettingsToggleAnimations(v) => {
                self.draft_settings.enable_animations = v;
                Task::none()
            }
            Message::SettingsModeToastDurationChanged(v) => {
                self.draft_mode_toast_secs_text = v.clone();
                if let Ok(secs) = v.trim().replace(',', ".").parse::<f64>() {
                    let ms = (secs * 1000.0).round().clamp(500.0, 10_000.0) as u32;
                    self.draft_settings.mode_toast_duration_ms = ms;
                }
                Task::none()
            }
            Message::SettingsModeToastPreset(ms) => {
                let clamped = ms.clamp(500, 10_000);
                self.draft_settings.mode_toast_duration_ms = clamped;
                self.draft_mode_toast_secs_text = format!("{:.1}", clamped as f64 / 1000.0);
                Task::none()
            }
            Message::SettingsDownloadDirChanged(v) => {
                self.draft_settings.default_download_directory = v;
                Task::none()
            }
            Message::SettingsBrowseDownloadDir => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_string_lossy().into_owned())
                },
                |opt| match opt {
                    Some(dir) => Message::SettingsDownloadDirChanged(dir),
                    None => Message::Noop,
                },
            ),
            Message::SettingsTogglePerTypeFolders(v) => {
                self.draft_settings.enable_per_type_default_folders = v;
                Task::none()
            }
            Message::SettingsPerTypeFolderChanged(slot, v) => {
                match slot {
                    0 => self.draft_settings.default_video_folder = v,
                    1 => self.draft_settings.default_audio_folder = v,
                    2 => self.draft_settings.default_documents_folder = v,
                    3 => self.draft_settings.default_archives_folder = v,
                    4 => self.draft_settings.default_programs_folder = v,
                    _ => self.draft_settings.default_other_folder = v,
                }
                Task::none()
            }
            Message::SettingsBrowsePerTypeFolder(slot) => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| (slot, h.path().to_string_lossy().into_owned()))
                },
                |opt| match opt {
                    Some((s, dir)) => Message::SettingsPerTypeFolderChanged(s, dir),
                    None => Message::Noop,
                },
            ),
            Message::SettingsMaxConnChanged(v) => {
                self.draft_max_conn_text = v.clone();
                if let Ok(n) = v.trim().parse::<i32>() {
                    let clamped = n.clamp(1, 48);
                    let mode = self.draft_settings.performance_mode;
                    self.draft_settings.default_max_connections = clamped;
                    self.draft_settings
                        .performance_mode_profiles
                        .profile_mut(mode)
                        .max_connections = clamped;
                    self.draft_mode_conns_text = clamped.to_string();
                }
                Task::none()
            }
            Message::SettingsStepMaxConn(delta) => {
                let next = (self.draft_settings.default_max_connections + delta).clamp(1, 48);
                let mode = self.draft_settings.performance_mode;
                self.draft_settings.default_max_connections = next;
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .max_connections = next;
                self.draft_max_conn_text = next.to_string();
                self.draft_mode_conns_text = next.to_string();
                Task::none()
            }
            Message::SettingsMaxConcurrentChanged(v) => {
                self.draft_max_concurrent_text = v.clone();
                if let Ok(n) = v.trim().parse::<i32>() {
                    let clamped = n.clamp(1, 16);
                    let mode = self.draft_settings.performance_mode;
                    self.draft_settings.max_concurrent_downloads = clamped;
                    self.draft_settings
                        .performance_mode_profiles
                        .profile_mut(mode)
                        .max_concurrent_downloads = clamped;
                    self.draft_mode_concurrent_text = clamped.to_string();
                }
                Task::none()
            }
            Message::SettingsGlobalLimitChanged(v) => {
                self.draft_global_limit_text = v.clone();
                if let Ok(kbps) = v.trim().parse::<i64>() {
                    self.draft_settings.global_speed_limit_bps = kbps.max(0) * 1024;
                }
                Task::none()
            }
            Message::SettingsStepGlobalLimit(delta_kbps) => {
                let cur_kbps = self.draft_settings.global_speed_limit_bps / 1024;
                let next_kbps = (cur_kbps + delta_kbps).max(0);
                self.draft_settings.global_speed_limit_bps = next_kbps * 1024;
                self.draft_global_limit_text = next_kbps.to_string();
                Task::none()
            }
            Message::SettingsSetDraftPerformanceMode(mode) => {
                self.draft_settings.apply_performance_mode(mode);
                self.sync_draft_text_fields();
                Task::none()
            }
            Message::SettingsModeProfileConnsChanged(v) => {
                self.draft_mode_conns_text = v.clone();
                if let Ok(n) = v.trim().parse::<i32>() {
                    let clamped = n.clamp(1, 48);
                    let mode = self.draft_settings.performance_mode;
                    self.draft_settings
                        .performance_mode_profiles
                        .profile_mut(mode)
                        .max_connections = clamped;
                    self.draft_settings.default_max_connections = clamped;
                    self.draft_max_conn_text = clamped.to_string();
                }
                Task::none()
            }
            Message::SettingsModeProfileStepConns(delta) => {
                let mode = self.draft_settings.performance_mode;
                let cur = self
                    .draft_settings
                    .performance_mode_profiles
                    .profile(mode)
                    .max_connections;
                let next = (cur + delta).clamp(1, 48);
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .max_connections = next;
                self.draft_settings.default_max_connections = next;
                self.draft_mode_conns_text = next.to_string();
                self.draft_max_conn_text = next.to_string();
                Task::none()
            }
            Message::SettingsModeProfileConcurrentChanged(v) => {
                self.draft_mode_concurrent_text = v.clone();
                if let Ok(n) = v.trim().parse::<i32>() {
                    let clamped = n.clamp(1, 16);
                    let mode = self.draft_settings.performance_mode;
                    self.draft_settings
                        .performance_mode_profiles
                        .profile_mut(mode)
                        .max_concurrent_downloads = clamped;
                    self.draft_settings.max_concurrent_downloads = clamped;
                    self.draft_max_concurrent_text = clamped.to_string();
                }
                Task::none()
            }
            Message::SettingsModeProfileStepConcurrent(delta) => {
                let mode = self.draft_settings.performance_mode;
                let cur = self
                    .draft_settings
                    .performance_mode_profiles
                    .profile(mode)
                    .max_concurrent_downloads;
                let next = (cur + delta).clamp(1, 16);
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .max_concurrent_downloads = next;
                self.draft_settings.max_concurrent_downloads = next;
                self.draft_mode_concurrent_text = next.to_string();
                self.draft_max_concurrent_text = next.to_string();
                Task::none()
            }
            Message::SettingsModeProfileSpeedCapChanged(v) => {
                self.draft_mode_speed_cap_text = v.clone();
                if let Ok(kbps) = v.trim().parse::<i64>() {
                    let clamped = kbps.max(0);
                    let mode = self.draft_settings.performance_mode;
                    self.draft_settings
                        .performance_mode_profiles
                        .profile_mut(mode)
                        .speed_limit_kbps = clamped;
                }
                Task::none()
            }
            Message::SettingsModeProfileStepSpeedCap(delta) => {
                let mode = self.draft_settings.performance_mode;
                let cur = self
                    .draft_settings
                    .performance_mode_profiles
                    .profile(mode)
                    .speed_limit_kbps;
                let next = (cur + delta).max(0);
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .speed_limit_kbps = next;
                self.draft_mode_speed_cap_text = next.to_string();
                Task::none()
            }
            Message::SettingsModeProfileToggleEcoQos(v) => {
                let mode = self.draft_settings.performance_mode;
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .low_impact_eco_qos = v;
                self.draft_settings.low_impact_performance_mode = v;
                Task::none()
            }
            Message::SettingsModeProfileTogglePreventSleep(v) => {
                let mode = self.draft_settings.performance_mode;
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .prevent_sleep = v;
                self.draft_settings.prevent_sleep_while_downloading = v;
                Task::none()
            }
            Message::SettingsToggleAutoEcoBattery(v) => {
                self.draft_settings.auto_eco_on_battery = v;
                Task::none()
            }
            Message::SettingsToggleAutoEcoMinimized(v) => {
                self.draft_settings.auto_eco_on_minimized = v;
                Task::none()
            }
            Message::SettingsAutoTurboLargeFileChanged(v) => {
                self.draft_auto_turbo_mb_text = v.clone();
                if let Ok(mb) = v.trim().parse::<i32>() {
                    self.draft_settings.auto_turbo_large_file_mb = mb.clamp(32, 10_240);
                }
                Task::none()
            }
            Message::SettingsStepAutoTurboLargeFile(delta) => {
                let next = (self.draft_settings.auto_turbo_large_file_mb + delta).clamp(32, 10_240);
                self.draft_settings.auto_turbo_large_file_mb = next;
                self.draft_auto_turbo_mb_text = next.to_string();
                Task::none()
            }
            Message::SettingsResetModeProfiles => {
                let cur_mode = self.draft_settings.performance_mode;
                self.draft_settings.performance_mode_profiles =
                    jdi_core::models::PerformanceModeProfiles::default();
                self.draft_settings.auto_eco_on_battery = true;
                self.draft_settings.auto_eco_on_minimized = true;
                self.draft_settings.auto_turbo_large_file_mb = 64;
                self.draft_settings.apply_performance_mode(cur_mode);
                self.sync_draft_text_fields();
                Task::none()
            }
            Message::SettingsTogglePreventSleep(v) => {
                let mode = self.draft_settings.performance_mode;
                self.draft_settings.prevent_sleep_while_downloading = v;
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .prevent_sleep = v;
                Task::none()
            }
            Message::SettingsToggleAutoTurbo(v) => {
                self.draft_settings.enable_turbo_auto_scaling = v;
                Task::none()
            }
            Message::SettingsToggleAutoReconnect(v) => {
                self.draft_settings.auto_reconnect_on_network_drop = v;
                Task::none()
            }
            Message::SettingsToggleLowImpact(v) => {
                let mode = self.draft_settings.performance_mode;
                self.draft_settings.low_impact_performance_mode = v;
                self.draft_settings
                    .performance_mode_profiles
                    .profile_mut(mode)
                    .low_impact_eco_qos = v;
                Task::none()
            }
            Message::SettingsMinFreeDiskChanged(v) => {
                self.draft_min_free_disk_text = v.clone();
                if let Ok(mb) = v.trim().parse::<i64>() {
                    self.draft_settings.minimum_free_disk_space_mb = mb.clamp(0, 102_400);
                }
                Task::none()
            }
            Message::SettingsStepMinFreeDisk(delta) => {
                let next =
                    (self.draft_settings.minimum_free_disk_space_mb + delta).clamp(0, 102_400);
                self.draft_settings.minimum_free_disk_space_mb = next;
                self.draft_min_free_disk_text = next.to_string();
                Task::none()
            }
            Message::SettingsReadTimeoutChanged(v) => {
                self.draft_read_timeout_text = v.clone();
                if let Ok(secs) = v.trim().parse::<i32>() {
                    self.draft_settings.read_timeout_seconds = secs.clamp(5, 120);
                }
                Task::none()
            }
            Message::SettingsStepReadTimeout(delta) => {
                let next = (self.draft_settings.read_timeout_seconds + delta).clamp(5, 120);
                self.draft_settings.read_timeout_seconds = next;
                self.draft_read_timeout_text = next.to_string();
                Task::none()
            }
            Message::SettingsToggleResumeOverlap(v) => {
                self.draft_settings.enable_resume_overlap_verification = v;
                Task::none()
            }
            Message::SettingsToggleHostResolvers(v) => {
                self.draft_settings.enable_host_resolvers = v;
                Task::none()
            }
            Message::SettingsToggleHttpPreview(v) => {
                self.draft_settings.enable_http_sequential_preview = v;
                Task::none()
            }
            Message::SettingsRamCapChanged(v) => {
                self.draft_ram_cap_text = v.clone();
                if let Ok(mb) = v.trim().parse::<i32>() {
                    self.draft_settings.max_write_buffer_ram_mb = mb.clamp(16, 1024);
                }
                Task::none()
            }
            Message::SettingsStepRamCap(delta) => {
                let next = (self.draft_settings.max_write_buffer_ram_mb + delta).clamp(16, 1024);
                self.draft_settings.max_write_buffer_ram_mb = next;
                self.draft_ram_cap_text = next.to_string();
                Task::none()
            }
            Message::SettingsSiteRuleDomainChanged(v) => {
                self.site_rule_draft_domain = v;
                Task::none()
            }
            Message::SettingsSiteRuleMaxConnChanged(v) => {
                self.site_rule_draft_max_conn = v;
                Task::none()
            }
            Message::SettingsSiteRuleSpeedLimitChanged(v) => {
                self.site_rule_draft_speed_kbps = v;
                Task::none()
            }
            Message::SettingsSiteRuleSeqToggled(v) => {
                self.site_rule_draft_seq = v;
                Task::none()
            }
            Message::SettingsSiteRuleTlsToggled(v) => {
                self.site_rule_draft_tls = v;
                Task::none()
            }
            Message::SettingsAddSiteRule => {
                let domain = self.site_rule_draft_domain.trim().to_string();
                if domain.is_empty() {
                    return Task::none();
                }
                let max_connections = self
                    .site_rule_draft_max_conn
                    .trim()
                    .parse::<i32>()
                    .ok()
                    .map(|n| n.clamp(1, 48));
                let speed_limit_bps = self
                    .site_rule_draft_speed_kbps
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .filter(|&k| k > 0)
                    .map(|k| k * 1024);
                self.draft_settings.site_rules.push(SiteRule {
                    domain_pattern: domain,
                    max_connections,
                    speed_limit_bps,
                    sequential_mode: self.site_rule_draft_seq,
                    use_tls_impersonation: self.site_rule_draft_tls,
                    ..Default::default()
                });
                self.site_rule_draft_domain.clear();
                self.site_rule_draft_max_conn.clear();
                self.site_rule_draft_speed_kbps.clear();
                self.site_rule_draft_seq = false;
                self.site_rule_draft_tls = false;
                Task::none()
            }
            Message::SettingsToggleSiteRule(id) => {
                if let Some(r) = self
                    .draft_settings
                    .site_rules
                    .iter_mut()
                    .find(|r| r.id == id)
                {
                    r.is_enabled = !r.is_enabled;
                }
                Task::none()
            }
            Message::SettingsRemoveSiteRule(id) => {
                self.draft_settings.site_rules.retain(|r| r.id != id);
                Task::none()
            }
            Message::SettingsToggleAutoExtract(v) => {
                self.draft_settings.auto_extract_archives = v;
                Task::none()
            }
            Message::SettingsToggleVirusScan(v) => {
                self.draft_settings.scan_with_windows_defender = v;
                Task::none()
            }
            Message::SettingsAutoMoveDirChanged(v) => {
                let trimmed = v.trim().to_string();
                self.draft_settings.auto_move_completed_directory =
                    (!trimmed.is_empty()).then_some(trimmed);
                Task::none()
            }
            Message::SettingsBrowseAutoMoveDir => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_string_lossy().into_owned())
                },
                |opt| match opt {
                    Some(dir) => Message::SettingsAutoMoveDirChanged(dir),
                    None => Message::Noop,
                },
            ),
            Message::SettingsToggleAutoConvert(v) => {
                self.draft_settings.auto_convert_media = v;
                Task::none()
            }
            Message::SettingsAutoConvertVideoFmtChanged(v) => {
                self.draft_settings.auto_convert_video_format = v;
                Task::none()
            }
            Message::SettingsAutoConvertAudioFmtChanged(v) => {
                self.draft_settings.auto_convert_audio_format = v;
                Task::none()
            }
            Message::SettingsAutoConvertOverwriteToggled(v) => {
                self.draft_settings.auto_convert_overwrite_original = v;
                Task::none()
            }
            Message::SettingsPpApplyTemplate(idx) => {
                self.pp_rule_editing_id = None;
                self.pp_rule_draft_enabled = true;
                match idx {
                    0 => {
                        self.pp_rule_draft_name = "SoundCloud / Spotify MP4 -> MP3".to_string();
                        self.pp_rule_draft_action = PostProcessActionType::ConvertMedia;
                        self.pp_rule_draft_exts = ".mp4, .m4a, .webm".to_string();
                        self.pp_rule_draft_domain = "soundcloud.com, spotify.com".to_string();
                        self.pp_rule_draft_format = "mp3".to_string();
                        self.pp_rule_draft_overwrite = false;
                    }
                    1 => {
                        self.pp_rule_draft_name = "Convert MKV / WebM -> MP4".to_string();
                        self.pp_rule_draft_action = PostProcessActionType::ConvertMedia;
                        self.pp_rule_draft_exts = ".mkv, .webm".to_string();
                        self.pp_rule_draft_domain.clear();
                        self.pp_rule_draft_format = "mp4".to_string();
                        self.pp_rule_draft_overwrite = false;
                    }
                    2 => {
                        self.pp_rule_draft_name = "Convert M4A / Opus -> MP3".to_string();
                        self.pp_rule_draft_action = PostProcessActionType::ConvertMedia;
                        self.pp_rule_draft_exts = ".m4a, .opus, .ogg".to_string();
                        self.pp_rule_draft_domain.clear();
                        self.pp_rule_draft_format = "mp3".to_string();
                        self.pp_rule_draft_overwrite = false;
                    }
                    3 => {
                        self.pp_rule_draft_name = "Move Documents / PDF".to_string();
                        self.pp_rule_draft_action = PostProcessActionType::MoveToDirectory;
                        self.pp_rule_draft_exts = ".pdf, .docx, .xlsx".to_string();
                        self.pp_rule_draft_domain.clear();
                        self.pp_rule_draft_target_dir =
                            self.draft_settings.default_download_directory.clone();
                    }
                    4 => {
                        self.pp_rule_draft_name = "Extract Archives to Folder".to_string();
                        self.pp_rule_draft_action = PostProcessActionType::ExtractArchive;
                        self.pp_rule_draft_exts = ".zip, .7z, .rar, .tar.gz".to_string();
                        self.pp_rule_draft_domain.clear();
                        self.pp_rule_draft_target_dir.clear();
                    }
                    _ => {
                        self.pp_rule_draft_name = "Run Post-Download Script".to_string();
                        self.pp_rule_draft_action = PostProcessActionType::RunCommand;
                        self.pp_rule_draft_exts = "*".to_string();
                        self.pp_rule_draft_domain.clear();
                        self.pp_rule_draft_command = "echo Completed: {file}".to_string();
                    }
                }
                Task::none()
            }
            Message::SettingsPpRuleNameChanged(v) => {
                self.pp_rule_draft_name = v;
                Task::none()
            }
            Message::SettingsPpRuleActionChanged(action) => {
                self.pp_rule_draft_action = action;
                Task::none()
            }
            Message::SettingsPpRuleDomainChanged(v) => {
                self.pp_rule_draft_domain = v;
                Task::none()
            }
            Message::SettingsPpRuleExtsChanged(v) => {
                self.pp_rule_draft_exts = v;
                Task::none()
            }
            Message::SettingsPpRuleFormatChanged(v) => {
                self.pp_rule_draft_format = v;
                Task::none()
            }
            Message::SettingsPpRuleTargetDirChanged(v) => {
                self.pp_rule_draft_target_dir = v;
                Task::none()
            }
            Message::SettingsPpRuleBrowseTargetDir => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_string_lossy().into_owned())
                },
                |opt| match opt {
                    Some(dir) => Message::SettingsPpRuleTargetDirChanged(dir),
                    None => Message::Noop,
                },
            ),
            Message::SettingsPpRuleCommandChanged(v) => {
                self.pp_rule_draft_command = v;
                Task::none()
            }
            Message::SettingsPpRuleOverwriteChanged(v) => {
                self.pp_rule_draft_overwrite = v;
                Task::none()
            }
            Message::SettingsPpRuleEnabledChanged(v) => {
                self.pp_rule_draft_enabled = v;
                Task::none()
            }
            Message::SettingsPpRuleEdit(id) => {
                if let Some(r) = self
                    .draft_settings
                    .custom_post_process_rules
                    .iter()
                    .find(|r| r.id == id)
                {
                    self.pp_rule_editing_id = Some(r.id.clone());
                    self.pp_rule_draft_name = r.name.clone();
                    self.pp_rule_draft_action = r.action_type;
                    self.pp_rule_draft_domain = r.domain_pattern.clone();
                    self.pp_rule_draft_exts = r.source_extensions.clone();
                    self.pp_rule_draft_format = r.target_format.clone();
                    self.pp_rule_draft_target_dir = r.target_directory.clone();
                    self.pp_rule_draft_command = r.command_template.clone();
                    self.pp_rule_draft_overwrite = r.overwrite_original;
                    self.pp_rule_draft_enabled = r.is_enabled;
                }
                Task::none()
            }
            Message::SettingsPpRuleNew => {
                self.pp_rule_editing_id = None;
                self.pp_rule_draft_name.clear();
                self.pp_rule_draft_action = PostProcessActionType::ConvertMedia;
                self.pp_rule_draft_domain.clear();
                self.pp_rule_draft_exts = ".mkv, .webm".to_string();
                self.pp_rule_draft_format = "mp4".to_string();
                self.pp_rule_draft_target_dir.clear();
                self.pp_rule_draft_command.clear();
                self.pp_rule_draft_overwrite = false;
                self.pp_rule_draft_enabled = true;
                Task::none()
            }
            Message::SettingsAddPpRule => {
                let target_fmt = self
                    .pp_rule_draft_format
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                if self.pp_rule_draft_action == PostProcessActionType::ConvertMedia
                    && target_fmt.is_empty()
                {
                    return Task::none();
                }
                let exts = if self.pp_rule_draft_exts.trim().is_empty() {
                    "*".to_string()
                } else {
                    self.pp_rule_draft_exts.trim().to_string()
                };
                let name = if self.pp_rule_draft_name.trim().is_empty() {
                    match self.pp_rule_draft_action {
                        PostProcessActionType::ConvertMedia => {
                            if self.pp_rule_draft_domain.trim().is_empty() {
                                format!("Convert {exts} -> .{target_fmt}")
                            } else {
                                format!("{} -> .{target_fmt}", self.pp_rule_draft_domain.trim())
                            }
                        }
                        PostProcessActionType::MoveToDirectory => format!("Move {exts}"),
                        PostProcessActionType::ExtractArchive => format!("Extract {exts}"),
                        PostProcessActionType::RunCommand => format!("Run script ({exts})"),
                    }
                } else {
                    self.pp_rule_draft_name.trim().to_string()
                };

                if let Some(edit_id) = self.pp_rule_editing_id.take() {
                    if let Some(existing) = self
                        .draft_settings
                        .custom_post_process_rules
                        .iter_mut()
                        .find(|r| r.id == edit_id)
                    {
                        existing.name = name;
                        existing.is_enabled = self.pp_rule_draft_enabled;
                        existing.action_type = self.pp_rule_draft_action;
                        existing.domain_pattern = self.pp_rule_draft_domain.trim().to_string();
                        existing.source_extensions = exts;
                        existing.target_format = target_fmt;
                        existing.target_directory =
                            self.pp_rule_draft_target_dir.trim().to_string();
                        existing.command_template = self.pp_rule_draft_command.trim().to_string();
                        existing.overwrite_original = self.pp_rule_draft_overwrite;
                        self.pp_rule_draft_name.clear();
                        return Task::none();
                    }
                }

                self.draft_settings
                    .custom_post_process_rules
                    .push(CustomPostProcessRule {
                        name,
                        is_enabled: self.pp_rule_draft_enabled,
                        domain_pattern: self.pp_rule_draft_domain.trim().to_string(),
                        source_extensions: exts,
                        action_type: self.pp_rule_draft_action,
                        target_format: target_fmt,
                        overwrite_original: self.pp_rule_draft_overwrite,
                        target_directory: self.pp_rule_draft_target_dir.trim().to_string(),
                        command_template: self.pp_rule_draft_command.trim().to_string(),
                        ..Default::default()
                    });
                self.pp_rule_draft_name.clear();
                self.pp_rule_draft_domain.clear();
                Task::none()
            }
            Message::SettingsTogglePpRule(id) => {
                if let Some(r) = self
                    .draft_settings
                    .custom_post_process_rules
                    .iter_mut()
                    .find(|r| r.id == id)
                {
                    r.is_enabled = !r.is_enabled;
                }
                Task::none()
            }
            Message::SettingsRemovePpRule(id) => {
                self.draft_settings
                    .custom_post_process_rules
                    .retain(|r| r.id != id);
                Task::none()
            }
            Message::SettingsCopyMcpSnippet => {
                let snippet = self.mcp_stdio_config_snippet();
                self.status_banner = Some("Copied Stdio MCP config JSON to clipboard".to_string());
                iced::clipboard::write(snippet)
            }
            Message::SettingsToggleRemoteWeb(v) => {
                self.draft_settings.remote_web_api_enabled = v;
                if v && self.draft_settings.remote_web_api_key.trim().is_empty() {
                    self.draft_settings.remote_web_api_key =
                        jdi_web::remote_server::generate_api_key();
                }
                Task::none()
            }
            Message::SettingsRemoteWebPortChanged(v) => {
                self.draft_remote_port_text = v.clone();
                if let Ok(p) = v.trim().parse::<u16>() {
                    self.draft_settings.remote_web_api_port = p;
                }
                Task::none()
            }
            Message::SettingsGenerateApiKey => {
                self.draft_settings.remote_web_api_key = jdi_web::remote_server::generate_api_key();
                Task::none()
            }
            Message::SettingsToggleAria2(v) => {
                self.draft_settings.enable_aria2_rpc = v;
                Task::none()
            }
            Message::SettingsToggleMcp(v) => {
                self.draft_settings.enable_mcp_server = v;
                Task::none()
            }
            Message::SettingsToggleDebrid(v) => {
                self.draft_settings.enable_debrid = v;
                Task::none()
            }
            Message::SettingsDebridProviderChanged(v) => {
                self.draft_settings.debrid_provider = v;
                Task::none()
            }
            Message::SettingsDebridKeyChanged(v) => {
                self.draft_settings.debrid_api_key = v;
                Task::none()
            }
            Message::SettingsImportTheme => Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .add_filter("Themes", &["json", "yaml", "yml"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::SettingsThemeFilePicked,
            ),
            Message::SettingsThemeFilePicked(opt_path) => {
                if let Some(path) = opt_path {
                    if std::fs::metadata(&path).is_ok_and(|m| m.len() <= 2 * 1024 * 1024) {
                        if let Ok(content) = std::fs::read_to_string(&path) {
                            let fname = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("theme.json");
                            match ExternalThemeImporter::parse_file_content(fname, &content) {
                                Ok(payload) => {
                                    payload.apply_to(&mut self.draft_settings);
                                    self.palette = AppearancePaletteBuilder::from_settings(
                                        &self.draft_settings,
                                    );
                                    self.status_banner =
                                        Some(format!("Imported theme '{}'", payload.name));
                                }
                                Err(e) => {
                                    self.status_banner = Some(format!("Theme import failed: {e}"));
                                }
                            }
                        }
                    } else {
                        self.status_banner =
                            Some("Theme file exceeds 2 MB safety limit.".to_string());
                    }
                }
                Task::none()
            }
            Message::SettingsExportTheme => {
                let json = ExternalThemeImporter::export_justdownit_json(&self.draft_settings);
                Task::perform(
                    async move {
                        let json = json.map_err(|e| e.to_string())?;
                        let Some(handle) = rfd::AsyncFileDialog::new()
                            .set_file_name("justdownit-theme.json")
                            .add_filter("JSON", &["json"])
                            .save_file()
                            .await
                        else {
                            return Ok(String::new());
                        };
                        let path = handle.path().to_path_buf();
                        tokio::fs::write(&path, json)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(format!("Exported theme to {}", path.display()))
                    },
                    Message::ActionDone,
                )
            }
            Message::SettingsResetAppearance => {
                let def = PortableSettings::default();
                self.draft_settings.theme = def.theme;
                self.draft_settings.theme_preset = def.theme_preset;
                self.draft_settings.accent_color_hex = def.accent_color_hex;
                self.draft_settings.custom_surface_color_hex = def.custom_surface_color_hex;
                self.draft_settings.custom_card_color_hex = def.custom_card_color_hex;
                self.draft_settings.custom_progress_color_hex = def.custom_progress_color_hex;
                self.draft_settings.font_family_name = def.font_family_name;
                self.draft_settings.base_font_size = def.base_font_size;
                self.draft_settings.sidebar_width = def.sidebar_width;
                self.draft_settings.settings_nav_width = def.settings_nav_width;
                self.draft_settings.card_max_width = def.card_max_width;
                self.draft_settings.tab_padding_x = def.tab_padding_x;
                self.draft_settings.card_padding = def.card_padding;
                self.draft_settings.card_corner_radius = def.card_corner_radius;
                self.draft_settings.chart_style = def.chart_style;
                self.draft_settings.button_corner_radius = def.button_corner_radius;
                self.draft_settings.window_backdrop = def.window_backdrop;
                self.draft_settings.window_opacity = def.window_opacity;
                self.draft_settings.card_opacity = def.card_opacity;
                self.draft_settings.backdrop_blur_strength = def.backdrop_blur_strength;
                self.apply_draft_appearance_preview();
                Task::none()
            }
            Message::SettingsScanBrowsers => {
                let install_dir = self.boot.paths.install_dir().to_path_buf();
                let data_dir = self.boot.paths.base_dir().to_path_buf();
                let b_opt = self.backend.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let ext_dir =
                                ensure_extension_directory_synchronized(&install_dir, &data_dir)
                                    .unwrap_or_else(|_| data_dir.join("extension"))
                                    .to_string_lossy()
                                    .into_owned();
                            let detected = if let Some(b) = b_opt {
                                b.browser_installer.detect_installed_browsers()
                            } else {
                                Vec::new()
                            };
                            (detected, ext_dir)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(browsers, ext_dir)| Message::SettingsBrowsersScanned(browsers, ext_dir),
                )
            }
            Message::SettingsBrowsersScanned(browsers, ext_dir) => {
                if !ext_dir.is_empty() {
                    self.extension_staged_dir = ext_dir;
                }
                if let Some(found) = browsers
                    .iter()
                    .find_map(|b| b.discovered_extension_id.clone())
                {
                    if self.browser_extension_id_input.trim().is_empty() {
                        self.browser_extension_id_input = found;
                    }
                }
                self.detected_browsers = browsers;
                Task::none()
            }
            Message::SettingsOpenExtensionFolder => {
                let install_dir = self.boot.paths.install_dir().to_path_buf();
                let data_dir = self.boot.paths.base_dir().to_path_buf();
                let fallback = self.extension_staged_dir.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let dir =
                                ensure_extension_directory_synchronized(&install_dir, &data_dir)
                                    .unwrap_or_else(|_| PathBuf::from(fallback));
                            let _ = open::that(&dir);
                            format!("Opened extension folder: {}", dir.display())
                        })
                        .await
                        .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::SettingsCopyExtensionPath => {
                let path = self.extension_staged_dir.clone();
                self.browser_install_summary = format!("Copied extension path: {path}");
                self.status_banner = Some(self.browser_install_summary.clone());
                iced::clipboard::write(path)
            }
            Message::SettingsCopyBrowserUrl(url) => {
                self.browser_install_summary =
                    format!("Copied '{url}' — paste into your browser address bar!");
                iced::clipboard::write(url)
            }
            Message::SettingsExtensionIdChanged(v) => {
                self.browser_extension_id_input = v;
                Task::none()
            }
            Message::SettingsInstallBrowserWithId => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let custom_id = self.browser_extension_id_input.trim().to_string();
                Task::perform(
                    async move {
                        let opt = (!custom_id.is_empty()).then_some(custom_id.as_str());
                        let res = b
                            .browser_installer
                            .auto_detect_and_install_all(opt)
                            .map_err(|e| e.to_string())?;
                        b.ipc_bridge
                            .set_allowed_extension_ids(res.allowed_extension_ids.clone());
                        Ok(res)
                    },
                    Message::SettingsBrowsersInstalled,
                )
            }
            Message::SettingsUninstallBrowsers => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            b.browser_installer
                                .uninstall_all()
                                .map(|_| {
                                    "Uninstalled NativeMessagingHost from all browsers.".to_string()
                                })
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::ActionDone,
                )
            }
            Message::SettingsExtMinSizeChanged(v) => {
                self.draft_ext_min_size_text = v.clone();
                if let Ok(mb) = v.trim().parse::<i32>() {
                    self.draft_settings.extension_intercept_min_size_mb = mb.clamp(0, 1024);
                }
                Task::none()
            }
            Message::SettingsExtMonitoredChanged(v) => {
                self.draft_settings.extension_monitored_extensions = v;
                Task::none()
            }
            Message::SettingsExtIgnoredChanged(v) => {
                self.draft_settings.extension_ignored_domains = v;
                Task::none()
            }
            Message::SettingsInstallBrowsers => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                let custom_id = self.browser_extension_id_input.trim().to_string();
                Task::perform(
                    async move {
                        let opt = (!custom_id.is_empty()).then_some(custom_id.as_str());
                        let res = b
                            .browser_installer
                            .auto_detect_and_install_all(opt)
                            .map_err(|e| e.to_string())?;
                        b.ipc_bridge
                            .set_allowed_extension_ids(res.allowed_extension_ids.clone());
                        Ok(res)
                    },
                    Message::SettingsBrowsersInstalled,
                )
            }
            Message::SettingsBrowsersInstalled(res) => {
                match res {
                    Ok(info) => {
                        self.detected_browsers = info.browsers;
                        self.extension_staged_dir = info.extension_directory;
                        self.browser_extension_id_input = info.effective_extension_id;
                        self.browser_install_summary = info.summary_message.clone();
                        self.status_banner = Some(info.summary_message);
                    }
                    Err(e) => {
                        self.browser_install_summary = format!("Install failed: {e}");
                        self.status_banner = Some(format!("Browser setup error: {e}"));
                    }
                }
                Task::none()
            }
            Message::SettingsCheckAppUpdate => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                self.app_update_ui.stage = UpdateTransferStage::Checking;
                self.app_update_ui.status_message = self.loc.tr("Update_StageChecking").to_string();
                self.app_update_ui
                    .push_log("Checking GitHub Releases API...");
                Task::perform(
                    async move {
                        b.app_updater
                            .check_for_update()
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::AppUpdateChecked,
                )
            }
            Message::SettingsOpenUpdateDialog => {
                // Embed the entire App Update view directly inside Settings -> Updates tab
                // instead of opening a separate popup window.
                if !self.windows.values().any(|k| *k == WindowKind::Settings) {
                    self.draft_settings = self.settings.clone();
                    self.sync_draft_text_fields();
                }
                self.settings_tab = SettingsTab::Updates;
                let close_old = self.close_window_kind(&WindowKind::AppUpdate);
                let open_settings = self.open_or_focus_window(WindowKind::Settings);
                let busy = matches!(
                    self.app_update_ui.stage,
                    UpdateTransferStage::Checking
                        | UpdateTransferStage::Downloading
                        | UpdateTransferStage::VerifyingSha256
                );
                let should_check = !busy
                    && self
                        .update_info
                        .as_ref()
                        .is_none_or(|u| !u.is_update_available);
                if should_check {
                    return Task::batch([
                        close_old,
                        open_settings,
                        self.update(Message::SettingsCheckAppUpdate),
                    ]);
                }
                Task::batch([close_old, open_settings])
            }
            Message::AppUpdateChecked(res) => {
                match res {
                    Ok(info) => {
                        self.status_banner = Some(info.status_message.clone());
                        self.app_update_ui.stage = UpdateTransferStage::Idle;
                        self.app_update_ui.status_message = info.status_message.clone();
                        self.app_update_ui.total_bytes = info.asset_size_bytes;
                        self.app_update_ui.push_log(format!(
                            "Latest release: v{} ({})",
                            info.latest_version, info.status_message
                        ));
                        self.update_info = Some(info);
                    }
                    Err(e) => {
                        self.status_banner = Some(format!("Update check: {e}"));
                        self.app_update_ui.stage = UpdateTransferStage::Failed;
                        self.app_update_ui.status_message = format!("Check failed: {e}");
                        self.app_update_ui.push_log(format!("Error: {e}"));
                    }
                }
                Task::none()
            }
            Message::AppUpdateStartDownload => {
                let (Some(b), Some(info)) = (self.backend.clone(), self.update_info.clone()) else {
                    return Task::none();
                };
                // Strict duplicate-version guard: never re-download when already on latest version!
                if !info.is_update_available {
                    self.app_update_ui.status_message =
                        self.loc.tr("Update_AlreadyLatestBanner").to_string();
                    self.status_banner = Some(self.app_update_ui.status_message.clone());
                    return Task::none();
                }
                if matches!(
                    self.app_update_ui.stage,
                    UpdateTransferStage::Downloading | UpdateTransferStage::VerifyingSha256
                ) {
                    return Task::none();
                }
                self.update_details_expanded = true;
                let shared = Arc::new(Mutex::new(UpdateDownloadProgress {
                    stage: UpdateTransferStage::Downloading,
                    downloaded_bytes: 0,
                    total_bytes: info.asset_size_bytes,
                    speed_bps: 0.0,
                    eta_seconds: None,
                    message: self.loc.tr("Update_StageDownloading").to_string(),
                }));
                let cancel = Arc::new(AtomicBool::new(false));
                self.update_progress_shared = Some(Arc::clone(&shared));
                self.update_cancel_flag = Some(Arc::clone(&cancel));
                self.app_update_ui.stage = UpdateTransferStage::Downloading;
                self.app_update_ui.downloaded_bytes = 0;
                self.app_update_ui.total_bytes = info.asset_size_bytes;
                self.app_update_ui.speed_bps = 0.0;
                self.app_update_ui.eta_seconds = None;
                self.app_update_ui.sha256_verified = false;
                self.app_update_ui.downloaded_path = None;
                self.app_update_ui.speed_samples.clear();
                self.app_update_ui.push_log(format!(
                    "Starting download: {} ({} bytes)",
                    info.asset_name.as_deref().unwrap_or("release package"),
                    info.asset_size_bytes
                ));

                let dest_dir = self.boot.paths.base_dir().join("updates");
                Task::perform(
                    async move {
                        b.app_updater
                            .download_and_verify_with_progress(&info, &dest_dir, cancel, move |p| {
                                if let Ok(mut g) = shared.lock() {
                                    *g = p;
                                }
                            })
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::AppUpdateDownloadFinished,
                )
            }
            Message::AppUpdateCancelDownload => {
                if let Some(flag) = &self.update_cancel_flag {
                    flag.store(true, Ordering::Relaxed);
                }
                self.app_update_ui.stage = UpdateTransferStage::Cancelled;
                self.app_update_ui.speed_bps = 0.0;
                self.app_update_ui.push_log("Download cancelled by user.");
                Task::none()
            }
            Message::AppUpdateDownloadFinished(res) => {
                self.update_progress_shared = None;
                self.update_cancel_flag = None;
                match res {
                    Ok(path) => {
                        self.app_update_ui.stage = UpdateTransferStage::Completed;
                        self.app_update_ui.sha256_verified = true;
                        self.app_update_ui.downloaded_path = Some(path.clone());
                        self.app_update_ui.status_message =
                            format!("SHA-256 verified! Saved to {}", path.display());
                        self.app_update_ui.push_log(format!(
                            "SHA-256 checksum verified OK -> {}",
                            path.display()
                        ));
                        self.status_banner = Some(self.app_update_ui.status_message.clone());
                    }
                    Err(e) => {
                        if self.app_update_ui.stage != UpdateTransferStage::Cancelled {
                            self.app_update_ui.stage = UpdateTransferStage::Failed;
                        }
                        self.app_update_ui.speed_bps = 0.0;
                        self.app_update_ui.status_message = e.clone();
                        self.app_update_ui.push_log(format!("Failed: {e}"));
                    }
                }
                Task::none()
            }
            Message::AppUpdateInstallNow => {
                let Some(path) = self.app_update_ui.downloaded_path.clone() else {
                    return Task::none();
                };
                let latest_ver = self
                    .update_info
                    .as_ref()
                    .map(|u| u.latest_version.clone())
                    .unwrap_or_else(|| "latest".to_string());
                let updates_dir = self.boot.paths.base_dir().join("updates");
                self.app_update_ui
                    .push_log(format!("Launching verified update: {}", path.display()));
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let ext = path
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or_default()
                                .to_ascii_lowercase();
                            if ext == "zip" {
                                let out_dir =
                                    updates_dir.join(format!("JustDownIt_v2_v{latest_ver}"));
                                jdi_core::updates::github_updater::extract_update_zip_safely(
                                    &path, &out_dir,
                                )
                                .map_err(|e| e.to_string())?;
                                let _ = open::that(&out_dir);
                                Ok((
                                    format!("Extracted portable update to {}", out_dir.display()),
                                    false,
                                ))
                            } else {
                                open::that(&path).map_err(|e| {
                                    format!("Failed to launch installer {}: {e}", path.display())
                                })?;
                                // Exit gracefully on Windows Setup.exe so Inno Setup can replace binaries cleanly.
                                let should_exit = cfg!(windows) && ext == "exe";
                                Ok((
                                    format!("Launched installer {}", path.display()),
                                    should_exit,
                                ))
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::AppUpdateInstallLaunched,
                )
            }
            Message::AppUpdateInstallLaunched(res) => match res {
                Ok((msg, should_exit)) => {
                    self.app_update_ui.status_message = msg.clone();
                    self.app_update_ui.push_log(msg.clone());
                    self.status_banner = Some(msg);
                    if should_exit {
                        return self.update(Message::QuitApp);
                    }
                    Task::none()
                }
                Err(e) => {
                    self.app_update_ui.status_message = e.clone();
                    self.app_update_ui
                        .push_log(format!("Install launch error: {e}"));
                    self.status_banner = Some(e);
                    Task::none()
                }
            },
            Message::AppUpdateOpenDownloaded => {
                if let Some(path) = self.app_update_ui.downloaded_path.clone() {
                    return Task::perform(
                        async move {
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = jdi_platform::os_integration::reveal_in_file_manager(&path);
                            })
                            .await;
                        },
                        |_| Message::Noop,
                    );
                }
                Task::none()
            }
            Message::SettingsScanTools => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                self.tools_scanning = true;
                let custom_curl = self.draft_settings.curl_impersonate_path.clone();
                Task::perform(
                    async move {
                        let opt = (!custom_curl.trim().is_empty()).then_some(custom_curl.as_str());
                        b.tool_updater.inspect_all_tools(opt).await
                    },
                    Message::SettingsToolsScanned,
                )
            }
            Message::SettingsToolsScanned(tools) => {
                self.tools_scanning = false;
                for t in &tools {
                    if t.id == ManagedToolId::YtDlp {
                        self.yt_dlp_installed = t.is_installed;
                    } else if t.id == ManagedToolId::Ffmpeg {
                        self.ffmpeg_installed = t.is_installed;
                    }
                }
                self.managed_tools = tools;
                Task::none()
            }
            Message::SettingsToolDownload(id) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                if self.active_tool_transfers.contains_key(&id) {
                    return Task::none();
                }
                let initial = ToolDownloadProgress::initial(
                    id,
                    ToolTransferStage::Resolving,
                    "Resolving release...",
                );
                let shared = Arc::new(Mutex::new(initial.clone()));
                let cancel = Arc::new(AtomicBool::new(false));
                self.tool_errors.remove(&id);
                self.tool_progress_shared.insert(id, Arc::clone(&shared));
                self.tool_cancel_flags.insert(id, Arc::clone(&cancel));
                self.active_tool_transfers
                    .insert(id, ToolTransferUiState::new(id, initial));
                self.tool_drawer_anim_t.insert(
                    id,
                    if self.settings.enable_animations {
                        0.0
                    } else {
                        1.0
                    },
                );
                if self.settings.enable_animations {
                    self.last_anim_tick = Some(std::time::Instant::now());
                }
                self.tool_busy
                    .insert(id, format!("{}...", self.loc.tr("Tools_BtnDownload")));
                ActivityLog::record(
                    "INFO",
                    "Tools",
                    &format!("User started download for {}", id.display_name()),
                );
                Task::perform(
                    async move {
                        let res = b
                            .tool_updater
                            .install_tool_with_progress_cancellable(id, Some(cancel), move |p| {
                                if let Ok(mut g) = shared.lock() {
                                    *g = p;
                                }
                            })
                            .await
                            .map(|p| format!("Installed {} at {}", id.display_name(), p.display()))
                            .map_err(|e| e.to_string());
                        (id, res)
                    },
                    |(id, res)| Message::SettingsToolOpFinished(id, res),
                )
            }
            Message::SettingsToolRepair(id) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                if self.active_tool_transfers.contains_key(&id) {
                    return Task::none();
                }
                let initial = ToolDownloadProgress::initial(
                    id,
                    ToolTransferStage::Resolving,
                    "Preparing repair...",
                );
                let shared = Arc::new(Mutex::new(initial.clone()));
                let cancel = Arc::new(AtomicBool::new(false));
                self.tool_errors.remove(&id);
                self.tool_progress_shared.insert(id, Arc::clone(&shared));
                self.tool_cancel_flags.insert(id, Arc::clone(&cancel));
                self.active_tool_transfers
                    .insert(id, ToolTransferUiState::new(id, initial));
                self.tool_drawer_anim_t.insert(
                    id,
                    if self.settings.enable_animations {
                        0.0
                    } else {
                        1.0
                    },
                );
                if self.settings.enable_animations {
                    self.last_anim_tick = Some(std::time::Instant::now());
                }
                self.tool_busy
                    .insert(id, format!("{}...", self.loc.tr("Tools_BtnRepair")));
                ActivityLog::record(
                    "INFO",
                    "Tools",
                    &format!("User started repair for {}", id.display_name()),
                );
                Task::perform(
                    async move {
                        let res = b
                            .tool_updater
                            .repair_tool_with_progress_cancellable(id, Some(cancel), move |p| {
                                if let Ok(mut g) = shared.lock() {
                                    *g = p;
                                }
                            })
                            .await
                            .map(|info| {
                                format!(
                                    "Repaired {} ({})",
                                    info.display_name,
                                    info.version.unwrap_or_else(|| "OK".into())
                                )
                            })
                            .map_err(|e| e.to_string());
                        (id, res)
                    },
                    |(id, res)| Message::SettingsToolOpFinished(id, res),
                )
            }
            Message::SettingsToolCancel(id) => {
                if let Some(flag) = self.tool_cancel_flags.get(&id) {
                    flag.store(true, Ordering::Release);
                }
                self.tool_busy
                    .insert(id, format!("{}...", self.loc.tr("Tools_BtnCancel")));
                ActivityLog::record(
                    "WARN",
                    "Tools",
                    &format!("User cancelled transfer for {}", id.display_name()),
                );
                Task::none()
            }
            Message::SettingsToolDismissError(id) => {
                self.tool_errors.remove(&id);
                Task::none()
            }
            Message::SettingsToolDelete(id) => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                if self.active_tool_transfers.contains_key(&id) {
                    return Task::none();
                }
                self.tool_errors.remove(&id);
                self.tool_busy
                    .insert(id, format!("{}...", self.loc.tr("Tools_BtnDelete")));
                ActivityLog::record(
                    "INFO",
                    "Tools",
                    &format!("User requested delete for {}", id.display_name()),
                );
                Task::perform(
                    async move {
                        let res = b
                            .tool_updater
                            .delete_tool(id)
                            .await
                            .map(|_| format!("Removed managed {}", id.display_name()))
                            .map_err(|e| e.to_string());
                        (id, res)
                    },
                    |(id, res)| Message::SettingsToolOpFinished(id, res),
                )
            }
            Message::SettingsToolOpFinished(id, res) => {
                self.tool_busy.remove(&id);
                self.active_tool_transfers.remove(&id);
                self.tool_drawer_anim_t.remove(&id);
                self.tool_progress_shared.remove(&id);
                let was_cancelled = self
                    .tool_cancel_flags
                    .remove(&id)
                    .is_some_and(|f| f.load(Ordering::Acquire));
                match res {
                    Ok(msg) => {
                        self.tool_errors.remove(&id);
                        ActivityLog::record("INFO", "Tools", &msg);
                        self.status_banner = Some(msg);
                    }
                    Err(e) => {
                        if was_cancelled || e.to_ascii_lowercase().contains("canceled") {
                            self.tool_errors.remove(&id);
                            let msg = format!(
                                "{}: {}",
                                id.display_name(),
                                self.loc.tr("Tools_Drawer_Cancelled")
                            );
                            ActivityLog::record("INFO", "Tools", &msg);
                            self.status_banner = Some(msg);
                        } else {
                            let full = format!("{}: {e}", id.display_name());
                            self.tool_errors.insert(id, e);
                            ActivityLog::record("ERROR", "Tools", &full);
                            self.status_banner = Some(full);
                        }
                    }
                }
                self.update(Message::SettingsScanTools)
            }
            Message::SettingsUpdateYtDlp => {
                self.update(Message::SettingsToolDownload(ManagedToolId::YtDlp))
            }
            Message::SettingsUpdateFfmpeg => {
                self.update(Message::SettingsToolDownload(ManagedToolId::Ffmpeg))
            }
            Message::SettingsCheckpointWal => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        b.download_repo
                            .checkpoint_wal()
                            .await
                            .map(|_| "SQLite WAL checkpoint completed".to_string())
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::SettingsToggleDetailedLog(enabled) => {
                self.draft_settings.enable_detailed_activity_log = enabled;
                self.settings.enable_detailed_activity_log = enabled;
                let sink =
                    enabled.then(|| self.boot.paths.base_dir().join("logs").join("activity.log"));
                ActivityLog::set_file_sink(sink);
                ActivityLog::record(
                    "INFO",
                    "Diagnostics",
                    if enabled {
                        "Detailed file activity logging enabled"
                    } else {
                        "Detailed file activity logging disabled"
                    },
                );
                self.activity_log_preview = ActivityLog::snapshot(240);
                Task::none()
            }
            Message::SettingsRefreshActivityLog => {
                self.activity_log_preview = ActivityLog::snapshot(240);
                Task::none()
            }
            Message::SettingsCopyActivityLog => {
                let snap = ActivityLog::snapshot(500);
                self.status_banner = Some("Activity log copied to clipboard".to_string());
                iced::clipboard::write(snap)
            }
            Message::SettingsOpenLogsFolder => {
                let dir = self.boot.paths.base_dir().join("logs");
                let _ = std::fs::create_dir_all(&dir);
                self.update(Message::OpenExternalUrl(dir.to_string_lossy().into_owned()))
            }
            Message::SettingsClearActivityLog => {
                ActivityLog::clear_all();
                ActivityLog::record("INFO", "Diagnostics", "Activity logs cleared by user");
                self.activity_log_preview = ActivityLog::snapshot(240);
                self.status_banner = Some("Activity logs cleared".to_string());
                Task::none()
            }
            Message::SettingsSave => {
                let prev_mini = self.settings.enable_mini_widget;
                let prev_drop = self.settings.enable_drop_zone;
                self.settings = self.draft_settings.clone();
                if self.settings.enable_animations {
                    self.mode_anim_start = Some(std::time::Instant::now());
                    self.last_anim_tick = Some(std::time::Instant::now());
                } else {
                    self.mode_slide_pos =
                        performance_mode_index(self.settings.performance_mode) as f32;
                }
                let sink = self
                    .settings
                    .enable_detailed_activity_log
                    .then(|| self.boot.paths.base_dir().join("logs").join("activity.log"));
                ActivityLog::set_file_sink(sink);
                ActivityLog::record("INFO", "Settings", "Settings saved & applied");
                self.sync_draft_text_fields();
                self.refresh_palette_and_loc();
                let mut tasks = Vec::new();
                if !self.settings.enable_mini_widget {
                    tasks.push(self.close_window_kind(&WindowKind::MiniWidget));
                } else if !prev_mini {
                    tasks.push(self.open_or_focus_window(WindowKind::MiniWidget));
                }
                if !self.settings.enable_drop_zone {
                    tasks.push(self.close_window_kind(&WindowKind::DropZone));
                } else if !prev_drop {
                    tasks.push(self.open_or_focus_window(WindowKind::DropZone));
                }
                if let Some(b) = self.backend.clone() {
                    let s = self.settings.clone();
                    let saved_msg = self.loc.tr("Banner_SettingsSaved").to_string();
                    tasks.push(Task::perform(
                        async move {
                            b.apply_settings(&s)
                                .await
                                .map(|_| saved_msg)
                                .map_err(|e| e.to_string())
                        },
                        Message::ActionDone,
                    ));
                }
                Task::batch(tasks)
            }

            // Animations, Mode Toast & Donate handlers
            Message::AnimTick => {
                if let Some(toast) = &self.mode_toast {
                    if toast.is_expired() {
                        self.mode_toast = None;
                    }
                }
                let now = std::time::Instant::now();
                let dt = self
                    .last_anim_tick
                    .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
                    .unwrap_or(0.016)
                    .clamp(0.001, 0.05);
                self.last_anim_tick = Some(now);

                if self.settings.enable_animations {
                    let target_insp = if self.inspector_expanded { 152.0 } else { 0.0 };
                    self.inspector_anim_height = crate::theme::smooth_damp(
                        self.inspector_anim_height,
                        target_insp,
                        14.0,
                        dt,
                    );
                    if (self.inspector_anim_height - target_insp).abs() <= 0.5 {
                        self.inspector_anim_height = target_insp;
                    }

                    let target_cat = if self.categories_expanded { 1.0 } else { 0.0 };
                    self.categories_anim_t =
                        crate::theme::smooth_damp(self.categories_anim_t, target_cat, 14.0, dt);
                    if (self.categories_anim_t - target_cat).abs() <= 0.006 {
                        self.categories_anim_t = target_cat;
                    }

                    let target_seg = if self.segment_tray_expanded { 1.0 } else { 0.0 };
                    self.segment_tray_anim_t =
                        crate::theme::smooth_damp(self.segment_tray_anim_t, target_seg, 14.0, dt);
                    if (self.segment_tray_anim_t - target_seg).abs() <= 0.006 {
                        self.segment_tray_anim_t = target_seg;
                    }

                    if self.sidebar_view_anim_t < 1.0 {
                        self.sidebar_view_anim_t = (self.sidebar_view_anim_t + dt * 6.0).min(1.0);
                        if self.sidebar_view_anim_t >= 0.99 {
                            self.sidebar_view_anim_t = 1.0;
                        }
                    }
                    if self.tab_transition_t < 1.0 {
                        self.tab_transition_t = (self.tab_transition_t + dt * 5.8).min(1.0);
                        if self.tab_transition_t >= 0.99 {
                            self.tab_transition_t = 1.0;
                        }
                    }
                    if self.window_open_anim_t < 1.0 {
                        self.window_open_anim_t = (self.window_open_anim_t + dt * 5.5).min(1.0);
                        if self.window_open_anim_t >= 0.99 {
                            self.window_open_anim_t = 1.0;
                        }
                    }
                    for val in self.tool_drawer_anim_t.values_mut() {
                        *val = crate::theme::smooth_damp(*val, 1.0, 14.5, dt);
                        if *val >= 0.992 {
                            *val = 1.0;
                        }
                    }
                    let target_mode_pos =
                        performance_mode_index(self.settings.performance_mode) as f32;
                    self.mode_slide_pos =
                        crate::theme::smooth_damp(self.mode_slide_pos, target_mode_pos, 18.0, dt);
                    if (self.mode_slide_pos - target_mode_pos).abs() <= 0.004 {
                        self.mode_slide_pos = target_mode_pos;
                    }
                    self.update_neon_phase =
                        (self.update_neon_phase + dt * 3.2) % std::f32::consts::TAU;
                    if self
                        .mode_anim_start
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(320))
                    {
                        self.mode_anim_start = None;
                    }
                } else {
                    self.inspector_anim_height = if self.inspector_expanded { 152.0 } else { 0.0 };
                    self.categories_anim_t = if self.categories_expanded { 1.0 } else { 0.0 };
                    self.segment_tray_anim_t = if self.segment_tray_expanded { 1.0 } else { 0.0 };
                    self.sidebar_view_anim_t = 1.0;
                    self.tab_transition_t = 1.0;
                    self.window_open_anim_t = 1.0;
                    for val in self.tool_drawer_anim_t.values_mut() {
                        *val = 1.0;
                    }
                    self.mode_slide_pos =
                        performance_mode_index(self.settings.performance_mode) as f32;
                    self.mode_anim_start = None;
                }
                if !self.has_active_animation() {
                    self.last_anim_tick = None;
                }
                Task::none()
            }
            Message::DismissModeToast => {
                self.mode_toast = None;
                Task::none()
            }
            Message::DonateSelectTier(idx) => {
                self.donate_selected_tier = idx.min(4);
                self.donate_copied_feedback = None;
                Task::none()
            }
            Message::DonateCopyField(val) => {
                self.donate_copied_feedback =
                    Some(format!("{} {val}", self.loc.tr("Donate_CopiedPrefix")));
                iced::clipboard::write(val)
            }

            // Legal Notice, Power Countdown & external URLs
            Message::LegalSelectTab(tab) => {
                self.legal_tab = tab;
                Task::none()
            }
            Message::OpenLegalDoc(tab) => {
                self.legal_tab = tab;
                self.open_or_focus_window(WindowKind::LegalNotice)
            }
            Message::LegalAccept => {
                self.settings.accepted_legal_notice_version = LEGAL_NOTICE_VERSION.to_string();
                self.draft_settings.accepted_legal_notice_version =
                    LEGAL_NOTICE_VERSION.to_string();
                let close_task = self.close_window_kind(&WindowKind::LegalNotice);
                if let Some(b) = self.backend.clone() {
                    let s = self.settings.clone();
                    let save_task = Task::perform(
                        async move {
                            b.settings_store
                                .save(&s)
                                .await
                                .map(|_| "Legal terms accepted (Apache-2.0)".to_string())
                                .map_err(|e| e.to_string())
                        },
                        Message::ActionDone,
                    );
                    return Task::batch([close_task, save_task]);
                }
                close_task
            }
            Message::LegalDecline => self.update(Message::QuitApp),
            Message::PowerExecuteNow => {
                let action = self.power_countdown.take().map(|p| p.action);
                let close_task = self.close_window_kind(&WindowKind::PowerCountdown);
                if let (Some(b), Some(act)) = (self.backend.clone(), action) {
                    let run_task = Task::perform(
                        async move {
                            use jdi_core::traits::PlatformServices;
                            b.platform
                                .power()
                                .execute_power_action(act)
                                .map(|_| format!("Executed {act:?}"))
                                .map_err(|e| e.to_string())
                        },
                        Message::ActionDone,
                    );
                    return Task::batch([close_task, run_task]);
                }
                close_task
            }
            Message::PowerCancel => {
                self.power_countdown = None;
                self.close_window_kind(&WindowKind::PowerCountdown)
            }
            Message::OpenExternalUrl(url) => Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = open::that(url);
                    })
                    .await;
                },
                |_| Message::Noop,
            ),
            Message::DismissBanner => {
                self.status_banner = None;
                Task::none()
            }
        }
    }

    pub fn recompute_converter_shrink_plan(&mut self) {
        if let Some(summary) = &self.converter_form.probe_summary {
            let target = self.converter_form.shrink_preset.target_bytes();
            self.converter_form.shrink_plan = Some(plan_shrink(summary, target));
        } else {
            self.converter_form.shrink_plan = None;
        }
    }

    pub fn native_host_binary_path(&self) -> PathBuf {
        #[cfg(windows)]
        let name = "jdi-native-host.exe";
        #[cfg(not(windows))]
        let name = "jdi-native-host";
        self.boot.paths.install_dir().join(name)
    }

    pub fn mcp_stdio_config_snippet(&self) -> String {
        let host = self.native_host_binary_path();
        serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": {
                "justdownit": {
                    "command": host.to_string_lossy(),
                    "args": ["mcp"]
                }
            }
        }))
        .unwrap_or_default()
    }

    pub fn filtered_presets(&self) -> Vec<&'static crate::theme::ThemePresetDefinition> {
        BUILT_IN_PRESETS
            .iter()
            .filter(|p| match self.theme_category_filter {
                ThemeCategoryFilter::All => true,
                ThemeCategoryFilter::OsSkin => p.category == "OS Skin",
                ThemeCategoryFilter::Style => p.category == "Style",
            })
            .collect()
    }
}

fn infer_filename_hint(url: &str) -> String {
    let trimmed = url.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        if let Some(seg) = parsed
            .path_segments()
            .and_then(|mut s| s.rfind(|part| !part.is_empty()))
        {
            return seg.to_string();
        }
    }
    std::path::Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

fn is_known_media_platform_or_playlist(raw_url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let path_lower = parsed.path().to_ascii_lowercase();
    if path_lower.ends_with(".m3u8") || path_lower.ends_with(".mpd") {
        return true;
    }
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    matches!(
        host.as_str(),
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
            | "tiktok.com"
            | "www.tiktok.com"
            | "vm.tiktok.com"
            | "vimeo.com"
            | "www.vimeo.com"
            | "soundcloud.com"
            | "www.soundcloud.com"
            | "bandcamp.com"
            | "mixcloud.com"
            | "www.mixcloud.com"
            | "audiomack.com"
            | "zingmp3.vn"
            | "nhaccuatui.com"
            | "www.nhaccuatui.com"
            | "twitch.tv"
            | "www.twitch.tv"
            | "bilibili.com"
            | "www.bilibili.com"
            | "dailymotion.com"
            | "www.dailymotion.com"
    )
}

fn load_task_details_preview(
    final_path: &str,
    temp_path: &str,
) -> (
    Option<iced::widget::image::Handle>,
    Option<String>,
    bool,
    Option<u64>,
) {
    let candidate = if std::path::Path::new(final_path).is_file() {
        std::path::Path::new(final_path)
    } else if std::path::Path::new(temp_path).is_file() {
        std::path::Path::new(temp_path)
    } else {
        return (None, None, false, None);
    };

    let disk_bytes = std::fs::metadata(candidate).ok().map(|m| m.len());
    let ext = candidate
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    // 1. Live Image Preview (up to 25 MB, resized to crisp 420x210 RGBA thumbnail)
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
    ) && disk_bytes.is_some_and(|b| b > 0 && b <= 25 * 1024 * 1024)
    {
        if let Ok(raw) = std::fs::read(candidate) {
            if let Ok(img) = ::image::load_from_memory(&raw) {
                let thumb = img.thumbnail(420, 210).to_rgba8();
                let (w, h) = thumb.dimensions();
                let handle = iced::widget::image::Handle::from_rgba(w, h, thumb.into_raw());
                return (Some(handle), None, true, disk_bytes);
            }
        }
    }

    // 2. Live Text / Code / Subtitle Preview (first 12 KB UTF-8 safely truncated)
    if matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "json"
            | "xml"
            | "csv"
            | "log"
            | "srt"
            | "vtt"
            | "ass"
            | "rs"
            | "js"
            | "ts"
            | "py"
            | "html"
            | "css"
            | "yml"
            | "yaml"
            | "toml"
            | "ini"
            | "sh"
            | "ps1"
            | "bat"
    ) && disk_bytes.is_some_and(|b| b > 0)
    {
        if let Ok(mut file) = std::fs::File::open(candidate) {
            use std::io::Read;
            let mut buf = vec![0u8; 12 * 1024];
            if let Ok(n) = file.read(&mut buf) {
                buf.truncate(n);
                let text_lossy = String::from_utf8_lossy(&buf).into_owned();
                let preview = if disk_bytes.unwrap_or(0) > (n as u64) {
                    format!("{text_lossy}\n\n... (preview truncated at 12 KB)")
                } else {
                    text_lossy
                };
                return (None, Some(preview), true, disk_bytes);
            }
        }
    }

    (None, None, true, disk_bytes)
}
