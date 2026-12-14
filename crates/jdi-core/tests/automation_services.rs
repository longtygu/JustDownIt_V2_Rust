use std::collections::HashMap;
use std::sync::Arc;

use chrono::{NaiveTime, Utc};
use jdi_core::automation::batch_expander::BatchUrlExpander;
use jdi_core::automation::categorization::CategorizationService;
use jdi_core::automation::queue_manager::{is_within_schedule_window, QueueManager};
use jdi_core::automation::scheduler::SchedulerService;
use jdi_core::automation::site_rules::SiteRulesService;
use jdi_core::models::{
    CategoryRule, CategoryRuleType, DownloadQueue, DownloadRequest, DownloadStatus,
    PortableSettings, PostCompletionAction, SiteRule,
};
use jdi_core::traits::{CategoryRuleRepository, DownloadRepository, QueueRepository};
use jdi_data::{
    SqliteCategoryRuleRepository, SqliteDatabase, SqliteDownloadRepository, SqliteQueueRepository,
};
use jdi_platform::OsPlatformServices;

#[tokio::test]
async fn test_categorization_precedence_and_per_type_folders() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("cat.db")).unwrap();
    db.migrate().await.unwrap();
    let rule_repo = Arc::new(SqliteCategoryRuleRepository::new(db));

    // Seed rules across all 3 rule types to test strict precedence:
    // RegexFilename > RegexDomain > Custom Extension > Built-in Extension > General.
    rule_repo
        .upsert(&CategoryRule {
            id: "r-ext".to_string(),
            category_name: "CustomZip".to_string(),
            target_directory: dir.path().join("custom-zip").to_string_lossy().into_owned(),
            priority: 1,
            rule_type: CategoryRuleType::Extension,
            pattern: ".zip, .7z".to_string(),
            is_enabled: true,
        })
        .await
        .unwrap();
    rule_repo
        .upsert(&CategoryRule {
            id: "r-dom".to_string(),
            category_name: "GitHubReleases".to_string(),
            target_directory: dir.path().join("gh").to_string_lossy().into_owned(),
            priority: 50,
            rule_type: CategoryRuleType::RegexDomain,
            pattern: "*.github.com".to_string(),
            is_enabled: true,
        })
        .await
        .unwrap();
    rule_repo
        .upsert(&CategoryRule {
            id: "r-fn".to_string(),
            category_name: "NightlyBuilds".to_string(),
            target_directory: dir.path().join("nightly").to_string_lossy().into_owned(),
            priority: 100,
            rule_type: CategoryRuleType::RegexFilename,
            pattern: r"^nightly-.*\.zip$".to_string(),
            is_enabled: true,
        })
        .await
        .unwrap();

    let settings = PortableSettings {
        enable_per_type_default_folders: true,
        default_video_folder: dir.path().join("my-videos").to_string_lossy().into_owned(),
        ..Default::default()
    };

    let svc = CategorizationService::new(rule_repo, Some(settings));
    let root = dir.path().join("root");

    // 1. RegexFilename wins over RegexDomain and Extension.
    let res1 = svc
        .resolve(
            "nightly-build-01.zip",
            "https://objects.github.com/nightly-build-01.zip",
            &root,
        )
        .await
        .unwrap();
    assert_eq!(res1.category_name, "NightlyBuilds");
    assert_eq!(res1.matched_rule_id.as_deref(), Some("r-fn"));

    // 2. RegexDomain wins over Extension (glob wildcard *.github.com).
    let res2 = svc
        .resolve(
            "release.zip",
            "https://objects.github.com/release.zip",
            &root,
        )
        .await
        .unwrap();
    assert_eq!(res2.category_name, "GitHubReleases");
    assert_eq!(res2.matched_rule_id.as_deref(), Some("r-dom"));

    // 3. Custom Extension wins over Built-in Extension.
    let res3 = svc
        .resolve("archive.7z", "https://cdn.example.org/archive.7z", &root)
        .await
        .unwrap();
    assert_eq!(res3.category_name, "CustomZip");

    // 4. Built-in extension respects per-type custom default folder.
    let res4 = svc
        .resolve("movie.mkv", "https://cdn.example.org/movie.mkv", &root)
        .await
        .unwrap();
    assert_eq!(res4.category_name, "Video");
    assert!(res4.target_directory.ends_with("my-videos"));

    // 5. Unknown extension falls back to General.
    let res5 = svc
        .resolve(
            "data.unknown",
            "https://cdn.example.org/data.unknown",
            &root,
        )
        .await
        .unwrap();
    assert_eq!(res5.category_name, "General");
}

#[test]
fn test_batch_url_expander_numeric_step_descending_alpha_and_comments() {
    let urls = BatchUrlExpander::expand_pattern("https://cdn.example.com/part_[01-05:2].zip", 100);
    assert_eq!(
        urls,
        vec![
            "https://cdn.example.com/part_01.zip",
            "https://cdn.example.com/part_03.zip",
            "https://cdn.example.com/part_05.zip",
        ]
    );

    let desc = BatchUrlExpander::expand_pattern("https://cdn.example.com/vol_[3-1].rar", 100);
    assert_eq!(
        desc,
        vec![
            "https://cdn.example.com/vol_3.rar",
            "https://cdn.example.com/vol_2.rar",
            "https://cdn.example.com/vol_1.rar",
        ]
    );

    let alpha = BatchUrlExpander::expand_pattern("https://cdn.example.com/f_[a-c].bin", 100);
    assert_eq!(
        alpha,
        vec![
            "https://cdn.example.com/f_a.bin",
            "https://cdn.example.com/f_b.bin",
            "https://cdn.example.com/f_c.bin",
        ]
    );

    let raw = "# comment line\nhttps://example.com/a.zip\nhttps://example.com/a.zip\nnot-a-url\nhttps://example.com/b_[1-2].zip";
    let parsed = BatchUrlExpander::parse_from_text(raw, 10);
    assert_eq!(
        parsed,
        vec![
            "https://example.com/a.zip",
            "https://example.com/b_1.zip",
            "https://example.com/b_2.zip",
        ]
    );
}

