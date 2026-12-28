use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::engine::hash_verifier::HashVerifier;
use jdi_core::engine::preview_server::HttpPartPreviewServer;
use jdi_core::engine::remote_zip::RemoteZipService;
use jdi_core::models::{DownloadRequest, DownloadStatus, HashAlgorithmType, PortableSettings};
use jdi_core::protocols::mirror_pool::MirrorPool;
use jdi_core::traits::DownloadRepository;
use jdi_data::{SqliteDatabase, SqliteDownloadRepository};
use jdi_platform::OsPlatformServices;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

#[derive(Clone)]
struct ServerState {
    payload: Arc<Mutex<Vec<u8>>>,
    zip_payload: Arc<Vec<u8>>,
    active_limited: Arc<AtomicUsize>,
    expire_old_url: Arc<AtomicBool>,
    slow_delay_ms: Arc<AtomicUsize>,
    redirect_target: Arc<Mutex<String>>,
    captured_headers: Arc<Mutex<Vec<HashMap<String, String>>>>,
}

fn parse_range(headers: &HeaderMap, total: usize) -> Option<(usize, usize)> {
    let raw = headers.get(header::RANGE)?.to_str().ok()?;
    let spec = raw.strip_prefix("bytes=")?;
    let (s, e) = spec.split_once('-')?;
    let start: usize = s.parse().ok()?;
    let end: usize = if e.is_empty() {
        total.saturating_sub(1)
    } else {
        e.parse::<usize>().ok()?.min(total.saturating_sub(1))
    };
    (start <= end && start < total).then_some((start, end))
}

fn serve_bytes(data: &[u8], headers: &HeaderMap, etag: &str, filename: &str) -> Response {
    let total = data.len();
    if let Some((start, end)) = parse_range(headers, total) {
        let slice = data[start..=end].to_vec();
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, slice.len())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{total}"),
            )
            .header(header::ETAG, etag)
            .header(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            )
            .body(Body::from(slice))
            .unwrap()
    } else {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, total)
            .header(header::ETAG, etag)
            .header(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            )
            .body(Body::from(data.to_vec()))
            .unwrap()
    }
}

async fn handle_file(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let data = state.payload.lock().clone();
    serve_bytes(&data, &headers, "\"etag-static\"", "payload.bin")
}

async fn handle_slow(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let delay = state.slow_delay_ms.load(Ordering::Relaxed);
    if delay > 0 {
        tokio::time::sleep(Duration::from_millis(delay as u64)).await;
    }
    let data = state.payload.lock().clone();
    serve_bytes(&data, &headers, "\"etag-same\"", "slow.bin")
}

async fn handle_limited(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let prev = state.active_limited.fetch_add(1, Ordering::SeqCst);
    if prev >= 2 {
        state.active_limited.fetch_sub(1, Ordering::SeqCst);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    tokio::time::sleep(Duration::from_millis(40)).await;
    let data = state.payload.lock().clone();
    let resp = serve_bytes(&data, &headers, "\"etag-lim\"", "limited.bin");
    state.active_limited.fetch_sub(1, Ordering::SeqCst);
    resp
}

async fn handle_expired(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    if state.expire_old_url.load(Ordering::SeqCst) {
        return StatusCode::FORBIDDEN.into_response();
    }
    tokio::time::sleep(Duration::from_millis(60)).await;
    let data = state.payload.lock().clone();
    serve_bytes(&data, &headers, "\"etag-exp\"", "expiring.bin")
}

async fn handle_redirect(State(state): State<ServerState>) -> Response {
    let target = state.redirect_target.lock().clone();
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, target)
        .body(Body::empty())
        .unwrap()
}

async fn handle_target_capture(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let mut map = HashMap::new();
    for (k, v) in &headers {
        if let Ok(s) = v.to_str() {
            map.insert(k.as_str().to_ascii_lowercase(), s.to_string());
        }
    }
    state.captured_headers.lock().push(map);
    let data = state.payload.lock().clone();
    serve_bytes(&data, &headers, "\"etag-target\"", "target.bin")
}

async fn handle_zip(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_bytes(&state.zip_payload, &headers, "\"etag-zip\"", "archive.zip")
}

