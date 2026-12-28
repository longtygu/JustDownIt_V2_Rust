use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use chrono::{NaiveTime, Utc};
use jdi_core::automation::batch_expander::BatchUrlExpander;
use jdi_core::automation::categorization::CategorizationService;
use jdi_core::automation::post_processor::{PostProcessOptions, PostProcessor, ProcessRunner};
use jdi_core::automation::queue_manager::is_within_schedule_window;
use jdi_core::automation::site_rules::SiteRulesService;
use jdi_core::eco::clipboard::ClipboardUrlParser;
use jdi_core::eco::eco_power::EcoPowerService;
use jdi_core::media::parser::YtDlpParser;
use jdi_core::media::updater::{resolve_tool_download_urls, MediaToolUpdaterService, TargetOs};
use jdi_core::models::{
    AuthType, CategoryRule, CategoryRuleType, DownloadItem, DownloadPerformanceMode,
    DownloadProtocol, DownloadQueue, DownloadRequest, DownloadStatus, PortableSettings,
    PostCompletionAction, PowerSource, SiteRule,
};
use jdi_core::protocols::debrid::{is_safe_public_http_url, DebridService};
use jdi_core::protocols::ftp::FtpProtocolHandler;
use jdi_core::protocols::tls_impersonation::build_curl_stdin_config;
use jdi_core::torrent::engine::parse_magnet_info_hash;
use jdi_core::traits::{CategoryRuleRepository, PlatformPower};
use jdi_core::updates::github_updater::{parse_sha256_sums, AppUpdateInfo, GitHubAppUpdater};
use sha2::{Digest, Sha256};

struct NoopOkRunner;

#[async_trait::async_trait]
impl ProcessRunner for NoopOkRunner {
    async fn run(&self, _program: &str, _args: &[String]) -> jdi_core::Result<i32> {
        Ok(0)
    }
}

struct DummyPower;

impl PlatformPower for DummyPower {
    fn power_source(&self) -> PowerSource {
        PowerSource::Ac
    }
    fn set_eco_mode(&self, _enabled: bool) -> jdi_core::Result<()> {
        Ok(())
    }
    fn set_prevent_sleep(&self, _enabled: bool) -> jdi_core::Result<()> {
        Ok(())
    }
    fn is_fullscreen_app_active(&self) -> bool {
        false
    }
    fn execute_power_action(&self, _action: PostCompletionAction) -> jdi_core::Result<()> {
        Ok(())
    }
}

struct InMemRules(Vec<CategoryRule>);

#[async_trait::async_trait]
impl CategoryRuleRepository for InMemRules {
    async fn get_all(&self) -> jdi_core::Result<Vec<CategoryRule>> {
        Ok(self.0.clone())
    }
    async fn upsert(&self, _rule: &CategoryRule) -> jdi_core::Result<()> {
        Ok(())
    }
    async fn delete(&self, _id: &str) -> jdi_core::Result<()> {
        Ok(())
    }
}

fn make_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    let f = std::fs::File::create(path).unwrap();
    let mut zw = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zw.start_file(*name, opts).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap();
}

#[tokio::test]
async fn test_c1_ftps_refuses_plaintext_downgrade_and_never_sends_credentials() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    // Fake plaintext FTP server that rejects AUTH TLS (500) to verify client aborts BEFORE USER/PASS.
    let server_task = tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (stream, _) = listener.accept().await.unwrap();
        let (r, mut w) = stream.into_split();
        let _ = w.write_all(b"220 Fake Plaintext FTP\r\n").await;
        let mut lines = BufReader::new(r).lines();
        let mut saw_user_or_pass = false;
        while let Ok(Some(line)) = lines.next_line().await {
            let up = line.to_ascii_uppercase();
            if up.starts_with("USER ") || up.starts_with("PASS ") {
                saw_user_or_pass = true;
            }
            if up.starts_with("AUTH ") {
                let _ = w.write_all(b"500 AUTH TLS not supported\r\n").await;
            } else {
                let _ = w.write_all(b"500 nope\r\n").await;
            }
        }
        saw_user_or_pass
    });

    let url = format!("ftps://alice:topsecret@127.0.0.1:{port}/secret.zip");
    let res = FtpProtocolHandler::probe(&url).await;
    assert!(
        res.is_err(),
        "ftps:// must fail hard when AUTH TLS is rejected"
    );
    let saw_creds = server_task.await.unwrap();
    assert!(
        !saw_creds,
        "FTPS must NEVER transmit USER/PASS in plaintext"
    );
}

