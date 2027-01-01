use std::time::Duration;

use jdi_core::media::parser::YtDlpParser;
use jdi_core::media::updater::{resolve_tool_download_urls, MediaToolUpdaterService, TargetOs};
use jdi_core::media::yt_dlp::{
    build_yt_dlp_args, write_ephemeral_cookie_file, YtDlpDownloadRequest,
};

#[test]
fn test_yt_dlp_parser_parses_info_json_and_progress_lines() {
    let json = r#"{
        "title": "Sample 4K Demo",
        "uploader": "Longtygu",
        "duration": 185.5,
        "thumbnail": "https://img.example.com/thumb.jpg",
        "subtitles": { "en": [], "vi": [] },
        "formats": [
            { "format_id": "sb0", "ext": "mhtml", "vcodec": "none", "acodec": "none" },
            { "format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "filesize": 3145728, "format_note": "medium" },
            { "format_id": "137", "ext": "mp4", "width": 1920, "height": 1080, "fps": 60.0, "vcodec": "avc1", "acodec": "none", "filesize": 52428800 },
            { "format_id": "313", "ext": "webm", "width": 3840, "height": 2160, "fps": 60.0, "dynamic_range": "HDR10", "vcodec": "vp9", "acodec": "none", "filesize_approx": 150000000 }
        ]
    }"#;

    let info = YtDlpParser::parse_info_json(json, "https://www.youtube.com/watch?v=demo").unwrap();
    assert_eq!(info.title, "Sample 4K Demo");
    assert_eq!(info.uploader.as_deref(), Some("Longtygu"));
    assert_eq!(info.duration, Some(Duration::from_secs_f64(185.5)));
    assert_eq!(info.subtitles.len(), 2);
    // mhtml skipped; sorted by height desc (2160p -> 1080p -> audio).
    assert_eq!(info.formats.len(), 3);
    assert_eq!(info.formats[0].format_id, "313");
    assert!(info.formats[0].display_label.contains("2160p"));
    assert!(info.formats[0].display_label.contains("HDR10"));
    assert_eq!(info.formats[1].format_id, "137");
    assert_eq!(info.formats[2].format_id, "140");

    let prog = YtDlpParser::parse_progress_line(
        "[download]  42.5% of ~100.00MiB at  12.50MiB/s ETA 00:05",
    )
    .expect("progress line must parse");
    assert!((prog.percent - 42.5).abs() < 0.01);
    assert!(prog.total_bytes > 100_000_000);
    assert!(prog.speed_bps > 12_000_000.0);
    assert_eq!(prog.eta, Some(Duration::from_secs(5)));
}

#[test]
fn test_yt_dlp_args_never_expose_raw_cookies_and_ephemeral_cookie_file_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let cookie_file = write_ephemeral_cookie_file(
        dir.path(),
        "https://www.youtube.com/watch?v=abc",
        "SID=topsecret123; HSID=xyz",
    )
    .unwrap();
    assert!(cookie_file.path().exists());
    let content = std::fs::read_to_string(cookie_file.path()).unwrap();
    assert!(content.contains("# Netscape HTTP Cookie File"));
    assert!(content.contains("topsecret123"));

    let args = build_yt_dlp_args(&YtDlpDownloadRequest {
        url: "https://www.youtube.com/watch?v=abc".to_string(),
        format_id: "bestvideo+bestaudio/best".to_string(),
        output_template: dir
            .path()
            .join("%(title)s.%(ext)s")
            .to_string_lossy()
            .into_owned(),
        ffmpeg_location: Some(dir.path().join("ffmpeg")),
        cookie_file: Some(cookie_file.path().to_path_buf()),
        referer: Some("https://www.youtube.com/".to_string()),
        user_agent: None,
        ..Default::default()
    });

    // Raw cookie secret MUST NOT appear anywhere in CLI arguments!
    for arg in &args {
        assert!(
            !arg.contains("topsecret123"),
            "cookie leaked into argv: {arg}"
        );
    }
    assert!(args.iter().any(|a| a == "--cookies"));

    let path_copy = cookie_file.path().to_path_buf();
    drop(cookie_file);
    assert!(
        !path_copy.exists(),
        "ephemeral cookie file must be deleted on drop"
    );
}