fn build_test_zip() -> (Vec<u8>, Vec<u8>) {
    // Minimal valid ZIP with 2 entries: alpha.txt (stored) and beta.bin (deflated).
    let entry1_name = b"docs/alpha.txt";
    let entry1_data = b"Hello Remote ZIP Stored Entry!".to_vec();
    let entry2_name = b"bin/beta.bin";
    let entry2_data: Vec<u8> = (0..8192).map(|i| (i % 199) as u8).collect();

    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&entry2_data).unwrap();
    let entry2_compressed = enc.finish().unwrap();

    let crc1 = crc32fast::hash(&entry1_data);
    let crc2 = crc32fast::hash(&entry2_data);

    let mut out = Vec::new();

    // Local header 1 (stored, method 0)
    let off1 = out.len() as u32;
    out.extend_from_slice(&0x04034b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&crc1.to_le_bytes());
    out.extend_from_slice(&(entry1_data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry1_data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry1_name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(entry1_name);
    out.extend_from_slice(&entry1_data);

    // Local header 2 (deflate, method 8)
    let off2 = out.len() as u32;
    out.extend_from_slice(&0x04034b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&crc2.to_le_bytes());
    out.extend_from_slice(&(entry2_compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry2_data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry2_name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(entry2_name);
    out.extend_from_slice(&entry2_compressed);

    // Central directory
    let cd_offset = out.len() as u32;
    for (name, method, crc, comp_len, uncomp_len, local_off) in [
        (
            entry1_name.as_slice(),
            0u16,
            crc1,
            entry1_data.len() as u32,
            entry1_data.len() as u32,
            off1,
        ),
        (
            entry2_name.as_slice(),
            8u16,
            crc2,
            entry2_compressed.len() as u32,
            entry2_data.len() as u32,
            off2,
        ),
    ] {
        out.extend_from_slice(&0x02014b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&local_off.to_le_bytes());
        out.extend_from_slice(name);
    }
    let cd_size = (out.len() as u32) - cd_offset;

    // EOCD
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    (out, entry2_data)
}

async fn spawn_test_server(payload: Vec<u8>) -> (String, ServerState) {
    let (zip_bytes, _) = build_test_zip();
    let state = ServerState {
        payload: Arc::new(Mutex::new(payload)),
        zip_payload: Arc::new(zip_bytes),
        active_limited: Arc::new(AtomicUsize::new(0)),
        expire_old_url: Arc::new(AtomicBool::new(false)),
        slow_delay_ms: Arc::new(AtomicUsize::new(0)),
        redirect_target: Arc::new(Mutex::new(String::new())),
        captured_headers: Arc::new(Mutex::new(Vec::new())),
    };

    let app = Router::new()
        .route("/payload.bin", get(handle_file).head(handle_file))
        .route("/slow.bin", get(handle_slow).head(handle_slow))
        .route("/limited.bin", get(handle_limited).head(handle_limited))
        .route("/expired.bin", get(handle_expired).head(handle_expired))
        .route("/fresh.bin", get(handle_file).head(handle_file))
        .route(
            "/secret-redirect",
            get(handle_redirect).head(handle_redirect),
        )
        .route(
            "/target.bin",
            get(handle_target_capture).head(handle_target_capture),
        )
        .route("/archive.zip", get(handle_zip).head(handle_zip))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{}", addr.port()), state)
}

async fn setup_engine(
    dir: &std::path::Path,
) -> (Arc<DownloadEngine>, Arc<SqliteDownloadRepository>) {
    let db = SqliteDatabase::open(&dir.join("justdownit.db")).unwrap();
    db.migrate().await.unwrap();
    let repo = Arc::new(SqliteDownloadRepository::new(db));
    let platform = Arc::new(OsPlatformServices::new(dir.to_path_buf()));
    let settings = PortableSettings {
        default_download_directory: dir.join("downloads").to_string_lossy().into_owned(),
        default_max_connections: 8,
        chunk_checkpoint_interval_ms: 100,
        enable_resume_overlap_verification: true,
        ..Default::default()
    };
    let engine = Arc::new(DownloadEngine::new(repo.clone(), platform, settings));
    engine.initialize().await.unwrap();
    (engine, repo)
}

async fn wait_terminal(repo: &SqliteDownloadRepository, id: &str) -> DownloadStatus {
    for _ in 0..200 {
        let item = repo.get_by_id(id).await.unwrap().unwrap();
        if matches!(
            item.status,
            DownloadStatus::Completed | DownloadStatus::Failed | DownloadStatus::Canceled
        ) {
            return item.status;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("download {id} did not reach terminal state in time");
}

#[tokio::test]
async fn test_adaptive_multi_segment_download_and_sha256_match() {
    let payload: Vec<u8> = (0..(4 * 1024 * 1024))
        .map(|i| ((i * 31) % 256) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let (base_url, _) = spawn_test_server(payload).await;

    let dir = tempfile::tempdir().unwrap();
    let (engine, repo) = setup_engine(dir.path()).await;

    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{base_url}/payload.bin"),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(8),
            auto_start: true,
            ..Default::default()
        })
        .await
        .unwrap();

    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Completed);

    let final_item = repo.get_by_id(&item.id).await.unwrap().unwrap();
    let actual_sha = HashVerifier::compute(
        std::path::Path::new(&final_item.final_path),
        HashAlgorithmType::Sha256,
    )
    .await
    .unwrap();
    assert_eq!(actual_sha, expected_sha);
}

#[tokio::test]
async fn test_strict_host_limit_conn_learns_cap_without_failing() {
    let payload: Vec<u8> = (0..(2 * 1024 * 1024))
        .map(|i| ((i * 17) % 256) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let (base_url, _) = spawn_test_server(payload).await;

    let dir = tempfile::tempdir().unwrap();
    let (engine, repo) = setup_engine(dir.path()).await;

    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{base_url}/limited.bin"),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(8),
            auto_start: true,
            ..Default::default()
        })
        .await
        .unwrap();

    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Completed);

    let final_item = repo.get_by_id(&item.id).await.unwrap().unwrap();
    let actual_sha = HashVerifier::compute(
        std::path::Path::new(&final_item.final_path),
        HashAlgorithmType::Sha256,
    )
    .await
    .unwrap();
    assert_eq!(actual_sha, expected_sha);
}

#[tokio::test]
async fn test_pause_resume_with_64b_overlap_and_detects_silent_mutation() {
    let payload: Vec<u8> = (0..(2 * 1024 * 1024))
        .map(|i| ((i * 13) % 256) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let (base_url, state) = spawn_test_server(payload.clone()).await;
    state.slow_delay_ms.store(120, Ordering::Relaxed);

    let dir = tempfile::tempdir().unwrap();
    let (engine, repo) = setup_engine(dir.path()).await;

    // Case 1: Clean pause and resume on unchanged server file.
    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{base_url}/slow.bin"),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(2),
            auto_start: true,
            ..Default::default()
        })
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(220)).await;
    engine.pause(&item.id).await.unwrap();
    state.slow_delay_ms.store(0, Ordering::Relaxed);
    engine.resume(&item.id).await.unwrap();

    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Completed);
    let final_item = repo.get_by_id(&item.id).await.unwrap().unwrap();
    assert_eq!(
        HashVerifier::compute(
            std::path::Path::new(&final_item.final_path),
            HashAlgorithmType::Sha256
        )
        .await
        .unwrap(),
        expected_sha
    );

    // Case 2: Silent remote mutation without ETag change -> 64B overlap check must fail safely.
    let item2 = engine
        .enqueue(DownloadRequest {
            url: format!("{base_url}/slow.bin"),
            filename: Some("mutated.bin".to_string()),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(1),
            auto_start: false,
            ..Default::default()
        })
        .await
        .unwrap();

    // Pre-seed a partial file + chunk checkpoint at offset 65536 matching original payload.
    let dl_dir = dir.path().join("downloads");
    tokio::fs::create_dir_all(&dl_dir).await.unwrap();
    let part_path = std::path::PathBuf::from(&item2.temp_path);
    tokio::fs::write(&part_path, &payload[..65536])
        .await
        .unwrap();
    let mut paused_item = repo.get_by_id(&item2.id).await.unwrap().unwrap();
    paused_item.total_bytes = payload.len() as i64;
    paused_item.downloaded_bytes = 65536;
    paused_item.supports_ranges = true;
    paused_item.status = DownloadStatus::Paused;
    repo.upsert(&paused_item).await.unwrap();
    repo.save_chunks(
        &item2.id,
        &[jdi_core::models::DownloadChunk {
            download_id: item2.id.clone(),
            chunk_index: 0,
            start_offset: 0,
            end_offset: (payload.len() - 1) as i64,
            current_offset: 65536,
            state: jdi_core::models::ChunkState::Pending,
            updated_at: chrono::Utc::now(),
        }],
    )
    .await
    .unwrap();

    // Silently mutate bytes inside the overlap window [65472..65536] without changing ETag!
    {
        let mut locked = state.payload.lock();
        for b in &mut locked[65472..65536] {
            *b ^= 0xFF;
        }
    }

    engine.resume(&item2.id).await.unwrap();
    let status2 = wait_terminal(&repo, &item2.id).await;
    assert_eq!(status2, DownloadStatus::Failed);
    let failed_item = repo.get_by_id(&item2.id).await.unwrap().unwrap();
    let err_msg = failed_item.error_message.unwrap_or_default().to_lowercase();
    assert!(
        err_msg.contains("changed") || err_msg.contains("overlap"),
        "unexpected error message: {err_msg}"
    );
}

