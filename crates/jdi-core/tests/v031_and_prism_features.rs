use std::io::Write;
use std::path::Path;

use jdi_core::automation::post_processor::matches_domain_pattern;
use jdi_core::engine::zone::{format_zone_identifier, mark_file};
use jdi_core::media::converter::{
    build_convert_ffmpeg_args, parse_probe_output, plan_shrink, MediaConvertRequest,
    MediaProbeSummary, ShrinkGrade, ShrinkPreset, ShrinkVerdict,
};
use jdi_core::media::embedded_resolver::EmbeddedMediaStreamResolver;
use jdi_core::media::sponsorblock::{
    build_hash_prefix_url, parse_segments, SponsorBlockMode, DEFAULT_CATEGORIES,
    DEFAULT_SPONSORBLOCK_API,
};
use jdi_core::media::yt_dlp::{build_yt_dlp_args, YtDlpDownloadRequest};
use jdi_core::protocols::http::is_one_shot_or_live_relay_host;
use jdi_core::updates::github_updater::extract_update_zip_safely;
use url::Url;

#[test]
fn test_one_shot_relay_host_detection() {
    assert!(is_one_shot_or_live_relay_host(
        &Url::parse("https://dl.send-anywhere.com/file.zip").unwrap()
    ));
    assert!(is_one_shot_or_live_relay_host(
        &Url::parse("https://sendanywhe.re/abc").unwrap()
    ));
    assert!(is_one_shot_or_live_relay_host(
        &Url::parse("https://relay.example.com/web/v1/key/123456").unwrap()
    ));
    assert!(!is_one_shot_or_live_relay_host(
        &Url::parse("https://cdn.example.com/ubuntu.iso").unwrap()
    ));
}

#[test]
fn test_zone_identifier_strips_credentials_and_writes_ads_safely() {
    let host = Url::parse("https://alice:topsecret@cdn.example.com/installer.exe").unwrap();
    let payload = format_zone_identifier(Some(&host), Some("https://bob:pw@example.com/page"));
    assert!(payload.starts_with("[ZoneTransfer]\r\nZoneId=3\r\n"));
    assert!(payload.contains("HostUrl=https://cdn.example.com/installer.exe\r\n"));
    assert!(payload.contains("ReferrerUrl=https://example.com/page\r\n"));
    assert!(!payload.contains("topsecret"));
    assert!(!payload.contains("alice:"));
    assert!(!payload.contains("bob:"));

    // Non-HTTP(S)/FTP(S) schemes emit ZoneId=3 only.
    let magnet =
        Url::parse("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567").unwrap();
    let mag_payload = format_zone_identifier(Some(&magnet), Some("javascript:alert(1)"));
    assert_eq!(mag_payload, "[ZoneTransfer]\r\nZoneId=3\r\n");

    let dir = tempfile::tempdir().unwrap();
    let sample = dir.path().join("sample.bin");
    std::fs::write(&sample, b"hello").unwrap();
    mark_file(&sample, "https://cdn.example.com/sample.bin", None);
    assert!(sample.is_file());
}

#[test]
fn test_domain_scoped_post_processing_matcher() {
    assert!(matches_domain_pattern(
        "https://www.youtube.com/watch?v=123",
        "",
        "youtube.com"
    ));
    assert!(matches_domain_pattern(
        "https://cdn.tiktok.com/v/1.mp4",
        "",
        "youtube.com, *.tiktok.com"
    ));
    assert!(!matches_domain_pattern(
        "https://notyoutube.com/v/1.mp4",
        "",
        "youtube.com"
    ));
    assert!(matches_domain_pattern(
        "https://any.example.org/file.mkv",
        "",
        "*"
    ));
    assert!(matches_domain_pattern(
        "https://any.example.org/file.mkv",
        "",
        ""
    ));
}

