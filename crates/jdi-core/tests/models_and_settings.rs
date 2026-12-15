use std::sync::Arc;

use jdi_core::models::{
    ChunkState, DownloadPerformanceMode, DownloadProtocol, DownloadStatus, PortableSettings,
};
use jdi_core::settings_store::PortableSettingsStore;
use jdi_core::traits::SecretProtector;

struct MockProtector;

impl SecretProtector for MockProtector {
    fn is_protected(&self, value: &str) -> bool {
        value.starts_with("mock:v1:")
    }

    fn protect(&self, plaintext: &str) -> jdi_core::Result<String> {
        if plaintext.is_empty() || self.is_protected(plaintext) {
            return Ok(plaintext.to_string());
        }
        Ok(format!("mock:v1:{plaintext}"))
    }

    fn unprotect(&self, stored: &str) -> jdi_core::Result<Option<String>> {
        if stored.is_empty() {
            return Ok(Some(String::new()));
        }
        if let Some(rest) = stored.strip_prefix("mock:v1:") {
            return Ok(Some(rest.to_string()));
        }
        Ok(Some(stored.to_string()))
    }
}

#[test]
fn test_enum_discriminants_match_v027() {
    assert_eq!(DownloadProtocol::Http.as_i32(), 0);
    assert_eq!(DownloadProtocol::Ftp.as_i32(), 1);
    assert_eq!(DownloadProtocol::Sftp.as_i32(), 2);
    assert_eq!(DownloadProtocol::Media.as_i32(), 3);
    assert_eq!(DownloadProtocol::Torrent.as_i32(), 4);
    assert_eq!(
        DownloadProtocol::try_from(4).unwrap(),
        DownloadProtocol::Torrent
    );
    assert!(DownloadProtocol::try_from(99).is_err());

    assert_eq!(DownloadStatus::Queued.as_i32(), 0);
    assert_eq!(DownloadStatus::Probing.as_i32(), 1);
    assert_eq!(DownloadStatus::Downloading.as_i32(), 2);
    assert_eq!(DownloadStatus::Paused.as_i32(), 3);
    assert_eq!(DownloadStatus::Verifying.as_i32(), 4);
    assert_eq!(DownloadStatus::PostProcessing.as_i32(), 5);
    assert_eq!(DownloadStatus::Seeding.as_i32(), 6);
    assert_eq!(DownloadStatus::Completed.as_i32(), 7);
    assert_eq!(DownloadStatus::Failed.as_i32(), 8);
    assert_eq!(DownloadStatus::Canceled.as_i32(), 9);
    assert_eq!(
        DownloadStatus::try_from(7).unwrap(),
        DownloadStatus::Completed
    );

    assert_eq!(ChunkState::Pending.as_i32(), 0);
    assert_eq!(ChunkState::Active.as_i32(), 1);
    assert_eq!(ChunkState::Completed.as_i32(), 2);
    assert_eq!(ChunkState::Failed.as_i32(), 3);

    assert_eq!(DownloadPerformanceMode::Eco.as_i32(), 0);
    assert_eq!(DownloadPerformanceMode::Balance.as_i32(), 1);
    assert_eq!(DownloadPerformanceMode::Turbo.as_i32(), 2);
    assert_eq!(DownloadPerformanceMode::Heavy24x7.as_i32(), 3);
    assert_eq!(DownloadPerformanceMode::Auto.as_i32(), 4);
}

#[test]
fn test_portable_settings_deserializes_v027_camel_case_json() {
    let raw = r#"{
        "defaultDownloadDirectory": "D:\\Downloads\\JustDownIt",
        "defaultMaxConnections": 24,
        "maxWriteBufferRamMb": 256,
        "performanceMode": 2,
        "themePreset": "MacOsAqua",
        "language": "vi",
        "remoteWebApiEnabled": true,
        "remoteWebApiPort": 17890,
        "remoteWebApiKey": "plain-api-key",
        "debridApiKey": "plain-debrid-key",
        "enableAria2Rpc": true,
        "enableMcpServer": true,
        "siteRules": [
            {
                "id": "rule-1",
                "domainPattern": "*.fshare.vn",
                "maxConnections": 2,
                "sequentialMode": false,
                "useTlsImpersonation": false,
                "isEnabled": true
            }
        ],
        "customPostProcessRules": [
            {
                "id": "pp-1",
                "name": "Convert MKV",
                "isEnabled": true,
                "sourceExtensions": ".mkv",
                "actionType": "ConvertMedia",
                "targetFormat": "mp4",
                "overwriteOriginal": false,
                "targetDirectory": "",
                "commandTemplate": ""
            }
        ]
    }"#;

    let settings: PortableSettings = serde_json::from_str(raw).expect("valid v0.2.7 config.json");
    assert_eq!(settings.default_max_connections, 24);
    assert_eq!(settings.max_write_buffer_ram_mb, 256);
    assert_eq!(settings.performance_mode, DownloadPerformanceMode::Turbo);
    assert_eq!(settings.theme_preset, "MacOsAqua");
    assert_eq!(settings.language, "vi");
    assert!(settings.enable_aria2_rpc);
    assert!(settings.enable_mcp_server);
    assert_eq!(settings.site_rules.len(), 1);
    assert_eq!(settings.site_rules[0].max_connections, Some(2));
    assert_eq!(settings.custom_post_process_rules.len(), 1);
    assert_eq!(settings.custom_post_process_rules[0].target_format, "mp4");
}

