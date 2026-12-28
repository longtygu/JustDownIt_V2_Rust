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
const LARGE_FILE_THRESHOLD_BYTES: i64 = 512 * 1024 * 1024; // 512 MiB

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
    pub max_concurrent_files: usize,
    pub flush_buffer_bytes: usize,
    pub ui_refresh_interval_ms: u64,
    pub eco_qos_enabled: bool,
    pub prevent_sleep: bool,
    pub animations_enabled: bool,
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
            st.settings.performance_mode,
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
    configured: DownloadPerformanceMode,
    profile: PowerProfile,
    is_background: bool,
    fullscreen_active: bool,
    file_total_bytes: i64,
    queued_count: usize,
) -> DownloadPerformanceMode {
    if configured != DownloadPerformanceMode::Auto {
        return configured;
    }

    if profile == PowerProfile::Battery || fullscreen_active || is_background {
        return DownloadPerformanceMode::Eco;
    }
    if queued_count >= 20 {
        return DownloadPerformanceMode::Heavy24x7;
    }
    if file_total_bytes >= LARGE_FILE_THRESHOLD_BYTES {
        return DownloadPerformanceMode::Turbo;
    }
    DownloadPerformanceMode::Balance
}

#[allow(clippy::too_many_arguments)]
fn compute_policy(
    settings: &PortableSettings,
    profile: PowerProfile,
    is_background: bool,
    active_downloads: usize,
    fullscreen_active: bool,
    requested_connections: usize,
    file_total_bytes: i64,
    queued_count: usize,
) -> EcoPolicy {
    let effective = resolve_mode(
        settings.performance_mode,
        profile,
        is_background,
        fullscreen_active,
        file_total_bytes,
        queued_count,
    );

    let (mode_cap, max_files, flush_bytes, mode_eco_qos) = match effective {
        DownloadPerformanceMode::Eco => (
            ECO_MAX_CONNECTIONS,
            settings.max_concurrent_downloads.clamp(1, 2) as usize,
            4 * 1024 * 1024,
            true,
        ),
        DownloadPerformanceMode::Balance => (
            BALANCE_MAX_CONNECTIONS,
            settings.max_concurrent_downloads.max(1) as usize,
            2 * 1024 * 1024,
            false,
        ),
        DownloadPerformanceMode::Turbo => (
            TURBO_MAX_CONNECTIONS,
            settings.max_concurrent_downloads.max(1) as usize,
            1024 * 1024,
            false,
        ),
        DownloadPerformanceMode::Heavy24x7 => (
            HEAVY_MAX_CONNECTIONS,
            HEAVY_MAX_CONCURRENT_FILES,
            4 * 1024 * 1024,
            true,
        ),
        DownloadPerformanceMode::Auto => (
            BALANCE_MAX_CONNECTIONS,
            settings.max_concurrent_downloads.max(1) as usize,
            2 * 1024 * 1024,
            false,
        ),
    };

    let mut max_conns = requested_connections.min(mode_cap);
    let mut final_flush = flush_bytes;
    let ui_refresh_interval_ms = if profile == PowerProfile::Battery {
        max_conns = max_conns.min(BATTERY_MAX_CONNECTIONS);
        final_flush = final_flush.max(4 * 1024 * 1024);
        DC_UI_REFRESH_INTERVAL_MS
    } else {
        AC_UI_REFRESH_INTERVAL_MS
    };

    // Only throttle the GUI process with OS EcoQoS / PRIO_DARWIN_BG when explicitly requested
    // by Eco/Heavy24x7 mode or on battery — never throttle an interactive idle GUI on AC power.
    let eco_qos_enabled = mode_eco_qos || profile == PowerProfile::Battery;
    let prevent_sleep = active_downloads > 0
        && (settings.prevent_sleep_while_downloading
            || effective == DownloadPerformanceMode::Heavy24x7);

    EcoPolicy {
        profile,
        effective_mode: effective,
        max_connections: max_conns.max(1),
        max_concurrent_files: max_files.max(1),
        flush_buffer_bytes: final_flush,
        ui_refresh_interval_ms,
        eco_qos_enabled,
        prevent_sleep,
        animations_enabled: settings.enable_animations && profile != PowerProfile::Battery,
    }
}