#[test]
fn test_extract_update_zip_safely_blocks_zip_slip_and_extracts_valid_entries() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Valid ZIP
    let good_zip = dir.path().join("good.zip");
    {
        let f = std::fs::File::create(&good_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        zw.start_file("nested/hello.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"verified").unwrap();
        zw.finish().unwrap();
    }
    let out_good = dir.path().join("out_good");
    extract_update_zip_safely(&good_zip, &out_good).unwrap();
    assert_eq!(
        std::fs::read_to_string(out_good.join("nested/hello.txt")).unwrap(),
        "verified"
    );

    // 2. Malicious Zip-Slip ZIP
    let bad_zip = dir.path().join("bad.zip");
    {
        let f = std::fs::File::create(&bad_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        zw.start_file("../escape.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"evil").unwrap();
        zw.finish().unwrap();
    }
    let out_bad = dir.path().join("out_bad");
    assert!(extract_update_zip_safely(&bad_zip, &out_bad).is_err());
    assert!(!dir.path().join("escape.txt").exists());
}

#[test]
fn test_embedded_media_stream_resolver_extracts_hls_audio_jsonld_and_filters_ads() {
    assert!(!EmbeddedMediaStreamResolver::should_attempt_fallback(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
    ));
    assert!(!EmbeddedMediaStreamResolver::should_attempt_fallback(
        "https://cdn.example.com/movie.m3u8"
    ));
    assert!(EmbeddedMediaStreamResolver::should_attempt_fallback(
        "https://stream-site.example/watch/episode-1"
    ));

    let html = r#"
    <html>
      <head>
        <title>Episode 01 — Demo</title>
        <meta property="og:title" content="Episode 01 HD" />
        <meta property="og:image" content="//cdn.example/poster.jpg" />
        <meta property="og:audio" content="https://audio.example/track.mp3" />
        <script type="application/ld+json">
          {"@type":"VideoObject","contentUrl":"https:\/\/vod.example\/fallback.mp4"}
        </script>
      </head>
      <body>
        <button class="streaming-server btn-active" data-type="m3u8" data-link="https://hls.example/master.m3u8?tok=1">VIP</button>
        <video src="https://ads.doubleclick.net/1s_blank.mp4"></video>
      </body>
    </html>
    "#;
    let base = Url::parse("https://stream-site.example/watch/ep1").unwrap();
    let res = EmbeddedMediaStreamResolver::extract_from_html(html, &base);
    assert_eq!(res.title.as_deref(), Some("Episode 01 HD"));
    assert_eq!(
        res.thumbnail_url.as_deref(),
        Some("https://cdn.example/poster.jpg")
    );
    assert_eq!(
        res.candidates[0].stream_url,
        "https://hls.example/master.m3u8?tok=1"
    );
    assert_eq!(res.candidates[0].stream_kind, "hls");
    assert!(res
        .candidates
        .iter()
        .any(|c| c.stream_url == "https://vod.example/fallback.mp4"));
    assert!(res
        .candidates
        .iter()
        .any(|c| c.stream_url == "https://audio.example/track.mp3" && c.stream_kind == "audio"));
    assert!(!res
        .candidates
        .iter()
        .any(|c| c.stream_url.contains("doubleclick")));
}

#[test]
fn test_sponsorblock_hash_prefix_and_yt_dlp_v031_args() {
    let url = build_hash_prefix_url(DEFAULT_SPONSORBLOCK_API, "dQw4w9WgXcQ", DEFAULT_CATEGORIES);
    // Privacy check: raw video ID must NOT appear in request URL!
    assert!(!url.contains("dQw4w9WgXcQ"));
    assert!(url.contains("/api/skipSegments/"));

    let payload = r#"[
        {"videoID":"other","segments":[{"segment":[1.0,5.0],"category":"sponsor","actionType":"skip"}]},
        {"videoID":"target123","segments":[
            {"segment":[45.0,70.5],"category":"sponsor","actionType":"skip"},
            {"segment":[10.0,18.0],"category":"intro","actionType":"skip"}
        ]}
    ]"#;
    let segs = parse_segments(payload, "target123").unwrap();
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0].category, "intro");
    assert_eq!(segs[1].category, "sponsor");

    let req = YtDlpDownloadRequest {
        url: "https://www.youtube.com/watch?v=target123".into(),
        format_id: String::new(),
        output_template: "/tmp/out.%(ext)s".into(),
        audio_extract_format: Some("mp3".into()),
        is_audio_only: true,
        sponsorblock_mode: SponsorBlockMode::Remove,
        hls_resilient_fallback: true,
        referer: Some("https://should-omit-on-hls-fallback.example".into()),
        ..Default::default()
    };
    let args = build_yt_dlp_args(&req);
    assert!(args.contains(&"-x".to_string()));
    assert!(args.contains(&"--audio-format".to_string()));
    assert!(args.contains(&"mp3".to_string()));
    assert!(args.contains(&"--sponsorblock-remove".to_string()));
    assert!(args.contains(&"--hls-prefer-native".to_string()));
    assert!(!args.contains(&"--referer".to_string()));
}

#[test]
fn test_media_converter_probe_args_and_shrink_planner() {
    let stderr = "\
Input #0, matroska,webm, from 'sample.mkv':
  Duration: 00:01:00.00, start: 0.000000, bitrate: 8000 kb/s
  Stream #0:0: Video: h264 (High), yuv420p, 1920x1080, 60 fps, 60 tbr
  Stream #0:1: Audio: aac (LC), 48000 Hz, stereo, fltp, 192 kb/s
";
    let probe = parse_probe_output("sample.mkv", 60 * 1024 * 1024, stderr);
    assert!(probe.has_video);
    assert!(probe.has_audio);
    assert_eq!(probe.resolution.as_deref(), Some("1920x1080"));
    assert_eq!(probe.duration_secs, Some(60.0));
    assert_eq!(probe.audio_bitrate_kbps, Some(192));

    // 60s video into Discord 10 MB -> ~1.29 Mbps -> 720p Ok grade
    let plan = plan_shrink(&probe, ShrinkPreset::Discord10Mb.target_bytes());
    assert_eq!(plan.verdict, ShrinkVerdict::Ok);
    assert_eq!(plan.max_height, Some(720));
    assert_eq!(plan.grade, Some(ShrinkGrade::Ok));

    // File already smaller than 100 MB -> AlreadySmall
    let small = plan_shrink(&probe, 100 * 1024 * 1024);
    assert_eq!(small.verdict, ShrinkVerdict::AlreadySmall);

    // 2-hour video into 10 MB -> TooLong
    let long_probe = MediaProbeSummary {
        duration_secs: Some(7200.0),
        file_size_bytes: 2 * 1024 * 1024 * 1024,
        ..probe
    };
    assert_eq!(
        plan_shrink(&long_probe, ShrinkPreset::Discord10Mb.target_bytes()).verdict,
        ShrinkVerdict::TooLong
    );

    let args = build_convert_ffmpeg_args(
        &MediaConvertRequest {
            input_path: "in.mkv".into(),
            target_format: "mp4".into(),
            video_codec: "libx264".into(),
            crf: 21,
            max_height: Some(720),
            audio_bitrate_kbps: 192,
            trim_start: Some("00:00:05".into()),
            trim_end: Some("00:00:30".into()),
            ..Default::default()
        },
        Path::new("out.mp4"),
        true,
    )
    .unwrap();
    assert!(args.contains(&"-progress".to_string()));
    assert!(args.contains(&"pipe:1".to_string()));
    assert!(args.contains(&"-ss".to_string()));
    assert!(args.contains(&"-to".to_string()));
    assert!(args.contains(&"+faststart".to_string()));
}
