use std::fs::OpenOptions;
use std::io::Cursor;

use jdi_core::traits::{PlatformFs, PlatformPower, SecretProtector};
use jdi_platform::fs::OsPlatformFs;
use jdi_platform::ipc::{
    read_frame, write_frame, LocalIpcClient, LocalIpcListener, MAX_FRAME_BYTES,
};
use jdi_platform::paths::AppPaths;
use jdi_platform::power::OsPlatformPower;
use jdi_platform::secrets::OsSecretProtector;

#[test]
fn test_app_paths_portable_override_and_subdirectories() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::resolve(Some(dir.path()));

    assert_eq!(paths.base_dir(), dir.path());
    assert_eq!(paths.config_file(), dir.path().join("config.json"));
    assert_eq!(paths.database_file(), dir.path().join("justdownit.db"));
    assert_eq!(paths.bin_dir(), dir.path().join("bin"));
    assert_eq!(paths.logs_dir(), dir.path().join("logs"));
    assert_eq!(paths.torrent_cache_dir(), dir.path().join("torrent-cache"));
    assert_eq!(paths.extension_dir(), dir.path().join("extension"));

    #[cfg(windows)]
    {
        assert!(paths.yt_dlp_path().ends_with("yt-dlp.exe"));
        assert!(paths.ffmpeg_path().ends_with("ffmpeg.exe"));
    }
    #[cfg(not(windows))]
    {
        assert!(paths.yt_dlp_path().ends_with("yt-dlp"));
        assert!(paths.ffmpeg_path().ends_with("ffmpeg"));
    }
}

#[test]
fn test_secret_protector_roundtrip_and_passthrough_legacy_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let protector = OsSecretProtector::new(dir.path().to_path_buf());

    let secret = "api-key-super-secret-123456";
    let protected = protector.protect(secret).unwrap();
    assert_ne!(protected, secret);
    assert!(protector.is_protected(&protected));

    #[cfg(windows)]
    assert!(protected.starts_with("dpapi:v1:"));
    #[cfg(not(windows))]
    assert!(protected.starts_with("secret:v2:"));

    // Protecting an already-protected value is idempotent.
    assert_eq!(protector.protect(&protected).unwrap(), protected);

    let restored = protector.unprotect(&protected).unwrap().unwrap();
    assert_eq!(restored, secret);

    // Unencrypted legacy plaintext passes through seamlessly.
    assert_eq!(
        protector
            .unprotect("legacy-plain-token")
            .unwrap()
            .as_deref(),
        Some("legacy-plain-token")
    );
}

#[test]
fn test_positional_write_and_read_at_and_free_space() {
    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("sparse.jdi.part");
    let fs = OsPlatformFs;

    let file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&file_path)
        .unwrap();

    fs.preallocate_sparse(&file, 4 * 1024 * 1024).unwrap();

    let block_b = vec![0xBBu8; 4096];
    let block_a = vec![0xAAu8; 4096];
    fs.write_all_at(&file, 2_097_152, &block_b).unwrap();
    fs.write_all_at(&file, 0, &block_a).unwrap();

    let mut read_a = vec![0u8; 4096];
    let mut read_b = vec![0u8; 4096];
    fs.read_exact_at(&file, 0, &mut read_a).unwrap();
    fs.read_exact_at(&file, 2_097_152, &mut read_b).unwrap();

    assert_eq!(read_a, block_a);
    assert_eq!(read_b, block_b);
    assert!(fs.free_disk_space_bytes(dir.path()).unwrap() > 0);
}

#[tokio::test]
async fn test_ipc_framing_rejects_zero_and_oversized_frames() {
    let mut buf = Vec::new();
    let msg = r#"{"type":"ping","requestId":"1"}"#;
    write_frame(&mut buf, msg).await.unwrap();

    let mut cursor = Cursor::new(buf);
    let decoded = read_frame(&mut cursor).await.unwrap().unwrap();
    assert_eq!(decoded, msg);

    let mut zero = Cursor::new(0u32.to_le_bytes().to_vec());
    assert!(read_frame(&mut zero).await.is_err());

    let mut huge = Cursor::new(((MAX_FRAME_BYTES as u32) + 1).to_le_bytes().to_vec());
    assert!(read_frame(&mut huge).await.is_err());
}