#[tokio::test]
async fn test_cross_origin_redirect_and_mirror_strip_credentials() {
    let payload: Vec<u8> = (0..(256 * 1024)).map(|i| (i % 251) as u8).collect();
    let (url1, state1) = spawn_test_server(payload.clone()).await;
    let (url2, state2) = spawn_test_server(payload.clone()).await;

    *state1.redirect_target.lock() = format!("{url2}/target.bin");

    let dir = tempfile::tempdir().unwrap();
    let (engine, repo) = setup_engine(dir.path()).await;

    let mut headers = HashMap::new();
    headers.insert("Authorization".to_string(), "Bearer top-secret".to_string());
    headers.insert(
        "Referer".to_string(),
        "https://private.example/".to_string(),
    );

    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{url1}/secret-redirect"),
            filename: Some("redirected.bin".to_string()),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            headers: headers.clone(),
            cookies: Some("session=secret-cookie".to_string()),
            max_connections: Some(2),
            auto_start: true,
            ..Default::default()
        })
        .await
        .unwrap();

    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Completed);

    let captured = state2.captured_headers.lock().clone();
    assert!(!captured.is_empty());
    for h in &captured {
        assert!(
            !h.contains_key("authorization"),
            "Authorization leaked across origin!"
        );
        assert!(!h.contains_key("cookie"), "Cookie leaked across origin!");
        assert!(!h.contains_key("referer"), "Referer leaked across origin!");
    }

    // Also verify MirrorPool strips credentials when validating cross-origin mirror.
    state2.captured_headers.lock().clear();
    let pool = MirrorPool::verify_same_bytes(
        &format!("{url1}/payload.bin"),
        &[format!("{url2}/target.bin")],
        payload.len() as u64,
        &headers,
        Some("session=secret-cookie"),
    )
    .await
    .unwrap();
    assert_eq!(pool.healthy_mirrors().len(), 2);
    for h in state2.captured_headers.lock().iter() {
        assert!(!h.contains_key("authorization"));
        assert!(!h.contains_key("cookie"));
        assert!(!h.contains_key("referer"));
    }
}

