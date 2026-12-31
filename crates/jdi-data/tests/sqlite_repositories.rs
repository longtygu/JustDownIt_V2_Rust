use std::sync::Arc;

use chrono::Utc;
use jdi_core::models::{
    AuthType, CategoryRule, CategoryRuleType, ChunkState, DownloadChunk, DownloadItem,
    DownloadProtocol, DownloadStatus,
};
use jdi_core::traits::{
    CategoryRuleRepository, DownloadRepository, QueueRepository, SettingsRepository,
};
use jdi_data::{
    SqliteCategoryRuleRepository, SqliteDatabase, SqliteDownloadRepository, SqliteQueueRepository,
    SqliteSettingsRepository,
};

fn sample_download(id: &str) -> DownloadItem {
    let now = Utc::now();
    DownloadItem {
        id: id.to_string(),
        url: "https://cdn.example.com/archive.bin".to_string(),
        original_url: "https://cdn.example.com/archive.bin".to_string(),
        filename: "archive.bin".to_string(),
        save_directory: "/downloads".to_string(),
        final_path: "/downloads/archive.bin".to_string(),
        temp_path: "/downloads/archive.bin.jdi.part".to_string(),
        protocol: DownloadProtocol::Http,
        status: DownloadStatus::Queued,
        category: "Archives".to_string(),
        queue_id: "main".to_string(),
        total_bytes: 10_485_760,
        downloaded_bytes: 0,
        supports_ranges: true,
        etag: Some("\"v1\"".to_string()),
        last_modified: Some("Wed, 21 Oct 2025 07:28:00 GMT".to_string()),
        mime_type: Some("application/octet-stream".to_string()),
        headers_json: None,
        cookies_json: None,
        auth_type: AuthType::None,
        auth_payload: None,
        proxy_json: None,
        max_connections: 16,
        speed_limit_bps: 0,
        expected_hash_algo: None,
        expected_hash_value: None,
        actual_hash_value: None,
        hash_verified: None,
        media_format_id: None,
        torrent_info_hash: None,
        torrent_selected_files_json: None,
        share_ratio_limit: None,
        upload_limit_bps: 0,
        mirror_urls_json: Some(r#"["https://m2.example.com/archive.bin"]"#.to_string()),
        sequential_mode: true,
        error_message: None,
        retry_count: 0,
        created_at: now,
        started_at: None,
        completed_at: None,
        updated_at: now,
    }
}

#[tokio::test]
async fn test_migrations_apply_idempotently_and_seed_default_queues() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("justdownit.db");

    let db = SqliteDatabase::open(&db_path).unwrap();
    db.migrate().await.unwrap();
    // Idempotent second run must succeed cleanly.
    db.migrate().await.unwrap();

    let queues = SqliteQueueRepository::new(db.clone())
        .get_all()
        .await
        .unwrap();
    assert_eq!(queues.len(), 2);
    let main = queues.iter().find(|q| q.id == "main").unwrap();
    assert_eq!(main.max_concurrent, 4);
    assert!(main.is_default);
    let night = queues.iter().find(|q| q.id == "night").unwrap();
    assert_eq!(night.max_concurrent, 2);
    assert!(night.schedule_enabled);
    assert_eq!(night.start_time.as_deref(), Some("00:00"));
    assert_eq!(night.stop_time.as_deref(), Some("06:00"));

    // Verify migrations 1 & 2 recorded and WAL mode enabled.
    let applied = db.applied_migrations().await.unwrap();
    assert_eq!(applied, vec![1, 2]);
    assert_eq!(db.journal_mode().await.unwrap().to_lowercase(), "wal");
}

