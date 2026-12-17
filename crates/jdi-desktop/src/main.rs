#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use jdi_core::models::PortableSettings;
use jdi_platform::ipc::{write_frame, LocalIpcClient, DEFAULT_PIPE_NAME};
use jdi_platform::os_integration::SingleInstanceGuard;
use jdi_platform::paths::AppPaths;

use jdi_desktop::state::{BootConfig, JustDownItApp};

fn load_initial_settings_sync(paths: &AppPaths) -> PortableSettings {
    std::fs::read_to_string(paths.config_file())
        .ok()
        .and_then(|raw| serde_json::from_str::<PortableSettings>(&raw).ok())
        .unwrap_or_default()
}

fn notify_running_instance(urls: &[String]) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    rt.block_on(async {
        if urls.is_empty() {
            if let Ok(mut stream) = LocalIpcClient::connect(DEFAULT_PIPE_NAME).await {
                let payload = serde_json::json!({
                    "type": "show_main",
                    "requestId": uuid::Uuid::new_v4().to_string(),
                });
                let _ = write_frame(&mut stream, &payload.to_string()).await;
            }
            return;
        }
        for url in urls {
            if let Ok(mut stream) = LocalIpcClient::connect(DEFAULT_PIPE_NAME).await {
                let payload = serde_json::json!({
                    "type": "add_download",
                    "requestId": uuid::Uuid::new_v4().to_string(),
                    "url": url,
                });
                let _ = write_frame(&mut stream, &payload.to_string()).await;
            }
        }
    });
}

fn main() -> iced::Result {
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
    let _single_instance_guard = match SingleInstanceGuard::try_acquire(paths.base_dir()) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            notify_running_instance(&initial_urls);
            return Ok(());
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

    let boot = BootConfig {
        paths,
        initial_settings,
        start_minimized,
        initial_urls,
    };

    iced::daemon(
        JustDownItApp::title,
        JustDownItApp::update,
        JustDownItApp::view,
    )
    .subscription(JustDownItApp::subscription)
    .theme(JustDownItApp::theme)
    .run_with(move || JustDownItApp::new(boot))
}
