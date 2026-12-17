use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
use jdi_core::models::{
    AuthType, CategoryRule, CategoryRuleType, ChunkSnapshot, CustomPostProcessRule, DownloadItem,
    DownloadLogEntry, DownloadPerformanceMode, DownloadProgressSnapshot, DownloadProtocol,
    DownloadQueue, DownloadRequest, DownloadStatus, HashAlgorithmType, PortableSettings,
    PostCompletionAction, PostProcessActionType, ProxyConfig, ProxyType,
};
use jdi_core::torrent::engine::{TorrentFileFilter, TorrentMetadata};
use jdi_core::traits::{CategoryRuleRepository, DownloadRepository, QueueRepository};
use jdi_core::updates::github_updater::AppUpdateInfo;
use jdi_platform::browser_installer::BrowserAutoInstallResult;
use jdi_platform::paths::AppPaths;
use jdi_web::ipc_contracts::{BrowserDownloadInterceptedEvent, BrowserMediaDownloadRequestedEvent};
use tokio::sync::broadcast;

use crate::backend::DesktopBackend;
use crate::i18n::{Language, Localization};
use crate::theme::importer::ExternalThemeImporter;
use crate::theme::{AppearancePalette, AppearancePaletteBuilder, BUILT_IN_PRESETS};
use crate::tray::{TrayAction, TrayController};
use crate::views;