#[tokio::test]
async fn test_v027_schema_roundtrip_downloads_chunks_logs() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("justdownit.db")).unwrap();
    db.migrate().await.unwrap();

    let dl_repo = SqliteDownloadRepository::new(db.clone());
    let rule_repo = SqliteCategoryRuleRepository::new(db.clone());
    let settings_repo = SqliteSettingsRepository::new(db.clone());

    let item = sample_download("dl-001");
    dl_repo.upsert(&item).await.unwrap();

    let fetched = dl_repo.get_by_id("dl-001").await.unwrap().unwrap();
    assert_eq!(fetched.filename, "archive.bin");
    assert!(fetched.sequential_mode);
    assert_eq!(
        fetched.mirror_urls_json.as_deref(),
        Some(r#"["https://m2.example.com/archive.bin"]"#)
    );

    let chunks = vec![
        DownloadChunk {
            download_id: "dl-001".to_string(),
            chunk_index: 0,
            start_offset: 0,
            end_offset: 5_242_879,
            current_offset: 1_048_576,
            state: ChunkState::Active,
            updated_at: Utc::now(),
        },
        DownloadChunk {
            download_id: "dl-001".to_string(),
            chunk_index: 1,
            start_offset: 5_242_880,
            end_offset: 10_485_759,
            current_offset: 5_242_880,
            state: ChunkState::Pending,
            updated_at: Utc::now(),
        },
    ];
    dl_repo.save_chunks("dl-001", &chunks).await.unwrap();
    let loaded_chunks = dl_repo.get_chunks("dl-001").await.unwrap();
    assert_eq!(loaded_chunks.len(), 2);
    assert_eq!(loaded_chunks[0].current_offset, 1_048_576);

    dl_repo
        .append_log("dl-001", "Info", "Started download")
        .await
        .unwrap();
    let logs = dl_repo.get_logs("dl-001", 50).await.unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].message, "Started download");

    let rule = CategoryRule {
        id: "cat-1".to_string(),
        category_name: "Archives".to_string(),
        target_directory: "/downloads/archives".to_string(),
        priority: 10,
        rule_type: CategoryRuleType::Extension,
        pattern: ".zip,.7z".to_string(),
        is_enabled: true,
    };
    rule_repo.upsert(&rule).await.unwrap();
    assert_eq!(rule_repo.get_all().await.unwrap().len(), 1);

    settings_repo.set("theme", "Dark").await.unwrap();
    assert_eq!(
        settings_repo.get("theme").await.unwrap().as_deref(),
        Some("Dark")
    );

    // Cascade delete must clear chunks and logs cleanly.
    dl_repo.delete("dl-001").await.unwrap();
    assert!(dl_repo.get_by_id("dl-001").await.unwrap().is_none());
    assert!(dl_repo.get_chunks("dl-001").await.unwrap().is_empty());
    assert!(dl_repo.get_logs("dl-001", 50).await.unwrap().is_empty());
}

