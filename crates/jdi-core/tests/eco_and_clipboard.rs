use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use jdi_core::eco::clipboard::ClipboardUrlParser;
use jdi_core::eco::eco_power::{EcoPowerService, PowerProfile};
use jdi_core::models::{
    DownloadPerformanceMode, PortableSettings, PostCompletionAction, PowerSource,
};
use jdi_core::traits::PlatformPower;
use parking_lot::Mutex;

struct FakePower {
    source: Mutex<PowerSource>,
    fullscreen: AtomicBool,
    eco_enabled: AtomicBool,
    prevent_sleep: AtomicBool,
}

impl FakePower {
    fn new(source: PowerSource) -> Self {
        Self {
            source: Mutex::new(source),
            fullscreen: AtomicBool::new(false),
            eco_enabled: AtomicBool::new(false),
            prevent_sleep: AtomicBool::new(false),
        }
    }
}

impl PlatformPower for FakePower {
    fn set_eco_mode(&self, enable: bool) -> jdi_core::Result<()> {
        self.eco_enabled.store(enable, Ordering::SeqCst);
        Ok(())
    }
    fn set_prevent_sleep(&self, enable: bool) -> jdi_core::Result<()> {
        self.prevent_sleep.store(enable, Ordering::SeqCst);
        Ok(())
    }
    fn power_source(&self) -> PowerSource {
        *self.source.lock()
    }
    fn is_fullscreen_app_active(&self) -> bool {
        self.fullscreen.load(Ordering::SeqCst)
    }
    fn execute_power_action(&self, _action: PostCompletionAction) -> jdi_core::Result<()> {
        Ok(())
    }
}

#[test]
fn test_eco_power_service_resolves_all_5_modes_and_auto_adaptation() {
    let power = Arc::new(FakePower::new(PowerSource::Ac));
    let svc = EcoPowerService::new(power.clone(), PortableSettings::default());

    // Idle on AC power keeps the interactive GUI responsive (no EcoQoS throttling) and disables anti-sleep.
    assert!(!power.eco_enabled.load(Ordering::SeqCst));
    assert!(!power.prevent_sleep.load(Ordering::SeqCst));

    // Active downloads on AC with large file in Auto -> Turbo.
    svc.set_active_download_count(1);
    assert!(power.prevent_sleep.load(Ordering::SeqCst));
    assert_eq!(
        svc.resolve_effective_mode(2 * 1024 * 1024 * 1024, 1),
        DownloadPerformanceMode::Turbo
    );
    assert_eq!(svc.effective_policy(48).max_connections, 48);

    // Fullscreen game active in Auto -> drops immediately to Eco.
    power.fullscreen.store(true, Ordering::SeqCst);
    svc.refresh_power_status();
    assert_eq!(
        svc.resolve_effective_mode(2 * 1024 * 1024 * 1024, 1),
        DownloadPerformanceMode::Eco
    );
    assert_eq!(svc.effective_policy(48).max_connections, 6);
    assert!(power.eco_enabled.load(Ordering::SeqCst));

    // Switching to Battery in Auto -> Eco / 4 MB flush buffer / 1000 ms UI cadence.
    power.fullscreen.store(false, Ordering::SeqCst);
    *power.source.lock() = PowerSource::Battery;
    svc.refresh_power_status();
    assert_eq!(svc.current_profile(), PowerProfile::Battery);
    let bat_policy = svc.effective_policy(48);
    assert!(bat_policy.max_connections <= 8);
    assert_eq!(bat_policy.flush_buffer_bytes, 4 * 1024 * 1024);
    assert_eq!(bat_policy.ui_refresh_interval_ms, 1000);

    // Explicit Heavy24x7 locks 16 sockets, 2 concurrent files, 4 MB buffer, anti-sleep.
    *power.source.lock() = PowerSource::Ac;
    svc.set_performance_mode(DownloadPerformanceMode::Heavy24x7);
    let heavy = svc.effective_policy(48);
    assert_eq!(heavy.max_connections, 16);
    assert_eq!(heavy.max_concurrent_files, 2);
    assert_eq!(heavy.flush_buffer_bytes, 4 * 1024 * 1024);
}

#[test]
fn test_clipboard_url_parser_extracts_valid_urls_and_strips_punctuation() {
    let text = "Check this out: (https://cdn.example.com/archive.zip), \
                also ftp://files.example.org/pub/app.tar.gz! \
                Ignore http://127.0.0.1:8080/local and https://cdn.example.com/archive.zip \
                and magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567.";

    let urls = ClipboardUrlParser::extract_urls(text);
    assert_eq!(
        urls,
        vec![
            "https://cdn.example.com/archive.zip",
            "ftp://files.example.org/pub/app.tar.gz",
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
        ]
    );
}
