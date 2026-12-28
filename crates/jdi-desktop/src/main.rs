#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use jdi_core::models::PortableSettings;
use jdi_platform::ipc::{read_frame, write_frame, LocalIpcClient, DEFAULT_PIPE_NAME};
use jdi_platform::os_integration::SingleInstanceGuard;
use jdi_platform::paths::AppPaths;

use jdi_desktop::state::{BootConfig, JustDownItApp};

fn load_initial_settings_sync(paths: &AppPaths) -> PortableSettings {
    std::fs::read_to_string(paths.config_file())
        .ok()
        .and_then(|raw| serde_json::from_str::<PortableSettings>(&raw).ok())
        .unwrap_or_default()
}

fn notify_running_instance(urls: &[String]) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    let timeout = std::time::Duration::from_millis(1500);
    rt.block_on(tokio::time::timeout(timeout, async {
        if urls.is_empty() {
            if let Ok(mut stream) = LocalIpcClient::connect(DEFAULT_PIPE_NAME).await {
                let payload = serde_json::json!({
                    "type": "show_main",
                    "requestId": uuid::Uuid::new_v4().to_string(),
                });
                if write_frame(&mut stream, &payload.to_string()).await.is_ok() {
                    let _ = read_frame(&mut stream).await;
                    return true;
                }
            }
            return false;
        }
        let mut any_ok = false;
        for url in urls {
            if let Ok(mut stream) = LocalIpcClient::connect(DEFAULT_PIPE_NAME).await {
                let payload = serde_json::json!({
                    "type": "add_download",
                    "requestId": uuid::Uuid::new_v4().to_string(),
                    "url": url,
                });
                if write_frame(&mut stream, &payload.to_string()).await.is_ok() {
                    let _ = read_frame(&mut stream).await;
                    any_ok = true;
                }
            }
        }
        any_ok
    }))
    .unwrap_or(false)
}

fn main() -> iced::Result {
    #[cfg(windows)]
    jdi_platform::os_integration::enable_win32_dark_mode_menus();

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let mut start_minimized = false;
    let mut initial_urls = Vec::new();
    for arg in std::env::args().skip(1) {
        if arg.eq_ignore_ascii_case("--minimized") || arg.eq_ignore_ascii_case("-m") {
            start_minimized = true;
        } else if !arg.starts_with('-') {
            initial_urls.push(arg);
        }
    }

    let paths = AppPaths::resolve(None);
    let initial_settings = load_initial_settings_sync(&paths);

    // Enforce single running instance; forward CLI URLs/magnets to existing daemon via local IPC.
    // If the previous instance is mid-shutdown (pipe closed), retry acquiring once after 350ms
    // so rapid close-and-reopen never leaves the user unable to launch the app.
    let single_instance_guard = match SingleInstanceGuard::try_acquire(paths.base_dir()) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            if notify_running_instance(&initial_urls) {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(350));
            match SingleInstanceGuard::try_acquire(paths.base_dir()) {
                Ok(Some(guard)) => Some(guard),
                Ok(None) => {
                    let _ = notify_running_instance(&initial_urls);
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Single-instance lock retry failed; continuing");
                    None
                }
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "Single-instance lock unavailable; continuing startup");
            None
        }
    };

    // Select deterministic CPU `tiny-skia` renderer by default (eliminating cross-OS GPU driver bugs),
    // switching to `wgpu` only when explicitly enabled in Settings or via user `ICED_BACKEND` override.
    // Called strictly before `iced::daemon` spawns any background threads.
    if std::env::var_os("ICED_BACKEND").is_none() {
        let backend = if initial_settings.enable_gpu_acceleration {
            "wgpu"
        } else {
            "tiny-skia"
        };
        std::env::set_var("ICED_BACKEND", backend);
    }

    jdi_desktop::theme::set_active_font_family(&initial_settings.font_family_name);
    jdi_desktop::theme::set_active_language(jdi_desktop::i18n::Language::from_code(
        &initial_settings.language,
    ));
    let startup_text_size = (initial_settings.base_font_size as f32).clamp(11.0, 18.0);

    let boot = BootConfig {
        paths,
        initial_settings,
        start_minimized,
        initial_urls,
    };

    let res = iced::daemon(
        JustDownItApp::title,
        JustDownItApp::update,
        JustDownItApp::view,
    )
    .settings(iced::Settings {
        // Use system SansSerif as base fallback so live-switching into Japanese, Korean, or Thai
        // renders every non-Latin glyph crisply without restart, while explicit UI typography
        // resolves through `ui_font()` (Arial for Latin/VI/RU/DE, Yu Gothic UI / Malgun / Tahoma for CJK/TH).
        default_font: iced::Font::DEFAULT,
        default_text_size: iced::Pixels(startup_text_size),
        ..iced::Settings::default()
    })
    .subscription(JustDownItApp::subscription)
    .theme(JustDownItApp::theme)
    .style(JustDownItApp::style)
    .run_with(move || JustDownItApp::new(boot));

    // Explicitly release the single-instance lock file before process termination.
    drop(single_instance_guard);
    res
}