#[tokio::test]
async fn test_refresh_address_resumes_expired_403_download() {
    let payload: Vec<u8> = (0..(1024 * 1024)).map(|i| ((i * 7) % 256) as u8).collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let (base_url, state) = spawn_test_server(payload.clone()).await;

    let dir = tempfile::tempdir().unwrap();
    let (engine, repo) = setup_engine(dir.path()).await;

    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{base_url}/expired.bin"),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(1),
            auto_start: false,
            ..Default::default()
        })
        .await
        .unwrap();

    // Seed partial checkpoint at 128 KiB, then expire the old URL with 403.
    let dl_dir = dir.path().join("downloads");
    tokio::fs::create_dir_all(&dl_dir).await.unwrap();
    tokio::fs::write(&item.temp_path, &payload[..131072])
        .await
        .unwrap();
    let mut paused = repo.get_by_id(&item.id).await.unwrap().unwrap();
    paused.total_bytes = payload.len() as i64;
    paused.downloaded_bytes = 131072;
    paused.supports_ranges = true;
    paused.status = DownloadStatus::Failed;
    repo.upsert(&paused).await.unwrap();
    repo.save_chunks(
        &item.id,
        &[jdi_core::models::DownloadChunk {
            download_id: item.id.clone(),
            chunk_index: 0,
            start_offset: 0,
            end_offset: (payload.len() - 1) as i64,
            current_offset: 131072,
            state: jdi_core::models::ChunkState::Pending,
            updated_at: chrono::Utc::now(),
        }],
    )
    .await
    .unwrap();

    state.expire_old_url.store(true, Ordering::SeqCst);

    // Refresh address to fresh URL and resume!
    engine
        .refresh_url(&item.id, format!("{base_url}/fresh.bin"), None, None)
        .await
        .unwrap();
    engine.resume(&item.id).await.unwrap();

    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Completed);
    let final_item = repo.get_by_id(&item.id).await.unwrap().unwrap();
    assert_eq!(
        HashVerifier::compute(
            std::path::Path::new(&final_item.final_path),
            HashAlgorithmType::Sha256
        )
        .await
        .unwrap(),
        expected_sha
    );
}

