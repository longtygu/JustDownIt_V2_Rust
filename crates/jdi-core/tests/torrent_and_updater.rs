use axum::routing::get;
use axum::{Json, Router};
use jdi_core::media::updater::TargetOs;
use jdi_core::torrent::engine::{
    filter_torrent_files, parse_magnet_info_hash, should_stop_for_share_ratio, TorrentFileFilter,
    TorrentFileInfo, TorrentMetadata,
};
use jdi_core::updates::github_updater::{
    parse_sha256_sums, select_release_asset, GitHubAppUpdater, ReleaseAsset,
};
use serde_json::json;
use sha2::{Digest, Sha256};

#[test]
fn test_torrent_magnet_parser_file_filter_and_share_ratio_stop() {
    let magnet = "magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=Ubuntu+ISO";
    let hash = parse_magnet_info_hash(magnet).unwrap();
    assert_eq!(hash, "0123456789abcdef0123456789abcdef01234567");

    let meta = TorrentMetadata {
        info_hash: hash,
        name: "Ubuntu ISO".to_string(),
        total_bytes: 1_500_000_000,
        files: vec![
            TorrentFileInfo {
                index: 0,
                path: "docs/README.txt".to_string(),
                size_bytes: 2048,
                selected: true,
            },
            TorrentFileInfo {
                index: 1,
                path: "video/trailer.mkv".to_string(),
                size_bytes: 500_000_000,
                selected: true,
            },
            TorrentFileInfo {
                index: 2,
                path: "ubuntu-24.04.iso".to_string(),
                size_bytes: 999_997_952,
                selected: true,
            },
        ],
    };

    let only_video = filter_torrent_files(&meta.files, "", TorrentFileFilter::Video);
    assert_eq!(only_video.len(), 1);
    assert_eq!(only_video[0].index, 1);

    let search_iso = filter_torrent_files(&meta.files, "ubuntu", TorrentFileFilter::All);
    assert_eq!(search_iso.len(), 1);
    assert_eq!(search_iso[0].index, 2);

    // Share ratio observer: uploaded / downloaded >= limit triggers stop.
    assert!(!should_stop_for_share_ratio(1_000, 1_500, Some(2.0)));
    assert!(should_stop_for_share_ratio(1_000, 2_000, Some(2.0)));
    assert!(!should_stop_for_share_ratio(1_000, 9_999, None));
}

