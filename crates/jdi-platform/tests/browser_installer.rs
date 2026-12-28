use std::path::Path;

use jdi_platform::browser_installer::{
    build_chromium_manifest_json, build_firefox_manifest_json, discover_extension_id_in_user_data,
    ensure_extension_directory_synchronized, find_extension_id_in_preferences_json,
    DEFAULT_DETERMINISTIC_EXTENSION_ID, DEFAULT_FIREFOX_ADDON_ID, NATIVE_HOST_NAME,
};
use serde_json::{json, Value};

#[test]
fn test_manifest_builders_emit_exact_chromium_and_firefox_contracts() {
    let host = Path::new("/opt/justdownit/jdi-native-host");
    let custom_id = "abcdefghijklmnopabcdefghijklmnop";
    let chromium = build_chromium_manifest_json(
        host,
        &[
            DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string(),
            custom_id.to_string(),
            DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string(), // duplicate should be deduped
        ],
    )
    .unwrap();
    let v: Value = serde_json::from_str(&chromium).unwrap();
    assert_eq!(v["name"], NATIVE_HOST_NAME);
    assert_eq!(v["type"], "stdio");
    let origins = v["allowed_origins"].as_array().unwrap();
    assert_eq!(origins.len(), 2);
    assert_eq!(
        origins[0],
        format!("chrome-extension://{DEFAULT_DETERMINISTIC_EXTENSION_ID}/")
    );
    assert_eq!(origins[1], format!("chrome-extension://{custom_id}/"));

    // Invalid / wildcard Chromium extension IDs MUST be rejected.
    assert!(build_chromium_manifest_json(host, &["*".to_string()]).is_err());
    assert!(build_chromium_manifest_json(host, &["foo/bar".to_string()]).is_err());
    assert!(build_firefox_manifest_json(host, "*").is_err());

    let firefox = build_firefox_manifest_json(host, DEFAULT_FIREFOX_ADDON_ID).unwrap();
    let fv: Value = serde_json::from_str(&firefox).unwrap();
    assert_eq!(fv["name"], NATIVE_HOST_NAME);
    assert_eq!(fv["type"], "stdio");
    assert_eq!(fv["allowed_extensions"][0], DEFAULT_FIREFOX_ADDON_ID);
}

#[test]
fn test_preferences_scanner_and_extension_directory_sync() {
    let valid_discovered_id = "bcdefghijklmnopabcdefghijklmnopa";
    let spoof_id = "cdefghijklmnopabcdefghijklmnopab";
    let legacy_v1_id = "lomdfpfjmjbepcoifmjbanlmkdojcgjh";
    let prefs = json!({
        "extensions": {
            "settings": {
                "otherid": { "manifest": { "name": "Other Tool" } },
                spoof_id: { "manifest": { "name": "JustDownIt Helper Spoof" } },
                legacy_v1_id: {
                    "path": "C:\\Users\\Me\\AppData\\Local\\JustDownIt\\extension",
                    "manifest": { "name": "JustDownIt Browser Integration" }
                },
                valid_discovered_id: {
                    "path": "C:\\Users\\Me\\AppData\\Local\\JustDownIt\\extension-v2",
                    "manifest": { "name": "JustDownIt V2 Browser Integration" }
                }
            }
        }
    });
    assert_eq!(
        find_extension_id_in_preferences_json(&prefs).as_deref(),
        Some(valid_discovered_id)
    );

    let dir = tempfile::tempdir().unwrap();
    let profile_dir = dir.path().join("Profile 1");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join("Preferences"),
        serde_json::to_string(&prefs).unwrap(),
    )
    .unwrap();
    assert_eq!(
        discover_extension_id_in_user_data(dir.path()).as_deref(),
        Some(valid_discovered_id)
    );

    // Extension directory sync copies manifest.json & assets into writable data dir.
    let install_dir = dir.path().join("install");
    let src_ext = install_dir.join("extension");
    std::fs::create_dir_all(&src_ext).unwrap();
    std::fs::write(src_ext.join("manifest.json"), r#"{"version":"1.0.0"}"#).unwrap();
    std::fs::write(src_ext.join("background.js"), "console.log('ok');").unwrap();

    let data_dir = dir.path().join("data");
    let staged = ensure_extension_directory_synchronized(&install_dir, &data_dir).unwrap();
    assert!(staged.join("manifest.json").is_file());
    assert!(staged.join("background.js").is_file());
}

#[test]
fn test_cross_os_extension_resolution_unc_normalization_and_missing_manifest_error() {
    use jdi_platform::browser_installer::resolve_source_extension_dir;

    // 1. macOS `.app/Contents/MacOS` resolves `../Resources/extension`
    let mac_tmp = tempfile::tempdir().unwrap();
    let mac_macos = mac_tmp.path().join("JustDownIt V2.app/Contents/MacOS");
    let mac_res_ext = mac_tmp
        .path()
        .join("JustDownIt V2.app/Contents/Resources/extension");
    std::fs::create_dir_all(&mac_macos).unwrap();
    std::fs::create_dir_all(&mac_res_ext).unwrap();
    std::fs::write(mac_res_ext.join("manifest.json"), r#"{"version":"1.0.0"}"#).unwrap();
    assert_eq!(resolve_source_extension_dir(&mac_macos), Some(mac_res_ext));

    // 2. Linux `/usr/bin` or AppImage `usr/bin` resolves `../share/justdownit/extension`
    let lin_tmp = tempfile::tempdir().unwrap();
    let lin_bin = lin_tmp.path().join("usr/bin");
    let lin_share_ext = lin_tmp.path().join("usr/share/justdownit/extension");
    std::fs::create_dir_all(&lin_bin).unwrap();
    std::fs::create_dir_all(&lin_share_ext).unwrap();
    std::fs::write(
        lin_share_ext.join("manifest.json"),
        r#"{"version":"1.0.0"}"#,
    )
    .unwrap();
    assert_eq!(resolve_source_extension_dir(&lin_bin), Some(lin_share_ext));

    // 3. Missing `manifest.json` returns `Err(NotFound)` instead of silently claiming success
    let empty_tmp = tempfile::tempdir().unwrap();
    let missing_install = empty_tmp.path().join("install");
    let missing_data = empty_tmp.path().join("data");
    std::fs::create_dir_all(&missing_install).unwrap();
    assert!(ensure_extension_directory_synchronized(&missing_install, &missing_data).is_err());

    // 4. Windows UNC verbatim path `\\?\UNC\server\share\...` normalizes to `\\server\share\...`
    #[cfg(windows)]
    {
        let unc_manifest = build_chromium_manifest_json(
            Path::new(r"\\?\UNC\127.0.0.1\share\jdi-native-host.exe"),
            &[DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string()],
        )
        .unwrap();
        let unc_v: Value = serde_json::from_str(&unc_manifest).unwrap();
        assert_eq!(unc_v["path"], r"\\127.0.0.1\share\jdi-native-host.exe");
    }
}