#[tokio::test]
async fn test_remote_zip_lists_and_extracts_single_entry_with_crc32() {
    let (_, expected_beta) = build_test_zip();
    let (base_url, _) = spawn_test_server(vec![0u8; 16]).await;

    let service = RemoteZipService::new();
    let zip_url = format!("{base_url}/archive.zip");
    let entries = service
        .list_entries(&zip_url, &HashMap::new())
        .await
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "docs/alpha.txt");
    assert_eq!(entries[1].name, "bin/beta.bin");

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("beta.bin");
    service
        .extract_entry(&zip_url, &entries[1], &out_path, &HashMap::new())
        .await
        .unwrap();

    let actual = tokio::fs::read(&out_path).await.unwrap();
    assert_eq!(actual, expected_beta);
}

#[tokio::test]
async fn test_preview_server_requires_token_and_serves_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let part_path = dir.path().join("video.mp4.jdi.part");
    let data: Vec<u8> = (0..4096).map(|i| (i % 256) as u8).collect();
    tokio::fs::write(&part_path, &data).await.unwrap();

    let handle = HttpPartPreviewServer::start(part_path, data.len() as u64)
        .await
        .unwrap();

    let client = reqwest::Client::new();

    // Missing token -> 403
    let base_no_token = handle.url().split('?').next().unwrap();
    let resp_forbidden = client.get(base_no_token).send().await.unwrap();
    assert_eq!(resp_forbidden.status(), StatusCode::FORBIDDEN);

    // Valid token + Range -> 206 with exact bytes
    let resp_ok = client
        .get(handle.url())
        .header(header::RANGE, "bytes=100-199")
        .send()
        .await
        .unwrap();
    assert_eq!(resp_ok.status(), StatusCode::PARTIAL_CONTENT);
    let body = resp_ok.bytes().await.unwrap();
    assert_eq!(body.as_ref(), &data[100..=199]);

    handle.shutdown().await;
}