#[test]
fn test_media_tool_updater_resolves_all_3_os_feeds_and_status() {
    let win = resolve_tool_download_urls(TargetOs::WindowsX64);
    assert!(win.yt_dlp_url.ends_with("yt-dlp.exe"));
    assert!(win.ffmpeg_url.unwrap().contains("win64"));

    let linux = resolve_tool_download_urls(TargetOs::LinuxX64);
    assert!(linux.yt_dlp_url.ends_with("yt-dlp_linux"));
    assert!(linux.ffmpeg_url.unwrap().contains("linux64"));

    let mac_arm = resolve_tool_download_urls(TargetOs::MacOsArm64);
    assert!(mac_arm.yt_dlp_url.ends_with("yt-dlp_macos"));
    assert!(mac_arm.ffmpeg_url.is_some());

    let dir = tempfile::tempdir().unwrap();
    let updater = MediaToolUpdaterService::new(dir.path().to_path_buf());
    let status = updater.yt_dlp_status();
    assert!(!status.is_installed);
}

#[test]
fn test_yt_dlp_parser_hls_space_after_tilde_and_unknown_speed() {
    let hls_line = "[download]  18.4% of ~ 1.42GiB at  8.50MiB/s ETA 02:15";
    let p1 = YtDlpParser::parse_progress_line(hls_line).expect("HLS line with space after ~");
    assert!((p1.percent - 18.4).abs() < 0.01);
    assert!(p1.total_bytes > 1_400_000_000);
    assert!(p1.speed_bps > 8_000_000.0);
    assert_eq!(p1.eta, Some(Duration::from_secs(135)));

    let unknown_speed_line = "[download]   0.5% of ~ 520.00MiB at Unknown B/s ETA Unknown";
    let p2 = YtDlpParser::parse_progress_line(unknown_speed_line).expect("line with Unknown B/s");
    assert!((p2.percent - 0.5).abs() < 0.01);
    assert!(p2.total_bytes > 500_000_000);
    assert_eq!(p2.speed_bps, 0.0);
    assert_eq!(p2.eta, None);
}

#[test]
fn test_resolve_yt_dlp_format_selector_presets_audio_and_no_ffmpeg_fallback() {
    use jdi_core::media::yt_dlp::{
        canonicalize_media_url, resolve_default_referer, resolve_yt_dlp_format_selector,
    };

    // 1080p with FFmpeg merges separate streams; without FFmpeg degrades to progressive MP4.
    assert_eq!(
        resolve_yt_dlp_format_selector("1080p", false, true, "https://www.youtube.com/watch?v=1"),
        "bestvideo*[height<=1080]+bestaudio/best[height<=1080]/best"
    );
    assert_eq!(
        resolve_yt_dlp_format_selector("1080p", false, false, "https://www.youtube.com/watch?v=1"),
        "best[height<=1080][ext=mp4]/best[height<=1080]/best"
    );

    // Single video-only DASH format ID auto-attaches +bestaudio when FFmpeg is present.
    assert_eq!(
        resolve_yt_dlp_format_selector("137", false, true, "https://www.youtube.com/watch?v=1"),
        "137+bestaudio/137/best"
    );

    // Embedded fallback ID never passes literal "embedded-0" to yt-dlp.
    assert_eq!(
        resolve_yt_dlp_format_selector("embedded-0", false, true, "https://movies.example/watch"),
        "bestvideo*+bestaudio/best"
    );

    // Audio platform (SoundCloud / ZingMP3) always selects audio-only without video merge.
    let sc_fmt = resolve_yt_dlp_format_selector(
        "best",
        false,
        true,
        "https://soundcloud.com/artist/track-name",
    );
    assert!(sc_fmt.contains("bestaudio") && !sc_fmt.contains("bestvideo"));

    // URL canonicalization and default Referer map.
    assert_eq!(
        canonicalize_media_url("https://www.bilibili.com/video/BV1xx411c7mD?spm_id_from=333&p=2"),
        "https://www.bilibili.com/video/BV1xx411c7mD?p=2"
    );
    assert_eq!(
        canonicalize_media_url("https://www.douyin.com/discover?modal_id=7321456789012345678"),
        "https://www.douyin.com/video/7321456789012345678"
    );
    assert_eq!(
        resolve_default_referer("https://www.bilibili.com/video/BV1xx411c7mD"),
        Some("https://www.bilibili.com/")
    );
    assert_eq!(
        resolve_default_referer("https://zingmp3.vn/bai-hat/demo.html"),
        Some("https://zingmp3.vn/")
    );
}