#[tokio::test]
async fn test_c4_and_i1_post_processor_preserves_source_and_cleans_bomb_staging() {
    let dir = tempfile::tempdir().unwrap();

    // C4: convert_media must NOT delete original when ffmpeg exits 0 without producing output.
    let src = dir.path().join("clip.mkv");
    std::fs::write(&src, b"original-video-bytes").unwrap();
    let now = Utc::now();
    let item = DownloadItem {
        id: "dl-c4".into(),
        url: "https://example.com/clip.mkv".into(),
        original_url: "https://example.com/clip.mkv".into(),
        filename: "clip.mkv".into(),
        save_directory: dir.path().to_string_lossy().into_owned(),
        final_path: src.to_string_lossy().into_owned(),
        temp_path: format!("{}.jdi.part", src.display()),
        protocol: DownloadProtocol::Http,
        status: DownloadStatus::Completed,
        category: "Video".into(),
        queue_id: "main".into(),
        total_bytes: 20,
        downloaded_bytes: 20,
        supports_ranges: true,
        etag: None,
        last_modified: None,
        mime_type: None,
        headers_json: None,
        cookies_json: None,
        auth_type: AuthType::None,
        auth_payload: None,
        proxy_json: None,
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
        started_at: Some(now),
        completed_at: Some(now),
        updated_at: now,
    };

    let pp = PostProcessor::with_hooks(Arc::new(NoopOkRunner), None, Some(PathBuf::from("ffmpeg")));
    let res = pp
        .execute(
            &item,
            &PostProcessOptions {
                auto_convert_media: true,
                auto_convert_video_format: Some("mp4".into()),
                auto_convert_overwrite_original: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!res.converted);
    assert!(
        src.exists(),
        "original source must be preserved if output missing"
    );

    // I1: Zip-Bomb rollback leaves ZERO partial files inside destination directory.
    let bomb_zip = dir.path().join("bomb_clean.zip");
    let zeros = vec![0u8; 2 * 1024 * 1024];
    make_zip(&bomb_zip, &[("good.txt", b"ok"), ("huge.bin", &zeros)]);
    let dest_dir = dir.path().join("bomb_out");
    let pp_strict = PostProcessor::with_limits(256 * 1024, 50.0);
    assert!(pp_strict
        .extract_archive_safely(&bomb_zip, &dest_dir)
        .await
        .is_err());
    let entries: Vec<_> = std::fs::read_dir(&dest_dir).unwrap().collect();
    assert!(
        entries.is_empty(),
        "dest_dir must contain zero partial bomb files"
    );
}

#[tokio::test]
async fn test_c5_media_tool_updater_verifies_sha256_and_rejects_tampered_binary() {
    let feed = resolve_tool_download_urls(TargetOs::current());
    let good_bin = b"fake-yt-dlp-binary-v1".to_vec();
    let good_sha = hex::encode(Sha256::digest(&good_bin));
    let asset = feed.yt_dlp_asset_name;

    let bin_c = good_bin.clone();
    let sums_good = format!("{good_sha}  {asset}\n");
    let app = Router::new()
        .route(
            &format!("/{asset}"),
            get(move || {
                let b = bin_c.clone();
                async move { b }
            }),
        )
        .route(
            "/SHA2-256SUMS",
            get(move || {
                let s = sums_good.clone();
                async move { s }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = tempfile::tempdir().unwrap();
    let updater = MediaToolUpdaterService::with_yt_dlp_base_override(
        dir.path().to_path_buf(),
        format!("http://127.0.0.1:{port}"),
    );
    let installed = updater.update_yt_dlp().await.unwrap();
    assert_eq!(std::fs::read(&installed).unwrap(), good_bin);

    // Tampered checksum server must reject install and clean temp file.
    let bad_app = Router::new()
        .route(&format!("/{asset}"), get(|| async { b"tampered".to_vec() }))
        .route(
            "/SHA2-256SUMS",
            get(move || async move { format!("{}  {asset}\n", "f".repeat(64)) }),
        );
    let bad_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bad_port = bad_listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(bad_listener, bad_app).await;
    });
    let dir2 = tempfile::tempdir().unwrap();
    let bad_updater = MediaToolUpdaterService::with_yt_dlp_base_override(
        dir2.path().to_path_buf(),
        format!("http://127.0.0.1:{bad_port}"),
    );
    assert!(bad_updater.update_yt_dlp().await.is_err());
    assert!(!bad_updater.yt_dlp_status().is_installed);
}

#[test]
fn test_c9_tls_impersonation_protocol_allowlist_and_control_char_rejection() {
    let mut headers = HashMap::new();
    headers.insert("Authorization".into(), "Bearer secret".into());
    let cfg = build_curl_stdin_config(
        "https://example.com/file.bin",
        std::path::Path::new("/tmp/f.part"),
        &headers,
        Some("sid=1"),
        None,
    )
    .unwrap();
    assert!(cfg.contains("proto = \"=http,https\""));
    assert!(cfg.contains("proto-redir = \"=http,https\""));
    assert!(
        !cfg.contains("\nlocation\n"),
        "must not auto-follow redirects with sensitive credentials"
    );

    // Non-HTTP scheme blocked.
    assert!(build_curl_stdin_config(
        "file:///etc/passwd",
        std::path::Path::new("/tmp/f.part"),
        &HashMap::new(),
        None,
        None,
    )
    .is_err());

    // Control char (`\t` / `\x1b`) blocked.
    assert!(build_curl_stdin_config(
        "https://example.com/file.bin",
        std::path::Path::new("/tmp/f.part"),
        &HashMap::new(),
        Some("sid=1\x1b[31m"),
        None,
    )
    .is_err());
}

#[tokio::test]
async fn test_c10_and_i5_debrid_ssrf_blocks_ipv6_loopback_private_and_handles_http_errors() {
    assert!(!is_safe_public_http_url("http://[::1]/secret"));
    assert!(!is_safe_public_http_url("http://127.0.0.2/secret"));
    assert!(!is_safe_public_http_url("http://10.0.0.1/admin"));
    assert!(!is_safe_public_http_url(
        "http://169.254.169.254/latest/meta-data/"
    ));
    assert!(!is_safe_public_http_url("file:///etc/passwd"));
    assert!(is_safe_public_http_url(
        "https://cdn.example.com/archive.zip"
    ));

    // I5: HTTP 502 HTML from AllDebrid returns is_valid = false instead of JSON parse error.
    let app = Router::new().route(
        "/v4/user",
        get(|| async { (StatusCode::BAD_GATEWAY, "<html>502 Bad Gateway</html>") }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let svc = DebridService::with_base_url_override(
        PortableSettings::default(),
        format!("http://127.0.0.1:{port}"),
    );
    let acct = svc.verify_account("AllDebrid", "key").await.unwrap();
    assert!(!acct.is_valid);
}

#[tokio::test]
async fn test_c11_github_updater_enforces_https_and_trusted_github_hosts() {
    let dir = tempfile::tempdir().unwrap();
    let prod_updater = GitHubAppUpdater::new("1.0.0", dir.path().to_path_buf());

    assert!(prod_updater
        .validate_release_url(
            "https://github.com/longtygu/JustDownIt_V2_Rust/releases/download/v1.1.0/a.zip"
        )
        .is_ok());
    assert!(prod_updater
        .validate_release_url(
            "http://github.com/longtygu/JustDownIt_V2_Rust/releases/download/v1.1.0/a.zip"
        )
        .is_err());
    assert!(prod_updater
        .validate_release_url("https://evil.attacker.com/JustDownIt.exe")
        .is_err());

    let bad_info = AppUpdateInfo {
        current_version: "1.0.0".into(),
        latest_version: "1.1.0".into(),
        is_update_available: true,
        release_title: "v1.1.0".into(),
        release_notes: String::new(),
        published_at: String::new(),
        release_page_url: String::new(),
        download_url: Some("https://evil.attacker.com/payload.zip".into()),
        asset_name: Some("payload.zip".into()),
        asset_size_bytes: 10,
        expected_sha256: Some("a".repeat(64)),
        status_message: String::new(),
    };
    assert!(prod_updater
        .download_and_verify(&bad_info, dir.path())
        .await
        .is_err());

    // Normalize `./` prefix in SHA256SUMS.txt.
    let sums = parse_sha256_sums(&format!("{}  ./JustDownIt.AppImage\n", "a".repeat(64)));
    assert!(sums.contains_key("JustDownIt.AppImage"));
}

#[tokio::test]
async fn test_i3_i7_i8_i9_i10_automation_torrent_clipboard_and_eco_hardening() {
    // I3: Magnet info hash rejects non-hex 40-char strings.
    assert!(
        parse_magnet_info_hash("magnet:?xt=urn:btih:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz")
            .is_err()
    );

    // I7: BatchUrlExpander bounds massive range without OOM and preserves case-sensitive query params.
    let bounded = BatchUrlExpander::expand_pattern("https://example.com/f_[1-999999999].bin", 5);
    assert_eq!(bounded.len(), 5);
    assert_eq!(bounded[4], "https://example.com/f_5.bin");

    let max_i64 = BatchUrlExpander::expand_pattern(
        "https://example.com/[9223372036854775806-9223372036854775807].bin",
        10,
    );
    assert_eq!(max_i64.len(), 2);

    let case_urls = BatchUrlExpander::parse_from_text(
        "https://Example.com/dl?v=AbC\nhttps://example.com/dl?v=abc\nhttps://EXAMPLE.COM/dl?v=AbC",
        10,
    );
    assert_eq!(case_urls.len(), 2);

    // I8: Overnight schedule window weekday mask (Friday-only 22:00 -> 06:00).
    let friday_only_overnight = DownloadQueue {
        id: "night".into(),
        name: "Night".into(),
        max_concurrent: 2,
        is_default: false,
        schedule_enabled: true,
        start_time: Some("22:00".into()),
        stop_time: Some("06:00".into()),
        days_mask: 1 << 5, // Friday only (Sun=0..Fri=5, Sat=6)
        post_action: PostCompletionAction::None,
        created_at: Utc::now(),
    };
    assert!(is_within_schedule_window(
        &friday_only_overnight,
        NaiveTime::from_hms_opt(23, 0, 0).unwrap(),
        5, // Fri 23:00 -> active
    ));
    assert!(is_within_schedule_window(
        &friday_only_overnight,
        NaiveTime::from_hms_opt(2, 0, 0).unwrap(),
        6, // Sat 02:00 -> continuation of Friday's overnight window -> active!
    ));
    assert!(!is_within_schedule_window(
        &friday_only_overnight,
        NaiveTime::from_hms_opt(2, 0, 0).unwrap(),
        5, // Fri 02:00 -> Thursday was NOT enabled -> inactive!
    ));

    // I9: CategorizationService RegexDomain matches host only (no path spoofing).
    let repo = Arc::new(InMemRules(vec![CategoryRule {
        id: "r1".into(),
        category_name: "GitHub".into(),
        rule_type: CategoryRuleType::RegexDomain,
        pattern: r"github\.com".into(),
        target_directory: "/gh".into(),
        priority: 100,
        is_enabled: true,
    }]));
    let cat_svc = CategorizationService::new(repo, None);
    let spoof = cat_svc
        .resolve(
            "payload.exe",
            "https://evil.com/github.com/payload.exe",
            std::path::Path::new("/dl"),
        )
        .await
        .unwrap();
    assert_ne!(spoof.category_name, "GitHub");

    // I9: SiteRulesService propagates `use_tls_impersonation`.
    let settings = PortableSettings {
        site_rules: vec![SiteRule {
            domain_pattern: "protected.example.com".into(),
            is_enabled: true,
            use_tls_impersonation: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let applied = SiteRulesService::new(settings).apply_rule(DownloadRequest {
        url: "https://protected.example.com/file.bin".into(),
        ..Default::default()
    });
    assert!(applied.use_tls_impersonation);

    // I10: ClipboardUrlParser preserves balanced parens, extracts reordered magnets, blocks 0.0.0.0/169.254.x.x.
    let clip = "Check (https://en.wikipedia.org/wiki/Rust_(programming_language)) and \
                magnet:?dn=Ubuntu&xt=urn:btih:0123456789abcdef0123456789abcdef01234567 \
                and http://0.0.0.0/bad http://169.254.169.254/meta";
    let extracted = ClipboardUrlParser::extract_urls(clip);
    assert_eq!(extracted.len(), 2);
    assert_eq!(
        extracted[0],
        "https://en.wikipedia.org/wiki/Rust_(programming_language)"
    );
    assert!(extracted[1].starts_with("magnet:?dn=Ubuntu&xt=urn:btih:"));

    // I10: EcoPowerService idle Auto mode does NOT force Turbo at 0 active downloads.
    let eco = EcoPowerService::new(Arc::new(DummyPower), PortableSettings::default());
    assert_eq!(
        eco.current_policy().effective_mode,
        DownloadPerformanceMode::Balance
    );

    // Minor: yt-dlp 100% summary line with `in 00:05 at ...` parses cleanly.
    let summary = "[download] 100% of 10.00MiB in 00:00:05 at 2.00MiB/s";
    let parsed = YtDlpParser::parse_progress_line(summary).expect("should parse 100% summary line");
    assert!((parsed.percent - 100.0).abs() < 0.01);

    // HostResolverService must enforce exact dot boundary (rejecting `evilmediafire.com`).
    use jdi_core::protocols::host_resolvers::HostResolverService;
    assert!(!HostResolverService::is_mediafire_host("evilmediafire.com"));
    assert!(HostResolverService::is_mediafire_host("mediafire.com"));
    assert!(HostResolverService::is_mediafire_host("www.mediafire.com"));
}