#[tokio::test]
async fn test_resume_rejects_etag_mismatch_and_200_ok_on_partial_range() {
    let payload: Vec<u8> = (0..(512 * 1024)).map(|i| (i % 251) as u8).collect();
    let (base_url, _) = spawn_test_server(payload.clone()).await;

    let dir = tempfile::tempdir().unwrap();
    let (engine, repo) = setup_engine(dir.path()).await;

    // Seed a paused download whose stored ETag differs from the server's "\"etag-static\"",
    // with chunk 0 completed and chunk 1 starting at its exact start_offset (overlap == 0).
    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{base_url}/payload.bin"),
            filename: Some("etag-mismatch.bin".to_string()),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(1),
            auto_start: false,
            ..Default::default()
        })
        .await
        .unwrap();

    let dl_dir = dir.path().join("downloads");
    tokio::fs::create_dir_all(&dl_dir).await.unwrap();
    tokio::fs::write(&item.temp_path, &payload).await.unwrap();

    let mut paused = repo.get_by_id(&item.id).await.unwrap().unwrap();
    paused.total_bytes = payload.len() as i64;
    paused.downloaded_bytes = 262_144;
    paused.supports_ranges = true;
    paused.etag = Some("\"etag-old-version\"".to_string());
    paused.status = DownloadStatus::Paused;
    repo.upsert(&paused).await.unwrap();
    repo.save_chunks(
        &item.id,
        &[
            jdi_core::models::DownloadChunk {
                download_id: item.id.clone(),
                chunk_index: 0,
                start_offset: 0,
                end_offset: 262_143,
                current_offset: 262_144,
                state: jdi_core::models::ChunkState::Completed,
                updated_at: chrono::Utc::now(),
            },
            jdi_core::models::DownloadChunk {
                download_id: item.id.clone(),
                chunk_index: 1,
                start_offset: 262_144,
                end_offset: (payload.len() - 1) as i64,
                current_offset: 262_144,
                state: jdi_core::models::ChunkState::Pending,
                updated_at: chrono::Utc::now(),
            },
        ],
    )
    .await
    .unwrap();

    engine.resume(&item.id).await.unwrap();
    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Failed);
    let err = repo
        .get_by_id(&item.id)
        .await
        .unwrap()
        .unwrap()
        .error_message
        .unwrap_or_default()
        .to_lowercase();
    assert!(
        err.contains("changed") || err.contains("etag"),
        "expected ETag mismatch error, got: {err}"
    );
}

#[tokio::test]
async fn test_remote_zip_rejects_oversized_zip_bomb_entry() {
    let (base_url, _) = spawn_test_server(vec![0u8; 16]).await;
    let service = RemoteZipService::new();
    let bomb_entry = jdi_core::engine::remote_zip::RemoteZipEntry {
        name: "bomb.bin".to_string(),
        compression_method: 8,
        crc32: 0,
        compressed_size: 1024,
        uncompressed_size: u64::MAX,
        local_header_offset: 0,
        is_directory: false,
    };
    let dir = tempfile::tempdir().unwrap();
    let res = service
        .extract_entry(
            &format!("{base_url}/archive.zip"),
            &bomb_entry,
            &dir.path().join("bomb.bin"),
            &HashMap::new(),
        )
        .await;
    assert!(
        res.is_err(),
        "oversized remote ZIP entry must be rejected safely"
    );
}

#[tokio::test]
async fn test_work_stealing_large_buffer_and_multi_mirror_sha256_match() {
    let payload: Vec<u8> = (0..(6 * 1024 * 1024))
        .map(|i| ((i * 29 + 7) % 256) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let (url1, _) = spawn_test_server(payload.clone()).await;
    let (url2, _) = spawn_test_server(payload).await;

    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("justdownit.db")).unwrap();
    db.migrate().await.unwrap();
    let repo = Arc::new(SqliteDownloadRepository::new(db));
    let platform = Arc::new(OsPlatformServices::new(dir.path().to_path_buf()));
    let settings = PortableSettings {
        default_download_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
        default_max_connections: 6,
        buffer_flush_size_ac_bytes: 4 * 1024 * 1024, // 4 MiB flush buffer triggers Critical #4 race if unclamped
        chunk_checkpoint_interval_ms: 100,
        ..Default::default()
    };
    let engine = Arc::new(DownloadEngine::new(repo.clone(), platform, settings));
    engine.initialize().await.unwrap();

    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{url1}/payload.bin"),
            mirror_urls: vec![format!("{url2}/payload.bin")],
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(6),
            auto_start: true,
            ..Default::default()
        })
        .await
        .unwrap();

    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Completed);
    let final_item = repo.get_by_id(&item.id).await.unwrap().unwrap();
    let actual_sha = HashVerifier::compute(
        std::path::Path::new(&final_item.final_path),
        HashAlgorithmType::Sha256,
    )
    .await
    .unwrap();
    assert_eq!(actual_sha, expected_sha);
}

