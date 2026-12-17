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