#[tokio::test]
async fn test_local_ipc_server_client_roundtrip() {
    let endpoint = format!("jdi_t_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let listener = LocalIpcListener::bind(&endpoint).unwrap();

    let server = tokio::spawn(async move {
        let mut conn = listener.accept().await.unwrap();
        let req = read_frame(&mut conn).await.unwrap().unwrap();
        assert!(req.contains("ping"));
        write_frame(&mut conn, r#"{"type":"pong","version":"1.0.0"}"#)
            .await
            .unwrap();
    });

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let mut client = LocalIpcClient::connect(&endpoint).await.unwrap();
    write_frame(&mut client, r#"{"type":"ping","requestId":"abc"}"#)
        .await
        .unwrap();
    let resp = read_frame(&mut client).await.unwrap().unwrap();
    assert!(resp.contains("pong"));

    server.await.unwrap();
}

#[test]
fn test_power_eco_and_awake_calls_never_panic() {
    let power = OsPlatformPower;
    power.set_eco_mode(true).unwrap();
    power.set_eco_mode(false).unwrap();
    power.set_prevent_sleep(true).unwrap();
    power.set_prevent_sleep(false).unwrap();
    let _ = power.power_source();
    let _ = power.is_fullscreen_app_active();
}

#[test]
fn test_portable_mode_detection_prevents_linux_bin_pollution_and_respects_flags() {
    use jdi_platform::paths::{evaluate_portable_mode, TargetOsKind};

    let dir = tempfile::tempdir().unwrap();

    // Linux ~/.local/bin (writable, no portable.flag or config.json) -> MUST NOT enter portable mode!
    assert!(!evaluate_portable_mode(
        dir.path(),
        true,
        TargetOsKind::Linux
    ));

    // Windows writable folder -> portable mode by default (unless non-writable Program Files).
    assert!(evaluate_portable_mode(
        dir.path(),
        true,
        TargetOsKind::Windows
    ));
    assert!(!evaluate_portable_mode(
        dir.path(),
        false,
        TargetOsKind::Windows
    ));

    // Linux with `portable.flag` -> enters portable mode when writable.
    std::fs::write(dir.path().join("portable.flag"), b"1").unwrap();
    assert!(evaluate_portable_mode(
        dir.path(),
        true,
        TargetOsKind::Linux
    ));

    // Windows per-user Inno Setup install (writable, but has `installed.flag` or `unins000.exe`) -> NOT portable!
    let win_installed = tempfile::tempdir().unwrap();
    std::fs::write(win_installed.path().join("installed.flag"), b"1").unwrap();
    assert!(!evaluate_portable_mode(
        win_installed.path(),
        true,
        TargetOsKind::Windows
    ));
    let win_unins = tempfile::tempdir().unwrap();
    std::fs::write(win_unins.path().join("unins000.exe"), b"").unwrap();
    assert!(!evaluate_portable_mode(
        win_unins.path(),
        true,
        TargetOsKind::Windows
    ));

    // macOS `.app` bundle keeps portable data OUTSIDE the signed `.app` bundle (`<parent>/JustDownIt-Data`).
    let mac_root = tempfile::tempdir().unwrap();
    let mac_bin = mac_root
        .path()
        .join("JustDownIt V2.app")
        .join("Contents")
        .join("MacOS");
    std::fs::create_dir_all(&mac_bin).unwrap();
    assert!(!evaluate_portable_mode(&mac_bin, true, TargetOsKind::MacOs));
    std::fs::write(mac_root.path().join("portable.flag"), b"1").unwrap();
    assert!(evaluate_portable_mode(&mac_bin, true, TargetOsKind::MacOs));
    assert_eq!(
        jdi_platform::paths::resolve_portable_base_dir(&mac_bin, TargetOsKind::MacOs),
        mac_root.path().join("JustDownIt-Data")
    );
}

#[test]
fn test_autostart_xml_and_desktop_exec_escaping() {
    use jdi_platform::os_integration::{escape_desktop_exec_arg, escape_plist_xml};

    assert_eq!(
        escape_plist_xml("/Applications/J&D <Test>/Contents/MacOS/jdi"),
        "/Applications/J&amp;D &lt;Test&gt;/Contents/MacOS/jdi"
    );
    assert_eq!(
        escape_desktop_exec_arg("/opt/Just \"Down\" 100%/jdi"),
        "\"/opt/Just \\\"Down\\\" 100%%/jdi\""
    );
}

#[test]
fn test_system_hardware_info_and_app_telemetry_sampler() {
    use jdi_platform::telemetry::{AppTelemetrySampler, SystemHardwareInfo};

    let hw = SystemHardwareInfo::collect();
    assert!(!hw.os_name.trim().is_empty());
    assert!(!hw.cpu_model.trim().is_empty());
    assert!(hw.logical_cores >= 1);
    assert!(hw.pid > 0);
    assert!(!hw.gpu_name.trim().is_empty());

    let mut sampler = AppTelemetrySampler::new();
    let s1 = sampler.sample();
    std::thread::sleep(std::time::Duration::from_millis(60));
    let s2 = sampler.sample();

    assert!((0.0..=100.0).contains(&s2.app_cpu_pct));
    assert!((0.0..=100.0).contains(&s2.system_cpu_pct));
    assert!(s2.disk_read_bps >= 0.0);
    assert!(s2.disk_write_bps >= 0.0);
    assert!(s2.uptime_secs >= s1.uptime_secs);
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    assert!(s2.app_ram_bytes > 0);
}
