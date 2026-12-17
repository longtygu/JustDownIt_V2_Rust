use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use chrono::Utc;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::engine::hash_verifier::HashVerifier;
use jdi_core::media::updater::TargetOs;
use jdi_core::models::{
    ChunkState, DownloadChunk, DownloadRequest, DownloadStatus, HashAlgorithmType, PortableSettings,
};
use jdi_core::traits::DownloadRepository;
use jdi_core::updates::github_updater::{parse_sha256_sums, select_release_asset, ReleaseAsset};
use jdi_data::{SqliteDatabase, SqliteDownloadRepository};
use jdi_platform::OsPlatformServices;
use sha2::{Digest, Sha256};

async fn serve_range(State(payload): State<Arc<Vec<u8>>>, headers: HeaderMap) -> Response {
    let total = payload.len();
    if let Some(range) = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("bytes="))
    {
        if let Some((s, e)) = range.split_once('-') {
            let start = s.parse::<usize>().unwrap_or(0);
            let end = e.parse::<usize>().unwrap_or(total - 1).min(total - 1);
            if start <= end && start < total {
                return (
                    StatusCode::PARTIAL_CONTENT,
                    [
                        (header::ACCEPT_RANGES, "bytes".to_string()),
                        (header::ETAG, "\"chaos-etag-v1\"".to_string()),
                        (
                            header::CONTENT_RANGE,
                            format!("bytes {start}-{end}/{total}"),
                        ),
                        (header::CONTENT_LENGTH, (end - start + 1).to_string()),
                    ],
                    payload[start..=end].to_vec(),
                )
                    .into_response();
            }
        }
    }

    (
        StatusCode::OK,
        [
            (header::ACCEPT_RANGES, "bytes".to_string()),
            (header::ETAG, "\"chaos-etag-v1\"".to_string()),
            (header::CONTENT_LENGTH, total.to_string()),
        ],
        (*payload).clone(),
    )
        .into_response()
}

