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
    let chromium = build_chromium_manifest_json(
        host,
        &[
            DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string(),
            "customid1234567890abcdef".to_string(),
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
    assert_eq!(origins[1], "chrome-extension://customid1234567890abcdef/");

    let firefox = build_firefox_manifest_json(host, DEFAULT_FIREFOX_ADDON_ID).unwrap();
    let fv: Value = serde_json::from_str(&firefox).unwrap();
    assert_eq!(fv["name"], NATIVE_HOST_NAME);
    assert_eq!(fv["type"], "stdio");
    assert_eq!(fv["allowed_extensions"][0], DEFAULT_FIREFOX_ADDON_ID);
}

#[test]
fn test_preferences_scanner_and_extension_directory_sync() {
    let prefs = json!({
        "extensions": {
            "settings": {
                "otherid": { "manifest": { "name": "Other Tool" } },
                "discovered123456": {
                    "path": "C:\\Users\\Me\\AppData\\Local\\JustDownIt\\extension",
                    "manifest": { "name": "JustDownIt Browser Integration" }
                }
            }
        }
    });
    assert_eq!(
        find_extension_id_in_preferences_json(&prefs).as_deref(),
        Some("discovered123456")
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
        Some("discovered123456")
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