#[tokio::test]
async fn test_hybrid_direct_media_offload_to_multi_segment_http_engine() {
    use axum::body::Body;
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::Response;
    use axum::routing::get;
    use axum::Router;
    use jdi_core::engine::download_engine::DownloadEngine;
    use jdi_core::engine::hash_verifier::HashVerifier;
    use jdi_core::models::{
        DownloadProtocol, DownloadRequest, DownloadStatus, HashAlgorithmType, PortableSettings,
    };
    use jdi_core::traits::DownloadRepository;
    use jdi_data::{SqliteDatabase, SqliteDownloadRepository};
    use jdi_platform::OsPlatformServices;
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    let payload: Vec<u8> = (0..(2 * 1024 * 1024))
        .map(|i| ((i * 23 + 5) % 256) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let pay_shared = Arc::new(payload);

    let serve = move |headers: HeaderMap, data: Arc<Vec<u8>>| {
        let total = data.len();
        if let Some(raw) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
            if let Some(spec) = raw.strip_prefix("bytes=") {
                if let Some((s, e)) = spec.split_once('-') {
                    if let Ok(start) = s.parse::<usize>() {
                        let end = e.parse::<usize>().unwrap_or(total - 1).min(total - 1);
                        let slice = data[start..=end].to_vec();
                        return Response::builder()
                            .status(StatusCode::PARTIAL_CONTENT)
                            .header(header::CONTENT_TYPE, "video/mp4")
                            .header(header::ACCEPT_RANGES, "bytes")
                            .header(header::CONTENT_LENGTH, slice.len())
                            .header(
                                header::CONTENT_RANGE,
                                format!("bytes {start}-{end}/{total}"),
                            )
                            .body(Body::from(slice))
                            .unwrap();
                    }
                }
            }
        }
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "video/mp4")
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, total)
            .body(Body::from(data.as_ref().clone()))
            .unwrap()
    };

    let d1 = Arc::clone(&pay_shared);
    let d2 = Arc::clone(&pay_shared);
    let app = Router::new().route(
        "/clip.mp4",
        get(move |h: HeaderMap| {
            let d = Arc::clone(&d1);
            async move { serve(h, d) }
        })
        .head(move |h: HeaderMap| {
            let d = Arc::clone(&d2);
            async move { serve(h, d) }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDatabase::open(&dir.path().join("jdi.db")).unwrap();
    db.migrate().await.unwrap();
    let repo = Arc::new(SqliteDownloadRepository::new(db));
    let platform = Arc::new(OsPlatformServices::new(dir.path().to_path_buf()));
    let settings = PortableSettings {
        default_download_directory: dir.path().join("dl").to_string_lossy().into_owned(),
        default_max_connections: 4,
        ..Default::default()
    };
    // Intentionally attach NO yt-dlp media engine: direct .mp4 MUST offload to Rust HTTP engine!
    let engine = Arc::new(DownloadEngine::new(repo.clone(), platform, settings));
    engine.initialize().await.unwrap();

    let mut item = engine
        .enqueue(DownloadRequest {
            url: format!("http://127.0.0.1:{}/clip.mp4", addr.port()),
            save_directory: dir.path().join("dl").to_string_lossy().into_owned(),
            max_connections: Some(4),
            auto_start: false,
            ..Default::default()
        })
        .await
        .unwrap();
    item.protocol = DownloadProtocol::Media;
    item.media_format_id = Some("best".to_string());
    repo.upsert(&item).await.unwrap();

    engine.resume(&item.id).await.unwrap();

    let mut final_status = DownloadStatus::Queued;
    for _ in 0..100 {
        let cur = repo.get_by_id(&item.id).await.unwrap().unwrap();
        if matches!(
            cur.status,
            DownloadStatus::Completed | DownloadStatus::Failed
        ) {
            final_status = cur.status;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(final_status, DownloadStatus::Completed);
    let final_item = repo.get_by_id(&item.id).await.unwrap().unwrap();
    assert_eq!(final_item.protocol, DownloadProtocol::Http);
    let actual_sha = HashVerifier::compute(
        std::path::Path::new(&final_item.final_path),
        HashAlgorithmType::Sha256,
    )
    .await
    .unwrap();
    assert_eq!(actual_sha, expected_sha);
}

#[test]
fn test_validate_media_http_url_rejects_unsafe_inputs_and_canonicalizes() {
    use jdi_core::media::yt_dlp::validate_media_http_url;

    for bad in [
        "",
        "   ",
        "-o/tmp/pwn",
        "--exec=calc.exe",
        "file:///C:/Windows/win.ini",
        "javascript:alert(1)",
        "https://example.com/watch\n--exec=whoami",
        "ftp://example.com/video.mp4",
    ] {
        assert!(
            validate_media_http_url(bad).is_err(),
            "expected validate_media_http_url to reject '{bad}'"
        );
    }

    let bili = validate_media_http_url(
        "https://www.bilibili.com/video/BV1xx411c7mD/?spm_id_from=333.999&p=2#reply",
    )
    .unwrap();
    assert_eq!(bili, "https://www.bilibili.com/video/BV1xx411c7mD/?p=2");

    let douyin =
        validate_media_http_url("https://www.douyin.com/discover?modal_id=7123456789012345678")
            .unwrap();
    assert_eq!(douyin, "https://www.douyin.com/video/7123456789012345678");
}

#[tokio::test]
async fn test_embedded_resolver_blocks_local_and_metadata_ssrf() {
    use jdi_core::media::embedded_resolver::EmbeddedMediaStreamResolver;

    for target in [
        "http://127.0.0.1:17890/watch",
        "http://localhost:8080/embed",
        "http://169.254.169.254/latest/meta-data/",
        "http://192.168.1.1/player",
    ] {
        let res = EmbeddedMediaStreamResolver::resolve(target, None, None, None).await;
        assert!(
            res.is_none(),
            "expected embedded resolver to reject internal target '{target}'"
        );
    }
}

#[test]
fn test_v107_media_audio_bitrate_extractor_and_yt_dlp_quality_args() {
    let json = r#"{
        "title": "High-Res Synthwave Track",
        "uploader": "Synth Artist",
        "extractor_key": "YouTube",
        "duration": 215,
        "formats": [
            {"format_id": "137", "ext": "mp4", "height": 1080, "fps": 60, "vcodec": "avc1", "acodec": "none", "filesize": 45000000},
            {"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 128.0, "filesize": 3500000},
            {"format_id": "251", "ext": "webm", "vcodec": "none", "acodec": "opus", "abr": 160.4, "filesize": 4200000}
        ]
    }"#;

    let info =
        YtDlpParser::parse_info_json(json, "https://www.youtube.com/watch?v=test107").unwrap();
    assert_eq!(info.extractor.as_deref(), Some("YouTube"));
    assert_eq!(info.max_detected_audio_bitrate_kbps(), Some(160));
    let fmt_251 = info.formats.iter().find(|f| f.format_id == "251").unwrap();
    assert_eq!(fmt_251.audio_bitrate_kbps, Some(160));
    assert!(fmt_251.quality_label().contains("160 kbps"));

    // Lossy MP3 extraction respects explicit bitrate (`--audio-quality 320K`)
    let mp3_args = build_yt_dlp_args(&YtDlpDownloadRequest {
        url: "https://www.youtube.com/watch?v=test107".into(),
        format_id: "bestaudio/best".into(),
        output_template: "/tmp/out.%(ext)s".into(),
        audio_extract_format: Some("mp3".into()),
        audio_bitrate_kbps: Some(320),
        is_audio_only: true,
        ..Default::default()
    });
    let q_idx = mp3_args
        .iter()
        .position(|a| a == "--audio-quality")
        .unwrap();
    assert_eq!(mp3_args[q_idx + 1], "320K");

    // Lossless FLAC keeps `--audio-quality 0` regardless of custom kbps
    let flac_args = build_yt_dlp_args(&YtDlpDownloadRequest {
        url: "https://www.youtube.com/watch?v=test107".into(),
        format_id: "bestaudio/best".into(),
        output_template: "/tmp/out.%(ext)s".into(),
        audio_extract_format: Some("flac".into()),
        audio_bitrate_kbps: Some(320),
        is_audio_only: true,
        ..Default::default()
    });
    let fq_idx = flac_args
        .iter()
        .position(|a| a == "--audio-quality")
        .unwrap();
    assert_eq!(flac_args[fq_idx + 1], "0");
}