/// Chaos test: simulates an abrupt process crash mid-download (SQLite left in `Downloading`
/// with partially written `.jdi.part` + active chunk checkpoints), restarts a brand-new
/// `DownloadEngine` instance, verifies `initialize()` recovers `Downloading -> Paused`,
/// resumes with 64-byte overlap verification, and confirms byte-exact SHA-256 completion.
#[tokio::test]
async fn test_chaos_abrupt_crash_recovery_resumes_with_exact_sha256() {
    let payload: Vec<u8> = (0..(2 * 1024 * 1024))
        .map(|i| ((i * 37 + 13) % 256) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));

    let app = Router::new()
        .route("/chaos.bin", get(serve_range).head(serve_range))
        .with_state(Arc::new(payload.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("justdownit.db");
    let dl_dir = dir.path().join("downloads");
    tokio::fs::create_dir_all(&dl_dir).await.unwrap();

    // --- Process Instance #1: seeds an in-flight download, then "crashes" mid-transfer ---
    let task_id = {
        let db = SqliteDatabase::open(&db_path).unwrap();
        db.migrate().await.unwrap();
        let repo = Arc::new(SqliteDownloadRepository::new(db));
        let platform = Arc::new(OsPlatformServices::new(dir.path().to_path_buf()));
        let settings = PortableSettings {
            default_download_directory: dl_dir.to_string_lossy().into_owned(),
            default_max_connections: 4,
            enable_resume_overlap_verification: true,
            ..Default::default()
        };
        let engine = Arc::new(DownloadEngine::new(repo.clone(), platform, settings));
        engine.initialize().await.unwrap();

        let item = engine
            .enqueue(DownloadRequest {
                url: format!("http://127.0.0.1:{port}/chaos.bin"),
                filename: Some("chaos.bin".into()),
                save_directory: dl_dir.to_string_lossy().into_owned(),
                max_connections: Some(4),
                auto_start: false,
                ..Default::default()
            })
            .await
            .unwrap();

        // Simulate partially written sparse `.jdi.part` (first 768 KiB written, rest zeroed).
        let mut partial = vec![0u8; payload.len()];
        partial[..768 * 1024].copy_from_slice(&payload[..768 * 1024]);
        tokio::fs::write(&item.temp_path, &partial).await.unwrap();

        let mut crashed = repo.get_by_id(&item.id).await.unwrap().unwrap();
        crashed.status = DownloadStatus::Downloading; // Left dirty by abrupt crash!
        crashed.total_bytes = payload.len() as i64;
        crashed.downloaded_bytes = 768 * 1024;
        crashed.supports_ranges = true;
        crashed.etag = Some("\"chaos-etag-v1\"".into());
        repo.upsert(&crashed).await.unwrap();

        repo.save_chunks(
            &item.id,
            &[
                DownloadChunk {
                    download_id: item.id.clone(),
                    chunk_index: 0,
                    start_offset: 0,
                    end_offset: 1024 * 1024 - 1,
                    current_offset: 768 * 1024, // Partial chunk -> triggers 64B overlap check!
                    state: ChunkState::Active,
                    updated_at: Utc::now(),
                },
                DownloadChunk {
                    download_id: item.id.clone(),
                    chunk_index: 1,
                    start_offset: 1024 * 1024,
                    end_offset: (payload.len() - 1) as i64,
                    current_offset: 1024 * 1024,
                    state: ChunkState::Pending,
                    updated_at: Utc::now(),
                },
            ],
        )
        .await
        .unwrap();

        item.id
    };

    // --- Process Instance #2: cold restart from SQLite + `.jdi.part` ---
    let db2 = SqliteDatabase::open(&db_path).unwrap();
    db2.migrate().await.unwrap();
    let repo2 = Arc::new(SqliteDownloadRepository::new(db2));
    let platform2 = Arc::new(OsPlatformServices::new(dir.path().to_path_buf()));
    let settings2 = PortableSettings {
        default_download_directory: dl_dir.to_string_lossy().into_owned(),
        default_max_connections: 4,
        enable_resume_overlap_verification: true,
        ..Default::default()
    };
    let engine2 = Arc::new(DownloadEngine::new(repo2.clone(), platform2, settings2));
    engine2.initialize().await.unwrap();

    // Crash recovery MUST have transitioned dirty `Downloading` -> `Paused`.
    let recovered = repo2.get_by_id(&task_id).await.unwrap().unwrap();
    assert_eq!(recovered.status, DownloadStatus::Paused);

    // Resume and verify byte-exact completion.
    engine2.resume(&task_id).await.unwrap();
    let mut final_status = DownloadStatus::Paused;
    for _ in 0..80 {
        let cur = repo2.get_by_id(&task_id).await.unwrap().unwrap();
        if matches!(
            cur.status,
            DownloadStatus::Completed | DownloadStatus::Failed | DownloadStatus::Canceled
        ) {
            final_status = cur.status;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(final_status, DownloadStatus::Completed);

    let done = repo2.get_by_id(&task_id).await.unwrap().unwrap();
    let actual_sha = HashVerifier::compute(Path::new(&done.final_path), HashAlgorithmType::Sha256)
        .await
        .unwrap();
    assert_eq!(actual_sha, expected_sha);
}

/// Verifies all Phase 5 release artifact names match `GitHubAppUpdater::select_release_asset`
/// and `SHA256SUMS.txt` parsing across all 4 release targets.
#[test]
fn test_phase5_release_asset_naming_and_checksum_manifest_contract() {
    let ver = env!("CARGO_PKG_VERSION");
    let names = [
        format!("JustDownIt_v2_v{ver}_Win_x64-Setup.exe"),
        format!("JustDownIt_v2_v{ver}_Win_x64-Portable.zip"),
        format!("JustDownIt_v2_v{ver}_Ubuntu_x64.deb"),
        format!("JustDownIt_v2_v{ver}_Linux_x64.AppImage"),
        format!("JustDownIt_v2_v{ver}_Linux_x64-Portable.tar.gz"),
        format!("JustDownIt_v2_v{ver}_macOS_AppleSilicon_arm64.dmg"),
        format!("JustDownIt_v2_v{ver}_macOS_Intel_x64.dmg"),
    ];
    let assets: Vec<ReleaseAsset> = names
        .iter()
        .map(|n| ReleaseAsset {
            name: n.clone(),
            download_url: format!(
                "https://github.com/longtygu/JustDownIt_V2_Rust/releases/download/v{ver}/{n}"
            ),
            size_bytes: 1024,
        })
        .collect();

    assert!(select_release_asset(&assets, TargetOs::WindowsX64, true)
        .unwrap()
        .name
        .ends_with("Win_x64-Setup.exe"));
    assert!(select_release_asset(&assets, TargetOs::WindowsX64, false)
        .unwrap()
        .name
        .ends_with("Win_x64-Portable.zip"));
    assert!(select_release_asset(&assets, TargetOs::LinuxX64, true)
        .unwrap()
        .name
        .ends_with("Ubuntu_x64.deb"));
    assert!(select_release_asset(&assets, TargetOs::MacOsArm64, false)
        .unwrap()
        .name
        .ends_with("macOS_AppleSilicon_arm64.dmg"));
    assert!(select_release_asset(&assets, TargetOs::MacOsX64, false)
        .unwrap()
        .name
        .ends_with("macOS_Intel_x64.dmg"));

    let sums_raw = names
        .iter()
        .map(|n| format!("{}  {n}", "a".repeat(64)))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed = parse_sha256_sums(&sums_raw);
    assert_eq!(parsed.len(), names.len());
    for n in &names {
        assert!(parsed.contains_key(n));
    }
}

/// Regression test: local `.torrent` file paths (both Windows and POSIX style) must be
/// accepted by `DownloadEngine::enqueue` as `DownloadProtocol::Torrent` rather than failing
/// `Url::parse`.
#[tokio::test]
async fn test_local_torrent_file_path_enqueues_as_torrent_protocol() {
    use jdi_core::models::DownloadProtocol;

    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("torrent_enqueue.db")).unwrap();
    db.migrate().await.unwrap();
    let repo = Arc::new(SqliteDownloadRepository::new(db));
    let platform = Arc::new(OsPlatformServices::new(dir.path().to_path_buf()));
    let dl_dir = dir.path().join("downloads");
    tokio::fs::create_dir_all(&dl_dir).await.unwrap();

    let torrent_file = dir.path().join("ubuntu-24.04.iso.torrent");
    tokio::fs::write(&torrent_file, b"d8:announce0:e")
        .await
        .unwrap();

    let engine = Arc::new(DownloadEngine::new(
        repo,
        platform,
        PortableSettings::default(),
    ));
    let item = engine
        .enqueue(DownloadRequest {
            url: torrent_file.to_string_lossy().into_owned(),
            save_directory: dl_dir.to_string_lossy().into_owned(),
            auto_start: false,
            ..Default::default()
        })
        .await
        .unwrap();

    assert_eq!(item.protocol, DownloadProtocol::Torrent);
    assert_eq!(item.filename, "ubuntu-24.04.iso.torrent");
}
