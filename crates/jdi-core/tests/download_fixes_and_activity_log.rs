use std::collections::HashMap;

use jdi_core::activity_log::redact_secrets;
use jdi_core::media::yt_dlp::{normalize_yt_dlp_format_id, try_extract_destination_path};
use jdi_core::protocols::http::{filter_google_auth_cookies, is_one_shot_or_live_relay_host};
use jdi_core::protocols::mirror_pool::{
    build_headers_for_url, is_same_google_drive_family, sanitize_cookie_header,
};
use jdi_core::ActivityLog;
use url::Url;

#[test]
fn test_google_drive_cookie_handoff_and_forbidden_header_sanitization() {
    let origin = Url::parse("https://drive.google.com/uc?id=123").unwrap();
    let takeout =
        Url::parse("https://takeout-download-drive.usercontent.google.com/download/abc").unwrap();
    let guc = Url::parse("https://doc-0c-4s-docs.googleusercontent.com/docs/securesc").unwrap();
    let evil = Url::parse("https://evil.example.com/file.zip").unwrap();

    assert!(is_same_google_drive_family(&origin, &takeout));
    assert!(is_same_google_drive_family(&origin, &guc));
    assert!(!is_same_google_drive_family(&origin, &evil));
    assert!(is_one_shot_or_live_relay_host(&takeout));
    assert!(!is_one_shot_or_live_relay_host(&origin));

    // Sanitizer preserves valid ASCII cookies even if one cookie contains non-ASCII UTF-8 bytes.
    let mixed = "SID=valid123; BAD=tiếng_việt; __Secure-1PSID=tok456; SID=dup_ignored";
    let clean = sanitize_cookie_header(mixed).unwrap();
    assert!(clean.contains("SID=valid123"));
    assert!(clean.contains("__Secure-1PSID=tok456"));
    assert!(!clean.contains("BAD="));
    assert!(!clean.contains("dup_ignored"));

    let auth_only =
        filter_google_auth_cookies("SID=s1; ANALYTICS_NOISE=junk; __Secure-1PSID=p1").unwrap();
    assert!(auth_only.contains("SID=s1"));
    assert!(auth_only.contains("__Secure-1PSID=p1"));
    assert!(!auth_only.contains("ANALYTICS_NOISE"));

    let mut raw_headers = HashMap::new();
    raw_headers.insert("Host".to_string(), "drive.google.com".to_string());
    raw_headers.insert("sec-fetch-site".to_string(), "same-origin".to_string());
    raw_headers.insert(
        "sec-ch-ua".to_string(),
        "\"Chromium\";v=\"131\"".to_string(),
    );
    raw_headers.insert(
        "Referer".to_string(),
        "https://drive.google.com/".to_string(),
    );
    raw_headers.insert("Accept-Encoding".to_string(), "gzip, br".to_string());

    let built_guc = build_headers_for_url(&origin, &guc, &raw_headers, Some("SID=secret123"));
    assert!(built_guc.get("host").is_none());
    assert!(built_guc.get("sec-fetch-site").is_none());
    assert!(built_guc.get("sec-ch-ua").is_none());
    assert!(built_guc.get("accept-encoding").is_none());
    assert_eq!(
        built_guc.get("cookie").and_then(|v| v.to_str().ok()),
        Some("SID=secret123")
    );
    assert!(built_guc
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ua| ua.contains("Chrome/")));

    // Cookies MUST be stripped on unrelated third-party hosts.
    let built_evil = build_headers_for_url(&origin, &evil, &raw_headers, Some("SID=secret123"));
    assert!(built_evil.get("cookie").is_none());
}

#[test]
fn test_normalize_yt_dlp_format_id_and_destination_path_parsing() {
    assert_eq!(
        normalize_yt_dlp_format_id("picker", false),
        "bestvideo*+bestaudio/best"
    );
    assert_eq!(normalize_yt_dlp_format_id("picker", true), "bestaudio/best");
    assert_eq!(
        normalize_yt_dlp_format_id("AUTO", false),
        "bestvideo*+bestaudio/best"
    );
    assert_eq!(
        normalize_yt_dlp_format_id("", false),
        "bestvideo*+bestaudio/best"
    );
    assert_eq!(normalize_yt_dlp_format_id("137+140", false), "137+140");

    assert_eq!(
        try_extract_destination_path(
            r#"[download] Destination: C:\Users\Test\Downloads\My Video.webm"#
        ),
        Some(r#"C:\Users\Test\Downloads\My Video.webm"#.to_string())
    );
    assert_eq!(
        try_extract_destination_path(
            r#"[Merger] Merging formats into "C:\Users\Test\Downloads\My Video.mkv""#
        ),
        Some(r#"C:\Users\Test\Downloads\My Video.mkv"#.to_string())
    );
    assert_eq!(
        try_extract_destination_path(
            r#"[ExtractAudio] Destination: C:\Users\Test\Downloads\Track.mp3"#
        ),
        Some(r#"C:\Users\Test\Downloads\Track.mp3"#.to_string())
    );
}

#[test]
fn test_activity_log_redacts_secrets_and_writes_to_sink() {
    let dir = tempfile::tempdir().unwrap();
    let log_file = dir.path().join("logs").join("activity.log");

    let cleaned = redact_secrets(
        "GET failed cookie: SID=abc123; Authorization: Bearer mysecrettoken123 apikey=xyz987",
    );
    assert!(!cleaned.contains("abc123"));
    assert!(!cleaned.contains("mysecrettoken123"));
    assert!(!cleaned.contains("xyz987"));
    assert!(cleaned.contains("[REDACTED]"));

    ActivityLog::set_file_sink(Some(log_file.clone()));
    ActivityLog::record("INFO", "Test", "hello cookie=topsecret");
    ActivityLog::set_file_sink(None);

    let snap = ActivityLog::snapshot(20);
    assert!(snap.contains("hello cookie=[REDACTED]"));
    assert!(!snap.contains("topsecret"));

    let disk = std::fs::read_to_string(&log_file).unwrap();
    assert!(disk.contains("hello cookie=[REDACTED]"));
    assert!(!disk.contains("topsecret"));
}
