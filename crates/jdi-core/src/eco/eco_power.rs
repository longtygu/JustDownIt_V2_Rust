use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::broadcast;

use crate::models::{DownloadPerformanceMode, PortableSettings, PowerSource};
use crate::traits::PlatformPower;

pub const AC_UI_REFRESH_INTERVAL_MS: u64 = 300;
pub const DC_UI_REFRESH_INTERVAL_MS: u64 = 1000;
pub const ECO_MAX_CONNECTIONS: usize = 6;
pub const BATTERY_MAX_CONNECTIONS: usize = 8;
pub const BALANCE_MAX_CONNECTIONS: usize = 24;
pub const TURBO_MAX_CONNECTIONS: usize = 48;
pub const HEAVY_MAX_CONNECTIONS: usize = 16;
pub const HEAVY_MAX_CONCURRENT_FILES: usize = 2;
const LARGE_FILE_THRESHOLD_BYTES: i64 = 64 * 1024 * 1024; // 64 MB

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerProfile {
    Ac,
    Battery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EcoPolicy {
    pub profile: PowerProfile,
    pub effective_mode: DownloadPerformanceMode,
    pub max_connections: usize,
    pub initial_workers: usize,
    pub max_concurrent_files: usize,
    pub flush_buffer_bytes: usize,
    pub ui_refresh_interval_ms: u64,
    pub eco_qos_enabled: bool,
    pub prevent_sleep: bool,
    pub animations_enabled: bool,
    pub max_retries: u32,
    pub read_timeout_secs: u64,
    pub auto_reconnect: bool,
}

struct EcoState {
    settings: PortableSettings,
    profile: PowerProfile,
    is_background: bool,
    active_downloads: usize,
    fullscreen_active: bool,
    policy: EcoPolicy,
}

pub struct EcoPowerService {
    power: Arc<dyn PlatformPower>,
    state: Mutex<EcoState>,
    policy_tx: broadcast::Sender<EcoPolicy>,
}

impl EcoPowerService {
    pub fn new(power: Arc<dyn PlatformPower>, settings: PortableSettings) -> Self {
        let profile = match power.power_source() {
            PowerSource::Battery => PowerProfile::Battery,
            _ => PowerProfile::Ac,
        };
        let fullscreen = power.is_fullscreen_app_active();
        let initial_conns = settings.default_max_connections.clamp(1, 48) as usize;
        let initial_policy = compute_policy(
            &settings,
            profile,
            false,
            0,
            fullscreen,
            initial_conns,
            0,
            0,
        );

        let _ = power.set_eco_mode(initial_policy.eco_qos_enabled);
        let _ = power.set_prevent_sleep(initial_policy.prevent_sleep);

        let (policy_tx, _) = broadcast::channel(32);
        Self {
            power,
            state: Mutex::new(EcoState {
                settings,
                profile,
                is_background: false,
                active_downloads: 0,
                fullscreen_active: fullscreen,
                policy: initial_policy,
            }),
            policy_tx,
        }
    }

    pub fn subscribe_policy(&self) -> broadcast::Receiver<EcoPolicy> {
        self.policy_tx.subscribe()
    }

    pub fn current_profile(&self) -> PowerProfile {
        self.state.lock().profile
    }

    pub fn current_policy(&self) -> EcoPolicy {
        self.state.lock().policy
    }

    pub fn set_active_download_count(&self, count: usize) {
        let updated = {
            let mut st = self.state.lock();
            st.active_downloads = count;
            self.recalculate_locked(&mut st)
        };
        if let Some(p) = updated {
            let _ = self.policy_tx.send(p);
        }
    }

    pub fn set_background_mode(&self, is_background: bool) {
        let updated = {
            let mut st = self.state.lock();
            if st.is_background == is_background {
                return;
            }
            st.is_background = is_background;
            self.recalculate_locked(&mut st)
        };
        if let Some(p) = updated {
            let _ = self.policy_tx.send(p);
        }
    }

    pub fn set_performance_mode(&self, mode: DownloadPerformanceMode) {
        let profile = match self.power.power_source() {
            PowerSource::Battery => PowerProfile::Battery,
            _ => PowerProfile::Ac,
        };
        let fullscreen = self.power.is_fullscreen_app_active();
        let updated = {
            let mut st = self.state.lock();
            st.profile = profile;
            st.fullscreen_active = fullscreen;
            st.settings.apply_performance_mode(mode);
            self.recalculate_locked(&mut st)
        };
        if let Some(p) = updated {
            let _ = self.policy_tx.send(p);
        }
    }

    pub fn update_settings(&self, settings: PortableSettings) {
        let profile = match self.power.power_source() {
            PowerSource::Battery => PowerProfile::Battery,
            _ => PowerProfile::Ac,
        };
        let fullscreen = self.power.is_fullscreen_app_active();
        let updated = {
            let mut st = self.state.lock();
            st.profile = profile;
            st.fullscreen_active = fullscreen;
            st.settings = settings;
            self.recalculate_locked(&mut st)
        };
        if let Some(p) = updated {
            let _ = self.policy_tx.send(p);
        }
    }

    pub fn refresh_power_status(&self) {
        let profile = match self.power.power_source() {
            PowerSource::Battery => PowerProfile::Battery,
            _ => PowerProfile::Ac,
        };
        let fullscreen = self.power.is_fullscreen_app_active();
        let updated = {
            let mut st = self.state.lock();
            st.profile = profile;
            st.fullscreen_active = fullscreen;
            self.recalculate_locked(&mut st)
        };
        if let Some(p) = updated {
            let _ = self.policy_tx.send(p);
        }
    }

    pub fn resolve_effective_mode(
        &self,
        file_total_bytes: i64,
        queued_count: usize,
    ) -> DownloadPerformanceMode {
        let st = self.state.lock();
        resolve_mode(
            &st.settings,
            st.profile,
            st.is_background,
            st.fullscreen_active,
            file_total_bytes,
            queued_count,
        )
    }

    pub fn effective_policy(&self, requested_connections: usize) -> EcoPolicy {
        let st = self.state.lock();
        compute_policy(
            &st.settings,
            st.profile,
            st.is_background,
            st.active_downloads,
            st.fullscreen_active,
            requested_connections.clamp(1, TURBO_MAX_CONNECTIONS),
            LARGE_FILE_THRESHOLD_BYTES,
            st.active_downloads,
        )
    }

    /// Computes a task-specific runtime policy honoring all 5 performance modes,
    /// file size (for Turbo auto-scaling / Auto mode), queue depth, and live power state.
    pub fn policy_for_download(
        &self,
        requested_connections: usize,
        file_total_bytes: i64,
        active_or_queued_count: usize,
    ) -> EcoPolicy {
        let st = self.state.lock();
        compute_policy(
            &st.settings,
            st.profile,
            st.is_background,
            st.active_downloads.max(1),
            st.fullscreen_active,
            requested_connections.clamp(1, TURBO_MAX_CONNECTIONS),
            file_total_bytes,
            active_or_queued_count.max(st.active_downloads),
        )
    }

    fn recalculate_locked(&self, st: &mut EcoState) -> Option<EcoPolicy> {
        let file_hint = if st.active_downloads > 0 {
            LARGE_FILE_THRESHOLD_BYTES
        } else {
            0
        };
        let policy = compute_policy(
            &st.settings,
            st.profile,
            st.is_background,
            st.active_downloads,
            st.fullscreen_active,
            st.settings.default_max_connections.clamp(1, 48) as usize,
            file_hint,
            st.active_downloads,
        );
        if st.policy == policy {
            return None;
        }
        st.policy = policy;
        let _ = self.power.set_eco_mode(policy.eco_qos_enabled);
        let _ = self.power.set_prevent_sleep(policy.prevent_sleep);
        Some(policy)
    }
}

fn resolve_mode(
    settings: &PortableSettings,
    profile: PowerProfile,
    is_background: bool,
    fullscreen_active: bool,
    file_total_bytes: i64,
    queued_count: usize,
) -> DownloadPerformanceMode {
    if settings.performance_mode != DownloadPerformanceMode::Auto {
        return settings.performance_mode;
    }

    if (profile == PowerProfile::Battery && settings.auto_eco_on_battery)
        || fullscreen_active
        || (is_background && settings.auto_eco_on_minimized)
    {
        return DownloadPerformanceMode::Eco;
    }
    if queued_count >= 20 {
        return DownloadPerformanceMode::Heavy24x7;
    }
    let turbo_threshold_bytes =
        (settings.auto_turbo_large_file_mb.clamp(32, 10_240) as i64) * 1024 * 1024;
    if file_total_bytes >= turbo_threshold_bytes {
        return DownloadPerformanceMode::Turbo;
    }
    DownloadPerformanceMode::Balance
}

/// Pure policy computation shared by `EcoPowerService` and `DownloadEngine` (including
/// standalone engine tests where no `EcoPowerService` was attached).
#[allow(clippy::too_many_arguments)]
pub fn compute_policy(
    settings: &PortableSettings,
    profile: PowerProfile,
    is_background: bool,
    active_downloads: usize,
    fullscreen_active: bool,
    requested_connections: usize,
    file_total_bytes: i64,
    queued_count: usize,
) -> EcoPolicy {
    let mut effective = resolve_mode(
        settings,
        profile,
        is_background,
        fullscreen_active,
        file_total_bytes,
        queued_count,
    );
    if settings.performance_mode == DownloadPerformanceMode::Auto
        && settings.low_impact_performance_mode
    {
        effective = DownloadPerformanceMode::Eco;
    }

    let concurrent = active_downloads.max(1);
    let base_retries = settings.max_retries.clamp(1, 30) as u32;
    let base_timeout = settings.read_timeout_seconds.clamp(5, 120) as u64;
    let mode_prof = settings.performance_mode_profiles.profile(effective);
    let prof_conns = mode_prof.max_connections.clamp(1, 48) as usize;
    let prof_concurrent = mode_prof.max_concurrent_downloads.clamp(1, 16) as usize;

    let (
        mut max_conns,
        initial_workers,
        max_files,
        mut final_flush,
        mode_eco_qos,
        max_retries,
        read_timeout_secs,
        auto_reconnect,
    ) = match effective {
        DownloadPerformanceMode::Eco => {
            let cap = (prof_conns.max(2) * 2 / concurrent).clamp(1, prof_conns.max(2));
            let conns = requested_connections.min(cap).max(1);
            (
                conns,
                conns.min(2),
                prof_concurrent,
                4 * 1024 * 1024,
                mode_prof.low_impact_eco_qos,
                base_retries.clamp(3, 8),
                base_timeout.max(20),
                settings.auto_reconnect_on_network_drop,
            )
        }
        DownloadPerformanceMode::Balance => {
            let cap = (48 / concurrent).clamp(4, prof_conns.max(4));
            let conns = requested_connections.min(cap).max(1);
            (
                conns,
                conns.min(8),
                prof_concurrent,
                settings
                    .buffer_flush_size_ac_bytes
                    .clamp(512 * 1024, 4 * 1024 * 1024) as usize,
                mode_prof.low_impact_eco_qos,
                base_retries.clamp(4, 10),
                base_timeout,
                settings.auto_reconnect_on_network_drop,
            )
        }
        DownloadPerformanceMode::Turbo => {
            let turbo_ceiling = prof_conns.clamp(8, TURBO_MAX_CONNECTIONS);
            let turbo_boost = if settings.enable_turbo_auto_scaling && file_total_bytes > 0 {
                if file_total_bytes >= 64 * 1024 * 1024 {
                    turbo_ceiling
                } else if file_total_bytes >= 16 * 1024 * 1024 {
                    turbo_ceiling.min(32)
                } else if file_total_bytes >= 4 * 1024 * 1024 {
                    turbo_ceiling.min(16)
                } else {
                    requested_connections.max(8).min(turbo_ceiling)
                }
            } else {
                requested_connections.max(turbo_ceiling.min(24))
            };
            let shared_budget = (64 / concurrent).clamp(8, turbo_ceiling);
            let conns = requested_connections
                .max(turbo_boost)
                .min(shared_budget)
                .clamp(1, turbo_ceiling);
            (
                conns,
                conns.min(16),
                prof_concurrent,
                1024 * 1024,
                mode_prof.low_impact_eco_qos,
                base_retries.clamp(5, 12),
                base_timeout.clamp(8, 30),
                settings.auto_reconnect_on_network_drop,
            )
        }
        DownloadPerformanceMode::Heavy24x7 => {
            let cap = (32 / concurrent).clamp(2, prof_conns.max(2));
            let conns = requested_connections.min(cap).max(1);
            (
                conns,
                conns.min(4),
                prof_concurrent,
                4 * 1024 * 1024,
                mode_prof.low_impact_eco_qos,
                base_retries.max(15),
                base_timeout.max(30),
                true,
            )
        }
        DownloadPerformanceMode::Auto => {
            let cap = (48 / concurrent).clamp(4, prof_conns.max(4));
            let conns = requested_connections.min(cap).max(1);
            (
                conns,
                conns.min(8),
                prof_concurrent,
                2 * 1024 * 1024,
                mode_prof.low_impact_eco_qos,
                base_retries.clamp(5, 10),
                base_timeout,
                true,
            )
        }
    };

    let ui_refresh_interval_ms = if profile == PowerProfile::Battery {
        max_conns = max_conns.min(BATTERY_MAX_CONNECTIONS);
        final_flush = final_flush.max(4 * 1024 * 1024);
        DC_UI_REFRESH_INTERVAL_MS
    } else {
        match effective {
            DownloadPerformanceMode::Eco => 800,
            DownloadPerformanceMode::Heavy24x7 => 650,
            _ => AC_UI_REFRESH_INTERVAL_MS,
        }
    };

    // Only throttle the GUI process with OS EcoQoS / PRIO_DARWIN_BG when explicitly requested
    // by Eco/Heavy24x7 mode or on battery — never throttle an interactive idle GUI on AC power.
    let eco_qos_enabled =
        mode_eco_qos || (profile == PowerProfile::Battery && settings.auto_eco_on_battery);
    let prevent_sleep = active_downloads > 0
        && (mode_prof.prevent_sleep || effective == DownloadPerformanceMode::Heavy24x7);

    let effective_max = max_conns.max(1);
    EcoPolicy {
        profile,
        effective_mode: effective,
        max_connections: effective_max,
        initial_workers: initial_workers.clamp(1, effective_max),
        max_concurrent_files: max_files.max(1),
        flush_buffer_bytes: final_flush,
        ui_refresh_interval_ms,
        eco_qos_enabled,
        prevent_sleep,
        animations_enabled: settings.enable_animations && profile != PowerProfile::Battery,
        max_retries,
        read_timeout_secs,
        auto_reconnect,
    }
}

/// Computes the effective aggregate speed cap (bytes/sec) combining the global cap
/// with the active/resolved performance mode's per-mode cap (0 = unlimited).
pub fn effective_speed_limit_bps(
    settings: &PortableSettings,
    effective_mode: DownloadPerformanceMode,
) -> u64 {
    let mode_cap_bps = settings
        .performance_mode_profiles
        .profile(effective_mode)
        .speed_limit_kbps
        .max(0) as u64
        * 1024;
    let global_cap_bps = settings.global_speed_limit_bps.max(0) as u64;
    match (global_cap_bps, mode_cap_bps) {
        (0, m) => m,
        (g, 0) => g,
        (g, m) => g.min(m),
    }
}
