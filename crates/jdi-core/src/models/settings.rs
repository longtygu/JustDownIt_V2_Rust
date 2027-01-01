use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::download::ProxyConfig;
use super::enums::{DownloadPerformanceMode, PostProcessActionType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomPostProcessRule {
    pub id: String,
    pub name: String,
    pub is_enabled: bool,
    pub domain_pattern: String,
    pub source_extensions: String,
    pub action_type: PostProcessActionType,
    pub target_format: String,
    pub overwrite_original: bool,
    pub target_directory: String,
    pub command_template: String,
}

impl Default for CustomPostProcessRule {
    fn default() -> Self {
        let short = &Uuid::new_v4().simple().to_string()[..8];
        Self {
            id: format!("pp-{short}"),
            name: String::new(),
            is_enabled: true,
            domain_pattern: String::new(),
            source_extensions: "*".to_string(),
            action_type: PostProcessActionType::ConvertMedia,
            target_format: "mp4".to_string(),
            overwrite_original: false,
            target_directory: String::new(),
            command_template: String::new(),
        }
    }
}

impl CustomPostProcessRule {
    pub fn has_domain_filter(&self) -> bool {
        let trimmed = self.domain_pattern.trim();
        !trimmed.is_empty() && trimmed != "*"
    }

    pub fn summary_text(&self) -> String {
        let prefix = if self.has_domain_filter() {
            format!("[{}] ", self.domain_pattern.trim())
        } else {
            String::new()
        };
        match self.action_type {
            PostProcessActionType::ConvertMedia => format!(
                "{}{} -> .{} ({})",
                prefix,
                self.source_extensions,
                self.target_format.trim_start_matches('.'),
                if self.overwrite_original {
                    "Overwrite"
                } else {
                    "Copy"
                }
            ),
            PostProcessActionType::MoveToDirectory => {
                format!(
                    "{}{} -> Move: {}",
                    prefix, self.source_extensions, self.target_directory
                )
            }
            PostProcessActionType::ExtractArchive => format!(
                "{}{} -> Extract: {}",
                prefix,
                self.source_extensions,
                if self.target_directory.trim().is_empty() {
                    "Sibling folder"
                } else {
                    self.target_directory.trim()
                }
            ),
            PostProcessActionType::RunCommand => {
                format!(
                    "{}{} -> Cmd: {}",
                    prefix, self.source_extensions, self.command_template
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteRule {
    pub id: String,
    pub domain_pattern: String,
    pub max_connections: Option<i32>,
    pub speed_limit_bps: Option<i64>,
    pub save_directory: Option<String>,
    pub proxy: Option<ProxyConfig>,
    pub custom_headers: Option<HashMap<String, String>>,
    pub sequential_mode: bool,
    pub use_tls_impersonation: bool,
    pub is_enabled: bool,
}

impl Default for SiteRule {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            domain_pattern: String::new(),
            max_connections: None,
            speed_limit_bps: None,
            save_directory: None,
            proxy: None,
            custom_headers: None,
            sequential_mode: false,
            use_tls_impersonation: false,
            is_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PerformanceModeProfile {
    pub max_connections: i32,
    pub max_concurrent_downloads: i32,
    pub speed_limit_kbps: i64,
    pub low_impact_eco_qos: bool,
    pub prevent_sleep: bool,
}

impl Default for PerformanceModeProfile {
    fn default() -> Self {
        Self {
            max_connections: 16,
            max_concurrent_downloads: 3,
            speed_limit_kbps: 0,
            low_impact_eco_qos: false,
            prevent_sleep: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PerformanceModeProfiles {
    pub eco: PerformanceModeProfile,
    pub balance: PerformanceModeProfile,
    pub turbo: PerformanceModeProfile,
    pub heavy_24x7: PerformanceModeProfile,
    pub auto: PerformanceModeProfile,
}

impl Default for PerformanceModeProfiles {
    fn default() -> Self {
        Self {
            eco: PerformanceModeProfile {
                max_connections: 6,
                max_concurrent_downloads: 1,
                speed_limit_kbps: 0,
                low_impact_eco_qos: true,
                prevent_sleep: false,
            },
            balance: PerformanceModeProfile {
                max_connections: 16,
                max_concurrent_downloads: 3,
                speed_limit_kbps: 0,
                low_impact_eco_qos: false,
                prevent_sleep: true,
            },
            turbo: PerformanceModeProfile {
                max_connections: 48,
                max_concurrent_downloads: 5,
                speed_limit_kbps: 0,
                low_impact_eco_qos: false,
                prevent_sleep: true,
            },
            heavy_24x7: PerformanceModeProfile {
                max_connections: 16,
                max_concurrent_downloads: 2,
                speed_limit_kbps: 0,
                low_impact_eco_qos: true,
                prevent_sleep: true,
            },
            auto: PerformanceModeProfile {
                max_connections: 16,
                max_concurrent_downloads: 3,
                speed_limit_kbps: 0,
                low_impact_eco_qos: false,
                prevent_sleep: true,
            },
        }
    }
}

impl PerformanceModeProfiles {
    pub fn profile(&self, mode: DownloadPerformanceMode) -> &PerformanceModeProfile {
        match mode {
            DownloadPerformanceMode::Eco => &self.eco,
            DownloadPerformanceMode::Balance => &self.balance,
            DownloadPerformanceMode::Turbo => &self.turbo,
            DownloadPerformanceMode::Heavy24x7 => &self.heavy_24x7,
            DownloadPerformanceMode::Auto => &self.auto,
        }
    }

    pub fn profile_mut(&mut self, mode: DownloadPerformanceMode) -> &mut PerformanceModeProfile {
        match mode {
            DownloadPerformanceMode::Eco => &mut self.eco,
            DownloadPerformanceMode::Balance => &mut self.balance,
            DownloadPerformanceMode::Turbo => &mut self.turbo,
            DownloadPerformanceMode::Heavy24x7 => &mut self.heavy_24x7,
            DownloadPerformanceMode::Auto => &mut self.auto,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PortableSettings {
    pub default_download_directory: String,

    // Per-file-type default destination folders
    pub enable_per_type_default_folders: bool,
    pub default_video_folder: String,
    pub default_audio_folder: String,
    pub default_documents_folder: String,
    pub default_archives_folder: String,
    pub default_programs_folder: String,
    pub default_other_folder: String,

    pub default_max_connections: i32,
    pub global_speed_limit_bps: i64,
    pub buffer_flush_size_ac_bytes: i32,
    pub buffer_flush_size_dc_bytes: i32,
    pub max_retries: i32,
    pub base_retry_delay_ms: i32,
    pub chunk_checkpoint_interval_ms: i32,
    pub read_timeout_seconds: i32,
    pub auto_reconnect_on_network_drop: bool,
    pub low_impact_performance_mode: bool,
    pub enable_turbo_auto_scaling: bool,
    pub performance_mode: DownloadPerformanceMode,
    pub performance_mode_profiles: PerformanceModeProfiles,
    pub auto_eco_on_battery: bool,
    pub auto_eco_on_minimized: bool,
    pub auto_turbo_large_file_mb: i32,
    pub max_concurrent_downloads: i32,
    pub prevent_sleep_while_downloading: bool,
    pub minimum_free_disk_space_mb: i64,

    // UI, Appearance & Localization preferences
    pub language: String,
    pub theme: String,
    pub theme_preset: String,
    pub accent_color_hex: String,
    pub custom_surface_color_hex: String,
    pub custom_card_color_hex: String,
    pub custom_progress_color_hex: String,
    pub font_family_name: String,
    pub button_corner_radius: f64,
    pub use_system_accent: bool,
    pub window_backdrop: String,
    pub backdrop_blur_strength: i32,
    pub ui_density: String,
    pub text_size: String,
    pub base_font_size: f64,
    pub card_max_width: f64,
    pub card_corner_radius: f64,
    pub card_padding: f64,
    pub sidebar_width: f64,
    pub settings_nav_width: f64,
    pub tab_padding_x: f64,
    pub window_opacity: f64,
    pub card_opacity: f64,
    pub card_tint_strength: f64,
    pub enable_animations: bool,
    pub mode_toast_duration_ms: u32,
    pub show_speed_graph_in_inspector: bool,
    pub chart_style: String,
    pub enable_mini_widget: bool,
    pub enable_drop_zone: bool,
    pub enable_clipboard_monitor: bool,
    pub prompt_on_browser_download: bool,
    pub extension_intercept_min_size_mb: i32,
    pub extension_ignored_domains: String,
    pub extension_monitored_extensions: String,
    pub enable_toast_notifications: bool,
    pub minimize_to_tray_on_close: bool,
    pub start_with_windows: bool,
    pub auto_check_for_updates: bool,
    pub compact_segment_view: bool,

    // V2 rendering option (tiny-skia default; opt-in wgpu GPU acceleration)
    pub enable_gpu_acceleration: bool,

    // Post-processing preferences
    pub auto_extract_archives: bool,
    pub scan_with_windows_defender: bool,
    pub auto_move_completed_directory: Option<String>,
    pub auto_convert_media: bool,
    pub auto_convert_video_format: String,
    pub auto_convert_audio_format: String,
    pub auto_convert_overwrite_original: bool,
    pub custom_post_process_rules: Vec<CustomPostProcessRule>,

    // Diagnostics & detailed activity logging
    pub enable_detailed_activity_log: bool,

    // Optional LAN Remote Web UI (disabled by default)
    pub remote_web_api_enabled: bool,
    pub remote_web_api_bind_address: String,
    pub remote_web_api_port: u16,
    pub remote_web_api_key: String,

    // Group A: Engine reliability, slow-disk backpressure, host resolvers & per-site rules
    pub max_write_buffer_ram_mb: i32,
    pub enable_resume_overlap_verification: bool,
    pub enable_host_resolvers: bool,
    pub site_rules: Vec<SiteRule>,

    // Group B: HTTP sequential streaming preview & multi-mirror
    pub enable_http_sequential_preview: bool,

    // Group C: Opt-in TLS impersonation fallback, Debrid, Aria2 JSON-RPC, and MCP Server
    pub enable_tls_impersonation_fallback: bool,
    pub curl_impersonate_path: String,
    pub tls_impersonation_profile: String,
    pub enable_debrid: bool,
    pub debrid_provider: String,
    pub debrid_api_key: String,
    pub enable_aria2_rpc: bool,
    pub enable_mcp_server: bool,
    /// Tracks which version of the Legal Notice & Apache-2.0 Terms the user accepted (e.g. "1.0").
    pub accepted_legal_notice_version: String,
}

impl Default for PortableSettings {
    fn default() -> Self {
        let default_dl = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Downloads")
            .join("JustDownIt");

        Self {
            default_download_directory: default_dl.to_string_lossy().into_owned(),
            enable_per_type_default_folders: false,
            default_video_folder: String::new(),
            default_audio_folder: String::new(),
            default_documents_folder: String::new(),
            default_archives_folder: String::new(),
            default_programs_folder: String::new(),
            default_other_folder: String::new(),
            default_max_connections: 16,
            global_speed_limit_bps: 0,
            buffer_flush_size_ac_bytes: 2_097_152,
            buffer_flush_size_dc_bytes: 4_194_304,
            max_retries: 5,
            base_retry_delay_ms: 400,
            chunk_checkpoint_interval_ms: 1500,
            read_timeout_seconds: 20,
            auto_reconnect_on_network_drop: true,
            low_impact_performance_mode: false,
            enable_turbo_auto_scaling: true,
            performance_mode: DownloadPerformanceMode::Auto,
            performance_mode_profiles: PerformanceModeProfiles::default(),
            auto_eco_on_battery: true,
            auto_eco_on_minimized: true,
            auto_turbo_large_file_mb: 64,
            max_concurrent_downloads: 3,
            prevent_sleep_while_downloading: true,
            minimum_free_disk_space_mb: 512,
            language: "system".to_string(),
            theme: "Light".to_string(),
            theme_preset: "BraunTactile".to_string(),
            accent_color_hex: "#F05819".to_string(),
            custom_surface_color_hex: String::new(),
            custom_card_color_hex: String::new(),
            custom_progress_color_hex: String::new(),
            font_family_name: "Noto Sans".to_string(),
            button_corner_radius: 4.0,
            use_system_accent: false,
            window_backdrop: "None".to_string(),
            backdrop_blur_strength: 60,
            ui_density: "Comfortable".to_string(),
            text_size: "Normal".to_string(),
            base_font_size: 13.0,
            card_max_width: 980.0,
            card_corner_radius: 6.0,
            card_padding: 14.0,
            sidebar_width: 236.0,
            settings_nav_width: 226.0,
            tab_padding_x: 12.0,
            window_opacity: 1.0,
            card_opacity: 1.0,
            card_tint_strength: 0.08,
            enable_animations: true,
            mode_toast_duration_ms: 2200,
            show_speed_graph_in_inspector: true,
            chart_style: "TaskManager".to_string(),
            enable_mini_widget: false,
            enable_drop_zone: false,
            enable_clipboard_monitor: true,
            prompt_on_browser_download: true,
            extension_intercept_min_size_mb: 5,
            extension_ignored_domains: "localhost, 127.0.0.1".to_string(),
            extension_monitored_extensions:
                ".zip, .rar, .7z, .tar, .gz, .iso, .exe, .msi, .mp4, .mkv, .webm, .mp3, .flac, .m4a, .wav, .aac, .ogg, .opus, .wma, .aiff, .weba, .pdf"
                    .to_string(),
            enable_toast_notifications: true,
            minimize_to_tray_on_close: true,
            start_with_windows: false,
            auto_check_for_updates: true,
            compact_segment_view: false,
            enable_gpu_acceleration: false,
            auto_extract_archives: false,
            scan_with_windows_defender: false,
            auto_move_completed_directory: None,
            auto_convert_media: false,
            auto_convert_video_format: "mp4".to_string(),
            auto_convert_audio_format: "mp3".to_string(),
            auto_convert_overwrite_original: false,
            custom_post_process_rules: Vec::new(),
            enable_detailed_activity_log: false,
            remote_web_api_enabled: false,
            remote_web_api_bind_address: "0.0.0.0".to_string(),
            remote_web_api_port: 17890,
            remote_web_api_key: String::new(),
            max_write_buffer_ram_mb: 128,
            enable_resume_overlap_verification: true,
            enable_host_resolvers: true,
            site_rules: Vec::new(),
            enable_http_sequential_preview: true,
            enable_tls_impersonation_fallback: false,
            curl_impersonate_path: String::new(),
            tls_impersonation_profile: "chrome131".to_string(),
            enable_debrid: false,
            debrid_provider: "RealDebrid".to_string(),
            debrid_api_key: String::new(),
            enable_aria2_rpc: false,
            enable_mcp_server: false,
            accepted_legal_notice_version: String::new(),
        }
    }
}

impl PortableSettings {
    pub fn apply_performance_mode(&mut self, mode: DownloadPerformanceMode) {
        self.performance_mode = mode;
        let prof = self.performance_mode_profiles.profile(mode).clone();
        self.default_max_connections = prof.max_connections.clamp(1, 48);
        self.max_concurrent_downloads = prof.max_concurrent_downloads.clamp(1, 16);
        self.low_impact_performance_mode = prof.low_impact_eco_qos;
        self.prevent_sleep_while_downloading = prof.prevent_sleep;
        match mode {
            DownloadPerformanceMode::Eco => {
                self.enable_turbo_auto_scaling = false;
            }
            DownloadPerformanceMode::Balance => {
                self.enable_turbo_auto_scaling = false;
            }
            DownloadPerformanceMode::Turbo => {
                self.enable_turbo_auto_scaling = true;
            }
            DownloadPerformanceMode::Heavy24x7 => {
                self.enable_turbo_auto_scaling = false;
                self.auto_reconnect_on_network_drop = true;
            }
            DownloadPerformanceMode::Auto => {
                self.enable_turbo_auto_scaling = true;
                self.auto_reconnect_on_network_drop = true;
            }
        }
    }
}