const MAX_SPEED_SAMPLES: usize = 60;
pub const LEGAL_NOTICE_VERSION: &str = "1.0";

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
    Donate,
    LegalNotice,
    PowerCountdown,
    MiniWidget,
    DropZone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarFilter {
    All,
    Active,
    Paused,
    Completed,
    Failed,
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
    pub save_dir: String,
    pub format_id: String,
    pub audio_only: bool,
    pub audio_extract_format: String,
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
    OpenWindow(WindowKind),
    WindowOpened(window::Id),
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    DragWindow(window::Id),
    MinimizeWindow(window::Id),
    MaximizeWindow(window::Id),
    FileDropped(window::Id, PathBuf),
    QuitApp,

    // Data refresh & live events
    DownloadsLoaded(Vec<DownloadItem>),
    QueuesLoaded(Vec<DownloadQueue>),
    RulesLoaded(Vec<CategoryRule>),
    LogsLoaded(String, Vec<DownloadLogEntry>),
    ActionDone(std::result::Result<String, String>),

    // Main window filters, selection & toolbar actions
    SetSidebarFilter(SidebarFilter),
    ToggleCategoriesExpanded,
    SetQueueFilter(String),
    SearchChanged(String),
    SetBulkMode(bool),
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
    PreviewDownload(String),
    PreviewStarted(std::result::Result<String, String>),
    VerifyDownloadHash(String),
    SetInspectorTab(InspectorTab),
    ToggleInspectorExpanded,
    ToggleCompactSegments,
    SetPerformanceMode(DownloadPerformanceMode),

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
    MediaFormatChanged(String),
    MediaAudioOnlyToggled(bool),
    MediaAudioFormatChanged(String),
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
    BrowserPopupAccept(bool),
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
    SetThemeCategoryFilter(ThemeCategoryFilter),
    SettingsSelectLanguage(Language),
    SettingsSelectThemePreset(String),
    SettingsSetThemeMode(String),
    SettingsAccentChanged(String),
    SettingsToggleGpu(bool),
    SettingsToggleMiniWidget(bool),
    SettingsToggleDropZone(bool),
    SettingsTogglePromptBrowser(bool),
    SettingsToggleClipboard(bool),
    SettingsToggleToasts(bool),
    SettingsToggleMinimizeTray(bool),
    SettingsToggleAutostart(bool),
    SettingsToggleAutoUpdates(bool),
    SettingsDownloadDirChanged(String),
    SettingsBrowseDownloadDir,
    SettingsMaxConnChanged(String),
    SettingsMaxConcurrentChanged(String),
    SettingsGlobalLimitChanged(String),
    SettingsRamCapChanged(String),
    SettingsToggleAutoExtract(bool),
    SettingsToggleVirusScan(bool),
    SettingsToggleAutoConvert(bool),
    SettingsPpRuleNameChanged(String),
    SettingsPpRuleDomainChanged(String),
    SettingsPpRuleExtsChanged(String),
    SettingsPpRuleFormatChanged(String),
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
    SettingsBrowsersInstalled(std::result::Result<BrowserAutoInstallResult, String>),
    SettingsCheckAppUpdate,
    AppUpdateChecked(std::result::Result<AppUpdateInfo, String>),
    SettingsUpdateYtDlp,
    SettingsUpdateFfmpeg,
    SettingsCheckpointWal,
    SettingsSave,

    // Power Countdown, Legal Notice & Links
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
    pub status_banner: Option<String>,
    pub update_info: Option<AppUpdateInfo>,
    pub browser_install_summary: String,

    // Clipboard monitor state
    pub tick_counter: u64,
    pub last_clipboard_text: String,
    pub clipboard: Option<arboard::Clipboard>,

    // Raw text buffers for numeric Settings inputs (allows clearing/backspacing cleanly)
    pub draft_max_conn_text: String,
    pub draft_max_concurrent_text: String,
    pub draft_global_limit_text: String,
    pub draft_ram_cap_text: String,
    pub draft_remote_port_text: String,

    // Draft fields for Domain-Scoped Custom Post-Processing Rules (v0.3.1)
    pub pp_rule_draft_name: String,
    pub pp_rule_draft_domain: String,
    pub pp_rule_draft_exts: String,
    pub pp_rule_draft_format: String,

    // Dialog & Secondary Window states
    pub settings_tab: SettingsTab,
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
        let loc = Localization::new(&settings.language);
        let palette = AppearancePaletteBuilder::from_settings(&settings);
        let tray = TrayController::try_create();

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
            aggregate_speed_bps: 0.0,
            active_count: 0,
            speed_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            sidebar_filter: SidebarFilter::All,
            categories_expanded: true,
            queue_filter_id: String::new(),
            search_query: String::new(),
            bulk_mode: false,
            selected_download_id: None,
            checked_ids: HashSet::new(),
            inspector_tab: InspectorTab::Overview,
            inspector_expanded: true,
            status_banner: None,
            update_info: None,
            browser_install_summary: String::new(),
            tick_counter: 0,
            last_clipboard_text: String::new(),
            clipboard: arboard::Clipboard::new().ok(),
            draft_max_conn_text: settings.default_max_connections.to_string(),
            draft_max_concurrent_text: settings.max_concurrent_downloads.to_string(),
            draft_global_limit_text: (settings.global_speed_limit_bps / 1024).to_string(),
            draft_ram_cap_text: settings.max_write_buffer_ram_mb.to_string(),
            draft_remote_port_text: settings.remote_web_api_port.to_string(),
            pp_rule_draft_name: String::new(),
            pp_rule_draft_domain: String::new(),
            pp_rule_draft_exts: ".webm,.mkv".to_string(),
            pp_rule_draft_format: "mp4".to_string(),
            settings_tab: SettingsTab::General,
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

        if !boot.start_minimized {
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
        let draft_remote_port_text = settings.remote_web_api_port.to_string();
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
            aggregate_speed_bps: 0.0,
            active_count: 0,
            speed_history: VecDeque::from(vec![0.0; MAX_SPEED_SAMPLES]),
            sidebar_filter: SidebarFilter::All,
            categories_expanded: true,
            queue_filter_id: String::new(),
            search_query: String::new(),
            bulk_mode: false,
            selected_download_id: None,
            checked_ids: HashSet::new(),
            inspector_tab: InspectorTab::Overview,
            inspector_expanded: true,
            status_banner: None,
            update_info: None,
            browser_install_summary: String::new(),
            tick_counter: 0,
            last_clipboard_text: String::new(),
            clipboard: None,
            draft_max_conn_text,
            draft_max_concurrent_text,
            draft_global_limit_text,
            draft_ram_cap_text,
            draft_remote_port_text,
            pp_rule_draft_name: String::new(),
            pp_rule_draft_domain: String::new(),
            pp_rule_draft_exts: ".webm,.mkv".to_string(),
            pp_rule_draft_format: "mp4".to_string(),
            settings_tab: SettingsTab::General,
            theme_category_filter: ThemeCategoryFilter::All,
            add_form: AddDownloadForm::default(),
            batch_form: BatchDownloadForm::default(),
            media_form: MediaDownloadForm {
                audio_extract_format: "mp3".to_string(),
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
                DownloadStatus::Paused | DownloadStatus::Queued => c.paused += 1,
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
                    SidebarFilter::Paused => {
                        matches!(d.status, DownloadStatus::Paused | DownloadStatus::Queued)
                    }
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
        self.selected_download_id
            .as_deref()
            .and_then(|id| self.live_snapshots.get(id))
            .map(|s| s.chunks.clone())
            .unwrap_or_default()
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
            Some(WindowKind::Donate) => self.loc.tr("Dialog_Donate_Title").to_string(),
            Some(WindowKind::LegalNotice) => {
                "JustDownIt V2 — Legal Notice & Apache-2.0 License".to_string()
            }
            Some(WindowKind::PowerCountdown) => self.loc.tr("Dialog_Power_Title").to_string(),
            Some(WindowKind::MiniWidget) => self.loc.tr("Widget_Mini_Title").to_string(),
            Some(WindowKind::DropZone) => self.loc.tr("Widget_DropZone_Title").to_string(),
            None => "JustDownIt V2".to_string(),
        }
    }

    pub fn theme(&self, _window_id: window::Id) -> Theme {
        self.palette.to_iced_theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::time::every(Duration::from_millis(250)).map(|_| Message::Tick),
            window::close_requests().map(Message::WindowCloseRequested),
            window::close_events().map(Message::WindowClosed),
            iced::event::listen_with(|event, _status, id| match event {
                iced::Event::Window(window::Event::FileDropped(path)) => {
                    Some(Message::FileDropped(id, path))
                }
                _ => None,
            }),
        ])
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
            return window::gain_focus(existing_id);
        }

        let (size, level, resizable) = match kind {
            WindowKind::Main => (Size::new(1220.0, 760.0), window::Level::Normal, true),
            WindowKind::Settings => (Size::new(1040.0, 720.0), window::Level::Normal, true),
            WindowKind::AddDownload => (Size::new(640.0, 560.0), window::Level::Normal, true),
            WindowKind::BatchDownload => (Size::new(660.0, 520.0), window::Level::Normal, true),
            WindowKind::MediaDownload => (Size::new(680.0, 560.0), window::Level::Normal, true),
            WindowKind::MediaConverter => (Size::new(640.0, 480.0), window::Level::Normal, true),
            WindowKind::TorrentSelection => (Size::new(720.0, 580.0), window::Level::Normal, true),
            WindowKind::BrowserDownloadPopup => {
                (Size::new(540.0, 340.0), window::Level::AlwaysOnTop, false)
            }
            WindowKind::RemoteZipPicker => (Size::new(680.0, 520.0), window::Level::Normal, true),
            WindowKind::RefreshAddress(_) => {
                (Size::new(560.0, 340.0), window::Level::Normal, false)
            }
            WindowKind::TaskDetails(_) => (Size::new(760.0, 580.0), window::Level::Normal, true),
            WindowKind::QueueManager => (Size::new(720.0, 540.0), window::Level::Normal, true),
            WindowKind::CategoryRules => (Size::new(760.0, 580.0), window::Level::Normal, true),
            WindowKind::Donate => (Size::new(520.0, 380.0), window::Level::Normal, false),
            WindowKind::LegalNotice => (Size::new(720.0, 580.0), window::Level::AlwaysOnTop, true),
            WindowKind::PowerCountdown => {
                (Size::new(460.0, 260.0), window::Level::AlwaysOnTop, false)
            }
            WindowKind::MiniWidget => (Size::new(260.0, 96.0), window::Level::AlwaysOnTop, false),
            WindowKind::DropZone => (Size::new(210.0, 150.0), window::Level::AlwaysOnTop, false),
        };

        let (id, open_task) = window::open(window::Settings {
            size,
            decorations: false,
            resizable,
            level,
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
        self.loc = Localization::new(&self.settings.language);
        self.palette = AppearancePaletteBuilder::from_settings(&self.settings);
    }

    pub fn sync_draft_text_fields(&mut self) {
        self.draft_max_conn_text = self.draft_settings.default_max_connections.to_string();
        self.draft_max_concurrent_text = self.draft_settings.max_concurrent_downloads.to_string();
        self.draft_global_limit_text =
            (self.draft_settings.global_speed_limit_bps / 1024).to_string();
        self.draft_ram_cap_text = self.draft_settings.max_write_buffer_ram_mb.to_string();
        self.draft_remote_port_text = self.draft_settings.remote_web_api_port.to_string();
    }

    fn reload_downloads_task(&self) -> Task<Message> {
        let Some(b) = self.backend.clone() else {
            return Task::none();
        };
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
                Ok((backend, loaded_settings)) => {
                    self.settings = loaded_settings.clone();
                    self.draft_settings = loaded_settings.clone();
                    self.sync_draft_text_fields();
                    self.refresh_palette_and_loc();
                    self.browser_dl_rx = Some(backend.ipc_bridge.subscribe_download_intercepted());
                    self.browser_media_rx =
                        Some(backend.ipc_bridge.subscribe_media_download_requested());
                    self.queue_done_rx = Some(backend.queue_manager.subscribe_queue_completed());
                    self.show_main_rx = Some(backend.ipc_bridge.subscribe_show_main());
                    self.backend = Some(Arc::clone(&backend));

                    let mut tasks = vec![
                        Task::perform(
                            {
                                let b = Arc::clone(&backend);
                                async move { b.load_downloads().await }
                            },
                            Message::DownloadsLoaded,
                        ),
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

            Message::Tick => {
                self.tick_counter = self.tick_counter.wrapping_add(1);
                let mut tasks = Vec::new();

                // 1. Poll live telemetry from DownloadEngine
                if let Some(b) = &self.backend {
                    let items = b.engine.active_snapshots();
                    let aggregate: f64 = items.iter().map(|s| s.speed_bytes_per_second).sum();
                    self.aggregate_speed_bps = aggregate;
                    self.active_count = items.len();
                    b.eco_power.set_active_download_count(self.active_count);
                    self.speed_history.pop_front();
                    self.speed_history.push_back(aggregate);
                    self.live_snapshots.clear();
                    for item in items {
                        self.live_snapshots.insert(item.download_id.clone(), item);
                    }

                    // Reload DB rows every ~1s when active or every ~3s when idle
                    if (self.active_count > 0 && self.tick_counter.is_multiple_of(4))
                        || self.tick_counter.is_multiple_of(12)
                    {
                        tasks.push(self.reload_downloads_task());
                        if let Some(sel_id) = self.selected_download_id.clone() {
                            if self.inspector_tab == InspectorTab::Logs {
                                let bc = Arc::clone(b);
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
                }

                // 2. Poll System Tray actions
                if let Some(tray) = &self.tray {
                    for action in tray.poll_actions() {
                        match action {
                            TrayAction::ShowMain => {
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
                                    tasks.push(self.close_window_kind(&WindowKind::MiniWidget));
                                } else {
                                    tasks.push(self.open_or_focus_window(WindowKind::MiniWidget));
                                }
                            }
                            TrayAction::ToggleDropZone => {
                                if self.windows.values().any(|k| *k == WindowKind::DropZone) {
                                    tasks.push(self.close_window_kind(&WindowKind::DropZone));
                                } else {
                                    tasks.push(self.open_or_focus_window(WindowKind::DropZone));
                                }
                            }
                            TrayAction::OpenSettings => {
                                self.draft_settings = self.settings.clone();
                                self.sync_draft_text_fields();
                                tasks.push(self.open_or_focus_window(WindowKind::Settings));
                            }
                            TrayAction::Quit => {
                                return self.update(Message::QuitApp);
                            }
                        }
                    }
                }

                // 3. Poll Browser Extension & Single-Instance IPC events
                let mut should_show_main = false;
                if let Some(rx) = &mut self.show_main_rx {
                    while rx.try_recv().is_ok() {
                        should_show_main = true;
                    }
                }
                if should_show_main {
                    tasks.push(self.open_or_focus_window(WindowKind::Main));
                    if !self.has_accepted_legal_notice() {
                        tasks.push(self.open_or_focus_window(WindowKind::LegalNotice));
                    }
                }

                let mut dl_ev = None;
                if let Some(rx) = &mut self.browser_dl_rx {
                    if let Ok(ev) = rx.try_recv() {
                        dl_ev = Some(ev);
                    }
                }
                if let Some(ev) = dl_ev {
                    self.browser_popup = Some(BrowserPopupForm {
                        url: ev.url,
                        filename: ev.filename,
                        save_dir: ev.save_directory,
                        category: ev.category,
                        reported_size: ev.reported_file_size,
                        headers: ev.headers,
                        cookies: ev.cookies,
                    });
                    tasks.push(self.open_or_focus_window(WindowKind::BrowserDownloadPopup));
                }

                let mut media_ev = None;
                if let Some(rx) = &mut self.browser_media_rx {
                    if let Ok(ev) = rx.try_recv() {
                        media_ev = Some(ev);
                    }
                }
                if let Some(ev) = media_ev {
                    self.media_form.url = ev.url;
                    self.media_form.cookies = ev.cookies.unwrap_or_default();
                    self.media_form.referer = ev.referer.unwrap_or_default();
                    self.media_form.user_agent = ev.user_agent.unwrap_or_default();
                    if let Some(preset) = ev.format_preset {
                        self.media_form.format_id = preset;
                    }
                    tasks.push(self.open_or_focus_window(WindowKind::MediaDownload));
                }

                let mut queue_ev = None;
                if let Some(rx) = &mut self.queue_done_rx {
                    if let Ok(ev) = rx.try_recv() {
                        queue_ev = Some(ev);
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

                // 5. Clipboard URL Monitor (every ~1.5s = 6 ticks)
                if self.settings.enable_clipboard_monitor && self.tick_counter.is_multiple_of(6) {
                    if self.clipboard.is_none() {
                        self.clipboard = arboard::Clipboard::new().ok();
                    }
                    if let Some(cb) = self.clipboard.as_mut() {
                        if let Ok(text) = cb.get_text() {
                            if !text.is_empty() && text != self.last_clipboard_text {
                                self.last_clipboard_text = text.clone();
                                let urls = ClipboardUrlParser::extract_urls(&text);
                                if let Some(first) = urls.first() {
                                    if first.starts_with("magnet:?") {
                                        self.torrent_form.source = first.clone();
                                        tasks.push(
                                            self.open_or_focus_window(WindowKind::TorrentSelection),
                                        );
                                    } else {
                                        self.add_form.url = first.clone();
                                        self.status_banner =
                                            Some(format!("Clipboard link detected: {first}"));
                                    }
                                }
                            }
                        }
                    }
                }

                Task::batch(tasks)
            }

            Message::OpenWindow(kind) => {
                if kind == WindowKind::Settings {
                    self.draft_settings = self.settings.clone();
                    self.sync_draft_text_fields();
                } else if let WindowKind::RefreshAddress(ref id) = kind {
                    self.refresh_form.download_id = id.clone();
                    if let Some(dl) = self.downloads.iter().find(|d| d.id == *id) {
                        self.refresh_form.new_url = dl.url.clone();
                    }
                } else if let WindowKind::TaskDetails(ref id) = kind {
                    self.selected_download_id = Some(id.clone());
                }
                self.open_or_focus_window(kind)
            }
            Message::WindowOpened(_) => Task::none(),
            Message::WindowCloseRequested(id) => {
                let kind = self.windows.get(&id).cloned();
                if matches!(kind, Some(WindowKind::LegalNotice))
                    && !self.has_accepted_legal_notice()
                {
                    return self.update(Message::QuitApp);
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
                self.windows.remove(&id);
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
                if let Some(b) = self.backend.clone() {
                    return Task::perform(
                        async move {
                            b.shutdown().await;
                        },
                        |_| Message::ActionDone(Ok(String::new())),
                    )
                    .chain(iced::exit());
                }
                iced::exit()
            }

            Message::DownloadsLoaded(items) => {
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
                if self.selected_download_id.as_deref() == Some(id.as_str()) {
                    self.selected_logs = logs;
                }
                Task::none()
            }
            Message::ActionDone(Ok(msg)) => {
                if !msg.is_empty() {
                    self.status_banner = Some(msg);
                }
                self.reload_downloads_task()
            }
            Message::ActionDone(Err(err)) => {
                self.status_banner = Some(format!("Error: {err}"));
                Task::none()
            }

            // Main window interactions
            Message::SetSidebarFilter(f) => {
                self.sidebar_filter = f;
                Task::none()
            }
            Message::ToggleCategoriesExpanded => {
                self.categories_expanded = !self.categories_expanded;
                Task::none()
            }
            Message::SetQueueFilter(qid) => {
                self.queue_filter_id = qid;
                Task::none()
            }
            Message::SearchChanged(q) => {
                self.search_query = q;
                Task::none()
            }
            Message::SetBulkMode(bulk) => {
                self.bulk_mode = bulk;
                if !bulk {
                    self.checked_ids.clear();
                }
                Task::none()
            }
            Message::SelectDownload(id) => {
                self.selected_download_id = Some(id.clone());
                if let Some(b) = self.backend.clone() {
                    return Task::perform(
                        async move {
                            let logs = b.load_logs(&id).await;
                            (id, logs)
                        },
                        |(id, logs)| Message::LogsLoaded(id, logs),
                    );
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
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    if self.clipboard.is_none() {
                        self.clipboard = arboard::Clipboard::new().ok();
                    }
                    if let Some(cb) = self.clipboard.as_mut() {
                        let _ = cb.set_text(d.url.clone());
                        self.last_clipboard_text = d.url.clone();
                        self.status_banner = Some("Copied URL to clipboard".to_string());
                    }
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
                let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let p = PathBuf::from(&d.final_path);
                        let sha = jdi_core::engine::hash_verifier::HashVerifier::compute(
                            &p,
                            HashAlgorithmType::Sha256,
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        Ok(format!("SHA-256 ({}) = {sha}", d.filename))
                    },
                    Message::ActionDone,
                )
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
                self.settings.apply_performance_mode(mode);
                self.draft_settings.apply_performance_mode(mode);
                self.sync_draft_text_fields();
                if let Some(b) = self.backend.clone() {
                    let s = self.settings.clone();
                    return Task::perform(
                        async move {
                            b.apply_settings(&s)
                                .await
                                .map(|_| format!("Performance mode: {mode:?}"))
                                .map_err(|e| e.to_string())
                        },
                        Message::ActionDone,
                    );
                }
                Task::none()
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
            Message::AddBrowseDir => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.add_form.save_dir = folder.to_string_lossy().into_owned();
                }
                Task::none()
            }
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
            Message::BatchBrowseDir => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.batch_form.save_dir = folder.to_string_lossy().into_owned();
                }
                Task::none()
            }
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
                if v && self.media_form.audio_extract_format.trim().is_empty() {
                    self.media_form.audio_extract_format = "mp3".to_string();
                }
                Task::none()
            }
            Message::MediaAudioFormatChanged(fmt) => {
                self.media_form.audio_extract_format = fmt;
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
                self.media_form.probing = true;
                self.media_form.error = None;
                Task::perform(
                    async move {
                        b.media_engine
                            .probe_formats(&url, cookies.as_deref())
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::MediaProbed,
                )
            }
            Message::MediaProbed(res) => {
                self.media_form.probing = false;
                match res {
                    Ok(info) => self.media_form.info = Some(info),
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
                if let Some(info) = &self.media_form.info {
                    if let Some(resolved_url) = &info.resolved_stream_url {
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

                // Pack v0.3.1 audio extraction + SponsorBlock directives cleanly for YtDlpMediaEngine.
                let mut format_directive = self.media_form.format_id.trim().to_string();
                if self.media_form.audio_only {
                    let af = if self.media_form.audio_extract_format.trim().is_empty() {
                        "mp3"
                    } else {
                        self.media_form.audio_extract_format.trim()
                    };
                    format_directive.push_str(&format!("|audio={af}"));
                }
                match self.media_form.sponsorblock_mode {
                    SponsorBlockMode::MarkChapters => format_directive.push_str("|sb=mark"),
                    SponsorBlockMode::Remove => format_directive.push_str("|sb=remove"),
                    SponsorBlockMode::Off => {}
                }

                let req = DownloadRequest {
                    url,
                    save_directory: if self.media_form.save_dir.trim().is_empty() {
                        self.settings.default_download_directory.clone()
                    } else {
                        self.media_form.save_dir.trim().to_string()
                    },
                    category: Some(if self.media_form.audio_only {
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
                        item.protocol = DownloadProtocol::Media;
                        item.media_format_id = Some(format_directive);
                        b.download_repo
                            .upsert(&item)
                            .await
                            .map_err(|e| e.to_string())?;
                        b.engine.resume(&item.id).await.map_err(|e| e.to_string())?;
                        Ok(format!("Media download started: {}", item.filename))
                    },
                    Message::ActionDone,
                );
                Task::batch([close_task, run_task])
            }

            // Media Converter & Shrink-to-Size Window handlers
            Message::ConverterPickFiles => {
                if let Some(files) = rfd::FileDialog::new()
                    .add_filter(
                        "Media",
                        &[
                            "mp4", "mkv", "webm", "avi", "mov", "mp3", "wav", "flac", "m4a",
                            "opus", "ogg",
                        ],
                    )
                    .pick_files()
                {
                    let paths = files
                        .into_iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                    return self.update(Message::ConverterFilesPicked(paths));
                }
                Task::none()
            }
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
            Message::TorrentPickFile => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Torrent", &["torrent"])
                    .pick_file()
                {
                    self.torrent_form.source = p.to_string_lossy().into_owned();
                }
                Task::none()
            }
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

            // Browser Download Popup handlers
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
            Message::BrowserPopupAccept(auto_start) => {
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
                                auto_start,
                                ..Default::default()
                            })
                            .await
                            .map(|d| format!("Captured {}", d.filename))
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                );
                Task::batch([close_task, run_task])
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
                Task::none()
            }
            Message::SetThemeCategoryFilter(f) => {
                self.theme_category_filter = f;
                Task::none()
            }
            Message::SettingsSelectLanguage(lang) => {
                self.draft_settings.language = lang.code().to_string();
                self.settings.language = lang.code().to_string();
                self.loc.set_language(lang);
                Task::none()
            }
            Message::SettingsSelectThemePreset(preset_id) => {
                let preset = AppearancePaletteBuilder::resolve_preset(Some(&preset_id));
                self.draft_settings.theme_preset = preset.id.to_string();
                self.draft_settings.theme = preset.recommended_mode.to_string();
                self.draft_settings.accent_color_hex = preset.accent_hex.to_string();
                self.draft_settings.card_corner_radius = f64::from(preset.card_corner_radius);
                self.draft_settings.button_corner_radius = f64::from(preset.button_corner_radius);
                self.draft_settings.custom_surface_color_hex.clear();
                self.draft_settings.custom_card_color_hex.clear();
                self.draft_settings.custom_progress_color_hex.clear();
                self.palette = AppearancePaletteBuilder::from_settings(&self.draft_settings);
                Task::none()
            }
            Message::SettingsSetThemeMode(mode) => {
                self.draft_settings.theme = mode;
                self.palette = AppearancePaletteBuilder::from_settings(&self.draft_settings);
                Task::none()
            }
            Message::SettingsAccentChanged(hex) => {
                self.draft_settings.accent_color_hex = hex;
                self.palette = AppearancePaletteBuilder::from_settings(&self.draft_settings);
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
            Message::SettingsDownloadDirChanged(v) => {
                self.draft_settings.default_download_directory = v;
                Task::none()
            }
            Message::SettingsBrowseDownloadDir => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.draft_settings.default_download_directory =
                        folder.to_string_lossy().into_owned();
                }
                Task::none()
            }
            Message::SettingsMaxConnChanged(v) => {
                self.draft_max_conn_text = v.clone();
                if let Ok(n) = v.trim().parse::<i32>() {
                    self.draft_settings.default_max_connections = n.clamp(1, 32);
                }
                Task::none()
            }
            Message::SettingsMaxConcurrentChanged(v) => {
                self.draft_max_concurrent_text = v.clone();
                if let Ok(n) = v.trim().parse::<i32>() {
                    self.draft_settings.max_concurrent_downloads = n.clamp(1, 16);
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
            Message::SettingsRamCapChanged(v) => {
                self.draft_ram_cap_text = v.clone();
                if let Ok(mb) = v.trim().parse::<i32>() {
                    self.draft_settings.max_write_buffer_ram_mb = mb.clamp(16, 1024);
                }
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
            Message::SettingsToggleAutoConvert(v) => {
                self.draft_settings.auto_convert_media = v;
                Task::none()
            }
            Message::SettingsPpRuleNameChanged(v) => {
                self.pp_rule_draft_name = v;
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
            Message::SettingsAddPpRule => {
                let target_fmt = self
                    .pp_rule_draft_format
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                if target_fmt.is_empty() {
                    return Task::none();
                }
                let name = if self.pp_rule_draft_name.trim().is_empty() {
                    if self.pp_rule_draft_domain.trim().is_empty() {
                        format!("Convert -> .{target_fmt}")
                    } else {
                        format!("{} -> .{target_fmt}", self.pp_rule_draft_domain.trim())
                    }
                } else {
                    self.pp_rule_draft_name.trim().to_string()
                };
                let exts = if self.pp_rule_draft_exts.trim().is_empty() {
                    "*".to_string()
                } else {
                    self.pp_rule_draft_exts.trim().to_string()
                };
                self.draft_settings
                    .custom_post_process_rules
                    .push(CustomPostProcessRule {
                        name,
                        domain_pattern: self.pp_rule_draft_domain.trim().to_string(),
                        source_extensions: exts,
                        action_type: PostProcessActionType::ConvertMedia,
                        target_format: target_fmt,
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
                if self.clipboard.is_none() {
                    self.clipboard = arboard::Clipboard::new().ok();
                }
                if let Some(cb) = self.clipboard.as_mut() {
                    let _ = cb.set_text(snippet);
                    self.status_banner =
                        Some("Copied Stdio MCP config JSON to clipboard".to_string());
                }
                Task::none()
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
            Message::SettingsImportTheme => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Themes", &["json", "yaml", "yml"])
                    .pick_file()
                {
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
                            Some("Theme file exceeds 2 MiB safety limit.".to_string());
                    }
                }
                Task::none()
            }
            Message::SettingsExportTheme => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("justdownit-theme.json")
                    .add_filter("JSON", &["json"])
                    .save_file()
                {
                    if let Ok(json) =
                        ExternalThemeImporter::export_justdownit_json(&self.draft_settings)
                    {
                        let _ = std::fs::write(&path, json);
                        self.status_banner = Some(format!("Exported theme to {}", path.display()));
                    }
                }
                Task::none()
            }
            Message::SettingsResetAppearance => {
                let def = PortableSettings::default();
                self.draft_settings.theme = def.theme;
                self.draft_settings.theme_preset = def.theme_preset;
                self.draft_settings.accent_color_hex = def.accent_color_hex;
                self.draft_settings.custom_surface_color_hex = def.custom_surface_color_hex;
                self.draft_settings.custom_card_color_hex = def.custom_card_color_hex;
                self.draft_settings.custom_progress_color_hex = def.custom_progress_color_hex;
                self.draft_settings.card_corner_radius = def.card_corner_radius;
                self.draft_settings.button_corner_radius = def.button_corner_radius;
                self.palette = AppearancePaletteBuilder::from_settings(&self.draft_settings);
                Task::none()
            }
            Message::SettingsInstallBrowsers => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let res = b
                            .browser_installer
                            .auto_detect_and_install_all(None)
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
            Message::AppUpdateChecked(res) => {
                match res {
                    Ok(info) => {
                        self.status_banner = Some(info.status_message.clone());
                        self.update_info = Some(info);
                    }
                    Err(e) => self.status_banner = Some(format!("Update check: {e}")),
                }
                Task::none()
            }
            Message::SettingsUpdateYtDlp => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        b.tool_updater
                            .update_yt_dlp()
                            .await
                            .map(|p| format!("Updated yt-dlp at {}", p.display()))
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
            }
            Message::SettingsUpdateFfmpeg => {
                let Some(b) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        b.tool_updater
                            .update_ffmpeg()
                            .await
                            .map(|p| format!("Updated FFmpeg at {}", p.display()))
                            .map_err(|e| e.to_string())
                    },
                    Message::ActionDone,
                )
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
            Message::SettingsSave => {
                self.settings = self.draft_settings.clone();
                self.sync_draft_text_fields();
                self.refresh_palette_and_loc();
                let mut tasks = Vec::new();
                if self.settings.enable_mini_widget {
                    tasks.push(self.open_or_focus_window(WindowKind::MiniWidget));
                } else {
                    tasks.push(self.close_window_kind(&WindowKind::MiniWidget));
                }
                if self.settings.enable_drop_zone {
                    tasks.push(self.open_or_focus_window(WindowKind::DropZone));
                } else {
                    tasks.push(self.close_window_kind(&WindowKind::DropZone));
                }
                if let Some(b) = self.backend.clone() {
                    let s = self.settings.clone();
                    tasks.push(Task::perform(
                        async move {
                            b.apply_settings(&s)
                                .await
                                .map(|_| "Settings saved & applied".to_string())
                                .map_err(|e| e.to_string())
                        },
                        Message::ActionDone,
                    ));
                }
                Task::batch(tasks)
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
            Message::OpenExternalUrl(url) => {
                let _ = open::that(url);
                Task::none()
            }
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