#[tokio::test]
async fn test_five_performance_modes_distinct_engine_policies_and_parallel_chunks() {
    use jdi_core::models::DownloadPerformanceMode;

    let payload: Vec<u8> = (0..(6 * 1024 * 1024))
        .map(|i| ((i * 53 + 11) % 256) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let (base_url, _) = spawn_test_server(payload).await;

    let dir = tempfile::tempdir().unwrap();
    let (engine, repo) = setup_engine(dir.path()).await;

    // Attach deterministic AC power service so test is independent of host laptop battery/fullscreen state.
    struct TestAcPower;
    impl jdi_core::traits::PlatformPower for TestAcPower {
        fn set_eco_mode(&self, _enable: bool) -> jdi_core::Result<()> {
            Ok(())
        }
        fn set_prevent_sleep(&self, _enable: bool) -> jdi_core::Result<()> {
            Ok(())
        }
        fn power_source(&self) -> jdi_core::models::PowerSource {
            jdi_core::models::PowerSource::Ac
        }
        fn is_fullscreen_app_active(&self) -> bool {
            false
        }
        fn execute_power_action(
            &self,
            _action: jdi_core::models::PostCompletionAction,
        ) -> jdi_core::Result<()> {
            Ok(())
        }
    }
    let eco_svc = Arc::new(jdi_core::eco::eco_power::EcoPowerService::new(
        Arc::new(TestAcPower),
        PortableSettings::default(),
    ));
    engine.set_eco_power(eco_svc);

    // Verify all 5 performance modes yield genuinely distinct runtime policies on a 100 MB file.
    let big_file: i64 = 100 * 1024 * 1024;
    let mut cfg = PortableSettings {
        default_max_connections: 16,
        ..Default::default()
    };

    cfg.apply_performance_mode(DownloadPerformanceMode::Eco);
    engine.update_settings(cfg.clone());
    let eco = engine.effective_policy_for(16, big_file, 1);

    cfg.apply_performance_mode(DownloadPerformanceMode::Balance);
    engine.update_settings(cfg.clone());
    let bal = engine.effective_policy_for(16, big_file, 1);

    cfg.apply_performance_mode(DownloadPerformanceMode::Turbo);
    engine.update_settings(cfg.clone());
    let turbo = engine.effective_policy_for(16, big_file, 1);

    cfg.apply_performance_mode(DownloadPerformanceMode::Heavy24x7);
    engine.update_settings(cfg.clone());
    let heavy = engine.effective_policy_for(16, big_file, 1);

    assert!(eco.max_connections < bal.max_connections);
    assert!(bal.max_connections < turbo.max_connections);
    assert_eq!(turbo.max_connections, 48);
    assert_eq!(turbo.flush_buffer_bytes, 1024 * 1024);
    assert_eq!(eco.flush_buffer_bytes, 4 * 1024 * 1024);
    assert_eq!(heavy.max_concurrent_files, 2);
    assert!(heavy.max_retries >= 15);
    assert!(heavy.read_timeout_secs >= 30);
    assert!(heavy.prevent_sleep);
    assert!(heavy.auto_reconnect);

    // Verify Auto adapts based on queue size (>=20 -> Heavy24x7).
    cfg.apply_performance_mode(DownloadPerformanceMode::Auto);
    engine.update_settings(cfg.clone());
    let auto_heavy = engine.effective_policy_for(16, 10 * 1024 * 1024, 25);
    assert_eq!(
        auto_heavy.effective_mode,
        DownloadPerformanceMode::Heavy24x7
    );

    // Run a real 6 MB download in Balance mode and verify multiple parallel chunks were created.
    cfg.apply_performance_mode(DownloadPerformanceMode::Balance);
    cfg.default_download_directory = dir.path().join("downloads").to_string_lossy().into_owned();
    engine.update_settings(cfg);
    let item = engine
        .enqueue(DownloadRequest {
            url: format!("{base_url}/payload.bin"),
            save_directory: dir.path().join("downloads").to_string_lossy().into_owned(),
            max_connections: Some(8),
            auto_start: true,
            ..Default::default()
        })
        .await
        .unwrap();

    let status = wait_terminal(&repo, &item.id).await;
    assert_eq!(status, DownloadStatus::Completed);
    let saved_chunks = repo.get_chunks(&item.id).await.unwrap();
    assert!(
        saved_chunks.len() >= 4,
        "expected >= 4 pre-split parallel segments, got {}",
        saved_chunks.len()
    );
    let final_item = repo.get_by_id(&item.id).await.unwrap().unwrap();
    let actual_sha = HashVerifier::compute(
        std::path::Path::new(&final_item.final_path),
        HashAlgorithmType::Sha256,
    )
    .await
    .unwrap();
    assert_eq!(actual_sha, expected_sha);
}