#[tokio::test]
async fn test_concurrent_writers_survive_sqlite_busy() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("justdownit.db")).unwrap();
    db.migrate().await.unwrap();

    let repo = Arc::new(SqliteDownloadRepository::new(db));
    for i in 0..8 {
        repo.upsert(&sample_download(&format!("dl-c-{i}")))
            .await
            .unwrap();
    }

    let mut handles = Vec::new();
    for i in 0..8 {
        let repo = Arc::clone(&repo);
        handles.push(tokio::spawn(async move {
            let id = format!("dl-c-{i}");
            for step in 1..=15 {
                repo.update_progress(&id, step * 65_536, DownloadStatus::Downloading)
                    .await
                    .unwrap();
                repo.append_log(&id, "Debug", &format!("tick {step}"))
                    .await
                    .unwrap();
            }
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    for i in 0..8 {
        let id = format!("dl-c-{i}");
        let item = repo.get_by_id(&id).await.unwrap().unwrap();
        assert_eq!(item.downloaded_bytes, 15 * 65_536);
        assert_eq!(repo.get_logs(&id, 50).await.unwrap().len(), 15);
    }
}

#[tokio::test]
async fn test_wal_checkpoint_and_log_pruning() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("justdownit.db")).unwrap();
    db.migrate().await.unwrap();

    let repo = SqliteDownloadRepository::new(db);
    repo.upsert(&sample_download("dl-log")).await.unwrap();
    for i in 0..25 {
        repo.append_log("dl-log", "Info", &format!("entry {i}"))
            .await
            .unwrap();
    }

    let pruned = repo.prune_old_logs(10).await.unwrap();
    assert_eq!(pruned, 15);
    assert_eq!(repo.get_logs("dl-log", 100).await.unwrap().len(), 10);
    repo.checkpoint_wal().await.unwrap();
}

#[tokio::test]
async fn test_repository_protects_credentials_at_rest_and_guards_terminal_status() {
    struct PrefixProtector;
    impl jdi_core::traits::SecretProtector for PrefixProtector {
        fn is_protected(&self, value: &str) -> bool {
            value.starts_with("enc:v1:")
        }
        fn protect(&self, plaintext: &str) -> jdi_core::Result<String> {
            if plaintext.is_empty() || self.is_protected(plaintext) {
                return Ok(plaintext.to_string());
            }
            Ok(format!("enc:v1:{plaintext}"))
        }
        fn unprotect(&self, stored: &str) -> jdi_core::Result<Option<String>> {
            Ok(Some(
                stored.strip_prefix("enc:v1:").unwrap_or(stored).to_string(),
            ))
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("secure.db");
    let db = SqliteDatabase::open(&db_path).unwrap();
    db.migrate().await.unwrap();

    let repo = SqliteDownloadRepository::with_secrets(db.clone(), Arc::new(PrefixProtector));
    let mut item = sample_download("dl-sec");
    item.headers_json = Some(r#"{"Authorization":"Bearer top-secret-jwt"}"#.to_string());
    item.cookies_json = Some("session=secret".to_string());
    item.auth_payload = Some("user:pass".to_string());
    item.proxy_json = Some(r#"{"proxyType":1,"host":"127.0.0.1","port":8080}"#.to_string());
    item.status = DownloadStatus::Completed;
    repo.upsert(&item).await.unwrap();

    // Raw DB row must store encrypted ciphertext, not plaintext, including headers_json.
    let (raw_headers, raw_cookie): (String, String) = db
        .execute_with_retry(|conn| {
            conn.query_row(
                "SELECT headers_json, cookies_json FROM downloads WHERE id = 'dl-sec';",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .await
        .unwrap();
    assert_eq!(
        raw_headers,
        r#"enc:v1:{"Authorization":"Bearer top-secret-jwt"}"#
    );
    assert_eq!(raw_cookie, "enc:v1:session=secret");

    // Repository load decrypts seamlessly.
    let loaded = repo.get_by_id("dl-sec").await.unwrap().unwrap();
    assert_eq!(
        loaded.headers_json.as_deref(),
        Some(r#"{"Authorization":"Bearer top-secret-jwt"}"#)
    );
    assert_eq!(loaded.cookies_json.as_deref(), Some("session=secret"));
    assert_eq!(loaded.auth_payload.as_deref(), Some("user:pass"));

    // Late progress update must NEVER overwrite terminal Completed status back to Downloading.
    repo.update_progress("dl-sec", 123, DownloadStatus::Downloading)
        .await
        .unwrap();
    let after = repo.get_by_id("dl-sec").await.unwrap().unwrap();
    assert_eq!(after.status, DownloadStatus::Completed);

    // Late checkpointer progress update must ALSO NEVER overwrite Paused back to Downloading.
    let mut paused = sample_download("dl-paused");
    paused.status = DownloadStatus::Paused;
    paused.downloaded_bytes = 500;
    repo.upsert(&paused).await.unwrap();
    repo.update_progress("dl-paused", 550, DownloadStatus::Downloading)
        .await
        .unwrap();
    let after_paused = repo.get_by_id("dl-paused").await.unwrap().unwrap();
    assert_eq!(after_paused.status, DownloadStatus::Paused);
    assert_eq!(after_paused.downloaded_bytes, 500);
}

#[tokio::test]
async fn test_get_all_summaries_omits_secrets_while_get_by_id_decrypts() {
    use jdi_core::traits::SecretProtector;

    struct PrefixProtector;
    impl SecretProtector for PrefixProtector {
        fn is_protected(&self, value: &str) -> bool {
            value.starts_with("enc:")
        }
        fn protect(&self, plaintext: &str) -> jdi_core::Result<String> {
            Ok(format!("enc:{plaintext}"))
        }
        fn unprotect(&self, stored: &str) -> jdi_core::Result<Option<String>> {
            Ok(Some(
                stored.strip_prefix("enc:").unwrap_or(stored).to_string(),
            ))
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("summary_test.db")).unwrap();
    db.migrate().await.unwrap();
    let repo = SqliteDownloadRepository::with_secrets(db.clone(), Arc::new(PrefixProtector));

    let now = Utc::now();
    let item = DownloadItem {
        id: "dl_secret_1".to_string(),
        url: "https://example.com/private.bin".to_string(),
        original_url: "https://example.com/private.bin".to_string(),
        filename: "private.bin".to_string(),
        save_directory: dir.path().to_string_lossy().into_owned(),
        final_path: dir
            .path()
            .join("private.bin")
            .to_string_lossy()
            .into_owned(),
        temp_path: dir
            .path()
            .join("private.bin.jdi.part")
            .to_string_lossy()
            .into_owned(),
        protocol: DownloadProtocol::Http,
        status: DownloadStatus::Queued,
        category: "General".to_string(),
        queue_id: "main".to_string(),
        total_bytes: 1000,
        downloaded_bytes: 0,
        supports_ranges: true,
        etag: None,
        last_modified: None,
        mime_type: None,
        headers_json: Some(r#"{"Authorization":"Bearer secret"}"#.to_string()),
        cookies_json: Some("sid=supersecret".to_string()),
        auth_type: AuthType::Bearer,
        auth_payload: Some("token123".to_string()),
        proxy_json: Some(r#"{"host":"127.0.0.1","port":8080}"#.to_string()),
        max_connections: 4,
        speed_limit_bps: 0,
        expected_hash_algo: None,
        expected_hash_value: None,
        actual_hash_value: None,
        hash_verified: None,
        media_format_id: None,
        torrent_info_hash: None,
        torrent_selected_files_json: None,
        share_ratio_limit: None,
        upload_limit_bps: 0,
        mirror_urls_json: None,
        sequential_mode: false,
        error_message: None,
        retry_count: 0,
        created_at: now,
        started_at: None,
        completed_at: None,
        updated_at: now,
    };
    repo.upsert(&item).await.unwrap();

    // Summary listing omits secret fields without calling unprotect().
    let summaries = repo.get_all_summaries().await.unwrap();
    assert_eq!(summaries.len(), 1);
    assert!(summaries[0].headers_json.is_none());
    assert!(summaries[0].cookies_json.is_none());
    assert!(summaries[0].auth_payload.is_none());
    assert!(summaries[0].proxy_json.is_none());
    assert_eq!(summaries[0].filename, "private.bin");

    // Full get_by_id still decrypts secrets cleanly.
    let loaded = repo.get_by_id("dl_secret_1").await.unwrap().unwrap();
    assert_eq!(loaded.cookies_json.as_deref(), Some("sid=supersecret"));
    assert_eq!(loaded.auth_payload.as_deref(), Some("token123"));

    // Concurrent reads reuse the bounded SQLite connection pool cleanly.
    let mut handles = Vec::new();
    for _ in 0..8 {
        let r = repo.clone();
        handles.push(tokio::spawn(async move { r.get_all_summaries().await }));
    }
    for h in handles {
        assert_eq!(h.await.unwrap().unwrap().len(), 1);
    }
}