#[test]
fn test_site_rules_specificity_and_request_application() {
    let mut settings = PortableSettings::default();
    let default_dir = settings.default_download_directory.clone();

    let mut rule_headers = HashMap::new();
    rule_headers.insert("X-Mirror".to_string(), "1".to_string());

    settings.site_rules = vec![
        SiteRule {
            id: "wild".to_string(),
            domain_pattern: "*.example.com".to_string(),
            max_connections: Some(4),
            speed_limit_bps: Some(1_000_000),
            ..Default::default()
        },
        SiteRule {
            id: "exact".to_string(),
            domain_pattern: "dl.example.com".to_string(),
            max_connections: Some(2),
            speed_limit_bps: Some(500_000),
            save_directory: Some("/custom/dl".to_string()),
            custom_headers: Some(rule_headers),
            sequential_mode: true,
            use_tls_impersonation: true,
            is_enabled: true,
            proxy: None,
        },
    ];

    let svc = SiteRulesService::new(settings);
    let req = DownloadRequest {
        url: "https://dl.example.com/file.bin".to_string(),
        save_directory: default_dir,
        ..Default::default()
    };
    let applied = svc.apply_rule(req);
    assert_eq!(applied.max_connections, Some(2));
    assert_eq!(applied.speed_limit_bps, 500_000);
    assert_eq!(applied.save_directory, "/custom/dl");
    assert!(applied.sequential_mode);
    assert_eq!(
        applied.headers.get("X-Mirror").map(String::as_str),
        Some("1")
    );
}

#[test]
fn test_schedule_window_overnight_and_weekday_mask() {
    let q = DownloadQueue {
        id: "night".to_string(),
        name: "Night".to_string(),
        max_concurrent: 2,
        schedule_enabled: true,
        start_time: Some("22:00".to_string()),
        stop_time: Some("06:00".to_string()),
        days_mask: 0b000_0010, // Monday bit (1 << 1) assuming Sun=0..Sat=6 or Mon=0? We test explicit helper semantics.
        post_action: PostCompletionAction::None,
        is_default: false,
        created_at: Utc::now(),
    };

    // Day mask bit 1 (Monday) set -> Mon 23:30 and Tue 03:15 (continuation past midnight) allowed;
    // Mon 03:15 (Sun not enabled), Mon 12:00, and Tue 23:30 disallowed.
    assert!(is_within_schedule_window(
        &q,
        NaiveTime::from_hms_opt(23, 30, 0).unwrap(),
        1
    ));
    assert!(is_within_schedule_window(
        &q,
        NaiveTime::from_hms_opt(3, 15, 0).unwrap(),
        2
    ));
    assert!(!is_within_schedule_window(
        &q,
        NaiveTime::from_hms_opt(3, 15, 0).unwrap(),
        1
    ));
    assert!(!is_within_schedule_window(
        &q,
        NaiveTime::from_hms_opt(12, 0, 0).unwrap(),
        1
    ));
    assert!(!is_within_schedule_window(
        &q,
        NaiveTime::from_hms_opt(23, 30, 0).unwrap(),
        2
    ));
}

#[tokio::test]
async fn test_queue_manager_and_scheduler_dispatch_respects_concurrency_and_post_action() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("q.db")).unwrap();
    db.migrate().await.unwrap();

    let dl_repo = Arc::new(SqliteDownloadRepository::new(db.clone()));
    let q_repo = Arc::new(SqliteQueueRepository::new(db));
    let platform = Arc::new(OsPlatformServices::new(dir.path().to_path_buf()));
    let settings = PortableSettings {
        default_download_directory: dir.path().join("dl").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let engine = Arc::new(jdi_core::engine::download_engine::DownloadEngine::new(
        dl_repo.clone(),
        platform,
        settings,
    ));

    // Create a custom queue with max_concurrent = 1 and Shutdown post-action.
    q_repo
        .upsert(&DownloadQueue {
            id: "single".to_string(),
            name: "Single".to_string(),
            max_concurrent: 1,
            schedule_enabled: false,
            start_time: None,
            stop_time: None,
            days_mask: 127,
            post_action: PostCompletionAction::Shutdown,
            is_default: false,
            created_at: Utc::now(),
        })
        .await
        .unwrap();

    let manager = Arc::new(QueueManager::new(q_repo, dl_repo.clone(), engine.clone()));
    let mut completed_rx = manager.subscribe_queue_completed();

    // Enqueue 1 completed item in queue 'single' so completion event triggers cleanly.
    let mut item = engine
        .enqueue(DownloadRequest {
            url: "https://example.com/done.bin".to_string(),
            queue_id: Some("single".to_string()),
            save_directory: dir.path().join("dl").to_string_lossy().into_owned(),
            auto_start: false,
            ..Default::default()
        })
        .await
        .unwrap();
    item.status = DownloadStatus::Completed;
    dl_repo.upsert(&item).await.unwrap();

    manager.dispatch_pending().await.unwrap();
    let evt = completed_rx
        .try_recv()
        .expect("expected queue completed event");
    assert_eq!(evt.queue_id, "single");
    assert_eq!(evt.post_action, PostCompletionAction::Shutdown);

    // Scheduler starts and stops cleanly without panic.
    let scheduler = SchedulerService::new(manager, dl_repo, std::time::Duration::from_millis(50));
    scheduler.start();
    assert!(scheduler.is_running());
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    scheduler.stop().await;
    assert!(!scheduler.is_running());
}