#[tokio::test]
async fn test_settings_store_protects_secrets_and_writes_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.json");
    let store = PortableSettingsStore::new(cfg_path.clone(), Arc::new(MockProtector));

    let settings = PortableSettings {
        remote_web_api_key: "super-secret-web-key".to_string(),
        debrid_api_key: "super-secret-debrid-key".to_string(),
        site_rules: vec![jdi_core::models::SiteRule {
            domain_pattern: "*.private.example".to_string(),
            proxy: Some(jdi_core::models::ProxyConfig {
                proxy_type: jdi_core::models::ProxyType::Http,
                host: "127.0.0.1".to_string(),
                port: 8080,
                username: Some("proxy-user".to_string()),
                password: Some("super-secret-proxy-pass".to_string()),
            }),
            custom_headers: Some(std::collections::HashMap::from([
                (
                    "Authorization".to_string(),
                    "Bearer secret-site-token".to_string(),
                ),
                ("X-Custom".to_string(), "public-flag".to_string()),
            ])),
            ..Default::default()
        }],
        ..Default::default()
    };

    store.save(&settings).await.unwrap();

    let raw_on_disk = tokio::fs::read_to_string(&cfg_path).await.unwrap();
    assert!(raw_on_disk.contains("mock:v1:super-secret-web-key"));
    assert!(raw_on_disk.contains("mock:v1:super-secret-debrid-key"));
    assert!(raw_on_disk.contains("mock:v1:super-secret-proxy-pass"));
    assert!(raw_on_disk.contains("mock:v1:Bearer secret-site-token"));
    assert!(!raw_on_disk.contains("\"super-secret-proxy-pass\""));
    assert!(!cfg_path.with_extension("json.tmp").exists());

    let loaded = store.load().await.unwrap();
    assert_eq!(loaded.remote_web_api_key, "super-secret-web-key");
    assert_eq!(loaded.debrid_api_key, "super-secret-debrid-key");
    assert_eq!(
        loaded.site_rules[0]
            .proxy
            .as_ref()
            .and_then(|p| p.password.as_deref()),
        Some("super-secret-proxy-pass")
    );
    assert_eq!(
        loaded.site_rules[0]
            .custom_headers
            .as_ref()
            .and_then(|h| h.get("Authorization").map(String::as_str)),
        Some("Bearer secret-site-token")
    );
}

#[test]
fn test_apply_performance_mode_matches_v027_rules() {
    let mut s = PortableSettings::default();

    s.apply_performance_mode(DownloadPerformanceMode::Eco);
    assert!(!s.enable_turbo_auto_scaling);
    assert!(s.low_impact_performance_mode);

    s.apply_performance_mode(DownloadPerformanceMode::Balance);
    assert!(!s.enable_turbo_auto_scaling);
    assert!(!s.low_impact_performance_mode);

    s.apply_performance_mode(DownloadPerformanceMode::Turbo);
    assert!(s.enable_turbo_auto_scaling);
    assert!(!s.low_impact_performance_mode);

    s.apply_performance_mode(DownloadPerformanceMode::Heavy24x7);
    assert!(!s.enable_turbo_auto_scaling);
    assert!(s.low_impact_performance_mode);
    assert!(s.auto_reconnect_on_network_drop);
    assert!(s.prevent_sleep_while_downloading);

    s.apply_performance_mode(DownloadPerformanceMode::Auto);
    assert!(s.enable_turbo_auto_scaling);
    assert!(!s.low_impact_performance_mode);
    assert!(s.auto_reconnect_on_network_drop);
}