#[test]
fn test_github_updater_asset_selection_across_3_os_and_sha256_parsing() {
    let assets = vec![
        ReleaseAsset {
            name: "JustDownIt-V2-1.1.0-win-x64-setup.exe".to_string(),
            download_url: "https://example.com/win-setup.exe".to_string(),
            size_bytes: 12_000_000,
        },
        ReleaseAsset {
            name: "JustDownIt-V2-1.1.0-win-x64-portable.zip".to_string(),
            download_url: "https://example.com/win-portable.zip".to_string(),
            size_bytes: 15_000_000,
        },
        ReleaseAsset {
            name: "JustDownIt-V2-1.1.0-linux-x64.AppImage".to_string(),
            download_url: "https://example.com/linux.AppImage".to_string(),
            size_bytes: 14_000_000,
        },
        ReleaseAsset {
            name: "JustDownIt-V2-1.1.0-linux-x64.deb".to_string(),
            download_url: "https://example.com/linux.deb".to_string(),
            size_bytes: 13_000_000,
        },
        ReleaseAsset {
            name: "JustDownIt-V2-1.1.0-macos-arm64.dmg".to_string(),
            download_url: "https://example.com/mac-arm64.dmg".to_string(),
            size_bytes: 13_500_000,
        },
        ReleaseAsset {
            name: "JustDownIt-V2-1.1.0-macos-x64.dmg".to_string(),
            download_url: "https://example.com/mac-x64.dmg".to_string(),
            size_bytes: 13_600_000,
        },
    ];

    assert_eq!(
        select_release_asset(&assets, TargetOs::WindowsX64, true)
            .unwrap()
            .name,
        "JustDownIt-V2-1.1.0-win-x64-setup.exe"
    );
    assert_eq!(
        select_release_asset(&assets, TargetOs::WindowsX64, false)
            .unwrap()
            .name,
        "JustDownIt-V2-1.1.0-win-x64-portable.zip"
    );
    assert_eq!(
        select_release_asset(&assets, TargetOs::LinuxX64, false)
            .unwrap()
            .name,
        "JustDownIt-V2-1.1.0-linux-x64.AppImage"
    );
    assert_eq!(
        select_release_asset(&assets, TargetOs::MacOsArm64, false)
            .unwrap()
            .name,
        "JustDownIt-V2-1.1.0-macos-arm64.dmg"
    );
    assert_eq!(
        select_release_asset(&assets, TargetOs::MacOsX64, false)
            .unwrap()
            .name,
        "JustDownIt-V2-1.1.0-macos-x64.dmg"
    );

    let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  JustDownIt-V2-1.1.0-linux-x64.AppImage\n\
                bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *JustDownIt-V2-1.1.0-macos-arm64.dmg\n";
    let parsed = parse_sha256_sums(sums);
    assert_eq!(
        parsed
            .get("JustDownIt-V2-1.1.0-linux-x64.AppImage")
            .map(String::as_str),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert_eq!(
        parsed
            .get("JustDownIt-V2-1.1.0-macos-arm64.dmg")
            .map(String::as_str),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );
}

#[tokio::test]
async fn test_github_updater_verifies_sha256_and_rejects_tampered_download() {
    let good_payload = b"justdownit-v2-release-binary-payload".to_vec();
    let good_sha = hex::encode(Sha256::digest(&good_payload));
    let bad_sha = "0".repeat(64);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());

    let asset_name = match TargetOs::current() {
        TargetOs::WindowsX64 => "JustDownIt-V2-1.1.0-win-x64-portable.zip",
        TargetOs::LinuxX64 => "JustDownIt-V2-1.1.0-linux-x64.AppImage",
        TargetOs::MacOsArm64 => "JustDownIt-V2-1.1.0-macos-arm64.dmg",
        TargetOs::MacOsX64 => "JustDownIt-V2-1.1.0-macos-x64.dmg",
    };

    let base_c = base.clone();
    let sums_body = format!("{good_sha}  {asset_name}\n");
    let payload_c = good_payload.clone();

    let app = Router::new()
        .route(
            "/repos/longtygu/JustDownIt_V2_Rust/releases/latest",
            get(move || {
                let b = base_c.clone();
                async move {
                    Json(json!({
                        "tag_name": "v1.1.0",
                        "name": "JustDownIt V2 v1.1.0",
                        "body": "Cross-platform Rust release",
                        "html_url": "https://github.com/longtygu/JustDownIt_V2_Rust/releases/tag/v1.1.0",
                        "assets": [
                            {
                                "name": asset_name,
                                "browser_download_url": format!("{b}/dl/{asset_name}"),
                                "size": 36
                            },
                            {
                                "name": "SHA256SUMS.txt",
                                "browser_download_url": format!("{b}/dl/SHA256SUMS.txt"),
                                "size": 120
                            }
                        ]
                    }))
                }
            }),
        )
        .route(
            &format!("/dl/{asset_name}"),
            get(move || {
                let p = payload_c.clone();
                async move { p }
            }),
        )
        .route(
            "/dl/SHA256SUMS.txt",
            get(move || {
                let s = sums_body.clone();
                async move { s }
            }),
        );

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = tempfile::tempdir().unwrap();
    let updater = GitHubAppUpdater::with_api_base("1.0.0", dir.path().to_path_buf(), base);
    let info = updater.check_for_update().await.unwrap();
    assert!(info.is_update_available);
    assert_eq!(info.latest_version, "1.1.0");
    assert_eq!(info.expected_sha256.as_deref(), Some(good_sha.as_str()));

    // Downloading with matching SHA-256 succeeds.
    let downloaded = updater
        .download_and_verify(&info, dir.path())
        .await
        .unwrap();
    assert_eq!(std::fs::read(&downloaded).unwrap(), good_payload);

    // Tampered SHA-256 MUST fail cleanly and remove untrusted file.
    let mut tampered = info.clone();
    tampered.expected_sha256 = Some(bad_sha);
    let err = updater.download_and_verify(&tampered, dir.path()).await;
    assert!(err.is_err(), "SHA-256 mismatch must reject update artifact");
}
